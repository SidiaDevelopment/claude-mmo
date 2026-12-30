//! A pretend server inside the client, for `--showcase`: no network, no
//! backend. It answers like the real one, with the same messages, so that
//! every window can be seen and tried with realistic content. A script
//! directs the other characters with `cue` steps.
//!
//! It is for looking at the client only. Nothing here decides how the game
//! works, and nothing is saved.

mod around;
mod bag;
mod deal;
mod fight;
mod folk;
mod tale;
mod talk;

use std::collections::{HashMap, VecDeque};
use std::sync::Arc;

use collision::CollisionWorld;
use gamedata::{GameData, MapDef};
use netclient::Event;
use protocol::{
    CharacterSummary, ClientMsg, EnteredWorld, EntityId, EntityKind, EntityMove, EntitySpawn,
    GameEvent, GameRequest, LeaveReason, LogoutCancel, LogoutEvent, MapId, MonsterId, MoveAck,
    MoveInput, MoveUpdate, NpcId, ServerMsg, SkillId, SocialEvent, Vec3, WorldError, TICK_DT,
    TICK_HZ,
};
use story::Happened;
use uuid::Uuid;

use around::Around;
use bag::Bag;
use deal::Deal;
use fight::Mob;
use folk::Folk;
use tale::Tale;
use talk::Circle;

const ME: EntityId = EntityId(1);
pub const HERO: &str = "Mira";

/// Where `--play` asks to begin: the key of a map and a place on it. Unset:
/// where the game begins.
pub static START: std::sync::OnceLock<(String, Option<[f32; 2]>)> = std::sync::OnceLock::new();
pub const PARTNER: &str = "Brenna";

pub struct FakeServer {
    data: Arc<GameData>,
    out: VecDeque<Event>,
    social_out: VecDeque<SocialEvent>,
    in_world: bool,
    map: MapDef,
    collision: CollisionWorld,
    tick: u32,
    last_seq: u32,
    inputs: VecDeque<MoveInput>,
    position: Vec3,
    yaw: f32,
    dead: bool,
    hp: u32,
    mana: u32,
    total_xp: u64,
    gold: u64,
    bag: Bag,
    mobs: HashMap<EntityId, Mob>,
    /// The monsters of each spawner of the map, while the player is near it.
    awake: Vec<Option<Vec<EntityId>>>,
    next_id: u32,
    target: Option<EntityId>,
    next_attack: u32,
    /// Tick at which each skill is ready.
    cooldowns: HashMap<SkillId, u32>,
    /// Tick, place and skill of blasts that have not struck yet.
    blasts: Vec<(u32, Vec3, SkillId)>,
    potion_ready: u32,
    deal: Option<Deal>,
    partner: Option<EntityId>,
    /// The other players who stand around.
    players: Vec<EntityId>,
    merchants: Vec<(EntityId, NpcId)>,
    folk: Folk,
    tale: Tale,
    around: Around,
    circle: Circle,
    /// Tick at which the player may leave; in combat until `combat_end`.
    logout: Option<u32>,
    combat_end: u32,
    random: u32,
}

impl FakeServer {
    pub fn new(data: Arc<GameData>) -> Result<Self, String> {
        let start = data.game.world.start_map;
        let asked = START.get();
        let map = match asked {
            Some((key, _)) => data.maps.iter().find(|map| map.key == *key).cloned(),
            None => data.maps.get(start).cloned(),
        };
        let map = map.ok_or("no such map to start on")?;
        let collision = CollisionWorld::new(&map);
        let spawn = asked.and_then(|(_, at)| *at).map_or(map.spawn, Into::into);
        let mut server = Self {
            out: VecDeque::new(),
            social_out: VecDeque::new(),
            in_world: false,
            position: collision.ground_at(spawn),
            collision,
            map,
            tick: 1,
            last_seq: 0,
            inputs: VecDeque::new(),
            yaw: std::f32::consts::PI,
            dead: false,
            hp: 1,
            mana: 1,
            total_xp: 760,
            gold: 184,
            bag: Bag::new(&data),
            mobs: HashMap::new(),
            awake: Vec::new(),
            next_id: 100,
            target: None,
            next_attack: 0,
            cooldowns: HashMap::new(),
            blasts: Vec::new(),
            potion_ready: 0,
            deal: None,
            partner: None,
            players: Vec::new(),
            merchants: Vec::new(),
            folk: Folk::default(),
            tale: Tale::default(),
            around: Around::default(),
            circle: Circle::new(&data),
            logout: None,
            combat_end: 0,
            random: 0x2f6e_2b1d,
            data,
        };
        let stats = server.stats();
        (server.hp, server.mana) = (stats.max_hp, stats.max_mana);
        Ok(server)
    }

    // --- The client's side ------------------------------------------------------

    pub fn poll(&mut self) -> Option<Event> {
        self.out.pop_front()
    }

    pub fn poll_social(&mut self) -> Option<SocialEvent> {
        self.social_out.pop_front()
    }

    pub fn send_moves(&mut self, inputs: &[MoveInput]) {
        let newest = self.inputs.back().map_or(self.last_seq, |i| i.seq);
        self.inputs
            .extend(inputs.iter().filter(|i| i.seq > newest).copied());
    }

    pub fn send(&mut self, msg: &ClientMsg) {
        match msg {
            ClientMsg::ListCharacters => {
                let character = CharacterSummary {
                    id: Uuid::from_u128(1),
                    name: HERO.into(),
                    map: self.map.id,
                };
                let list = vec![character];
                self.reply(ServerMsg::Characters { list });
            }
            ClientMsg::CreateCharacter { .. } => {
                let error = WorldError::Unavailable;
                self.reply(ServerMsg::WorldRequestFailed { error });
            }
            ClientMsg::EnterWorld { .. } => self.enter(),
            ClientMsg::LeaveWorld if self.in_world => self.start_logout(),
            ClientMsg::LeaveWorld => {
                let error = WorldError::NotInWorld;
                self.reply(ServerMsg::WorldRequestFailed { error });
            }
            ClientMsg::Game(request) if self.in_world => self.request(request),
            // There are no cores here.
            ClientMsg::DebugCores(_) => {}
            ClientMsg::Hello { .. } | ClientMsg::Ping { .. } | ClientMsg::Game(_) => {}
        }
    }

    fn request(&mut self, request: &GameRequest) {
        match request {
            GameRequest::StartAttack { target } => self.start_attack(*target),
            GameRequest::StopAttack => self.target = None,
            GameRequest::UseSkill { skill, target } => self.use_skill(*skill, *target),
            GameRequest::PickUp { drop } => self.pick_up(*drop),
            GameRequest::Item { req, op } => self.item_request(*req, op),
            GameRequest::Respawn => self.respawn(),
            GameRequest::Shop { req, op } => self.shop_request(*req, op),
            GameRequest::Trade(request) => self.trade_request(request),
            GameRequest::Talk { target } => self.talk_to(*target),
            GameRequest::TalkContinue => self.talk_answer(Happened::Continued),
            GameRequest::TalkChoose { option } => self.talk_answer(Happened::Chosen(*option)),
            GameRequest::TalkLeave => self.talk_leave(),
            GameRequest::Use { object } => self.story_use(*object),
            GameRequest::AnswerQuest { story, accept } => self.story_join(*story, *accept),
            GameRequest::Logout => self.start_logout(),
            GameRequest::CancelLogout => self.cancel_logout(LogoutCancel::Requested),
        }
    }

    // --- Leaving --------------------------------------------------------------------

    fn start_logout(&mut self) {
        let combat = self.combat_end.saturating_sub(self.tick);
        if combat > 0 {
            let seconds_left = combat.div_ceil(TICK_HZ) as u8;
            self.event(GameEvent::Logout(LogoutEvent::InCombat { seconds_left }));
        } else if self.logout.is_none() {
            let seconds = self.data.game.logout.seconds;
            self.logout = Some(self.tick + u32::from(seconds) * TICK_HZ);
            self.event(GameEvent::Logout(LogoutEvent::Started { seconds }));
        }
    }

    fn cancel_logout(&mut self, reason: LogoutCancel) {
        if self.logout.take().is_some() {
            self.event(GameEvent::Logout(LogoutEvent::Cancelled { reason }));
        }
    }

    /// The player has hit something or was hit.
    fn in_combat(&mut self) {
        self.combat_end = self.tick + u32::from(self.data.game.logout.combat_seconds) * TICK_HZ;
        self.cancel_logout(LogoutCancel::Combat);
    }

    fn finish_logout(&mut self) {
        if self.logout.is_some_and(|end| end <= self.tick) {
            self.logout = None;
            self.in_world = false;
            let reason = LeaveReason::Requested;
            self.reply(ServerMsg::LeftWorld { reason });
        }
    }

    fn reply(&mut self, msg: ServerMsg) {
        self.out.push_back(Event::Msg(msg));
    }

    fn event(&mut self, event: GameEvent) {
        self.reply(ServerMsg::Game(event));
    }

    // --- The world ----------------------------------------------------------------

    fn enter(&mut self) {
        self.in_world = true;
        self.inputs.clear();
        let entered = EnteredWorld {
            character_id: Uuid::from_u128(1),
            map: self.map.id,
            you: ME,
            position: self.position,
            yaw: self.yaw,
            stats: self.stats(),
            dead: self.dead,
            items: self.bag.views(),
            next_input_seq: self.last_seq + 1,
            // Always the same, so that the weather in its pictures is as well.
            world_time_at_tick_zero: 0.0,
        };
        self.reply(ServerMsg::EnteredWorld(Box::new(entered)));
        self.populate();
        self.forget_hints();
        self.send_quests();
    }

    fn change_map(&mut self, map: MapId, at: [f32; 2]) {
        let Some(map) = self.data.maps.get(map).cloned() else {
            return;
        };
        self.cancel_logout(LogoutCancel::MapChange);
        self.collision = CollisionWorld::new(&map);
        self.map = map;
        self.position = self.collision.ground_at(at);
        (self.target, self.deal) = (None, None);
        self.cooldowns.clear();
        self.blasts.clear();
        self.enter();
        self.circle.moved(self.map.id);
        self.send_state();
    }

    /// Puts everybody where they belong on this map.
    fn populate(&mut self) {
        self.mobs.clear();
        self.folk = Folk::default();
        self.partner = None;
        self.players.clear();
        self.merchants.clear();
        for npc in self.map.npc.clone() {
            let kind = EntityKind::Npc { npc: npc.npc };
            let merchant = self.spawn(kind, npc.position, npc.yaw_degrees.to_radians());
            self.merchants.push((merchant, npc.npc));
        }
        for portal in self.map.portal.clone() {
            let kind = EntityKind::Portal {
                name: portal.name,
                target_map: portal.target_map,
            };
            self.spawn(kind, portal.center, 0.0);
        }
        self.awake = vec![None; self.map.spawner.len()];
        self.wake_near();
        if self.map.safe || self.map.id == self.data.game.world.start_map {
            // The town of the large map has been moved there, with the place to begin.
            let first = self.data.maps.by_key("town").unwrap_or(&self.map).spawn;
            let moved = [self.map.spawn[0] - first[0], self.map.spawn[1] - first[1]];
            let at = |x: f32, z: f32| [x + moved[0], z + moved[1]];
            let partner = self.spawn_player(PARTNER, 5, "iron_sword", at(2.2, 3.4), 3.6);
            self.partner = Some(partner);
            self.spawn_player("Tobias", 2, "rusty_sword", at(-5.5, 6.0), 0.8);
            self.spawn_player("Old Henrik", 8, "wolf_fang_blade", at(10.0, -3.0), -1.2);
        }
    }

    /// As the real server, this one only tells of what is near: a large map has a thousand
    /// monsters. On small maps all are.
    fn wake_near(&mut self) {
        let view = self.data.game.world.view_distance;
        let is_large = scenery::is_large(&self.map);
        for (i, spawner) in self.map.spawner.clone().into_iter().enumerate() {
            let [x, z] = spawner.center;
            let far = (x - self.position.x).hypot(z - self.position.z) - spawner.radius;
            let is_awake = self.awake[i].is_some();
            if is_awake && is_large && far > view * 1.2 {
                for id in self.awake[i].take().into_iter().flatten() {
                    self.remove(id);
                }
            } else if !is_awake && (!is_large || far < view) {
                let all = (0..spawner.count).map(|_| {
                    let angle = self.chance() * std::f32::consts::TAU;
                    let far = self.chance().sqrt() * spawner.radius;
                    let at = [
                        spawner.center[0] + angle.sin() * far,
                        spawner.center[1] + angle.cos() * far,
                    ];
                    self.spawn_monster(spawner.monster, at, false)
                });
                let all = all.collect();
                self.awake[i] = Some(all);
            }
        }
    }

    fn spawn_player(
        &mut self,
        name: &str,
        level: u8,
        weapon: &str,
        at: [f32; 2],
        yaw: f32,
    ) -> EntityId {
        let max_hp = 100 + 15 * u32::from(level - 1);
        let kind = EntityKind::Player {
            name: name.into(),
            hp: max_hp,
            max_hp,
            dead: false,
            weapon: self.data.items.id_of(weapon),
            level,
        };
        let id = self.spawn(kind, at, yaw);
        self.players.push(id);
        id
    }

    /// For pictures of the town alone.
    fn players_cue(&mut self, cue: &str) -> bool {
        if cue != "players_gone" {
            return false;
        }
        self.partner = None;
        for id in std::mem::take(&mut self.players) {
            self.remove(id);
        }
        true
    }

    fn spawn_monster(&mut self, monster: MonsterId, at: [f32; 2], tame: bool) -> EntityId {
        let max_hp = self.data.monsters.get(monster).map_or(1, |m| m.max_hp);
        let kind = EntityKind::Monster {
            monster,
            hp: max_hp,
            max_hp,
        };
        let yaw = self.chance() * std::f32::consts::TAU;
        let id = self.spawn(kind, at, yaw);
        if let Some(mob) = self.mobs.get_mut(&id) {
            mob.monster = Some(monster);
            mob.tame = tame;
            (mob.hp, mob.max_hp) = (max_hp, max_hp);
        }
        id
    }

    fn spawn(&mut self, kind: EntityKind, at: [f32; 2], yaw: f32) -> EntityId {
        self.next_id += 1;
        let id = EntityId(self.next_id);
        let position = self.collision.ground_at(at);
        self.mobs.insert(id, Mob::new(position, yaw));
        self.event(GameEvent::Spawn(EntitySpawn {
            id,
            position,
            yaw,
            kind,
        }));
        id
    }

    fn remove(&mut self, id: EntityId) {
        if self.mobs.remove(&id).is_some() {
            self.event(GameEvent::Despawn { id });
        }
    }

    /// One step of the simulation. Call at `TICK_HZ`.
    pub fn step(&mut self) {
        if !self.in_world {
            return;
        }
        self.tick += 1;
        self.move_player();
        self.wake_near();
        let mut entities = self.move_mobs();
        entities.extend(self.move_folk());
        entities.extend(self.move_followers());
        self.watch_talk();
        self.watch_story();
        self.fight();
        self.strike_blasts();
        self.regenerate();
        let ack = MoveAck {
            input_seq: self.last_seq,
            position: self.position,
        };
        self.out.push_back(Event::Move(MoveUpdate {
            tick: self.tick,
            ack: Some(ack),
            entities,
        }));
        self.use_portal();
        self.finish_logout();
    }

    fn move_player(&mut self) {
        // One input per tick, two while catching up.
        let count = if self.inputs.len() > 3 { 2 } else { 1 };
        for _ in 0..count {
            let Some(input) = self.inputs.pop_front() else {
                return;
            };
            self.last_seq = input.seq;
            if self.dead {
                continue;
            }
            let player = &self.data.game.player;
            let (speed, radius) = (player.move_speed, player.radius);
            self.position = self
                .collision
                .step(self.position, input.dir, speed, radius, TICK_DT);
            self.yaw = input.yaw;
        }
    }

    fn use_portal(&mut self) {
        let inside = self.map.portal.iter().find(|p| {
            let center = self.collision.ground_at(p.center);
            collision::distance(center, self.position) <= p.radius
        });
        if let Some(portal) = inside.filter(|_| !self.dead).cloned() {
            self.change_map(portal.target_map, portal.target_pos);
        }
    }

    fn move_of(&self, id: EntityId) -> Option<EntityMove> {
        let mob = self.mobs.get(&id)?;
        Some(EntityMove {
            id,
            position: mob.position,
            yaw: mob.yaw,
        })
    }

    /// Repeatable pseudo-random number, 0..1.
    fn chance(&mut self) -> f32 {
        self.random ^= self.random << 13;
        self.random ^= self.random >> 17;
        self.random ^= self.random << 5;
        (self.random >> 8) as f32 / (1u32 << 24) as f32
    }

    // --- Direction ------------------------------------------------------------------

    /// Makes something happen. False if there is no such cue.
    pub fn cue(&mut self, name: &str) -> bool {
        self.fight_cue(name)
            || self.deal_cue(name)
            || self.talk_cue(name)
            || self.story_cue(name)
            || self.around_cue(name)
            || self.folk_cue(name)
            || self.players_cue(name)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::game::testing::data;
    use protocol::{ItemLocation, ShopRequest, TradeClosed, TradeEvent, TradeRequest};

    fn server() -> FakeServer {
        let mut data = data();
        data.game.world.start_map = data.maps["town"].id;
        let mut server = FakeServer::new(Arc::new(data)).unwrap();
        server.send(&ClientMsg::EnterWorld {
            character_id: Uuid::from_u128(1),
        });
        server
    }

    #[test]
    fn other_players_leave_and_the_merchant_stays() {
        let mut server = server();
        let before = server.mobs.len();
        assert!(server.cue("players_gone"));
        assert_eq!(server.mobs.len(), before - 3);
        assert!(server.partner.is_none());
    }

    fn events(server: &mut FakeServer) -> Vec<GameEvent> {
        let all = std::iter::from_fn(|| server.poll());
        all.filter_map(|e| match e {
            Event::Msg(ServerMsg::Game(event)) => Some(event),
            _ => None,
        })
        .collect()
    }

    #[test]
    fn everything_worn_and_a_way_to_the_meadow() {
        let mut s = server();
        let worn = s.bag.views().into_iter();
        let worn = worn.filter(|i| i.location == ItemLocation::Equipped);
        assert_eq!(worn.count(), 4);
        let portal = s.map.portal[0].clone();
        s.position = s.collision.ground_at(portal.center);
        s.poll();
        s.step();
        assert_eq!(s.map.key, "meadow");
    }

    #[test]
    fn a_trade_from_invitation_to_the_end() {
        let mut s = server();
        let gold = s.gold;
        let target = s.partner.unwrap();
        s.request(&GameRequest::Trade(TradeRequest::Invite { target }));
        s.cue("partner_offers");
        let set = TradeRequest::SetOffer {
            items: vec![],
            gold: 10,
        };
        s.request(&GameRequest::Trade(set));
        s.cue("partner_confirms");
        let version = s.deal.as_ref().unwrap().version();
        s.request(&GameRequest::Trade(TradeRequest::Confirm { version }));
        let events = events(&mut s);
        let done = GameEvent::Trade(TradeEvent::Closed {
            reason: TradeClosed::Completed,
        });
        assert!(events.contains(&done), "{events:?}");
        assert!(s.gold >= gold - 10);
        assert!(s.deal.is_none());
    }

    #[test]
    fn leaving_waits_and_a_fight_stops_it() {
        let mut s = server();
        let left = |s: &mut FakeServer| {
            std::iter::from_fn(|| s.poll())
                .any(|e| matches!(e, Event::Msg(ServerMsg::LeftWorld { .. })))
        };
        s.request(&GameRequest::Logout);
        s.in_combat();
        let news = events(&mut s);
        let reason = LogoutCancel::Combat;
        let stopped = GameEvent::Logout(LogoutEvent::Cancelled { reason });
        assert!(news.contains(&stopped), "{news:?}");
        s.request(&GameRequest::Logout);
        assert!(s.logout.is_none(), "still in combat");
        s.combat_end = 0;
        s.send(&ClientMsg::LeaveWorld);
        s.step();
        assert!(!left(&mut s));
        for _ in 0..u32::from(s.data.game.logout.seconds) * TICK_HZ {
            s.step();
        }
        assert!(left(&mut s) && !s.in_world);
    }

    #[test]
    fn shopping_moves_gold() {
        let mut s = server();
        let gold = s.gold;
        let npc = *s
            .mobs
            .keys()
            .min()
            .expect("the merchant is the first to appear");
        let price = u64::from(s.data.items["health_potion"].value);
        let buy = ShopRequest::Buy {
            npc,
            item: s.data.items["health_potion"].id,
            quantity: 2,
        };
        s.request(&GameRequest::Shop { req: 1, op: buy });
        assert_eq!(s.gold, gold - 2 * price);
    }
}
