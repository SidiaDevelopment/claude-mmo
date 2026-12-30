//! State of one map and the order of its tick. The parts live in their own
//! files as further `impl MapState` blocks: [`super::view`] (who sees what),
//! [`super::combat`], [`super::monsters`], [`super::loot`],
//! [`super::progress`], [`super::fixtures`], [`super::townsfolk`],
//! [`super::operations`], [`super::shop`], [`super::trade`],
//! [`super::stories`], [`super::talk`], [`super::places`], [`super::hints`]
//! and [`super::offers`].

use std::collections::HashMap;
use std::sync::Arc;

use collision::path::{PathFinder, Region};
use collision::CollisionWorld;
use gamedata::ids::AreaId;
use gamedata::{GameData, MapDef};
use protocol::{
    EnteredWorld, EntityId, GameEvent, ItemId, ItemLocation, ItemView, MapId, MoveInput, ServerMsg,
    StoryId, TradeClosed, Vec3, EQUIP_SLOT_WEAPON, TICK_DT,
};
use rules::{Item, Place};
use story::{Entry, NodeId};
use uuid::Uuid;

use super::attributes::self_stats;
use super::belongings::Belongings;
use super::border::travel::Heard;
use super::border::{Area, Ghost};
use super::combat::{Blast, Fighter};
use super::fixtures::{Fixture, PortalEntry};
use super::grid::{Grid, GridEntry};
use super::hints::Hints;
use super::input::InputQueue;
use super::keeper::{Grant, KeeperLine};
use super::loot::Drop;
use super::monsters::{Monster, Respawn, Spawner};
use super::offers::Offer;
use super::outbox::Session;
use super::progress::{Earned, Kill};
use super::story_state::StoryState;
use super::talk::Conversation;
use super::timers::{Arrival, Timers};
use super::townsfolk::Townsfolk;
use super::trade::{DealCopy, Ended};
use super::view::{Broadcast, SETTLE_TICKS};
use crate::area::OwnerView;
use crate::social::Parties;

/// How far from where it should be a character may enter a map.
const ENTRY_SEARCH: f32 = 10.0;

/// What a character is while loaded, whether or not it stands on the map.
#[derive(Debug)]
pub struct Character {
    pub id: Uuid,
    pub name: String,
    pub position: Vec3,
    pub yaw: f32,
    pub hp: u32,
    pub mana: u32,
    xp: u64,
    /// Follows from `xp`.
    level: u8,
    pub(super) belongings: Belongings,
    pub(super) stories: StoryState,
}

impl Character {
    /// At full health and mana.
    pub(super) fn new(
        id: Uuid,
        name: String,
        xp: u64,
        belongings: Belongings,
        data: &GameData,
    ) -> Self {
        let mut character = Self {
            id,
            name,
            position: Vec3::default(),
            yaw: 0.0,
            hp: 0,
            mana: 0,
            xp,
            level: data.game.progression.level_for(xp).0,
            belongings,
            stories: StoryState::default(),
        };
        let stats = self_stats(&character, data);
        (character.hp, character.mana) = (stats.max_hp, stats.max_mana);
        character
    }

    /// All experience ever gained.
    pub fn xp(&self) -> u64 {
        self.xp
    }

    pub fn level(&self) -> u8 {
        self.level
    }

    pub(super) fn gain_xp(&mut self, amount: u32, data: &GameData) {
        (self.xp, self.level) = self.xp_after(amount, data);
    }

    /// All experience and the level after a gain.
    pub(super) fn xp_after(&self, amount: u32, data: &GameData) -> (u64, u8) {
        let xp = self.xp.saturating_add(u64::from(amount));
        (xp, data.game.progression.level_for(xp).0)
    }
}

/// A character that stands on the map.
pub struct Player {
    pub character: Character,
    /// None while its client is gone.
    pub session: Option<Session>,
    pub(super) input: InputQueue,
    pub(super) fighter: Fighter,
    /// At which this core owns it.
    pub(super) epoch: i64,
    pub(super) deal: Option<DealCopy>,
    pub(super) ended: Option<Ended>,
    /// On the way to another map: out of the game, though still here.
    pub(super) frozen: bool,
    /// The tick at which a requested logout takes effect.
    pub(super) logout: Option<u32>,
    pub(super) talk: Option<Conversation>,
    /// Places it has been at since they are an objective of a stage.
    pub(super) places: Vec<(StoryId, NodeId, story::Place)>,
    /// The areas it is in.
    pub(super) areas: Vec<AreaId>,
    /// It can use nothing before this tick.
    pub(super) use_ready: u32,
    /// Quests of the party that it can join.
    pub(super) offers: Vec<Offer>,
    pub(super) hints: Hints,
    /// Portals do not work for it before this tick.
    pub(super) portal_ready: u32,
    /// Its client gets new stats with the next update.
    pub(super) stats_changed: bool,
    /// Entities this player has been sent a `Spawn` for; sorted.
    pub(super) view: Vec<EntityId>,
    /// What its client was told about who owns what, if it wants to know.
    pub(super) owners: Option<OwnerView>,
    /// How often it was handed to another core.
    pub(super) hop: u32,
    /// Another core is about to own it; see [`super::border::crossing`].
    pub(super) crossing: bool,
    /// A handover did not work: there is no other attempt before this tick.
    pub(super) stays_until: u32,
    /// It has just come from another core and stays until this tick if it can.
    pub(super) settles_until: u32,
    /// What it was told by the core that it came from.
    pub(super) heard: Option<Heard>,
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

    /// Alive and in the game: can act and be hurt.
    pub fn is_active(&self) -> bool {
        !self.is_dead() && !self.frozen
    }

    pub fn sees(&self, id: EntityId) -> bool {
        self.view.binary_search(&id).is_ok()
    }

    pub fn send(&self, msg: &ServerMsg) {
        if let Some(session) = &self.session {
            session.send(msg);
        }
    }

    pub(super) fn send_stats(&mut self, data: &GameData) {
        self.stats_changed = false;
        let stats = self_stats(&self.character, data);
        self.send(&ServerMsg::Game(GameEvent::Stats(stats)));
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
    pub id: MapId,
    pub(super) data: Arc<GameData>,
    pub(super) def: MapDef,
    pub(super) collision: CollisionWorld,
    pub(super) grid: Grid,
    pub(super) tick: u32,
    pub(super) players: HashMap<EntityId, Player>,
    pub(super) monsters: HashMap<EntityId, Monster>,
    pub(super) drops: HashMap<EntityId, Drop>,
    pub(super) fixtures: HashMap<EntityId, Fixture>,
    pub(super) townsfolk: Townsfolk,
    pub(super) blasts: Vec<Blast>,
    pub(super) keeper: KeeperLine,
    /// Drops that the keeper was asked to give to somebody, by the id of the item.
    pub(super) grants: HashMap<Uuid, Grant>,
    pub(super) spawners: Vec<Spawner>,
    pub(super) respawns: Vec<Respawn>,
    pub(super) paths: PathFinder,
    /// Where players can get to from the spawn.
    walkable: Region,
    /// See `EnteredWorld::world_time_at_tick_zero`.
    pub(super) world_time_at_tick_zero: f64,
    /// The hour and the weather when they were last looked at for the hints.
    pub(super) sky: Option<(u8, story::Weather)>,
    /// What happened since clients were last updated.
    pub(super) broadcasts: Vec<Broadcast>,
    pub(super) scratch: Scratch,
    /// Monsters that died and were not yet rewarded for.
    pub(super) kills: Vec<Kill>,
    /// For the simulation to deal with after the tick.
    pub(super) earned: Vec<Earned>,
    /// Characters with an exchange that has to be started.
    pub(super) stirred: Vec<Uuid>,
    /// Quests that somebody has begun, for their party.
    pub(super) shares: Vec<(EntityId, Entry)>,
    pub(super) portal_entries: Vec<PortalEntry>,
    last_entity: u32,
    /// Set if this core runs only a part of the map.
    pub(super) area: Option<Area>,
    /// Copies of what is near and owned by the cores of other areas.
    pub(super) ghosts: HashMap<EntityId, Ghost>,
}

/// Ids of entities are unique among all cores of a map: above so many bits is the area that an
/// entity began to exist in.
const AREA_SHIFT: u32 = 28;

impl MapState {
    /// Fails if the map has no room for a player or for one of its monsters. `area`: the only one
    /// that is run here, `tick`: the current one.
    pub(super) fn new(
        def: MapDef,
        data: Arc<GameData>,
        keeper: KeeperLine,
        world_time_at_tick_zero: f64,
        area: Option<Area>,
        tick: u32,
    ) -> anyhow::Result<Self> {
        let collision = CollisionWorld::new(&def);
        let radius = data.game.player.radius;
        let Some(start) = collision.nearest_free(collision.ground_at(def.spawn), radius) else {
            anyhow::bail!("map {}: there is no free place for a player", def.key);
        };
        let walkable = match &area {
            None => Region::around(&def, &collision, radius, start),
            Some(area) => {
                let (min, max) = area.window();
                Region::largest(&def, &collision, radius, min, max)
            }
        };
        let spawners = Spawner::load(&def, &data, &collision, area.as_ref())?;
        let townsfolk = Townsfolk::of(&def, &data, &collision, area.as_ref());
        let mut map = Self {
            id: def.id,
            grid: Grid::new(def.min, def.max, data.game.world.view_distance),
            data,
            def,
            collision,
            tick,
            players: HashMap::new(),
            monsters: HashMap::new(),
            drops: HashMap::new(),
            fixtures: HashMap::new(),
            townsfolk,
            blasts: Vec::new(),
            keeper,
            grants: HashMap::new(),
            spawners,
            respawns: Vec::new(),
            paths: PathFinder::default(),
            walkable,
            world_time_at_tick_zero,
            sky: None,
            broadcasts: Vec::new(),
            scratch: Scratch::default(),
            kills: Vec::new(),
            earned: Vec::new(),
            stirred: Vec::new(),
            shares: Vec::new(),
            portal_entries: Vec::new(),
            // A core that starts again must not give out numbers that live on elsewhere.
            last_entity: area.as_ref().map_or(0, |_| fastrand::u32(..)),
            area,
            ghosts: HashMap::new(),
        };
        let def = map.def.clone();
        map.place_fixtures(&def);
        map.populate();
        map.settle_townsfolk();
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

    /// Before anything of this tick is done.
    pub(super) fn begin_tick(&mut self, tick: u32) {
        self.tick = tick;
    }

    /// One step of everything on the map.
    pub fn tick(&mut self, parties: &Parties) {
        self.move_players();
        self.auto_attack();
        self.strike_blasts();
        self.move_monsters();
        self.move_townsfolk();
        self.reward_kills(parties);
        self.regenerate();
        self.expire_drops();
        self.respawn_monsters();
        self.check_deals();
        self.check_talks();
        self.check_places();
        self.check_escorts();
        self.check_times();
        self.offer_quests(parties);
        self.remind_keeper();
        self.check_portals();
        self.share_broadcasts();
        self.update_clients();
        self.show_owners();
        self.update_hints();
    }

    // ----------------------------------------------------------- players

    /// Where a character that should be at `wanted` enters the map: there or
    /// close to it, but if that is impossible at the map's spawn. Its height is
    /// always that of the ground: the map may have changed since it was saved.
    /// A place from which one cannot walk to the spawn, such as the inside of
    /// a new building, does not count.
    pub fn entry_position(&self, wanted: Vec3) -> Vec3 {
        let nearest = Some(wanted)
            .filter(Vec3::is_finite)
            .and_then(|p| self.collision.nearest_free(p, self.data.game.player.radius))
            .filter(|p| collision::distance(*p, wanted) <= ENTRY_SEARCH)
            .filter(|p| self.walkable.contains(&self.collision, *p));
        nearest.unwrap_or_else(|| self.spawn_position())
    }

    /// A free position scattered around the map's spawn.
    pub(super) fn spawn_position(&self) -> Vec3 {
        // `new` checked that there is a free one.
        self.scatter(
            self.def.spawn,
            self.def.spawn_radius,
            self.data.game.player.radius,
        )
        .unwrap_or_else(|| self.collision.ground_at(self.def.spawn))
    }

    /// A random free position within `distance` of `center`, or the nearest
    /// free one if there is hardly any room.
    pub(super) fn scatter(&self, center: [f32; 2], distance: f32, radius: f32) -> Option<Vec3> {
        for _ in 0..16 {
            let angle = fastrand::f32() * std::f32::consts::TAU;
            // The square root spreads the points evenly over the disc.
            let distance = fastrand::f32().sqrt() * distance;
            let p = self.collision.ground_at([
                center[0] + angle.cos() * distance,
                center[1] + angle.sin() * distance,
            ]);
            if self.collision.is_free(p, radius) {
                return Some(p);
            }
        }
        let center = self.collision.ground_at(center);
        self.collision.nearest_free(center, radius)
    }

    /// Puts a character on the map. Others see it from the next tick on.
    pub(super) fn insert_player(
        &mut self,
        character: Character,
        epoch: i64,
        arrival: Arrival,
    ) -> EntityId {
        let id = self.new_entity_id();
        self.show(id, character.position, character.yaw, true);
        let (fighter, input) = arrival.timers(self.tick, &self.data);
        self.players.insert(
            id,
            Player {
                character,
                session: None,
                input,
                fighter,
                epoch,
                deal: None,
                ended: None,
                frozen: false,
                logout: None,
                talk: None,
                places: Vec::new(),
                areas: Vec::new(),
                use_ready: self.tick,
                offers: Vec::new(),
                hints: Hints::default(),
                portal_ready: self.tick,
                stats_changed: false,
                view: Vec::new(),
                owners: None,
                hop: 0,
                crossing: false,
                stays_until: self.tick,
                settles_until: self.tick,
                heard: None,
            },
        );
        id
    }

    pub fn remove_player(&mut self, id: EntityId) -> Option<Departed> {
        self.leave_deal(id, TradeClosed::PartnerLeft, None);
        self.lose_followers(id);
        let mut player = self.players.remove(&id)?;
        self.grid.remove(id, player.character.position);
        let character = &mut player.character;
        character.stories.uncertain = character.belongings.exchange_in_flight();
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
        // An earlier session was trading, not this one.
        self.leave_deal(id, TradeClosed::PartnerLeft, None);
        self.end_talk(id, None);
        let Some(player) = self.players.get_mut(&id) else {
            return;
        };
        player.view.clear();
        player.heard = None;
        player.stats_changed = false;
        player.input.clear_pending();
        player.fighter.target = None;
        // Whoever is somewhere now has come there.
        player.places.clear();
        player.areas.clear();
        // Its client does not know of a countdown.
        player.logout = None;
        // Requests of an earlier session have nobody left to answer.
        player.character.belongings.start_session();
        player.session = Some(session);
        let Some(player) = self.players.get(&id) else {
            return;
        };
        player.send(&ServerMsg::EnteredWorld(Box::new(EnteredWorld {
            character_id: player.character.id,
            map: self.id,
            you: id,
            position: player.character.position,
            yaw: player.character.yaw,
            stats: self_stats(&player.character, &self.data),
            dead: player.is_dead(),
            items: player
                .character
                .belongings
                .inventory()
                .items()
                .map(item_view)
                .collect(),
            next_input_seq: player.input.next_seq(),
            world_time_at_tick_zero: self.world_time_at_tick_zero,
        })));
        self.enter_stories(id);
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
            if !player.is_active() {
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

    // ---------------------------------------------------------- entities

    pub(super) fn new_entity_id(&mut self) -> EntityId {
        loop {
            self.last_entity = self.last_entity.wrapping_add(1);
            let id = match &self.area {
                None => EntityId(self.last_entity),
                Some(area) => {
                    let counter = self.last_entity & ((1 << AREA_SHIFT) - 1);
                    EntityId((u32::from(area.index) + 1) << AREA_SHIFT | counter)
                }
            };
            let used = self.players.contains_key(&id)
                || self.monsters.contains_key(&id)
                || self.drops.contains_key(&id)
                || self.fixtures.contains_key(&id)
                || self.ghosts.contains_key(&id)
                || self.townsfolk.person(id).is_some();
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

/// The weapon others see.
pub fn weapon(character: &Character) -> Option<ItemId> {
    character
        .belongings
        .inventory()
        .at(Place::Equipped(EQUIP_SLOT_WEAPON))
        .map(|i| i.template)
}

pub fn item_view(item: &Item) -> ItemView {
    let (location, slot) = match item.place {
        Place::Bag(slot) => (ItemLocation::Bag, slot),
        Place::Equipped(slot) => (ItemLocation::Equipped, slot),
    };
    ItemView {
        id: item.id,
        template: item.template,
        location,
        slot,
        quantity: item.quantity,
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
