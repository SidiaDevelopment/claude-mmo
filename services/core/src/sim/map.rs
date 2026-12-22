//! State and per-tick work of one map: movement and interest management.

use std::collections::HashMap;
use std::sync::Arc;

use collision::CollisionWorld;
use gamedata::{MapDef, PlayerConfig, WorldConfig};
use protocol::{
    EnteredWorld, EntityId, EntityKind, EntityMove, EntitySpawn, GameEvent, MoveAck, MoveInput,
    MoveUpdate, SelfStats, ServerMsg, Vec3, TICK_DT,
};
use uuid::Uuid;

use super::grid::{Grid, GridEntry};
use super::input::InputQueue;
use super::outbox::Session;

/// An entity that stopped stays in the movement updates for this many more
/// ticks. Updates are unreliable: without the repeats, losing the last one
/// would leave the entity standing in the wrong place on that client.
pub const SETTLE_TICKS: u32 = 5;

/// What a character is while loaded, whether or not it stands on the map.
#[derive(Debug, Clone, PartialEq)]
pub struct Character {
    pub id: Uuid,
    pub name: String,
    pub position: Vec3,
    pub yaw: f32,
    pub hp: u32,
}

/// A character that stands on the map.
pub struct Player {
    pub character: Character,
    /// None while its gateway link is broken.
    pub session: Option<Session>,
    input: InputQueue,
    /// Entities this player has been sent a `Spawn` for; sorted.
    view: Vec<EntityId>,
}

impl Player {
    fn is_dead(&self) -> bool {
        self.character.hp == 0
    }
}

/// Buffers reused by every tick to avoid allocating.
#[derive(Default)]
struct Scratch {
    inputs: Vec<MoveInput>,
    viewers: Vec<EntityId>,
    near: Vec<GridEntry>,
}

pub struct MapState {
    pub key: Arc<str>,
    def: MapDef,
    rules: PlayerConfig,
    view_distance: f32,
    collision: CollisionWorld,
    grid: Grid,
    players: HashMap<EntityId, Player>,
    last_entity: u32,
    scratch: Scratch,
}

impl MapState {
    /// Fails if the map has no room for a player.
    pub fn new(def: MapDef, rules: PlayerConfig, world: &WorldConfig) -> anyhow::Result<Self> {
        let collision = CollisionWorld::new(&def);
        let spawn = Vec3::new(def.spawn[0], collision::GROUND_Y, def.spawn[1]);
        if collision.nearest_free(spawn, rules.radius).is_none() {
            anyhow::bail!("map {}: there is no free place for a player", def.key);
        }
        Ok(Self {
            key: def.key.as_str().into(),
            grid: Grid::new(def.min, def.max, world.view_distance),
            view_distance: world.view_distance,
            def,
            rules,
            collision,
            players: HashMap::new(),
            last_entity: 0,
            scratch: Scratch::default(),
        })
    }

    pub fn player(&self, id: EntityId) -> Option<&Player> {
        self.players.get(&id)
    }

    pub fn player_mut(&mut self, id: EntityId) -> Option<&mut Player> {
        self.players.get_mut(&id)
    }

    /// Where a character saved at `saved` enters the map: there if the place
    /// is free, otherwise at the map's spawn.
    pub fn entry_position(&self, saved: Vec3) -> Vec3 {
        if self.collision.is_free(saved, self.rules.radius) {
            return Vec3 {
                y: collision::GROUND_Y,
                ..saved
            };
        }
        self.spawn_position()
    }

    /// A free position scattered around the map's spawn.
    fn spawn_position(&self) -> Vec3 {
        let center = Vec3::new(self.def.spawn[0], collision::GROUND_Y, self.def.spawn[1]);
        for _ in 0..16 {
            let angle = fastrand::f32() * std::f32::consts::TAU;
            // The square root spreads the points evenly over the disc.
            let distance = fastrand::f32().sqrt() * self.def.spawn_radius;
            let p = Vec3::new(
                center.x + angle.cos() * distance,
                center.y,
                center.z + angle.sin() * distance,
            );
            if self.collision.is_free(p, self.rules.radius) {
                return p;
            }
        }
        // `new` checked that there is one.
        self.collision
            .nearest_free(center, self.rules.radius)
            .unwrap_or(center)
    }

    /// Puts a character on the map. Others see it from the next tick on.
    pub fn insert_player(&mut self, character: Character, tick: u32) -> EntityId {
        let id = self.new_entity_id();
        self.grid.insert(GridEntry {
            id,
            position: character.position,
            yaw: character.yaw,
            moved_tick: tick,
        });
        self.players.insert(
            id,
            Player {
                character,
                session: None,
                input: InputQueue::default(),
                view: Vec::new(),
            },
        );
        id
    }

    pub fn remove_player(&mut self, id: EntityId) -> Option<Player> {
        let player = self.players.remove(&id)?;
        self.grid.remove(id, player.character.position);
        Some(player)
    }

    /// Binds a session to a player and tells the client where it is. The
    /// surroundings follow in the next [`tick`](Self::tick).
    pub fn attach(&mut self, id: EntityId, session: Session) {
        let Some(player) = self.players.get_mut(&id) else {
            return;
        };
        player.view.clear();
        player.input.clear_pending();
        session.send(&ServerMsg::EnteredWorld(Box::new(EnteredWorld {
            character_id: player.character.id,
            map: self.key.to_string(),
            you: id,
            position: player.character.position,
            yaw: player.character.yaw,
            stats: SelfStats {
                hp: player.character.hp,
                max_hp: self.rules.max_hp,
                attack: self.rules.base_attack,
            },
            dead: player.is_dead(),
            items: Vec::new(),
            next_input_seq: player.input.next_seq(),
        })));
        player.session = Some(session);
    }

    pub fn push_inputs(&mut self, id: EntityId, inputs: &[MoveInput]) {
        if let Some(player) = self.players.get_mut(&id) {
            player.input.push(inputs);
        }
    }

    pub fn tick(&mut self, tick: u32) {
        self.move_players(tick);
        self.update_clients(tick);
    }

    fn move_players(&mut self, tick: u32) {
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
                    self.rules.move_speed,
                    self.rules.radius,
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
                        position,
                        yaw,
                        moved_tick: tick,
                    },
                );
            }
        }
    }

    /// Sends every attached player what appeared, disappeared and moved
    /// around it, and its own acknowledged position.
    fn update_clients(&mut self, tick: u32) {
        let mut viewers = std::mem::take(&mut self.scratch.viewers);
        let mut near = std::mem::take(&mut self.scratch.near);
        viewers.clear();
        viewers.extend(
            self.players
                .iter()
                .filter(|(_, p)| p.session.is_some())
                .map(|(id, _)| *id),
        );

        for viewer_id in &viewers {
            let Some(viewer) = self.players.get(viewer_id) else {
                continue;
            };
            let Some(session) = &viewer.session else {
                continue;
            };
            near.clear();
            self.grid
                .for_each_within(viewer.character.position, self.view_distance, |e| {
                    if e.id != *viewer_id {
                        near.push(*e);
                    }
                });
            near.sort_unstable_by_key(|e| e.id);

            // Both lists are sorted: walk them side by side.
            let mut entities = Vec::new();
            let mut known = viewer.view.iter().copied().peekable();
            let mut view_changed = false;
            for entry in &near {
                while let Some(gone) = known.next_if(|id| *id < entry.id) {
                    session.send_event(GameEvent::Despawn { id: gone });
                    view_changed = true;
                }
                if known.next_if_eq(&entry.id).is_none() {
                    if let Some(spawn) = self.describe(entry) {
                        session.send_event(GameEvent::Spawn(spawn));
                    }
                    view_changed = true;
                } else if tick.wrapping_sub(entry.moved_tick) <= SETTLE_TICKS {
                    entities.push(EntityMove {
                        id: entry.id,
                        position: entry.position,
                        yaw: entry.yaw,
                    });
                }
            }
            for gone in known {
                session.send_event(GameEvent::Despawn { id: gone });
                view_changed = true;
            }

            let ack = MoveAck {
                input_seq: viewer.input.last_seq(),
                position: viewer.character.position,
            };
            session.send_moves(&MoveUpdate {
                tick,
                ack: Some(ack),
                entities,
            });

            if view_changed {
                if let Some(viewer) = self.players.get_mut(viewer_id) {
                    viewer.view.clear();
                    viewer.view.extend(near.iter().map(|e| e.id));
                }
            }
        }
        self.scratch.viewers = viewers;
        self.scratch.near = near;
    }

    fn describe(&self, entry: &GridEntry) -> Option<EntitySpawn> {
        let player = self.players.get(&entry.id)?;
        Some(EntitySpawn {
            id: entry.id,
            position: entry.position,
            yaw: entry.yaw,
            kind: EntityKind::Player {
                name: player.character.name.clone(),
                hp: player.character.hp,
                max_hp: self.rules.max_hp,
                dead: player.is_dead(),
                weapon: None,
            },
        })
    }

    fn new_entity_id(&mut self) -> EntityId {
        loop {
            self.last_entity = self.last_entity.wrapping_add(1);
            let id = EntityId(self.last_entity);
            if !self.players.contains_key(&id) {
                return id;
            }
        }
    }
}
