//! The simulation alone, ticked by the test: exact and fast. The database is
//! either played by [`FakeDb`] or the real one (see `run_jobs_on`).

use std::collections::{HashMap, HashSet};
use std::ops::{Deref, DerefMut};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use core_service::config::Timings;
use core_service::persistence::{self, Job, JobResult, StayId};
use core_service::sim::{Control, FromLink, Outputs, Sim};
use core_service::social::{Parties, PartyChange};
use core_service::store::{LastSave, StoreError, StoredCharacter};
use core_service::world::{Release, TransferCall, TransferOutcome};
use gamedata::{GameData, MapDef};
use keeper_service::write::{Owner, Stored, Write, WriteError};
use keeping::{Progress, StoredStories, ToKeeper};
use protocol::{
    EnteredWorld, EntityId, EntitySpawn, GameEvent, GameRequest, MapId, MoveInput, MoveUpdate,
    ServerMsg, Vec3,
};
use rpc::core::{core_to_gateway, CoreToGateway};
use rules::{Action, Item, Place};
use tokio::sync::{mpsc, oneshot};
use tonic::Status;
use uuid::Uuid;

use super::keeper::{is_ask, FakeKeeper};
use super::{data_dir, timings, Event, Fault, TestStore, CORE_ID};

type LinkReceiver = mpsc::Receiver<Result<CoreToGateway, Status>>;

#[derive(Debug, Clone, Default)]
pub struct Possessions {
    pub items: Vec<Item>,
    pub gold: i64,
}

/// What is stored of a character: what the cores write, and what the keeper does.
#[derive(Debug, Clone)]
pub struct Row {
    pub of_core: StoredCharacter,
    pub possessions: Possessions,
}

impl Deref for Row {
    type Target = StoredCharacter;
    fn deref(&self) -> &StoredCharacter {
        &self.of_core
    }
}

impl DerefMut for Row {
    fn deref_mut(&mut self) -> &mut StoredCharacter {
        &mut self.of_core
    }
}

/// Characters and what they own in memory, with the checks of the real tables.
#[derive(Default)]
pub struct FakeDb {
    pub characters: HashMap<Uuid, Row>,
    /// Which core has a character, for the keeper.
    pub owners: HashMap<Uuid, Owner>,
    pub written: HashSet<Uuid>,
    /// The answer to `Job::Owns`.
    pub disowned: HashSet<Uuid>,
}

impl FakeDb {
    pub fn insert(&mut self, character: Uuid, map: &str, position: Vec3, hp: i32) {
        let stored = StoredCharacter {
            name: "Somebody".into(),
            map: super::map(map),
            position,
            yaw: 0.0,
            hp,
            mana: 0,
            xp: 0,
            progress_rev: 0,
            stories: StoredStories::default(),
            last_save: LastSave { id: 0, age: None },
        };
        let row = Row {
            of_core: stored,
            possessions: Possessions::default(),
        };
        self.characters.insert(character, row);
    }

    pub fn get(&mut self, character: Uuid) -> &mut Row {
        self.characters.get_mut(&character).unwrap()
    }

    pub fn give(&mut self, character: Uuid, template: &str, place: Place) -> Uuid {
        self.give_stack(character, template, place, 1)
    }

    pub fn give_stack(
        &mut self,
        character: Uuid,
        template: &str,
        place: Place,
        quantity: u16,
    ) -> Uuid {
        let id = Uuid::new_v4();
        self.get(character).possessions.items.push(Item {
            id,
            template: super::item(template),
            place,
            quantity,
        });
        id
    }

    /// What the keeper reads.
    pub fn stored(&self, character: Uuid) -> Option<Stored> {
        let row = self.characters.get(&character)?;
        let owner = self.owners.get(&character);
        let owner = owner.filter(|_| !self.disowned.contains(&character));
        Some(Stored {
            name: row.name.clone(),
            owner: owner.cloned(),
            items: row.possessions.items.clone(),
            gold: row.possessions.gold,
        })
    }

    /// Everything that the keeper writes at once, or nothing.
    pub fn write_all(&mut self, writes: Vec<Write>) -> Result<(), WriteError> {
        for write in &writes {
            if self.written.contains(&write.op) {
                return Err(WriteError::Repeated);
            }
            let Some((character, progress)) = &write.progress else {
                continue;
            };
            let owner = self.stored(*character).and_then(|s| s.owner);
            if !write
                .owners
                .iter()
                .any(|(id, o)| id == character && Some(o) == owner.as_ref())
            {
                return Err(WriteError::NotOwner);
            }
            if self.get(*character).progress_rev >= progress.rev {
                return Err(WriteError::Outdated);
            }
        }
        for write in writes {
            self.write(write);
        }
        Ok(())
    }

    fn write(&mut self, write: Write) {
        assert!(self.written.insert(write.op), "the same twice in one batch");
        if let Some((character, progress)) = write.progress {
            self.write_progress(character, progress);
        }
        for item in write.items {
            let change = item.change;
            let holder = item.previous_owner.unwrap_or(item.owner);
            if let Some(from) = change.from() {
                let quantity = match change.action {
                    Action::Adjust { from, .. } => from,
                    _ => change.quantity(),
                };
                let items = &mut self.get(holder).possessions.items;
                let expected = Item {
                    id: change.item,
                    template: change.template,
                    place: from,
                    quantity,
                };
                let at = items.iter().position(|i| *i == expected).unwrap();
                items.remove(at);
            }
            if let Some(place) = change.to() {
                let items = &mut self.get(item.owner).possessions.items;
                items.push(Item {
                    id: change.item,
                    template: change.template,
                    place,
                    quantity: change.quantity(),
                });
            }
        }
        for (owner, _) in &write.owners {
            let items = &self.get(*owner).possessions.items;
            let places: HashSet<Place> = items.iter().map(|i| i.place).collect();
            assert_eq!(places.len(), items.len(), "two items in one place");
        }
        for gold in write.gold {
            assert_ne!(gold.delta, 0);
            let balance = &mut self.get(gold.character).possessions.gold;
            *balance += gold.delta;
            assert!(*balance == gold.balance_after && *balance >= 0);
        }
    }

    fn write_progress(&mut self, character: Uuid, progress: Progress) {
        let row = self.get(character);
        (row.progress_rev, row.xp) = (progress.rev, progress.xp as i64);
        if let Some(stories) = progress.stories {
            row.stories = stories;
        }
    }

    pub fn execute(&mut self, job: Job) -> JobResult {
        match job {
            Job::Load { stay, .. } => JobResult::Loaded {
                stay,
                result: self
                    .characters
                    .get(&stay.character)
                    .map(|row| row.of_core.clone())
                    .ok_or(StoreError::NotFound),
            },
            Job::Save { stay, save } => {
                let row = self.get(save.character);
                (row.position, row.yaw, row.hp) = (save.position, save.yaw, save.hp as i32);
                row.mana = save.mana as i32;
                let stored = row.progress_rev;
                if stored < save.progress.rev && Some(stored) != save.uncertain {
                    self.write_progress(save.character, save.progress);
                }
                let row = self.get(save.character);
                row.last_save = LastSave {
                    id: row.last_save.id + 1,
                    age: Some(Duration::ZERO),
                };
                JobResult::Saved {
                    stay,
                    result: Ok(row.last_save.id),
                }
            }
            Job::Owns { stay, .. } => JobResult::Owns {
                stay,
                result: Ok(!self.disowned.contains(&stay.character)),
            },
        }
    }
}

pub struct Harness {
    pub sim: Sim,
    pub now: Instant,
    pub jobs: mpsc::UnboundedReceiver<Job>,
    /// What the keeper is told and asked.
    pub asks: mpsc::UnboundedReceiver<ToKeeper>,
    pub keeper: FakeKeeper,
    /// There is no line to the keeper.
    is_cut: bool,
    pub releases: mpsc::UnboundedReceiver<Release>,
    pub transfers: mpsc::UnboundedReceiver<TransferCall>,
    pub links: HashMap<u64, (LinkReceiver, oneshot::Receiver<()>)>,
    pub db: FakeDb,
}

impl Harness {
    pub fn new() -> Self {
        let mut data = GameData::load(data_dir()).unwrap();
        // A long and empty map for view distance tests.
        let field = MapDef {
            id: super::FIELD,
            key: "field".into(),
            min: [0.0, 0.0],
            max: [400.0, 50.0],
            spawn: [10.0; 2],
            obstacle: vec![],
            npc: vec![],
            area: vec![],
            object: vec![],
            portal: vec![],
            ..data.maps["meadow"].clone()
        };
        data.maps.insert(field);
        Self::with_data(&data)
    }

    pub fn with_data(data: &GameData) -> Self {
        let clock = SystemTime::now().duration_since(UNIX_EPOCH).unwrap();
        Self::starting_at(clock.as_secs_f64(), data)
    }

    /// With this world time at tick 0.
    pub fn starting_at(world_time: f64, data: &GameData) -> Self {
        Self::with_timings(world_time, data, timings())
    }

    pub fn with_timings(world_time: f64, data: &GameData, timings: Timings) -> Self {
        let (jobs_out, jobs) = mpsc::unbounded_channel();
        let (releases_out, releases) = mpsc::unbounded_channel();
        let (transfers_out, transfers) = mpsc::unbounded_channel();
        let (keeper_out, asks) = mpsc::unbounded_channel();
        let outputs = Outputs {
            jobs: jobs_out,
            releases: releases_out,
            transfers: transfers_out,
            keeper: keeper_out,
        };
        let maps: Vec<MapId> = data.maps.iter().map(|map| map.id).collect();
        let sim = Sim::starting_at(world_time, data, &maps, timings, outputs).unwrap();
        Self {
            sim,
            now: Instant::now(),
            jobs,
            asks,
            keeper: FakeKeeper::new(data),
            is_cut: false,
            releases,
            transfers,
            links: HashMap::new(),
            db: FakeDb::default(),
        }
    }

    pub fn open_link(&mut self, link: u64, capacity: usize) {
        let (sender, receiver) = mpsc::channel(capacity);
        let (open, closed) = oneshot::channel();
        self.links.insert(link, (receiver, closed));
        self.sim
            .handle_link(FromLink::Opened { link, sender, open }, self.now);
    }

    pub fn tick(&mut self) {
        self.now += Duration::from_millis(50);
        assert!(self.sim.tick(self.now));
    }

    /// Loads a character standing at (x, z) on the field and attaches it.
    pub fn enter(&mut self, link: u64, session: &str, x: f32, z: f32, hp: i32) -> Uuid {
        let character = Uuid::new_v4();
        self.db.insert(character, "field", Vec3::new(x, 0.0, z), hp);
        self.join(link, session, character, 1);
        character
    }

    /// Admits a character that is in the database and attaches it.
    pub fn join(&mut self, link: u64, session: &str, character: Uuid, epoch: i64) {
        let (reply, mut answer) = oneshot::channel();
        self.sim.handle_control(
            Control::Admit {
                character,
                epoch,
                reply,
            },
            self.now,
        );
        self.run_jobs();
        answer.try_recv().unwrap().unwrap();
        self.attach(link, session, character, epoch);
    }

    pub fn attach(&mut self, link: u64, session: &str, character: Uuid, epoch: i64) {
        self.sim.handle_link(
            FromLink::Attach {
                link,
                character,
                epoch,
                session: session.into(),
            },
            self.now,
        );
    }

    pub fn detach(&mut self, session: &str, character: Uuid) {
        self.sim.handle_link(
            FromLink::Detach {
                character,
                session: session.into(),
            },
            self.now,
        );
    }

    pub fn transferred(&mut self, stay: StayId, outcome: TransferOutcome) {
        let answer = Control::Transferred { stay, outcome };
        self.sim.handle_control(answer, self.now);
    }

    /// What social says: all these characters are in one party.
    pub fn party(&mut self, members: &[Uuid]) {
        let party = Uuid::new_v4();
        let parties: Parties = members.iter().map(|m| (*m, party)).collect();
        let change = Control::Parties(PartyChange::All(parties));
        self.sim.handle_control(change, self.now);
    }

    /// Lets the fake database answer all jobs, and the keeper everything that it
    /// is asked.
    pub fn run_jobs(&mut self) {
        loop {
            let mut idle = true;
            while let Ok(job) = self.jobs.try_recv() {
                let result = self.db.execute(job);
                self.sim.handle_control(Control::Job(result), self.now);
                idle = false;
            }
            let asks = self.asked();
            // Also when nothing is asked: invitations expire.
            idle &= asks.is_empty();
            self.keep(asks);
            if idle {
                return;
            }
        }
    }

    /// Everything that the keeper was told and asked since the last time.
    pub fn asked(&mut self) -> Vec<ToKeeper> {
        std::iter::from_fn(|| self.asks.try_recv().ok()).collect()
    }

    /// The next request to the keeper, if that is what it was told.
    pub fn ask(&mut self) -> Option<ToKeeper> {
        let ask = self.asks.try_recv().ok();
        assert!(ask.as_ref().is_none_or(is_ask), "{ask:?}");
        ask
    }

    /// Lets the keeper handle this, on the fake database.
    pub fn keep(&mut self, asks: Vec<ToKeeper>) {
        self.keep_with(asks, false);
    }

    /// The same. `fails`: nothing can be written.
    pub fn keep_with(&mut self, asks: Vec<ToKeeper>, fails: bool) {
        for reply in self.keeper_says(asks, fails) {
            self.sim.handle_control(Control::Keeper(reply), self.now);
        }
    }

    /// Lets the keeper handle this, and returns what it answers.
    pub fn keeper_says(&mut self, asks: Vec<ToKeeper>, fails: bool) -> Vec<keeping::FromKeeper> {
        for ask in &asks {
            // Whoever is admitted is the owner.
            if let ToKeeper::Enter {
                character, epoch, ..
            } = ask
            {
                let core = CORE_ID.into();
                let owner = Owner {
                    core,
                    epoch: *epoch,
                };
                self.db.owners.insert(*character, owner);
            }
        }
        let core: std::sync::Arc<str> = CORE_ID.into();
        let asks = asks.into_iter().map(|ask| (core.clone(), ask));
        let asks = asks.collect();
        let replies = self.keeper.serve(&mut self.db, asks, self.now, fails);
        replies.into_iter().map(|(_, reply)| reply).collect()
    }

    /// The line to the keeper was cut, and there is a new one.
    pub fn new_line(&mut self) {
        while self.asks.try_recv().is_ok() {}
        self.sim.handle_control(Control::KeeperBack, self.now);
    }

    /// Lets a real store answer all jobs, through the real persistence code, and
    /// the keeper with its real ledger everything else.
    pub async fn run_jobs_on(&mut self, store: &TestStore) {
        loop {
            let mut idle = true;
            while let Ok(job) = self.jobs.try_recv() {
                let result = persistence::execute(store, job).await;
                self.sim.handle_control(Control::Job(result), self.now);
                idle = false;
            }
            let fault = *store.fault.lock().unwrap();
            let loses = matches!(
                fault,
                Fault::LoseAnswer | Fault::LoseWrite | Fault::LoseOneWrite
            );
            if self.is_cut && !loses {
                self.is_cut = false;
                self.new_line();
            }
            if fault == Fault::Hang {
                return;
            }
            let asks = self.asked();
            idle &= asks.is_empty();
            // Nothing is lost on a line that stays: it is cut.
            let cuts = loses && asks.iter().any(is_ask);
            if self.is_cut || (cuts && fault != Fault::LoseAnswer) {
                self.is_cut = true;
                if fault == Fault::LoseOneWrite {
                    store.set(Fault::None);
                }
            } else {
                let replies = self.keeper.serve_on(store, asks, self.now).await;
                if cuts {
                    self.is_cut = true;
                } else {
                    for reply in replies {
                        self.sim.handle_control(Control::Keeper(reply), self.now);
                    }
                }
            }
            if idle {
                return;
            }
        }
    }

    pub fn send_inputs(&mut self, character: Uuid, session: &str, inputs: Vec<MoveInput>) {
        self.sim.handle_link(
            FromLink::Move {
                character,
                session: session.into(),
                inputs,
            },
            self.now,
        );
    }

    pub fn game(&mut self, character: Uuid, session: &str, request: GameRequest) {
        self.sim.handle_link(
            FromLink::Game {
                character,
                session: session.into(),
                request,
            },
            self.now,
        );
    }

    pub fn events(&mut self, link: u64) -> Vec<Event> {
        let receiver = &mut self.links.get_mut(&link).unwrap().0;
        std::iter::from_fn(|| receiver.try_recv().ok())
            .map(|m| match m.unwrap().msg.unwrap() {
                core_to_gateway::Msg::ToClient(m) => {
                    Event::Message(m.session_id, protocol::decode(&m.payload).unwrap())
                }
                core_to_gateway::Msg::Move(m) => {
                    Event::Move(m.session_id, protocol::decode(&m.payload).unwrap())
                }
                core_to_gateway::Msg::Dropped(d) => {
                    let reason = d.reason();
                    Event::Dropped(d.session_id, d.character_id.parse().unwrap(), reason)
                }
                core_to_gateway::Msg::Transferred(t) => Event::Transferred(t),
                core_to_gateway::Msg::HandedOver(h) => panic!("nobody asked for {h:?}"),
            })
            .collect()
    }
}

pub fn entered(events: &[Event], session: &str) -> EnteredWorld {
    let pick = |e: &Event| match e {
        Event::Message(s, ServerMsg::EnteredWorld(w)) if s == session => Some((**w).clone()),
        _ => None,
    };
    events.iter().find_map(pick).expect("EnteredWorld")
}

/// Game events for one session, in order.
pub fn game_events(events: &[Event], session: &str) -> Vec<GameEvent> {
    let pick = |e: &Event| match e {
        Event::Message(s, ServerMsg::Game(g)) if s == session => Some(g.clone()),
        _ => None,
    };
    events.iter().filter_map(pick).collect()
}

pub fn spawned(events: &[Event], session: &str) -> Vec<EntitySpawn> {
    let pick = |e: GameEvent| match e {
        GameEvent::Spawn(s) => Some(s),
        _ => None,
    };
    game_events(events, session)
        .into_iter()
        .filter_map(pick)
        .collect()
}

pub fn updates(events: &[Event], session: &str) -> Vec<MoveUpdate> {
    let pick = |e: &Event| match e {
        Event::Move(s, m) if s == session => Some(m.clone()),
        _ => None,
    };
    events.iter().filter_map(pick).collect()
}

pub fn spawns(events: &[Event], session: &str) -> Vec<EntityId> {
    let pick = |e: &Event| match e {
        Event::Message(s, ServerMsg::Game(GameEvent::Spawn(spawn))) if s == session => {
            Some(spawn.id)
        }
        _ => None,
    };
    events.iter().filter_map(pick).collect()
}

pub fn despawns(events: &[Event], session: &str) -> Vec<EntityId> {
    let pick = |e: &Event| match e {
        Event::Message(s, ServerMsg::Game(GameEvent::Despawn { id })) if s == session => Some(*id),
        _ => None,
    };
    events.iter().filter_map(pick).collect()
}
