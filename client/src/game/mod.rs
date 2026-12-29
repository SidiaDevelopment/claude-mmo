//! State of the game while in the world: what the server told us, plus the
//! prediction of our own movement. No drawing, no UI, no networking: server
//! messages go in through [`World::on_event`] and [`World::on_moves`], and
//! requests come out through [`World::take_requests`].
//!
//! `now` is always the local time in seconds.

pub mod cues;
pub mod effects;
pub mod entities;
pub mod goals;
mod intents;
pub mod interpolation;
pub mod inventory;
pub mod log;
pub mod marks;
pub mod names;
pub mod prediction;
pub mod progress;
pub mod quests;
mod server;
pub mod shop;
pub mod skills;
pub mod talk;
pub mod targeting;
#[cfg(test)]
pub mod testing;
#[cfg(test)]
mod tests;
pub mod trade;

use std::collections::{BTreeMap, HashMap, VecDeque};
use std::sync::Arc;

use anyhow::Context as _;
use character::camera::raised;
pub use character::steps::{to_glam, to_wire};
use collision::CollisionWorld;
use engine::Vec3;
use gamedata::{GameData, MapDef, Obstacle};
use protocol::{
    EnteredWorld, EntityId, GameRequest, ItemId, ItemRequest, MapId, Mark, ObjectId, SelfStats,
    ShopRequest, StoryId,
};

use cues::{Cue, Sound};
use effects::{Effects, Spell};
use entities::Entity;
use interpolation::ServerClock;
use inventory::{Inventory, OpenRequests};
use log::{MessageLog, Tone};
use marks::QuestOffer;
use prediction::Predictor;
use quests::{News, QuestState, NEWS_SECONDS};
use shop::OpenShop;
use skills::SkillBar;
use talk::Conversation;
use targeting::TabCycle;
use trade::Trade;

/// Whether tick or sequence number `a` comes after `b`, also across the wrap.
pub fn is_newer(a: u32, b: u32) -> bool {
    a != b && a.wrapping_sub(b) < u32::MAX / 2
}

/// Distance on the ground.
pub fn ground_distance(a: Vec3, b: Vec3) -> f32 {
    (a.x - b.x).hypot(a.z - b.z)
}

/// Facing for a direction on the ground (see `protocol::MoveInput::yaw`).
pub fn yaw_towards(from: Vec3, to: Vec3) -> Option<f32> {
    let (dx, dz) = (to.x - from.x, to.z - from.z);
    (dx.hypot(dz) > 1e-3).then(|| dx.atan2(dz))
}

/// Monsters are drawn at least this far from the player, centre to centre.
const MONSTER_SPACE: f32 = 2.0;

pub struct World {
    pub data: Arc<GameData>,
    pub map: MapDef,
    pub collision: CollisionWorld,
    /// Those of the map, as high as their tops are above height 0, wherever the
    /// ground is that they stand on: what rays are compared with.
    pub obstacles: Vec<Obstacle>,
    pub name: String,
    pub you: EntityId,
    pub me: Predictor,
    /// Time of the last frame.
    pub now: f64,
    /// Where the player's own body is drawn in this frame.
    pub own_drawn: Vec3,
    pub stats: SelfStats,
    pub dead: bool,
    pub inventory: Inventory,
    pub entities: HashMap<EntityId, Entity>,
    pub skills: SkillBar,
    pub effects: Effects,
    pub log: MessageLog,
    /// Whether the last selected target died since it was selected.
    pub target_died: bool,
    target: Option<EntityId>,
    attacking: bool,
    clock: ServerClock,
    /// See `EnteredWorld::world_time_at_tick_zero`.
    world_time_at_tick_zero: f64,
    /// World time at local time 0 as far as it can be told before the first update.
    estimated: Option<f64>,
    tab: TabCycle,
    /// Open shop window; closed when the merchant is out of reach.
    pub shop: Option<OpenShop>,
    pub trade: Trade,
    /// The conversation with an NPC or somebody of the town.
    pub talk: Option<Conversation>,
    /// Who was asked to talk last, unless the player has left since.
    talk_asked: Option<(EntityId, String)>,
    /// How often the server has said something in a conversation, its end
    /// included.
    pub answers: u32,
    /// All quests that were ever begun.
    pub quests: BTreeMap<StoryId, QuestState>,
    /// As they were on the map before, until the server tells of them again.
    quests_before: BTreeMap<StoryId, QuestState>,
    /// How many changes of quests there were.
    quest_changes: u32,
    /// What those in view have for the player. Who is not here has nothing.
    marks: HashMap<EntityId, Mark>,
    /// Objects of the map that are of use now, however far away.
    useful: Vec<ObjectId>,
    pub offers: Vec<QuestOffer>,
    /// See [`World::take_reload`].
    read_stories: bool,
    /// Short messages over the world, oldest first.
    pub news: VecDeque<News>,
    /// When the map was entered.
    entered: Option<f64>,
    /// From asking to leave the world until the end of the countdown. The
    /// player can do nothing else in this time.
    pub leaving: Option<Leaving>,
    /// Where the player last wanted to go. Outlives `leaving`: a logout asked
    /// for on the way through a portal starts on the next map.
    destination: Destination,
    /// A big announcement: reaching a level or a map.
    pub banner: Option<Banner>,
    /// Titles and texts of the banners that wait for this one to end.
    announced: VecDeque<(String, String)>,
    /// The last thing that was refused, by the server or before asking it.
    /// Scripts reset it before they ask for something.
    pub refused: Option<String>,
    /// When potions can be used again, as far as the client can tell.
    potion_ready: f64,
    item_requests: OpenRequests<ItemRequest>,
    /// With the template of a sold item, which may be gone when the answer
    /// comes.
    shop_requests: OpenRequests<(ShopRequest, Option<ItemId>)>,
    requests: Vec<GameRequest>,
    cues: Vec<Cue>,
    /// Not begun to play yet.
    spells: Vec<Spell>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Leaving {
    pub to: Destination,
    /// When the countdown is over. `None` until the server has started it.
    pub until: Option<f64>,
}

/// Where the player goes from the world. For the server it is all the same.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Destination {
    Login,
    Characters,
    /// The client closes.
    Desktop,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Banner {
    pub title: String,
    pub text: String,
    pub start: f64,
}

pub const BANNER_SECONDS: f64 = 4.0;

/// What of a [`World`] follows from its map alone. It takes a while to work out, so a
/// thread does it.
pub struct Site {
    map: MapDef,
    collision: CollisionWorld,
    obstacles: Vec<Obstacle>,
}

impl Site {
    pub fn of(data: &GameData, map: MapId) -> anyhow::Result<Self> {
        let map = data.maps.get(map).cloned().with_context(|| {
            format!(
                "The server put you on map {map}, which this client does not have. \
                 The client's data files are out of date."
            )
        })?;
        let collision = CollisionWorld::new(&map);
        Ok(Self {
            obstacles: raised(&map.obstacle, &collision),
            collision,
            map,
        })
    }
}

impl World {
    #[cfg(test)]
    pub fn new(data: Arc<GameData>, name: String, entered: EnteredWorld) -> anyhow::Result<Self> {
        let site = Site::of(&data, entered.map)?;
        Ok(Self::on(site, data, name, entered))
    }

    /// `site`: that of the map in `entered`.
    pub fn on(site: Site, data: Arc<GameData>, name: String, entered: EnteredWorld) -> Self {
        let Site {
            map,
            collision,
            obstacles,
        } = site;
        let player = &data.game.player;
        Self {
            obstacles,
            collision,
            map,
            name,
            you: entered.you,
            me: Predictor::new(
                to_glam(entered.position),
                entered.yaw,
                entered.next_input_seq,
                player.move_speed,
                player.radius,
            ),
            now: 0.0,
            own_drawn: to_glam(entered.position),
            stats: entered.stats,
            dead: entered.dead,
            inventory: Inventory::new(entered.items),
            entities: HashMap::new(),
            skills: SkillBar::new(&data),
            effects: Effects::default(),
            log: MessageLog::default(),
            target_died: false,
            target: None,
            attacking: false,
            clock: ServerClock::default(),
            world_time_at_tick_zero: entered.world_time_at_tick_zero,
            estimated: None,
            tab: TabCycle::default(),
            shop: None,
            trade: Trade::default(),
            talk: None,
            talk_asked: None,
            answers: 0,
            quests: BTreeMap::new(),
            quests_before: BTreeMap::new(),
            quest_changes: 0,
            marks: HashMap::new(),
            useful: Vec::new(),
            offers: Vec::new(),
            read_stories: false,
            news: VecDeque::new(),
            entered: None,
            leaving: None,
            destination: Destination::Characters,
            banner: None,
            announced: VecDeque::new(),
            refused: None,
            potion_ready: 0.0,
            item_requests: OpenRequests::default(),
            shop_requests: OpenRequests::default(),
            requests: Vec::new(),
            cues: Vec::new(),
            spells: Vec::new(),
            data,
        }
    }

    /// The same character on the next map: only what the player reads goes on.
    /// Everything about the old map, its entities, an open shop or trade, is
    /// over. Skills and potions are blocked for their full time: that is what
    /// the next core does. If one core hosts both maps they may be ready
    /// earlier, which the client cannot know.
    pub fn follow(&mut self, mut before: World, now: f64) {
        self.follow_quests(&mut before);
        if before.clock.is_known() {
            // All servers have the same time.
            self.estimate_time(before.server_time(now), now);
        }
        self.log = before.log;
        self.destination = before.destination;
        if self.map.id == before.map.id {
            self.skills = before.skills;
            self.skills.rejected();
            self.potion_ready = before.potion_ready;
        } else {
            self.skills.block_all(now);
            self.block_potions(now);
        }
        self.announce_map(now);
        self.cues = before.cues;
        self.cues.push(Cue::here(Sound::Portal));
    }

    /// All potions share one cooldown.
    fn block_potions(&mut self, now: f64) {
        let wait = self.data.game.economy.potion_cooldown_ms;
        self.potion_ready = now + f64::from(wait) / 1000.0;
    }

    /// Shows a banner, after the one that is there now.
    fn announce(&mut self, title: impl Into<String>, text: String, now: f64) {
        self.announced.push_back((title.into(), text));
        self.next_banner(now);
    }

    fn next_banner(&mut self, now: f64) {
        let over = |b: &Banner| now - b.start > BANNER_SECONDS;
        if self.banner.as_ref().is_some_and(over) {
            self.banner = None;
        }
        if self.banner.is_none() {
            let next = self.announced.pop_front();
            self.banner = next.map(|(title, text)| Banner {
                title,
                text,
                start: now,
            });
        }
    }

    pub fn announce_map(&mut self, now: f64) {
        self.entered = Some(now);
        self.banner = Some(Banner {
            title: self.map.name.clone(),
            text: if self.map.safe {
                "Safe place. Nobody can fight here.".to_owned()
            } else {
                "Hunting ground. Watch out for monsters!".to_owned()
            },
            start: now,
        });
    }

    // --- Queries ------------------------------------------------------------

    pub fn target(&self) -> Option<EntityId> {
        self.target
    }

    pub fn target_entity(&self) -> Option<&Entity> {
        self.entities.get(&self.target?)
    }

    pub fn attacking(&self) -> bool {
        self.attacking
    }

    /// World time, a little in the past: seconds since 1970 on the clock of the
    /// server. Until its tick is known an estimate, without which it is that of tick 0,
    /// perhaps hours ago. Far too big for an `f32`: what
    /// is calculated in one takes only differences or remainders of it.
    pub fn server_time(&self, now: f64) -> f64 {
        match self.estimated {
            Some(start) if !self.clock.is_known() => start + now,
            _ => self.world_time_at_tick_zero + self.clock.draw_time(now),
        }
    }

    /// What world time probably is, for the moments before the server says it: else
    /// the sky and the weather would be those of tick 0, and then jump.
    pub fn estimate_time(&mut self, world_time: f64, now: f64) {
        // Not for the pretend server, which has no real time, nor if it cannot be.
        if self.has_world_time() && world_time >= self.world_time_at_tick_zero {
            self.estimated = Some(world_time - now);
        }
    }

    /// Whether the server has a time of its own. The pretend one begins at 0.
    pub fn has_world_time(&self) -> bool {
        self.world_time_at_tick_zero > 0.0
    }

    /// The same place, on the ground that is drawn there. Between two steps of
    /// the simulation, and when the picture moves somebody a little, the height
    /// that came with the position is not exactly that.
    pub fn on_ground(&self, at: Vec3) -> Vec3 {
        at.with_y(self.collision.height_at(at.x, at.z))
    }

    /// Where another entity is drawn now. The server lets a monster stand so
    /// close that it would be drawn inside the player's body, and hidden by it;
    /// the picture keeps some space. Nothing but the picture uses this.
    pub fn drawn(&self, entity: &Entity, now: f64) -> (Vec3, f32) {
        let (position, yaw) = self.spaced(entity, now);
        (self.on_ground(position), yaw)
    }

    fn spaced(&self, entity: &Entity, now: f64) -> (Vec3, f32) {
        let (position, yaw) = entity.track.at(self.clock.draw_time(now));
        let attacker = matches!(entity.kind, entities::Kind::Monster { .. });
        if !attacker || self.dead || entity.dead {
            return (position, yaw);
        }
        let away = (position - self.own_drawn).with_y(0.0);
        let distance = away.length();
        if distance >= MONSTER_SPACE {
            return (position, yaw);
        }
        let direction = if distance > 0.05 {
            away / distance
        } else {
            // On the same spot: it looks at the player from in front.
            -Vec3::new(yaw.sin(), 0.0, yaw.cos())
        };
        let apart = self.own_drawn + direction * MONSTER_SPACE;
        (apart.with_y(position.y), yaw)
    }

    pub fn distance_to(&self, entity: &Entity) -> f32 {
        ground_distance(self.me.position(), entity.newest_position())
    }

    /// The nearest entity that `wanted` accepts.
    pub fn nearest(&self, wanted: impl Fn(&Entity) -> bool) -> Option<(EntityId, &Entity)> {
        self.entities
            .iter()
            .filter(|(_, e)| wanted(e))
            .map(|(id, e)| (*id, e))
            .min_by(|a, b| self.distance_to(a.1).total_cmp(&self.distance_to(b.1)))
    }

    pub fn player_named(&self, name: &str) -> Option<(EntityId, &Entity)> {
        self.nearest(|e| e.is_player() && e.name.eq_ignore_ascii_case(name))
    }

    /// The player's own drop that the pick-up key would take.
    pub fn loot_in_reach(&self) -> Option<(EntityId, &Entity)> {
        self.nearest(Entity::is_my_loot)
            .filter(|(_, e)| self.distance_to(e) <= self.data.game.world.loot_pickup_range)
    }

    /// An item or shop request has not been answered yet.
    pub fn item_request_open(&self) -> bool {
        self.item_requests.any_open() || self.shop_requests.any_open()
    }

    /// The nearest merchant close enough to trade with.
    pub fn shop_in_reach(&self) -> Option<(EntityId, &Entity)> {
        self.nearest(Entity::is_shop)
            .filter(|(_, e)| self.distance_to(e) <= self.data.game.economy.shop_range)
    }

    /// Seconds until potions work again, and which part of the wait that is.
    pub fn potion_wait(&self, now: f64) -> (f64, f32) {
        let left = (self.potion_ready - now).max(0.0);
        let total = f64::from(self.data.game.economy.potion_cooldown_ms) / 1000.0;
        (left, (left / total.max(0.001)).clamp(0.0, 1.0) as f32)
    }

    /// Tells the player that something is not possible.
    pub fn refuse(&mut self, text: impl Into<String>, now: f64) {
        let text = text.into();
        self.refused = Some(text.clone());
        self.log.add(Tone::Problem, text, now);
    }

    /// Sounds since the last call.
    pub fn take_cues(&mut self) -> Vec<Cue> {
        std::mem::take(&mut self.cues)
    }

    /// Skills since the last call that have an effect to play.
    pub fn take_spells(&mut self) -> Vec<Spell> {
        std::mem::take(&mut self.spells)
    }

    /// Forgets what is over. Call once per frame.
    pub fn expire(&mut self, now: f64) {
        self.now = now;
        let (entities, you) = (&self.entities, self.you);
        let corpses: Vec<_> = self.effects.corpses.iter().map(|c| c.id).collect();
        self.effects.expire(now, |id| {
            *id == you || entities.contains_key(id) || corpses.contains(id)
        });
        self.trade.expire(now);
        self.expire_talk(now);
        self.offers.retain(|offer| now < offer.until);
        self.next_banner(now);
        self.news.retain(|news| now - news.start < NEWS_SECONDS);
        let far = self.shop.as_ref().is_some_and(|shop| {
            let range = self.data.game.economy.shop_range;
            let npc = self.entities.get(&shop.npc);
            self.dead || npc.is_none_or(|npc| self.distance_to(npc) > range + 0.5)
        });
        if far {
            self.shop = None;
        }
    }
}
