//! Players on the maps of the test data, with exact ticks and a database
//! played by the test. Everybody is on link 1 and named by its session.

use gamedata::GameData;
use protocol::{
    EntityId, EntityKind, GameEvent, GameRequest, ItemRequest, SelfStats, ShopError, ShopRequest,
    TradeEvent, TradeRequest, Vec3,
};
use uuid::Uuid;

use super::harness::*;
use super::{data_dir, input, Event};
use core_service::store::StoredCharacter;

pub const DUMMY: Vec3 = Vec3::new(-60.0, 0.0, -60.0);
pub const OGRE: Vec3 = Vec3::new(60.0, 0.0, -60.0);
pub const SACK: Vec3 = Vec3::new(-60.0, 0.0, 0.0);
pub const MERCHANT: Vec3 = Vec3::new(-60.0, 0.0, 60.0);
pub const PORTAL: Vec3 = Vec3::new(-60.0, 0.0, 85.0);

pub fn near(p: Vec3, dx: f32) -> Vec3 {
    Vec3::new(p.x + dx, 0.0, p.z)
}

#[derive(Debug, Clone, Copy)]
pub struct Actor {
    pub character: Uuid,
    pub session: &'static str,
    pub id: EntityId,
}

pub struct Stage {
    pub h: Harness,
    next_req: u32,
    next_seq: u32,
}

impl Stage {
    pub fn new() -> Self {
        Self::with(|_| {})
    }

    pub fn with(change: impl FnOnce(&mut GameData)) -> Self {
        let mut data = GameData::load(data_dir()).unwrap();
        data.maps
            .retain(|map| map.key == "arena" || map.key == "haven");
        change(&mut data);
        let mut h = Harness::with_data(&data);
        h.open_link(1, 1_000_000);
        Self {
            h,
            next_req: 0,
            next_seq: 0,
        }
    }

    pub fn enter(&mut self, session: &'static str, position: Vec3) -> Actor {
        self.enter_as(session, "arena", position, |_| {})
    }

    pub fn enter_as(
        &mut self,
        session: &'static str,
        map: &str,
        position: Vec3,
        change: impl FnOnce(&mut StoredCharacter),
    ) -> Actor {
        let character = Uuid::new_v4();
        self.h.db.insert(character, map, position, 100);
        change(self.h.db.get(character));
        self.h.join(1, session, character, 1);
        self.h.tick();
        let id = entered(&self.h.events(1), session).you;
        Actor {
            character,
            session,
            id,
        }
    }

    pub fn run(&mut self, ticks: usize) -> Vec<Event> {
        for _ in 0..ticks {
            self.h.tick();
            self.h.run_jobs();
        }
        self.h.events(1)
    }

    pub fn request(&mut self, actor: Actor, request: GameRequest) {
        self.h.game(actor.character, actor.session, request);
    }

    /// Sends a request and returns everything the player is told until it is
    /// written.
    pub fn ask(&mut self, actor: Actor, request: GameRequest) -> Vec<GameEvent> {
        self.h.events(1);
        self.request(actor, request);
        self.h.run_jobs();
        game_events(&self.h.events(1), actor.session)
    }

    pub fn skill(&mut self, actor: Actor, skill: &str, target: Option<EntityId>) -> Vec<GameEvent> {
        let skill = super::skill(skill);
        self.ask(actor, GameRequest::UseSkill { skill, target })
    }

    pub fn item(
        &mut self,
        actor: Actor,
        op: ItemRequest,
    ) -> (Result<(), protocol::ItemError>, Vec<GameEvent>) {
        self.next_req += 1;
        let wanted = self.next_req;
        let events = self.ask(actor, GameRequest::Item { req: wanted, op });
        let result = events.iter().find_map(|e| match e {
            GameEvent::ItemResult { req, result } if *req == wanted => Some(*result),
            _ => None,
        });
        (result.expect("a result"), events)
    }

    pub fn shop(
        &mut self,
        actor: Actor,
        op: ShopRequest,
    ) -> (Result<(), ShopError>, Vec<GameEvent>) {
        self.next_req += 1;
        let wanted = self.next_req;
        let events = self.ask(actor, GameRequest::Shop { req: wanted, op });
        let result = events.iter().find_map(|e| match e {
            GameEvent::ShopResult { req, result } if *req == wanted => Some(*result),
            _ => None,
        });
        (result.expect("a result"), events)
    }

    pub fn trade(&mut self, actor: Actor, request: TradeRequest) -> Vec<TradeEvent> {
        trades(&self.ask(actor, GameRequest::Trade(request)))
    }

    /// The entity a player sees that `pick` accepts.
    pub fn look(&mut self, actor: Actor, pick: impl Fn(&EntityKind) -> bool) -> EntityId {
        let epoch = 1;
        self.h.events(1);
        self.h.attach(1, actor.session, actor.character, epoch);
        let events = self.run(1);
        let found = spawned(&events, actor.session);
        found
            .into_iter()
            .find(|s| pick(&s.kind))
            .expect("in view")
            .id
    }

    pub fn monster(&mut self, actor: Actor) -> EntityId {
        self.look(actor, |k| matches!(k, EntityKind::Monster { .. }))
    }

    pub fn npc(&mut self, actor: Actor, key: &str) -> EntityId {
        let wanted = super::npc(key);
        self.look(
            actor,
            |k| matches!(k, EntityKind::Npc { npc } if *npc == wanted),
        )
    }

    /// Kills the monster in view and returns all events until then.
    pub fn kill(&mut self, actor: Actor) -> Vec<Event> {
        let target = self.monster(actor);
        self.request(actor, GameRequest::StartAttack { target });
        let mut events = Vec::new();
        for _ in 0..200 {
            events.extend(self.run(1));
            let died = |e: &GameEvent| matches!(e, GameEvent::Died { id, .. } if *id == target);
            if game_events(&events, actor.session).iter().any(died) {
                events.extend(self.run(1));
                return events;
            }
        }
        panic!("it did not die");
    }

    pub fn walk(&mut self, actor: Actor, dir: [f32; 2], ticks: u32) -> Vec<Event> {
        let mut events = Vec::new();
        for _ in 0..ticks {
            self.next_seq += 1;
            let seq = self.next_seq;
            self.h
                .send_inputs(actor.character, actor.session, vec![input(seq, dir)]);
            events.extend(self.run(1));
        }
        events
    }
}

pub fn stats(events: &[GameEvent]) -> Option<SelfStats> {
    events.iter().rev().find_map(|e| match e {
        GameEvent::Stats(s) => Some(*s),
        _ => None,
    })
}

pub fn trades(events: &[GameEvent]) -> Vec<TradeEvent> {
    let pick = |e: &GameEvent| match e {
        GameEvent::Trade(t) => Some(t.clone()),
        _ => None,
    };
    events.iter().filter_map(pick).collect()
}
