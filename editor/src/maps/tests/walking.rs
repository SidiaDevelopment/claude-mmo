//! Walking on a map: keys and the mouse, what blocks and what does not, that nothing is
//! changed by it, and that the server lets one walk the same way.

use std::time::{Duration, Instant};

use character::camera::Stage as Shot;
use collision::Touch;
use core_service::config::Timings;
use core_service::persistence::{Job, JobResult};
use core_service::sim::{Control, FromLink, Outputs, Sim};
use core_service::store::{LastSave, Possessions, StoredCharacter, StoredStories};
use engine::egui::{MouseWheelUnit, TouchPhase};
use gamedata::map::place::Blocker;
use gamedata::Obstacle;
use protocol::{EnteredWorld, MoveInput, ServerMsg};
use rpc::core::core_to_gateway::Msg;
use tokio::sync::{mpsc, oneshot};
use uuid::Uuid;

use super::*;
use crate::maps::walk::Walk;

const RADIUS: f32 = 0.4;

impl Window {
    fn walk(&self) -> &Walk {
        self.maps.walk.as_ref().expect("somebody walks")
    }

    fn stands(&self) -> [f32; 2] {
        let at = self.walk().position();
        [at.x, at.z]
    }

    fn hold(&mut self, key: Key, pressed: bool) {
        let event = Event::Key {
            key,
            physical_key: Some(key),
            pressed,
            repeat: false,
            modifiers: self.modifiers,
        };
        self.frame(vec![event]);
    }

    /// Begins at a place, looking in a direction (x, z).
    fn walk_from(&mut self, at: [f32; 2], dir: [f32; 2]) {
        self.maps.stop_walk();
        self.maps.start_walk(Some(at));
        self.turn(dir);
    }

    fn turn(&mut self, dir: [f32; 2]) {
        let yaw = dir[0].atan2(dir[1]);
        let walk = self.maps.walk.as_mut().expect("somebody walks");
        walk.camera.set(yaw, None, None);
    }

    /// Ahead, for so many pictures of 0.04 s.
    fn ahead(&mut self, frames: usize) {
        self.hold(Key::W, true);
        self.wait(frames);
    }

    fn against(&self) -> String {
        self.maps.blocked_by().unwrap_or_default()
    }
}

fn away(a: [f32; 2], b: [f32; 2]) -> f32 {
    (a[0] - b[0]).hypot(a[1] - b[1])
}

/// Directions all around.
fn around() -> impl Iterator<Item = [f32; 2]> {
    (0..16).map(|i| {
        let (sin, cos) = (std::f32::consts::TAU * i as f32 / 16.0).sin_cos();
        [sin, cos]
    })
}

fn middle(blocker: &Blocker) -> ([f32; 2], f32) {
    match &blocker.obstacle {
        Obstacle::Box {
            center,
            half_extents: [x, z],
            ..
        } => (*center, x.hypot(*z)),
        Obstacle::Cylinder { center, radius, .. } => (*center, *radius),
    }
}

fn world(window: &Window) -> collision::CollisionWorld {
    collision::CollisionWorld::new(&window.maps.stage().unwrap().def)
}

/// A free place and a direction from which one walks straight against something of this
/// kind within three metres.
fn way_to(window: &Window, touch: Touch) -> ([f32; 2], [f32; 2]) {
    let world = world(window);
    let def = &window.maps.stage().unwrap().def;
    let steps = |i: usize| {
        let (from, to) = (def.min[i] as i32 + 1, def.max[i] as i32);
        (from..to).map(|v| v as f32)
    };
    for x in steps(0) {
        for z in steps(1) {
            let from = world.ground_at([x, z]);
            if !world.is_free(from, RADIUS) {
                continue;
            }
            for dir in around() {
                let mut at = from;
                for _ in 0..10 {
                    at = world.step(at, dir, 6.0, RADIUS, 0.05);
                }
                let gone = away([at.x, at.z], [x, z]);
                if gone < 2.0 && gone > 0.5 && world.touched(at, dir, RADIUS) == Some(touch) {
                    return ([x, z], dir);
                }
            }
        }
    }
    panic!("nothing like {touch:?} on the map");
}

/// Beside the house 45 of the town: where one walks against it.
fn house(window: &Window) -> ([f32; 2], [f32; 2]) {
    let stage = window.maps.stage().unwrap();
    let hard: Vec<&Blocker> = stage.blockers.iter().filter(|b| !b.soft).collect();
    let i = hard.iter().position(|b| b.thing == Some(45)).unwrap();
    let (at, radius) = middle(hard[i]);
    let world = world(window);
    let axes = [[1.0, 0.0], [-1.0, 0.0], [0.0, 1.0], [0.0, -1.0]];
    for dir in axes.into_iter().chain(around()) {
        let from = [0, 1].map(|axis| at[axis] - dir[axis] * (radius + 2.0));
        let mut feet = world.ground_at(from);
        if !world.is_free(feet, RADIUS) {
            continue;
        }
        for _ in 0..40 {
            feet = world.step(feet, dir, 6.0, RADIUS, 0.05);
        }
        let next = world.step(feet, dir, 6.0, RADIUS, 0.05);
        // Straight against it, not along it.
        let stopped = collision::distance(feet, next) < 1e-3;
        if stopped && world.touched(feet, dir, RADIUS) == Some(Touch::Obstacle(i)) {
            return (from, dir);
        }
    }
    panic!("no way to the house");
}

#[test]
fn it_begins_where_one_looks_and_ends_with_everything_as_before() {
    let mut window = Window::new("walk-begins", "town");
    window.look([3.0, -4.0], 40.0);
    window.maps.take_tool(Tool::Turn);
    let (view, map) = (window.doc().view, window.doc().map.clone());
    let (lens, revision) = (window.maps.lens.camera, window.doc().revision);
    window.keys(Modifiers::NONE, Key::P);
    let at = window.stands();
    assert!(away(at, [3.0, -4.0]) < 1.5, "{at:?}");
    assert!(window.maps.lens.camera.position.distance(lens.position) > 10.0);
    // The camera looks the same way as before, which is north.
    window.ahead(20);
    assert!(window.stands()[1] < at[1] - 2.0);
    let speed = window.walk().speed();
    assert!((speed - 6.0).abs() < 0.01, "{speed}");
    window.hold(Key::W, false);
    window.wait(3);
    assert_eq!(window.walk().speed(), 0.0);
    // What changes a map does nothing now.
    for key in [Key::Delete, Key::E, Key::B, Key::T, Key::F, Key::ArrowUp] {
        window.key(key);
    }
    window.keys(Modifiers::COMMAND, Key::D);
    window.keys(Modifiers::COMMAND, Key::A);
    window.maps.run(&Command::Delete);
    window.click(pos2(900.0, 500.0));
    window.drag(pos2(900.0, 500.0), pos2(1000.0, 600.0));
    window.key(Key::Escape);
    assert!(window.maps.walk.is_none());
    window.wait(1);
    assert_eq!(window.doc().view, view);
    assert_eq!(window.maps.lens.camera, lens);
    assert_eq!(window.maps.tool, Tool::Turn);
    assert!(window.maps.brushes.mode.is_none());
    assert!(std::sync::Arc::ptr_eq(&window.doc().map, &map));
    assert_eq!(window.doc().revision, revision);
    assert!(!window.doc().changed() && window.doc().chosen.is_empty());

    // From above too, and from what is chosen.
    window.maps.toggle_top();
    let house = window.thing(45);
    window.maps.doc_mut().unwrap().choose(vec![thing(45)]);
    window.wait(2);
    let (view, lens) = (window.doc().view, window.maps.lens.camera);
    window.keys(Modifiers::NONE, Key::P);
    assert!(away(window.stands(), house.at) < 12.0);
    let here = window.walk().position();
    assert!(world(&window).is_free(protocol::Vec3::new(here.x, here.y, here.z), RADIUS));
    window.ahead(5);
    window.key(Key::P);
    window.wait(1);
    assert_eq!((window.doc().view, window.maps.lens.camera), (view, lens));
    assert_eq!(window.doc().chosen, [thing(45)]);
}

#[test]
fn the_mouse_turns_the_camera_and_the_wheel_zooms_as_in_the_game() {
    let mut window = Window::new("walk-camera", "town");
    window.walk_from([0.0, 0.0], [0.0, 1.0]);
    window.wait(1);
    let (from, to) = (pos2(900.0, 400.0), pos2(1000.0, 400.0));
    window.drag_with(PointerButton::Secondary, from, to);
    let yaw = window.walk().camera.yaw;
    let turned = std::f32::consts::TAU - 100.0 * 0.005;
    assert!((yaw - turned).abs() < 0.03, "{yaw}");
    let scroll = |window: &mut Window, lines: f32| {
        window.frame(vec![Event::MouseWheel {
            unit: MouseWheelUnit::Line,
            delta: vec2(0.0, lines),
            phase: TouchPhase::Move,
            source: egui::MouseWheelSource::Unknown,
            modifiers: Modifiers::NONE,
        }]);
        window.wait(40);
    };
    let far = window.walk().camera.distance;
    scroll(&mut window, 1.0);
    assert!((window.walk().camera.distance / far - 0.88).abs() < 1e-3);
    for _ in 0..25 {
        scroll(&mut window, 1.0);
    }
    assert_eq!(window.walk().camera.stage, Shot::Face);
    // The hour of the day goes on being chosen.
    window.maps.hour = 22.0;
    window.wait(1);
    assert_eq!(window.maps.hour, 22.0);
}

#[test]
fn a_house_stops_and_an_unsaved_move_of_it_counts() {
    let mut window = Window::new("walk-house", "town");
    let (from, dir) = house(&window);
    window.walk_from(from, dir);
    window.ahead(60);
    let wall = window.stands();
    assert!(
        window.against().ends_with("(number 45)"),
        "{}",
        window.against()
    );
    assert_eq!(window.walk().speed(), 0.0);
    window.hold(Key::W, false);
    window.key(Key::Escape);

    // It goes 3 m out of the way, and nothing is saved.
    window.maps.doc_mut().unwrap().choose(vec![thing(45)]);
    let by = dir.map(|v| (v * 3.0).round());
    window.maps.nudge(by, 0.0);
    window.wait(2);
    assert!(window.doc().changed());
    window.walk_from(from, dir);
    window.ahead(60);
    let farther = away(window.stands(), from) - away(wall, from);
    let expected = by[0] * dir[0] + by[1] * dir[1];
    assert!(
        window.against().ends_with("(number 45)"),
        "{}",
        window.against()
    );
    assert!((farther - expected).abs() < 0.8, "{farther} of {expected}");
}

#[test]
fn a_bush_does_not_stop() {
    let mut window = Window::new("walk-bush", "town");
    let world = world(&window);
    let stage = window.maps.stage().unwrap();
    let soft = stage.blockers.iter().filter(|b| b.soft).find_map(|bush| {
        let (at, radius) = middle(bush);
        let reach = radius + 1.5;
        let mut ways = around().map(|dir| {
            let from = [0, 1].map(|i| at[i] - dir[i] * reach);
            let to = [0, 1].map(|i| at[i] + dir[i] * reach);
            (from, to, dir)
        });
        ways.find(|(from, to, _)| {
            let (from, to) = (world.ground_at(*from), world.ground_at(*to));
            world.is_path_free(from, to, RADIUS)
        })
    });
    let (from, to, dir) = soft.expect("a soft blocker that one can walk through");
    window.walk_from(from, dir);
    let mut nearest = f32::INFINITY;
    window.hold(Key::W, true);
    for _ in 0..60 {
        window.wait(1);
        nearest = nearest.min(away(window.stands(), to));
    }
    assert!(nearest < 0.4, "{nearest}");
}

#[test]
fn steep_ground_deep_water_and_the_edge_stop() {
    for (map, touch, name) in [
        ("meadow", Touch::Slope, "Ground that is too steep"),
        ("town", Touch::Water, "Water that is too deep"),
        ("town", Touch::Border, "The edge of the map"),
    ] {
        let mut window = Window::new(&format!("walk-{touch:?}"), map);
        let (from, dir) = way_to(&window, touch);
        window.walk_from(from, dir);
        window.ahead(12);
        assert_eq!(window.against(), name);
        let at = window.stands();
        assert!(away(at, from) < 2.0, "{at:?} from {from:?}");
        let stage = window.maps.stage().unwrap();
        // A little farther is what stopped it.
        let beyond = |far: f32| [0, 1].map(|i| at[i] + dir[i] * far);
        let terrain = stage.def.terrain.as_ref().unwrap();
        match touch {
            Touch::Border => {
                let (min, max) = (stage.def.min, stage.def.max);
                let beyond = beyond(0.6);
                assert!((0..2).any(|i| beyond[i] < min[i] || beyond[i] > max[i]));
            }
            _ => {
                let mut ahead = (4..16).map(|i| beyond(i as f32 * 0.1));
                assert!(ahead.any(|[x, z]| !terrain.is_walkable(x, z)));
            }
        }
    }
}

#[test]
fn a_bridge_carries_over_the_stream() {
    let mut window = Window::new("walk-bridge", "town");
    let bridge = window.doc().map.bridges[1].clone();
    let z = (bridge.min[1] + bridge.max[1]) / 2.0;
    window.walk_from([bridge.min[0], z], [1.0, 0.0]);
    window.ahead(60);
    let at = window.stands();
    assert!(at[0] > bridge.max[0] && (at[1] - z).abs() < 1.0, "{at:?}");
}

#[test]
fn an_invisible_wall_is_named() {
    let mut window = Window::new("walk-wall", "meadow");
    let world = world(&window);
    let at = window.doc().map.spawn.at;
    let free = |x: f32| world.is_free(world.ground_at([at[0] + x, at[1]]), RADIUS);
    assert!((0..6).all(|x| free(x as f32)));
    let walls = window.doc().map.walls.len();
    let wall = gamedata::map::component::Solid::Box {
        center: [at[0] + 5.0, at[1]],
        half: [0.5, 2.0],
        height: 2.0,
        yaw: 0.0,
        soft: false,
        rigid: false,
    };
    let edit = edit::add(&window.doc().map, Entry::Wall(wall));
    window.maps.change(edit);
    window.wait(2);
    window.walk_from(at, [1.0, 0.0]);
    window.ahead(40);
    assert_eq!(window.against(), format!("Invisible wall {}", walls + 1));
}

#[test]
fn another_map_ends_it() {
    let mut window = Window::new("walk-other", "town");
    window.key(Key::P);
    assert!(window.maps.walk.is_some());
    let path = window.file("town.map");
    assert!(window.maps.open_path(&path));
    assert!(window.maps.walk.is_some(), "it is the same");
    let path = window.file("meadow.map");
    assert!(window.maps.open_path(&path));
    window.wait(2);
    assert!(window.maps.walk.is_none());
}

/// The core with one player on a map.
struct Server {
    sim: Sim,
    now: Instant,
    link: mpsc::Receiver<Result<rpc::core::CoreToGateway, tonic::Status>>,
    who: Uuid,
    seq: u32,
}

impl Server {
    fn new(data: &GameData, map: protocol::MapId, at: Vec3) -> Self {
        let (jobs_out, mut jobs) = mpsc::unbounded_channel();
        let (releases, _) = mpsc::unbounded_channel();
        let (transfers, _) = mpsc::unbounded_channel();
        let outputs = Outputs {
            jobs: jobs_out,
            releases,
            transfers,
        };
        let maps: Vec<_> = data.maps.iter().map(|map| map.id).collect();
        let mut sim = Sim::starting_at(0.0, data, &maps, Timings::default(), outputs).unwrap();
        let (now, who) = (Instant::now(), Uuid::new_v4());
        let (sender, link) = mpsc::channel(4096);
        let (open, _closed) = oneshot::channel();
        let opened = FromLink::Opened {
            link: 1,
            sender,
            open,
        };
        sim.handle_link(opened, now);
        let (reply, _answer) = oneshot::channel();
        let admit = Control::Admit {
            character: who,
            epoch: 1,
            reply,
        };
        sim.handle_control(admit, now);
        while let Ok(job) = jobs.try_recv() {
            let Job::Load { stay, .. } = job else {
                panic!("only a character is loaded");
            };
            let result = Ok(StoredCharacter {
                name: "Somebody".into(),
                map,
                position: character::steps::to_wire(at),
                yaw: 0.0,
                hp: 100,
                mana: 0,
                xp: 0,
                progress_rev: 0,
                stories: StoredStories::default(),
                possessions: Possessions::default(),
                last_save: LastSave { id: 0, age: None },
            });
            let loaded = Control::Job(JobResult::Loaded { stay, result });
            sim.handle_control(loaded, now);
        }
        let attach = FromLink::Attach {
            link: 1,
            character: who,
            epoch: 1,
            session: "a".into(),
        };
        sim.handle_link(attach, now);
        Self {
            sim,
            now,
            link,
            who,
            seq: 0,
        }
    }

    fn entered(&mut self) -> EnteredWorld {
        while let Ok(message) = self.link.try_recv() {
            if let Msg::ToClient(message) = message.unwrap().msg.unwrap() {
                if let ServerMsg::EnteredWorld(entered) =
                    protocol::decode(&message.payload).unwrap()
                {
                    return *entered;
                }
            }
        }
        panic!("not let in");
    }

    /// One step; where the server says that the player is.
    fn step(&mut self, dir: [f32; 2]) -> protocol::Vec3 {
        self.seq += 1;
        let input = MoveInput {
            seq: self.seq,
            dir,
            yaw: 0.0,
        };
        let moved = FromLink::Move {
            character: self.who,
            session: "a".into(),
            inputs: vec![input],
        };
        self.sim.handle_link(moved, self.now);
        self.now += Duration::from_millis(50);
        assert!(self.sim.tick(self.now));
        let mut ack = None;
        while let Ok(message) = self.link.try_recv() {
            if let Msg::Move(update) = message.unwrap().msg.unwrap() {
                let update: protocol::MoveUpdate = protocol::decode(&update.payload).unwrap();
                ack = update.ack.or(ack);
            }
        }
        let ack = ack.expect("every step is answered");
        assert_eq!(ack.input_seq, self.seq);
        ack.position
    }
}

#[test]
fn the_server_lets_one_walk_the_same_way() {
    let mut window = Window::new("walk-server", "town");
    // Not the map of the files: one house stands elsewhere.
    let (from, dir) = house(&window);
    window.maps.doc_mut().unwrap().choose(vec![thing(45)]);
    window.maps.nudge(dir.map(|v| (v * 3.0).round()), 0.0);
    window.wait(2);
    window.walk_from(from, dir);
    let mut blocked = std::collections::BTreeSet::new();
    window.hold(Key::W, true);
    // Against the house, and then through the town, sometimes at an angle of the keys.
    let mut places = Vec::new();
    for turn in 0..60 {
        if turn == 20 {
            window.hold(Key::D, true);
        }
        if turn == 40 {
            window.hold(Key::D, false);
        }
        let angle = turn as f32 * 2.4;
        if turn > 1 {
            window.turn([angle.sin(), angle.cos()]);
        }
        for _ in 0..50 {
            window.wait(1);
            blocked.extend(window.maps.blocked_by());
            places.push((window.walk().inputs.len(), window.walk().position()));
        }
    }
    let inputs = window.walk().inputs.clone();
    let end = window.walk().position();
    assert!(inputs.len() > 2000 && blocked.len() > 5, "{blocked:?}");
    window.hold(Key::W, false);
    window.key(Key::Escape);

    window.maps.save_open();
    window.saved();
    assert!(!window.doc().changed(), "{}", window.maps.note);
    let data = GameData::load(&window.folder.path).unwrap();
    let start = world(&window).ground_at(from);
    let start = Vec3::new(start.x, start.y, start.z);
    let mut server = Server::new(&data, window.doc().map.id, start);
    assert_eq!(server.entered().position, character::steps::to_wire(start));
    let mut answers = vec![character::steps::to_wire(start)];
    answers.extend(inputs.iter().map(|dir| server.step(*dir)));
    let mut farthest = 0f32;
    let mut way = 0f32;
    for pair in answers.windows(2) {
        way += away([pair[0].x, pair[0].z], [pair[1].x, pair[1].z]);
    }
    for (steps, place) in places {
        let answer = character::steps::to_glam(answers[steps]);
        farthest = farthest.max(answer.distance(place));
    }
    println!(
        "{} steps, {way:.0} m, against {} things; at most {farthest} m apart, at the end {}",
        inputs.len(),
        blocked.len(),
        character::steps::to_glam(answers[inputs.len()]).distance(end),
    );
    assert_eq!(farthest, 0.0);
}

#[test]
fn on_a_large_map_what_blocks_is_worked_out_on_the_way() {
    let mut window = Window::new("walk-large", "town");
    window.maps.make_map(&fresh::Wish {
        name: "Far".to_owned(),
        key: "far".to_owned(),
        side: 1024.0,
        spacing: 1.0,
    });
    window.wait(2);
    assert_eq!(window.maps.open, "far");
    // Farther away than what is known at the beginning.
    let wall = [0.0, 200.0];
    let well = window.component("well");
    let new = acts::instance(&window.maps.store, well, wall, 0.0).unwrap();
    window.maps.place(new);
    window.wait(2);
    window.walk_from([0.0, 0.0], [0.0, 1.0]);
    window.ahead(1200);
    let at = window.stands();
    assert!((190.0..wall[1]).contains(&at[1]), "{at:?}");
    assert!(matches!(window.walk().touched, Some(Touch::Obstacle(_))));
}
