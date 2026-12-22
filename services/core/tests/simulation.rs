//! The simulation alone, ticked by the test: exact and fast. The test plays
//! the database.

mod common;

use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::Arc;
use std::time::{Duration, Instant};

use common::{data_dir, input, timings, Event};
use core_service::persistence::{Job, JobResult};
use core_service::sim::map::SETTLE_TICKS;
use core_service::sim::{Control, FromLink, Outputs, Sim};
use core_service::store::StoredCharacter;
use core_service::world::Release;
use gamedata::{GameData, MapDef};
use protocol::{EntityId, GameEvent, MoveInput, MoveUpdate, ServerMsg, Vec3};
use rpc::core::{core_to_gateway, CoreToGateway, DropReason};
use tokio::sync::{mpsc, oneshot};
use tonic::Status;
use uuid::Uuid;

type LinkReceiver = mpsc::Receiver<Result<CoreToGateway, Status>>;

struct Harness {
    sim: Sim,
    now: Instant,
    jobs: mpsc::UnboundedReceiver<Job>,
    releases: mpsc::UnboundedReceiver<Release>,
    links: HashMap<u64, (LinkReceiver, oneshot::Receiver<()>)>,
    positions: HashMap<Uuid, (Vec3, i32)>,
}

impl Harness {
    fn new() -> Self {
        let mut data = GameData::load(data_dir()).unwrap();
        let meadow = data.maps.remove("meadow").unwrap();
        // A second, long and empty map for view distance tests.
        let field = MapDef {
            key: "field".into(),
            min: [0.0, 0.0],
            max: [400.0, 50.0],
            spawn: [10.0; 2],
            ..meadow.clone()
        };
        data.maps.insert(
            "field".into(),
            MapDef {
                obstacle: vec![],
                ..field
            },
        );
        data.maps.insert("meadow".into(), meadow);
        let (jobs_out, jobs) = mpsc::unbounded_channel();
        let (releases_out, releases) = mpsc::unbounded_channel();
        let outputs = Outputs {
            jobs: jobs_out,
            releases: releases_out,
        };
        let sim = Sim::new(
            &data,
            &["field".into(), "meadow".into()],
            timings(),
            outputs,
        )
        .unwrap();
        Self {
            sim,
            now: Instant::now(),
            jobs,
            releases,
            links: HashMap::new(),
            positions: HashMap::new(),
        }
    }

    fn open_link(&mut self, link: u64, capacity: usize) {
        let (sender, receiver) = mpsc::channel(capacity);
        let (open, closed) = oneshot::channel();
        self.links.insert(link, (receiver, closed));
        self.sim
            .handle_link(FromLink::Opened { link, sender, open }, self.now);
    }

    fn tick(&mut self) {
        self.now += Duration::from_millis(50);
        assert!(self.sim.tick(self.now));
    }

    /// Loads a character standing at (x, z) on the field and attaches it.
    fn enter(&mut self, link: u64, session: &str, x: f32, z: f32, hp: i32) -> Uuid {
        let character = Uuid::new_v4();
        self.positions.insert(character, (Vec3::new(x, 0.0, z), hp));
        let (reply, mut answer) = oneshot::channel();
        self.sim.handle_control(
            Control::Admit {
                character,
                epoch: 1,
                reply,
            },
            self.now,
        );
        self.run_jobs();
        assert_eq!(answer.try_recv().unwrap().unwrap(), "field");
        self.sim.handle_link(
            FromLink::Attach {
                link,
                character,
                epoch: 1,
                session: session.into(),
            },
            self.now,
        );
        character
    }

    /// Answers all database jobs successfully.
    fn run_jobs(&mut self) {
        while let Ok(job) = self.jobs.try_recv() {
            let result = match job {
                Job::Load {
                    instance,
                    character,
                    ..
                } => {
                    let (position, hp) = self.positions[&character];
                    let stored = StoredCharacter {
                        name: "Somebody".into(),
                        map_key: "field".into(),
                        position,
                        yaw: 0.0,
                        hp,
                    };
                    JobResult::Loaded {
                        instance,
                        character,
                        result: Ok(stored),
                    }
                }
                Job::Save { instance, save } => JobResult::Saved {
                    instance,
                    character: save.character,
                    result: Ok(()),
                },
            };
            self.sim.handle_control(Control::Job(result), self.now);
        }
    }

    fn send_inputs(&mut self, character: Uuid, session: &str, inputs: Vec<MoveInput>) {
        self.sim.handle_link(
            FromLink::Move {
                character,
                session: session.into(),
                inputs,
            },
            self.now,
        );
    }

    fn events(&mut self, link: u64) -> Vec<Event> {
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

fn updates(events: &[Event], session: &str) -> Vec<MoveUpdate> {
    let pick = |e: &Event| match e {
        Event::Move(s, m) if s == session => Some(m.clone()),
        _ => None,
    };
    events.iter().filter_map(pick).collect()
}

fn spawns(events: &[Event], session: &str) -> Vec<EntityId> {
    let pick = |e: &Event| match e {
        Event::Message(s, ServerMsg::Game(GameEvent::Spawn(spawn))) if s == session => {
            Some(spawn.id)
        }
        _ => None,
    };
    events.iter().filter_map(pick).collect()
}

fn despawns(events: &[Event], session: &str) -> Vec<EntityId> {
    let pick = |e: &Event| match e {
        Event::Message(s, ServerMsg::Game(GameEvent::Despawn { id })) if s == session => Some(*id),
        _ => None,
    };
    events.iter().filter_map(pick).collect()
}

const EAST: [f32; 2] = [1.0, 0.0];

#[test]
fn duplicated_and_reordered_datagrams_move_once() {
    let mut h = Harness::new();
    h.open_link(1, 10_000);
    let a = h.enter(1, "a", 10.0, 10.0, 100);
    h.send_inputs(a, "a", vec![input(1, EAST), input(2, EAST)]);
    h.send_inputs(a, "a", vec![input(1, EAST), input(2, EAST), input(3, EAST)]);
    h.send_inputs(a, "a", vec![input(1, EAST)]);
    h.tick();
    h.send_inputs(
        a,
        "a",
        vec![
            input(2, EAST),
            input(3, EAST),
            input(4_000_000, EAST),
            input(u32::MAX, EAST),
        ],
    );
    h.tick();
    h.send_inputs(a, "a", vec![input(4, EAST)]);
    h.tick();
    let events = h.events(1);
    let acks: Vec<_> = updates(&events, "a")
        .iter()
        .map(|u| u.ack.unwrap())
        .collect();
    assert_eq!(
        acks.iter().map(|a| a.input_seq).collect::<Vec<_>>(),
        [3, 3, 4]
    );
    assert!((acks[0].position.x - 10.9).abs() < 1e-4);
    assert_eq!(acks[1].position, acks[0].position);
    assert!((acks[2].position.x - 11.2).abs() < 1e-4);
}

#[test]
fn facing_is_relayed_as_sent_if_it_is_finite() {
    let mut h = Harness::new();
    h.open_link(1, 10_000);
    let a = h.enter(1, "a", 10.0, 10.0, 100);
    h.enter(1, "b", 12.0, 10.0, 100);
    h.tick();
    h.events(1);
    let mut turn = |seq, yaw| {
        h.send_inputs(
            a,
            "a",
            vec![MoveInput {
                seq,
                dir: [0.0, 0.0],
                yaw,
            }],
        );
        h.tick();
        updates(&h.events(1), "b")[0].entities[0].yaw
    };
    assert_eq!(turn(1, 7.5), 7.5);
    assert_eq!(turn(2, f32::NAN), 7.5);
    assert_eq!(turn(3, f32::INFINITY), 7.5);
    assert_eq!(turn(4, -2.0), -2.0);
}

#[test]
fn a_dead_player_does_not_move() {
    let mut h = Harness::new();
    h.open_link(1, 10_000);
    let a = h.enter(1, "a", 10.0, 10.0, 0);
    h.send_inputs(a, "a", vec![input(1, EAST)]);
    h.tick();
    let events = h.events(1);
    assert!(
        matches!(&events[0], Event::Message(_, ServerMsg::EnteredWorld(w)) if w.dead && w.stats.hp == 0)
    );
    let ack = updates(&events, "a")[0].ack.unwrap();
    assert_eq!((ack.input_seq, ack.position.x), (1, 10.0));
}

#[test]
fn only_entities_that_moved_are_in_the_updates() {
    let mut h = Harness::new();
    h.open_link(1, 10_000);
    let a = h.enter(1, "a", 10.0, 10.0, 100);
    h.enter(1, "b", 12.0, 10.0, 100);
    for _ in 0..=SETTLE_TICKS + 1 {
        h.tick();
    }
    h.events(1);
    h.tick();
    let events = h.events(1);
    assert!(updates(&events, "a")
        .iter()
        .chain(&updates(&events, "b"))
        .all(|u| u.entities.is_empty()));

    h.send_inputs(a, "a", vec![input(1, EAST)]);
    for _ in 0..20 {
        h.tick();
    }
    let events = h.events(1);
    let seen: Vec<usize> = updates(&events, "b")
        .iter()
        .map(|u| u.entities.len())
        .collect();
    let repeats = SETTLE_TICKS as usize + 1;
    assert!(
        seen[..repeats].iter().all(|n| *n == 1) && seen[repeats..].iter().all(|n| *n == 0),
        "{seen:?}"
    );
    assert!(
        updates(&events, "a").iter().all(|u| u.entities.is_empty()),
        "never the player itself"
    );
}

#[test]
fn view_distance_decides_who_is_seen() {
    let mut h = Harness::new();
    h.open_link(1, 100_000);
    let a = h.enter(1, "a", 60.0, 10.0, 100);
    h.enter(1, "b", 100.0, 10.0, 100); // 40 m: visible
    h.enter(1, "far", 200.0, 10.0, 100); // never visible
    h.tick();
    let events = h.events(1);
    assert_eq!(
        (spawns(&events, "a").len(), spawns(&events, "b").len()),
        (1, 1)
    );
    assert!(spawns(&events, "far").is_empty());

    // Walk away until more than 48 m apart, then come back.
    let mut seq = 1;
    let mut walk = |h: &mut Harness, dir: [f32; 2], steps: u32| {
        for _ in 0..steps {
            h.send_inputs(a, "a", vec![input(seq, dir)]);
            seq += 1;
            h.tick();
        }
        h.events(1)
    };
    let events = walk(&mut h, [-1.0, 0.0], 26); // 47.8 m
    assert!(despawns(&events, "a").is_empty());
    let events = walk(&mut h, [-1.0, 0.0], 2); // 48.4 m
    assert_eq!(
        (despawns(&events, "a").len(), despawns(&events, "b").len()),
        (1, 1)
    );
    let events = walk(&mut h, [-1.0, 0.0], 10);
    assert!(updates(&events, "b")
        .iter()
        .chain(&updates(&events, "far"))
        .all(|u| u.entities.is_empty()));
    let events = walk(&mut h, EAST, 12);
    assert_eq!(
        (spawns(&events, "a").len(), spawns(&events, "b").len()),
        (1, 1)
    );
    assert!(spawns(&events, "far").is_empty() && despawns(&events, "far").is_empty());
}

#[test]
fn a_gateway_that_stops_reading_is_cut_off() {
    let mut h = Harness::new();
    h.open_link(1, 50);
    h.open_link(2, 10_000);
    let a = h.enter(1, "a", 10.0, 10.0, 100);
    h.enter(2, "b", 11.0, 10.0, 100);
    for _ in 0..100 {
        h.tick();
    }
    assert!(h
        .links
        .get_mut(&1)
        .unwrap()
        .1
        .try_recv()
        .is_err_and(|e| e == oneshot::error::TryRecvError::Closed));
    assert_eq!(
        updates(&h.events(2), "b").len(),
        100,
        "the other gateway is unaffected"
    );
    // 5 seconds later the character is saved and released.
    for _ in 0..100 {
        h.tick();
        h.run_jobs();
    }
    assert_eq!(
        h.releases.try_recv().unwrap(),
        Release {
            character: a,
            epoch: 1
        }
    );
}

#[test]
fn a_newer_admission_replaces_an_outdated_one() {
    let mut h = Harness::new();
    h.open_link(1, 10_000);
    let a = h.enter(1, "a", 10.0, 10.0, 100);
    let (reply, mut answer) = oneshot::channel();
    h.sim.handle_control(
        Control::Admit {
            character: a,
            epoch: 2,
            reply,
        },
        h.now,
    );
    assert!(
        matches!(h.jobs.try_recv(), Ok(Job::Load { epoch: 2, .. })),
        "not saved at the old epoch"
    );
    assert!(answer.try_recv().is_err());
    assert!(h
        .events(1)
        .iter()
        .any(|e| matches!(e, Event::Dropped(s, _, DropReason::Evicted) if s == "a")));
    let (reply, mut old) = oneshot::channel();
    h.sim.handle_control(
        Control::Admit {
            character: a,
            epoch: 1,
            reply,
        },
        h.now,
    );
    assert!(old.try_recv().unwrap().is_err());
}

#[test]
fn evicting_while_loading_cancels_the_admission() {
    let mut h = Harness::new();
    let character = Uuid::new_v4();
    h.positions
        .insert(character, (Vec3::new(5.0, 0.0, 5.0), 100));
    let (reply, mut admitted) = oneshot::channel();
    h.sim.handle_control(
        Control::Admit {
            character,
            epoch: 1,
            reply,
        },
        h.now,
    );
    let (reply, mut evicted) = oneshot::channel();
    h.sim
        .handle_control(Control::Evict { character, reply }, h.now);
    assert!(!evicted.try_recv().unwrap());
    assert!(admitted.try_recv().unwrap().is_err());
    h.run_jobs(); // the late result is ignored
    assert_eq!(h.sim.character_count(), 0);
}

#[test]
fn a_periodic_save_under_way_never_replaces_the_final_one() {
    let mut h = Harness::new();
    h.open_link(1, 100_000);
    let a = h.enter(1, "a", 10.0, 10.0, 100);
    let periodic = loop {
        h.now += Duration::from_secs(60);
        h.tick();
        if let Ok(Job::Save { instance, save }) = h.jobs.try_recv() {
            break (instance, save);
        }
    };
    h.send_inputs(a, "a", vec![input(1, EAST)]);
    h.tick();
    h.sim.handle_link(
        FromLink::Detach {
            character: a,
            session: "a".into(),
        },
        h.now,
    );
    assert!(h.jobs.try_recv().is_err(), "waits for the first save");
    let result = JobResult::Saved {
        instance: periodic.0,
        character: a,
        result: Ok(()),
    };
    h.sim.handle_control(Control::Job(result), h.now);
    assert!(h.releases.try_recv().is_err());
    let Ok(Job::Save { instance, save }) = h.jobs.try_recv() else {
        panic!("no final save")
    };
    assert!(save.position.x > periodic.1.position.x);
    h.sim.handle_control(
        Control::Job(JobResult::Saved {
            instance,
            character: a,
            result: Ok(()),
        }),
        h.now,
    );
    assert!(h.releases.try_recv().is_ok());
}

/// Random players walking around: what each client was told must always
/// match who is really within view distance.
#[test]
fn views_match_reality_under_random_movement() {
    let mut h = Harness::new();
    h.open_link(1, 1_000_000);
    let mut players = Vec::new();
    for i in 0..30 {
        let (x, z) = (5.0 + fastrand::f32() * 200.0, 5.0 + fastrand::f32() * 40.0);
        let session: Arc<str> = format!("p{i}").into();
        players.push((h.enter(1, &session, x, z, 100), session, [0f32; 2]));
    }
    let mut views: BTreeMap<String, HashSet<EntityId>> = BTreeMap::new();
    let mut own: HashMap<String, EntityId> = HashMap::new();
    for seq in 1..400 {
        for (character, session, dir) in &mut players {
            if fastrand::u32(..20) == 0 {
                *dir = [fastrand::f32() * 2.0 - 1.0, fastrand::f32() * 2.0 - 1.0];
            }
            h.sim.handle_link(
                FromLink::Move {
                    character: *character,
                    session: session.clone(),
                    inputs: vec![input(seq, *dir)],
                },
                h.now,
            );
        }
        h.tick();
        let mut positions = HashMap::new();
        for event in h.events(1) {
            match event {
                Event::Message(s, ServerMsg::EnteredWorld(w)) => drop(own.insert(s, w.you)),
                Event::Message(s, ServerMsg::Game(GameEvent::Spawn(e))) => {
                    assert!(views.entry(s).or_default().insert(e.id), "spawned twice")
                }
                Event::Message(s, ServerMsg::Game(GameEvent::Despawn { id })) => {
                    assert!(
                        views.entry(s).or_default().remove(&id),
                        "despawned without spawn"
                    )
                }
                Event::Move(s, m) => {
                    let view = views.entry(s.clone()).or_default();
                    assert!(m.entities.iter().all(|e| view.contains(&e.id)));
                    positions.insert(s, m.ack.unwrap().position);
                }
                other => panic!("{other:?}"),
            }
        }
        for (s, p) in &positions {
            let expected: HashSet<EntityId> = positions
                .iter()
                .filter(|(o, q)| *o != s && collision::distance(*p, **q) <= 48.0)
                .map(|(o, _)| own[o])
                .collect();
            assert_eq!(views[s], expected);
        }
    }
}

/// 200 players in view of each other, all moving. Guards against accidental
/// slowness with a wide margin; the load test measures the real thing.
#[test]
fn a_crowded_tick_is_fast() {
    let mut h = Harness::new();
    h.open_link(1, 1_000_000);
    let players: Vec<_> = (0..200)
        .map(|i| {
            (
                h.enter(
                    1,
                    &format!("p{i}"),
                    5.0 + (i % 20) as f32 * 2.0,
                    5.0 + (i / 20) as f32 * 4.0,
                    100,
                ),
                i,
            )
        })
        .collect();
    h.tick();
    h.events(1);
    let mut times = Vec::new();
    for seq in 1..=200 {
        let angle = seq as f32 * 0.1;
        for (character, i) in &players {
            h.send_inputs(
                *character,
                &format!("p{i}"),
                vec![input(seq, [angle.cos(), angle.sin()])],
            );
        }
        let start = Instant::now();
        h.tick();
        times.push(start.elapsed());
        // Drop the messages without decoding them.
        while h.links.get_mut(&1).unwrap().0.try_recv().is_ok() {}
    }
    times.sort();
    println!(
        "tick with 200 players: median {:?}, max {:?}",
        times[100], times[199]
    );
    assert!(times[100] < Duration::from_millis(25), "{:?}", times[100]);
}
