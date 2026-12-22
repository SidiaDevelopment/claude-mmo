//! The simulation alone, ticked by the test: exact and fast. The database is
//! either played by [`FakeDb`] or the real one (see `run_jobs_on`).

use std::collections::{HashMap, HashSet};
use std::time::{Duration, Instant};

use core_service::persistence::{self, Job, JobResult};
use core_service::sim::{Control, FromLink, Outputs, Sim};
use core_service::store::{ItemWrite, Store, StoreError, StoredCharacter};
use core_service::world::Release;
use gamedata::{GameData, MapDef};
use protocol::{
    EnteredWorld, EntityId, EntitySpawn, GameEvent, GameRequest, MoveInput, MoveUpdate, ServerMsg,
    Vec3,
};
use rpc::core::{core_to_gateway, CoreToGateway};
use rules::{Item, Place};
use tokio::sync::{mpsc, oneshot};
use tonic::Status;
use uuid::Uuid;

use super::{data_dir, timings, Event};

type LinkReceiver = mpsc::Receiver<Result<CoreToGateway, Status>>;

/// Characters and items in memory, with the checks of the real tables.
#[derive(Default)]
pub struct FakeDb {
    pub characters: HashMap<Uuid, StoredCharacter>,
    minted: HashSet<Uuid>,
}

impl FakeDb {
    pub fn insert(&mut self, character: Uuid, map: &str, position: Vec3, hp: i32) {
        let stored = StoredCharacter {
            name: "Somebody".into(),
            map_key: map.into(),
            position,
            yaw: 0.0,
            hp,
            items: Vec::new(),
        };
        self.characters.insert(character, stored);
    }

    pub fn give(&mut self, character: Uuid, template: &str, place: Place) -> Uuid {
        let id = Uuid::new_v4();
        let items = &mut self.characters.get_mut(&character).unwrap().items;
        items.push(Item {
            id,
            template: template.into(),
            place,
        });
        id
    }

    fn write(&mut self, write: ItemWrite) -> Result<(), StoreError> {
        let items = &mut self.characters.get_mut(&write.character).unwrap().items;
        for change in write.changes {
            match change.from {
                None if !self.minted.insert(change.item) => return Err(StoreError::AlreadyMinted),
                None => {}
                Some(from) => {
                    let at = items
                        .iter()
                        .position(|i| i.id == change.item && i.place == from)
                        .unwrap();
                    items.remove(at);
                }
            }
            if let Some(place) = change.to {
                items.push(Item {
                    id: change.item,
                    template: change.template,
                    place,
                });
            }
        }
        let places: HashSet<Place> = items.iter().map(|i| i.place).collect();
        assert_eq!(places.len(), items.len(), "two items in one place");
        Ok(())
    }

    pub fn execute(&mut self, job: Job) -> JobResult {
        match job {
            Job::Load {
                instance,
                character,
                ..
            } => {
                let result = self
                    .characters
                    .get(&character)
                    .cloned()
                    .ok_or(StoreError::NotFound);
                JobResult::Loaded {
                    instance,
                    character,
                    result,
                }
            }
            Job::Save { instance, save } => {
                let row = self.characters.get_mut(&save.character).unwrap();
                (row.position, row.yaw, row.hp) = (save.position, save.yaw, save.hp as i32);
                JobResult::Saved {
                    instance,
                    character: save.character,
                    result: Ok(()),
                }
            }
            Job::WriteItems {
                instance,
                write,
                drop,
            } => {
                let character = write.character;
                JobResult::ItemsWritten {
                    instance,
                    character,
                    drop,
                    result: self.write(write),
                }
            }
            Job::LoadItems {
                instance,
                character,
                ..
            } => {
                let result = Ok(self.characters[&character].items.clone());
                JobResult::ItemsLoaded {
                    instance,
                    character,
                    result,
                }
            }
        }
    }
}

pub struct Harness {
    pub sim: Sim,
    pub now: Instant,
    pub jobs: mpsc::UnboundedReceiver<Job>,
    pub releases: mpsc::UnboundedReceiver<Release>,
    pub links: HashMap<u64, (LinkReceiver, oneshot::Receiver<()>)>,
    pub db: FakeDb,
}

impl Harness {
    pub fn new() -> Self {
        let mut data = GameData::load(data_dir()).unwrap();
        // A long and empty map for view distance tests.
        let field = MapDef {
            key: "field".into(),
            min: [0.0, 0.0],
            max: [400.0, 50.0],
            spawn: [10.0; 2],
            obstacle: vec![],
            ..data.maps["meadow"].clone()
        };
        data.maps.insert("field".into(), field);
        Self::with_data(&data)
    }

    pub fn with_data(data: &GameData) -> Self {
        let (jobs_out, jobs) = mpsc::unbounded_channel();
        let (releases_out, releases) = mpsc::unbounded_channel();
        let outputs = Outputs {
            jobs: jobs_out,
            releases: releases_out,
        };
        let mut maps: Vec<String> = data.maps.keys().cloned().collect();
        maps.sort();
        let sim = Sim::new(data, &maps, timings(), outputs).unwrap();
        Self {
            sim,
            now: Instant::now(),
            jobs,
            releases,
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

    /// Lets the fake database answer all jobs.
    pub fn run_jobs(&mut self) {
        while let Ok(job) = self.jobs.try_recv() {
            let result = self.db.execute(job);
            self.sim.handle_control(Control::Job(result), self.now);
        }
    }

    /// Lets a real store answer all jobs, through the real persistence code.
    pub async fn run_jobs_on(&mut self, store: &dyn Store) {
        while let Ok(job) = self.jobs.try_recv() {
            let result = persistence::execute(store, job).await;
            self.sim.handle_control(Control::Job(result), self.now);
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
