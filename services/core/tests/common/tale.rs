//! Players who talk to the people of the real maps, with the real stories.
//! Those who are needed stand at their places day and night.

use std::collections::HashMap;
use std::time::Duration;

use core_service::config::Timings;
use core_service::persistence::{Job, JobResult};
use core_service::store::StoreError;
use gamedata::{DayEntry, GameData, Stay};
use keeping::ToKeeper;
use protocol::{
    ActivityId, EntityId, EntityKind, GameEvent, GameRequest, QuestPhase, StoryId, TalkSpeaker,
    Vec3,
};
use rules::Place;
use story::VarId;
use uuid::Uuid;

use super::harness::*;
use super::keeper::is_ask;
use super::{input, real_data_dir, timings, Event};

pub const SESSION: &str = "a";
/// Real seconds of one hour of the day, with 60 minutes a day.
pub const HOUR: f64 = 150.0;
/// Some midnight.
pub const MIDNIGHT: f64 = 500_000.0 * 24.0 * HOUR;

/// Who stands where, all day.
const PLACES: [(&str, &str, &str); 8] = [
    ("baker", "sell_bread", "sell"),
    ("miller", "mill_sacks", "lift_sacks"),
    ("guard", "gate_post", "guard"),
    ("watchman", "gate_arch", "guard"),
    ("captain", "harbour_look", "look_out"),
    ("tanner", "vats", "stir"),
    ("woodcutter", "chopping", "chop_wood"),
    ("clerk", "hall_door", "stand"),
];

/// A quest that pays without anybody to talk to: something else each time, and
/// it remembers how much. A number that is rolled again is hardly the same.
const BOUNTY: &str = r#"{
  "id": 900,
  "key": "bounty",
  "name": "A bounty",
  "quest": { "summary": "One wolf less.", "repeatable": false },
  "vars": [{ "id": 1, "name": "paid" }],
  "last_var": 1,
  "last_node": 8,
  "nodes": [
    { "id": 1, "kind": "talk", "at": [0, 0], "who": "captain", "topic": "", "next": 2 },
    { "id": 2, "kind": "start", "at": [0, 0], "next": 3 },
    { "id": 3, "kind": "stage", "at": [0, 0], "text": "Kill a wolf.",
      "objectives": [{ "kind": "kill", "target": "wolf", "count": 1 }], "done": 4 },
    { "id": 4, "kind": "exchange", "at": [0, 0], "take": [], "take_gold": 0, "give": [],
      "give_gold": { "from": 6 }, "give_xp": 5, "ok": 7, "failed": null },
    { "id": 6, "kind": "roll", "at": [0, 0], "from": 1, "to": 1000000 },
    { "id": 7, "kind": "set", "at": [0, 0], "var": 1, "op": "=", "value": { "from": 6 }, "next": 8 },
    { "id": 8, "kind": "change_regard", "at": [0, 0], "who": "captain", "by": 7, "next": 5 },
    { "id": 5, "kind": "finish", "at": [0, 0], "outcome": "done" }
  ]
}"#;

pub fn story(key: &str) -> StoryId {
    match key {
        "greetings" => StoryId(1),
        "flour" => StoryId(2),
        "wolves" => StoryId(3),
        "pelt" => StoryId(5),
        "men" => StoryId(6),
        "bounty" => StoryId(900),
        _ => panic!("no story {key}"),
    }
}

/// The real data, without fights and portals in the town, and with leaving at
/// once.
pub fn real_data() -> GameData {
    static DATA: std::sync::OnceLock<GameData> = std::sync::OnceLock::new();
    let load = || {
        let (mut data, mut stories) = GameData::load_with_story_files(real_data_dir()).unwrap();
        let bounty = story::file::parse("bounty", BOUNTY);
        let known = story::KnownStory::of(bounty.story.as_ref().unwrap());
        stories.names.stories.insert("bounty".into(), known);
        stories.files.push(bounty);
        stories.keys.push("bounty".into());
        data.stories = stories.compile().unwrap();
        // They are about the old town, and every test would build all of the large map.
        data.maps.retain(|map| map.key != "world");
        data.game.world.start_map = data.maps["town"].id;
        data
    };
    let mut data = DATA.get_or_init(load).clone();
    data.maps.by_key_mut("town").unwrap().portal.clear();
    data.game.world.view_distance = 1000.0;
    data.game.logout.seconds = 0;
    data.game.logout.combat_seconds = 0;
    for monster in data.monsters.iter_mut() {
        (monster.max_hp, monster.attack) = (1, 0);
        monster.loot.clear();
        monster.gold = Default::default();
    }
    data
}

pub fn activity(data: &GameData, key: &str) -> ActivityId {
    data.activities.by_key(key).unwrap().id
}

pub fn stay_put(data: &mut GameData) {
    for (person, spot, doing) in PLACES {
        let doing = activity(data, doing);
        let town = data.maps["town"].id;
        let people = data.people.get_mut(town).unwrap();
        let spot = Stay::Spot(people.spots.by_key(spot).unwrap().id);
        let person = people.persons.by_key_mut(person).unwrap();
        person.round.clear();
        (person.rain, person.storm_at_night) = (None, None);
        person.day = vec![DayEntry {
            from: 0.0,
            spot,
            doing,
        }];
    }
}

/// What goes wrong with one save, or one request to the keeper.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Trouble {
    /// The core dies before it is done, or before it learns that it is.
    DieBefore,
    DieAfter,
    /// Nothing is written, and it is known, or not.
    Fail,
    LoseWrite,
    /// It is written, but the answer is lost.
    LoseAnswer,
    /// The keeper dies before it is done, or before it can say so. Another one
    /// starts.
    KeeperDiesBefore,
    KeeperDiesAfter,
}

pub struct Tale {
    pub h: Harness,
    pub data: GameData,
    pub character: Uuid,
    pub me: EntityId,
    /// Where the character is, and the number of its next step.
    pub position: Vec3,
    seq: u32,
    pub seen: HashMap<EntityId, (EntityKind, Vec3)>,
    /// Everything the client was told since it was last asked for.
    pub told: Vec<GameEvent>,
    time: f64,
    timings: Timings,
    epoch: i64,
    /// Saves and requests until something goes wrong.
    pub trouble: Option<(usize, Trouble)>,
    /// Only requests go wrong and are counted, no saves.
    pub spare_saves: bool,
    pub crashed: bool,
}

impl Tale {
    /// At nine in the morning.
    pub fn new() -> Self {
        Self::at(9.0, |_| {})
    }

    pub fn at(hour: f64, change: impl FnOnce(&mut GameData)) -> Self {
        let mut data = real_data();
        stay_put(&mut data);
        change(&mut data);
        Self::with(MIDNIGHT + hour * HOUR, data, timings())
    }

    pub fn with(time: f64, data: GameData, timings: Timings) -> Self {
        let mut h = Harness::with_timings(time, &data, timings.clone());
        h.open_link(1, 1_000_000);
        let character = Uuid::new_v4();
        let [x, z] = data.maps["town"].spawn;
        h.db.insert(character, "town", Vec3::new(x, 0.0, z), 100);
        h.db.get(character).name = "Robin".into();
        let mut tale = Self {
            h,
            data,
            character,
            me: EntityId(0),
            position: Vec3::default(),
            seq: 0,
            seen: HashMap::new(),
            told: Vec::new(),
            time,
            timings,
            epoch: 0,
            trouble: None,
            spare_saves: false,
            crashed: false,
        };
        tale.join();
        tale
    }

    fn join(&mut self) {
        self.epoch += 1;
        self.seen.clear();
        self.h.join(1, SESSION, self.character, self.epoch);
        self.run(1);
    }

    /// Leaves, and enters where and as the row says after `change`.
    pub fn enter_again(&mut self, change: impl FnOnce(&mut Row)) {
        self.crashed = false;
        self.h.detach(SESSION, self.character);
        self.run(2);
        if self.crashed {
            return;
        }
        change(self.h.db.get(self.character));
        self.join();
    }

    /// Enters again with these quests done, all others as they are.
    pub fn has_done(&mut self, quests: &[&str]) {
        let done = story::Quest {
            phase: story::Phase::Done,
            ..Default::default()
        };
        self.enter_again(|row| {
            for id in quests.iter().map(|key| story(key)) {
                row.stories.quests.retain(|(other, _)| *other != id);
                row.stories.quests.push((id, done.clone()));
            }
        });
    }

    /// Enters again with this in the first free places of the bag.
    pub fn is_given(&mut self, item: &str, quantity: u16) {
        let template = self.data.items.by_key(item).unwrap().id;
        self.enter_again(|row| {
            let items = &mut row.possessions.items;
            let is_free = |slot: &u16| items.iter().all(|i| i.place != Place::Bag(*slot));
            let slot = (0..30).find(is_free).unwrap();
            items.push(rules::Item {
                id: Uuid::new_v4(),
                template,
                place: Place::Bag(slot),
                quantity,
            });
        });
    }

    pub fn go_to(&mut self, map: &str, x: f32, z: f32) {
        let map = self.data.maps[map].id;
        self.enter_again(|row| {
            row.map = map;
            row.position = Vec3::new(x, 0.0, z);
        });
    }

    /// Before the place of one of [`PLACES`].
    pub fn go_to_person(&mut self, person: &str) {
        let place = PLACES.iter().find(|p| p.0 == person).unwrap();
        self.go_to_spot(place.1);
    }

    pub fn go_to_spot(&mut self, spot: &str) {
        let [x, z] = self.data.people["town"].spots.by_key(spot).unwrap().step;
        self.go_to("town", x, z);
    }

    /// The core dies: what it had in memory and on the way is gone.
    fn crash(&mut self) {
        self.time += f64::from(self.h.sim.current_tick()) * 0.05;
        let next = Harness::with_timings(self.time, &self.data, self.timings.clone());
        let last = std::mem::replace(&mut self.h, next);
        (self.h.db, self.h.keeper) = (last.db, last.keeper);
        self.h.open_link(1, 1_000_000);
        self.h.new_line();
        self.crashed = true;
        self.join();
    }

    /// Whether this one goes wrong.
    fn trouble_now(&mut self) -> Option<Trouble> {
        match &mut self.trouble {
            Some((0, _)) => self.trouble.take().map(|(_, trouble)| trouble),
            Some((left, _)) => {
                *left -= 1;
                None
            }
            None => None,
        }
    }

    pub fn settle(&mut self) {
        loop {
            if let Ok(job) = self.h.jobs.try_recv() {
                self.do_job(job);
            } else if let Ok(ask) = self.h.asks.try_recv() {
                self.do_ask(ask);
            } else {
                return;
            }
        }
    }

    fn do_job(&mut self, job: Job) {
        let counts = matches!(job, Job::Save { .. }) && !self.spare_saves;
        let trouble = if counts { self.trouble_now() } else { None };
        let result = match trouble {
            None => self.h.db.execute(job),
            Some(Trouble::DieBefore) => return self.crash(),
            Some(Trouble::DieAfter) => {
                self.h.db.execute(job);
                return self.crash();
            }
            Some(Trouble::Fail | Trouble::LoseWrite) => fail(job),
            Some(Trouble::LoseAnswer) => {
                let Job::Save { stay, .. } = &job else {
                    unreachable!()
                };
                let stay = *stay;
                self.h.db.execute(job);
                let result = Err(StoreError::Unavailable("test".into()));
                JobResult::Saved { stay, result }
            }
            Some(_) => {
                self.keeper_dies();
                self.h.db.execute(job)
            }
        };
        let answer = core_service::sim::Control::Job(result);
        self.h.sim.handle_control(answer, self.h.now);
    }

    fn do_ask(&mut self, ask: ToKeeper) {
        let trouble = if is_ask(&ask) {
            self.trouble_now()
        } else {
            None
        };
        let ask = vec![ask];
        match trouble {
            None => self.h.keep(ask),
            Some(Trouble::Fail) => self.h.keep_with(ask, true),
            Some(Trouble::DieBefore) => self.crash(),
            Some(Trouble::LoseWrite) => self.h.new_line(),
            Some(Trouble::KeeperDiesBefore) => self.keeper_dies(),
            Some(after) => {
                self.h.keeper_says(ask, false);
                match after {
                    Trouble::DieAfter => self.crash(),
                    Trouble::LoseAnswer => self.h.new_line(),
                    _ => self.keeper_dies(),
                }
            }
        }
    }

    fn keeper_dies(&mut self) {
        let done = self.h.db.written.iter().copied();
        self.h.keeper.restart(done);
        self.h.new_line();
    }

    pub fn listen(&mut self) {
        for event in self.h.events(1) {
            let mine = matches!(&event, Event::Message(s, _) | Event::Move(s, _) if s == SESSION);
            if !mine {
                continue;
            }
            match &event {
                Event::Message(_, protocol::ServerMsg::EnteredWorld(w)) => {
                    (self.me, self.position) = (w.you, w.position);
                    self.seq = w.next_input_seq;
                }
                Event::Message(_, protocol::ServerMsg::Game(GameEvent::Spawn(s))) => {
                    self.seen.insert(s.id, (s.kind.clone(), s.position));
                }
                Event::Message(_, protocol::ServerMsg::Game(GameEvent::Despawn { id })) => {
                    self.seen.remove(id);
                }
                Event::Move(_, moved) => {
                    if let Some(ack) = &moved.ack {
                        self.position = ack.position;
                    }
                    for entity in &moved.entities {
                        if let Some(seen) = self.seen.get_mut(&entity.id) {
                            seen.1 = entity.position;
                        }
                    }
                }
                _ => {}
            }
            self.told.extend(game_events(&[event], SESSION));
        }
    }

    pub fn run(&mut self, ticks: usize) {
        for _ in 0..ticks {
            self.h.tick();
            self.settle();
            self.listen();
        }
    }

    /// Runs along a line of places, straight from one to the next.
    pub fn run_along(&mut self, places: &[Vec3]) {
        for place in places {
            for _ in 0..2000 {
                let (dx, dz) = (place.x - self.position.x, place.z - self.position.z);
                let left = dx.hypot(dz);
                if left < 0.4 {
                    break;
                }
                let stride = self.data.game.player.move_speed * 0.05;
                let speed = (left / stride).min(1.0) / left;
                let step = input(self.seq, [dx * speed, dz * speed]);
                self.seq += 1;
                self.h.send_inputs(self.character, SESSION, vec![step]);
                self.run(1);
            }
            let left = collision::distance(self.position, *place);
            assert!(left < 0.5, "stopped {left} m before {place:?}");
        }
    }

    /// The way of a player to a place of the map that they are on.
    pub fn way(&self, map: &str, to: [f32; 2]) -> Vec<Vec3> {
        let map = &self.data.maps[map];
        let world = collision::CollisionWorld::new(map);
        let radius = 0.5;
        let grid = collision::path::NavGrid::new(map, &world, radius);
        let mut finder = collision::path::PathFinder::with_limit(200_000);
        let to = world.ground_at(to);
        finder.find(&grid, &world, self.position, to).unwrap()
    }

    pub fn heard(&mut self) -> Vec<GameEvent> {
        std::mem::take(&mut self.told)
    }

    pub fn ask(&mut self, request: GameRequest) -> Vec<GameEvent> {
        self.told.clear();
        self.h.game(self.character, SESSION, request);
        self.settle();
        self.listen();
        self.heard()
    }

    pub fn somebody(&self, key: &str) -> EntityId {
        let people = &self.data.people["town"];
        let person = people.persons.by_key(key).map(|p| p.id);
        let npc = self.data.npcs.by_key(key).map(|n| n.id);
        let is_it = |kind: &EntityKind| match kind {
            EntityKind::Townsperson { person: p, .. } => Some(*p) == person,
            EntityKind::Npc { npc: n } => Some(*n) == npc,
            _ => false,
        };
        *self.seen.iter().find(|(_, s)| is_it(&s.0)).unwrap().0
    }

    /// What a player reads: `Name: words`, `[1] option`, `! notice`, `(end)`.
    pub fn read(&self, events: &[GameEvent]) -> Vec<String> {
        let name = |id: &EntityId| match &self.seen[id].0 {
            EntityKind::Townsperson { person, .. } => {
                let people = &self.data.people["town"];
                people.persons.get(*person).unwrap().key.clone()
            }
            EntityKind::Npc { npc } => self.data.npcs.get(*npc).unwrap().key.clone(),
            _ => "?".into(),
        };
        let mut lines = Vec::new();
        for event in events {
            match event {
                GameEvent::TalkLine { speaker, text } => {
                    let who = match speaker {
                        TalkSpeaker::Entity(id) => name(id),
                        TalkSpeaker::Player => "me".into(),
                        TalkSpeaker::Narrator => "narrator".into(),
                    };
                    lines.push(format!("{who}: {text}"));
                }
                GameEvent::TalkOptions { options } => {
                    let numbered = options.iter().enumerate();
                    lines.extend(numbered.map(|(i, o)| format!("[{i}] {o}")));
                }
                GameEvent::TalkEnded { shop: None } => lines.push("(end)".into()),
                GameEvent::TalkEnded { shop: Some(id) } => {
                    lines.push(format!("(shop of {})", name(id)));
                }
                GameEvent::Notice { text } => lines.push(format!("! {text}")),
                _ => {}
            }
        }
        lines
    }

    /// Speaks to somebody and reads what they say.
    pub fn talk(&mut self, key: &str) -> Vec<String> {
        let target = self.somebody(key);
        let events = self.ask(GameRequest::Talk { target });
        self.read(&events)
    }

    pub fn go_on(&mut self) -> Vec<String> {
        let events = self.ask(GameRequest::TalkContinue);
        self.read(&events)
    }

    pub fn choose(&mut self, option: u8) -> Vec<String> {
        let events = self.ask(GameRequest::TalkChoose { option });
        self.read(&events)
    }

    /// Phase, stage and counts of a quest, if it was ever begun.
    pub fn quest(&self, key: &str) -> Option<(QuestPhase, u16, Vec<u16>)> {
        let quest = self.h.sim.quest(self.character, story(key))?;
        let phase = match quest.phase {
            story::Phase::Active => QuestPhase::Active,
            story::Phase::Done => QuestPhase::Done,
            _ => QuestPhase::Failed,
        };
        let stage = quest.stage.map_or(0, |s| s.0);
        Some((phase, stage, quest.counts.clone()))
    }

    pub fn var(&self, key: &str, var: u16) -> i32 {
        let sim = &self.h.sim;
        sim.story_var(self.character, story(key), VarId(var))
            .unwrap()
    }

    /// What somebody of the town thinks of the character.
    pub fn regard(&self, person: &str) -> i32 {
        let people = &self.data.people["town"];
        let who = story::Who::Person(people.persons.by_key(person).unwrap().id);
        self.h.sim.regard(self.character, who).unwrap()
    }

    pub fn count(&self, item: &str) -> u32 {
        let item = self.data.items.by_key(item).unwrap().id;
        let inventory = self.h.sim.inventory(self.character).unwrap();
        let stacks = inventory.items().filter(|i| i.template == item);
        stacks.map(|i| u32::from(i.quantity)).sum()
    }

    /// Kills one wolf, in the Meadow.
    pub fn kill_wolf(&mut self) {
        let wolf = self.data.monsters.by_key("wolf").unwrap().id;
        let is_wolf =
            |k: &EntityKind| matches!(k, EntityKind::Monster { monster, .. } if *monster == wolf);
        for _ in 0..100 {
            let found = self.seen.iter().find(|(_, s)| is_wolf(&s.0));
            let Some((target, at)) = found.map(|(id, s)| (*id, s.1)) else {
                self.go_to("meadow", 0.0, 0.0);
                continue;
            };
            self.go_to("meadow", at.x + 0.8, at.z);
            // Everybody has another number now; the same one is the nearest.
            let distance = |s: &(EntityKind, Vec3)| collision::distance(s.1, at);
            let nearest = self
                .seen
                .iter()
                .filter(|(_, s)| is_wolf(&s.0))
                .min_by(|a, b| distance(a.1).total_cmp(&distance(b.1)));
            let target = nearest.map_or(target, |(id, _)| *id);
            self.h
                .game(self.character, SESSION, GameRequest::StartAttack { target });
            for _ in 0..40 {
                self.run(1);
                if !self.seen.contains_key(&target) {
                    return;
                }
                let died = |e: &GameEvent| matches!(e, GameEvent::Died { id, .. } if *id == target);
                if self.told.iter().any(died) {
                    return;
                }
            }
        }
        panic!("no wolf dies");
    }
}

fn fail(job: Job) -> JobResult {
    let Job::Save { stay, .. } = job else {
        unreachable!()
    };
    let result = Err(StoreError::Unavailable("test".into()));
    JobResult::Saved { stay, result }
}

/// Saves often, so that a crash finds something.
pub fn eager() -> Timings {
    Timings {
        save_interval: Duration::from_millis(200),
        ..timings()
    }
}
