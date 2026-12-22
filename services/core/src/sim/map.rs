//! State of one map and the order of its tick. The parts live in their own
//! files as further `impl MapState` blocks: [`super::view`] (who sees what),
//! [`super::combat`], [`super::monsters`] and [`super::loot`].

use std::collections::HashMap;
use std::sync::Arc;

use collision::{CollisionWorld, GROUND_Y};
use gamedata::{GameData, MapDef};
use protocol::{
    EnteredWorld, EntityId, ItemLocation, ItemView, MoveInput, SelfStats, ServerMsg, Vec3,
    EQUIP_SLOT_WEAPON, TICK_DT,
};
use rules::{Item, Place};
use uuid::Uuid;

use super::combat::Fighter;
use super::grid::{Grid, GridEntry};
use super::input::{InputQueue, MAX_BURST};
use super::items::CharacterItems;
use super::loot::Drop;
use super::monsters::{Monster, Respawn, Spawner};
use super::outbox::Session;
use super::path::PathFinder;
use super::view::{Broadcast, SETTLE_TICKS};

/// What a character is while loaded, whether or not it stands on the map.
#[derive(Debug)]
pub struct Character {
    pub id: Uuid,
    pub name: String,
    pub position: Vec3,
    pub yaw: f32,
    pub hp: u32,
    pub items: CharacterItems,
}

/// A character that stands on the map.
pub struct Player {
    pub character: Character,
    /// None while its gateway link is broken.
    pub session: Option<Session>,
    pub(super) input: InputQueue,
    pub(super) fighter: Fighter,
    /// Entities this player has been sent a `Spawn` for; sorted.
    pub(super) view: Vec<EntityId>,
}

/// What limits how fast a character acts. Kept for a while after it has left
/// the map, so that leaving and entering again gains nothing.
pub struct Timers {
    fighter: Fighter,
    input: InputQueue,
    left: u32,
}

impl Timers {
    /// Whether entering with these is no different from entering without.
    pub fn are_over(&self, tick: u32) -> bool {
        tick >= self
            .fighter
            .settled_at()
            .max(self.left.saturating_add(MAX_BURST))
    }
}

/// A character taken off the map.
pub struct Departed {
    pub character: Character,
    pub session: Option<Session>,
    pub timers: Timers,
}

impl Player {
    pub fn is_dead(&self) -> bool {
        self.character.hp == 0
    }

    pub fn sees(&self, id: EntityId) -> bool {
        self.view.binary_search(&id).is_ok()
    }

    pub fn send(&self, msg: &ServerMsg) {
        if let Some(session) = &self.session {
            session.send(msg);
        }
    }
}

/// Buffers reused by every tick to avoid allocating.
#[derive(Default)]
pub(super) struct Scratch {
    pub inputs: Vec<MoveInput>,
    pub viewers: Vec<EntityId>,
    pub near: Vec<GridEntry>,
    pub gone: Vec<EntityId>,
}

pub struct MapState {
    pub key: Arc<str>,
    pub(super) data: Arc<GameData>,
    pub(super) def: MapDef,
    pub(super) collision: CollisionWorld,
    pub(super) grid: Grid,
    pub(super) tick: u32,
    pub(super) players: HashMap<EntityId, Player>,
    pub(super) monsters: HashMap<EntityId, Monster>,
    pub(super) drops: HashMap<EntityId, Drop>,
    pub(super) spawners: Vec<Spawner>,
    pub(super) respawns: Vec<Respawn>,
    pub(super) paths: PathFinder,
    /// What happened since clients were last updated.
    pub(super) broadcasts: Vec<Broadcast>,
    pub(super) scratch: Scratch,
    last_entity: u32,
}

impl MapState {
    /// Fails if the map has no room for a player or for one of its monsters.
    pub fn new(def: MapDef, data: Arc<GameData>) -> anyhow::Result<Self> {
        let collision = CollisionWorld::new(&def);
        let spawn = Vec3::new(def.spawn[0], GROUND_Y, def.spawn[1]);
        if collision
            .nearest_free(spawn, data.game.player.radius)
            .is_none()
        {
            anyhow::bail!("map {}: there is no free place for a player", def.key);
        }
        let spawners = Spawner::load(&def, &data, &collision)?;
        let mut map = Self {
            key: def.key.as_str().into(),
            grid: Grid::new(def.min, def.max, data.game.world.view_distance),
            data,
            def,
            collision,
            tick: 0,
            players: HashMap::new(),
            monsters: HashMap::new(),
            drops: HashMap::new(),
            spawners,
            respawns: Vec::new(),
            paths: PathFinder::default(),
            broadcasts: Vec::new(),
            scratch: Scratch::default(),
            last_entity: 0,
        };
        map.populate();
        Ok(map)
    }

    pub fn player(&self, id: EntityId) -> Option<&Player> {
        self.players.get(&id)
    }

    pub fn player_mut(&mut self, id: EntityId) -> Option<&mut Player> {
        self.players.get_mut(&id)
    }

    pub fn monster_count(&self) -> usize {
        self.monsters.len()
    }

    /// One step of everything on the map.
    pub fn tick(&mut self, tick: u32) {
        self.tick = tick;
        self.move_players();
        self.auto_attack();
        self.move_monsters();
        self.regenerate();
        self.expire_drops();
        self.respawn_monsters();
        self.update_clients();
    }

    // ----------------------------------------------------------- players

    /// Where a character saved at `saved` enters the map: there if the place
    /// is free, otherwise at the map's spawn.
    pub fn entry_position(&self, saved: Vec3) -> Vec3 {
        if self.collision.is_free(saved, self.data.game.player.radius) {
            return Vec3 {
                y: GROUND_Y,
                ..saved
            };
        }
        self.spawn_position()
    }

    /// A free position scattered around the map's spawn.
    pub(super) fn spawn_position(&self) -> Vec3 {
        // `new` checked that there is a free one.
        self.scatter(
            self.def.spawn,
            self.def.spawn_radius,
            self.data.game.player.radius,
        )
        .unwrap_or(Vec3::new(self.def.spawn[0], GROUND_Y, self.def.spawn[1]))
    }

    /// A random free position within `distance` of `center`, or the nearest
    /// free one if there is hardly any room.
    pub(super) fn scatter(&self, center: [f32; 2], distance: f32, radius: f32) -> Option<Vec3> {
        let center = Vec3::new(center[0], GROUND_Y, center[1]);
        for _ in 0..16 {
            let angle = fastrand::f32() * std::f32::consts::TAU;
            // The square root spreads the points evenly over the disc.
            let distance = fastrand::f32().sqrt() * distance;
            let p = Vec3::new(
                center.x + angle.cos() * distance,
                GROUND_Y,
                center.z + angle.sin() * distance,
            );
            if self.collision.is_free(p, radius) {
                return Some(p);
            }
        }
        self.collision.nearest_free(center, radius)
    }

    /// Puts a character on the map. Others see it from the next tick on.
    /// `timers` are those of its last stay, if that was recent.
    pub fn insert_player(&mut self, character: Character, timers: Option<Timers>) -> EntityId {
        let id = self.new_entity_id();
        self.show(id, character.position, character.yaw, true);
        let (fighter, input) = match timers.filter(|t| !t.are_over(self.tick)) {
            Some(t) => (t.fighter, t.input.resume(self.tick.saturating_sub(t.left))),
            None => (Fighter::new(self.tick), InputQueue::default()),
        };
        self.players.insert(
            id,
            Player {
                character,
                session: None,
                input,
                fighter,
                view: Vec::new(),
            },
        );
        id
    }

    pub fn remove_player(&mut self, id: EntityId) -> Option<Departed> {
        let mut player = self.players.remove(&id)?;
        self.grid.remove(id, player.character.position);
        for drop in player.character.items.abandon() {
            self.free_drop(drop);
        }
        Some(Departed {
            character: player.character,
            session: player.session,
            timers: Timers {
                fighter: player.fighter,
                input: player.input,
                left: self.tick,
            },
        })
    }

    /// Binds a session to a player and tells the client where it is. The
    /// surroundings follow in the next [`tick`](Self::tick).
    pub fn attach(&mut self, id: EntityId, session: Session) {
        let Some(player) = self.players.get_mut(&id) else {
            return;
        };
        player.view.clear();
        player.input.clear_pending();
        player.fighter.target = None;
        // Requests of an earlier session have nobody left to answer.
        let freed = player.character.items.start_session();
        player.session = Some(session);
        for drop in freed {
            self.free_drop(drop);
        }
        let Some(player) = self.players.get(&id) else {
            return;
        };
        player.send(&ServerMsg::EnteredWorld(Box::new(EnteredWorld {
            character_id: player.character.id,
            map: self.key.to_string(),
            you: id,
            position: player.character.position,
            yaw: player.character.yaw,
            stats: self.stats(&player.character),
            dead: player.is_dead(),
            items: player
                .character
                .items
                .inventory()
                .items()
                .map(item_view)
                .collect(),
            next_input_seq: player.input.next_seq(),
        })));
    }

    pub fn push_inputs(&mut self, id: EntityId, inputs: &[MoveInput]) {
        if let Some(player) = self.players.get_mut(&id) {
            player.input.push(inputs);
        }
    }

    fn move_players(&mut self) {
        let rules = &self.data.game.player;
        for (id, player) in &mut self.players {
            player.input.take(&mut self.scratch.inputs);
            if player.is_dead() {
                continue;
            }
            let (from, from_yaw) = (player.character.position, player.character.yaw);
            for input in &self.scratch.inputs {
                player.character.position = self.collision.step(
                    player.character.position,
                    input.dir,
                    rules.move_speed,
                    rules.radius,
                    TICK_DT,
                );
                if input.yaw.is_finite() {
                    player.character.yaw = input.yaw;
                }
            }
            let (position, yaw) = (player.character.position, player.character.yaw);
            if position != from || yaw != from_yaw {
                self.grid.update(
                    from,
                    GridEntry {
                        id: *id,
                        is_player: true,
                        position,
                        yaw,
                        moved_tick: self.tick,
                    },
                );
            }
        }
    }

    pub fn stats(&self, character: &Character) -> SelfStats {
        SelfStats {
            hp: character.hp,
            max_hp: self.data.game.player.max_hp,
            attack: self.attack_power(character),
        }
    }

    /// Base attack plus that of everything equipped.
    pub fn attack_power(&self, character: &Character) -> u32 {
        let equipped = character
            .items
            .inventory()
            .items()
            .filter(|i| matches!(i.place, Place::Equipped(_)));
        equipped
            .filter_map(|i| self.data.items.get(&i.template))
            .fold(self.data.game.player.base_attack, |sum, item| {
                sum.saturating_add(item.attack)
            })
    }

    // ---------------------------------------------------------- entities

    pub(super) fn new_entity_id(&mut self) -> EntityId {
        loop {
            self.last_entity = self.last_entity.wrapping_add(1);
            let id = EntityId(self.last_entity);
            let used = self.players.contains_key(&id)
                || self.monsters.contains_key(&id)
                || self.drops.contains_key(&id);
            if !used {
                return id;
            }
        }
    }

    /// Adds an entity to the grid, not counted as having moved.
    pub(super) fn show(&mut self, id: EntityId, position: Vec3, yaw: f32, is_player: bool) {
        let moved_tick = self.tick.wrapping_sub(SETTLE_TICKS + 1);
        self.grid.insert(GridEntry {
            id,
            is_player,
            position,
            yaw,
            moved_tick,
        });
    }
}

/// Template key of the weapon others see.
pub fn weapon(character: &Character) -> Option<String> {
    character
        .items
        .inventory()
        .at(Place::Equipped(EQUIP_SLOT_WEAPON))
        .map(|i| i.template.clone())
}

pub fn item_view(item: &Item) -> ItemView {
    let (location, slot) = match item.place {
        Place::Bag(slot) => (ItemLocation::Bag, slot),
        Place::Equipped(slot) => (ItemLocation::Equipped, slot),
    };
    ItemView {
        id: item.id,
        template: item.template.clone(),
        location,
        slot,
    }
}

/// A duration in ticks, rounded up.
pub fn ticks(ms: u32) -> u32 {
    let tick_ms = 1000 / protocol::TICK_HZ;
    ms.div_ceil(tick_ms).max(1)
}

/// The yaw that faces along (x, z), by the convention of `MoveInput::yaw`.
pub fn facing(from: Vec3, to: Vec3) -> Option<f32> {
    let (x, z) = (to.x - from.x, to.z - from.z);
    (x * x + z * z > 1e-8).then(|| x.atan2(z))
}
