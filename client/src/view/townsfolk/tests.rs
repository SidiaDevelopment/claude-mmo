use engine::load_animated_gltf;
use protocol::{EntityKind, EntitySpawn, GameEvent};

use gamedata::Stay;

use super::*;
use crate::game::testing::shared;
use crate::game::{testing, to_wire};

fn who(key: &str) -> PersonId {
    shared().people["town"].persons[key].id
}

fn act(key: &str) -> ActivityId {
    shared().activities[key].id
}

const SMITH: EntityId = EntityId(7);
const FRAME: f32 = 0.02;

/// As drawn, but without a graphics card.
fn models() -> Townsfolk {
    let figure = || {
        let model = load_animated_gltf(testing::assets().join("models/player.glb")).unwrap();
        Figure {
            shape: Shape::Unseen(model.rig, 1.8),
            scale: 1.0,
            pace: PACE,
            tools: 1.0,
            hold: Hold::default(),
        }
    };
    let files = testing::reader();
    Townsfolk {
        looks: Looks::load(&files, shared()).unwrap(),
        files,
        figures: HashMap::new(),
        stranger: figure(),
        things: HashMap::new(),
    }
}

struct Stage {
    models: Townsfolk,
    world: World,
    villagers: Villagers,
    seats: Vec<Seat>,
    now: f64,
    tick: u32,
}

impl Stage {
    fn new() -> Self {
        let mut stage = Self {
            models: models(),
            world: testing::world_on("town"),
            villagers: Villagers::default(),
            seats: Vec::new(),
            now: 10.0,
            tick: 100,
        };
        stage.frames(1);
        stage
    }

    fn frames(&mut self, count: u32) {
        for _ in 0..count {
            self.now += f64::from(FRAME);
            self.villagers
                .advance(&self.models, &self.world, &self.seats, self.now, FRAME);
        }
    }

    fn spawn(&mut self, at: [f32; 2], doing: &str) {
        let kind = EntityKind::Townsperson {
            person: who("smith"),
            doing: act(doing),
        };
        let spawn = EntitySpawn {
            id: SMITH,
            position: to_wire(Vec3::new(at[0], 0.0, at[1])),
            yaw: 0.0,
            kind,
        };
        self.world.on_event(GameEvent::Spawn(spawn), self.now);
    }

    fn put(&mut self, at: Vec3) {
        self.turn_and_put(at, 0.0);
    }

    fn turn_and_put(&mut self, at: Vec3, yaw: f32) {
        self.tick += 1;
        let update = protocol::MoveUpdate {
            tick: self.tick,
            ack: None,
            entities: vec![protocol::EntityMove {
                id: SMITH,
                position: to_wire(at),
                yaw,
            }],
        };
        self.world.on_moves(&update, self.now);
    }

    fn doing(&mut self, doing: &str) {
        let doing = act(doing);
        let event = GameEvent::Doing { id: SMITH, doing };
        self.world.on_event(event, self.now);
    }

    fn smith(&self) -> &Villager {
        &self.villagers.here[&SMITH]
    }

    fn home(&self) -> [f32; 2] {
        let people = &self.world.data.people["town"];
        people.persons["smith"].home.unwrap()
    }
}

#[test]
fn everybody_has_a_door_to_go_through() {
    let world = testing::world_on("town");
    for person in &world.data.people["town"].persons {
        let Some(home) = person.home else { continue };
        let at = Vec3::new(home[0], 0.0, home[1]);
        let door = Door::of(&world, person.id, at);
        let door = door.unwrap_or_else(|| panic!("{} has no house", person.key));
        // Behind the wall, and not farther than a room.
        assert!((0.5..=TO_WALL + INSIDE).contains(&door.length));
        let inside = at + door.into_house * door.length;
        let depth = to_house(&world.map, Vec2::new(inside.x, inside.z));
        assert_eq!(depth, Some(Vec2::ZERO), "{}", person.key);
        let away = at + Vec3::X * 3.0;
        assert!(Door::of(&world, person.id, away).is_none());
    }
}

#[test]
fn they_come_out_of_the_house_and_go_back_in() {
    let mut stage = Stage::new();
    let home = stage.home();
    stage.spawn(home, "walk");
    stage.frames(1);
    let before = Vec3::new(home[0], 0.0, home[1]);
    let away = |stage: &Stage, v: &Villager, leaving| {
        let (feet, size) = v.seen(leaving, stage.now);
        assert_eq!(size, 1.0);
        ground_distance(feet, before)
    };
    let first = away(&stage, stage.smith(), false);
    assert!(first > 0.9, "starts inside: {first}");
    assert_eq!(stage.smith().clip, "walk");
    stage.frames(20);
    assert!(away(&stage, stage.smith(), false) < first - 0.3);
    stage.frames(100);
    assert!(away(&stage, stage.smith(), false) < 1e-3);
    assert!(stage.smith().passing.is_none());

    let now = stage.now;
    stage.world.on_event(GameEvent::Despawn { id: SMITH }, now);
    stage.frames(25);
    assert!(stage.villagers.here.is_empty());
    let gone = &stage.villagers.leaving[0];
    assert!((0.4..0.8).contains(&away(&stage, gone, true)));
    assert_eq!(gone.clip, "walk");
    stage.frames(100);
    assert!(stage.villagers.leaving.is_empty());
}

#[test]
fn elsewhere_they_grow_and_shrink_and_at_first_they_are_just_there() {
    let mut stage = Stage::new();
    stage.spawn([2.0, -12.0], "walk");
    stage.frames(1);
    assert!(stage.smith().seen(false, stage.now).1 < 0.2);
    stage.frames(30);
    assert_eq!(stage.smith().seen(false, stage.now).1, 1.0);

    let mut stage = Stage::new();
    stage.villagers = Villagers::default();
    let home = stage.home();
    stage.spawn(home, "walk");
    stage.frames(1);
    assert!(stage.smith().passing.is_none(), "the map was just entered");
}

#[test]
fn the_walk_is_as_fast_as_they_are_and_ends_in_what_they_do() {
    let mut stage = Stage::new();
    let start = Vec3::new(2.0, 0.0, -12.0);
    stage.spawn([start.x, start.z], "walk");
    stage.frames(40);
    let mut at = start;
    let mut furthest: f32 = 0.0;
    // A tick is as long as here two and a half frames.
    for step in 0..100 {
        if step % 5 != 0 {
            stage.frames(1);
            if step % 5 == 2 || step % 5 == 4 {
                at.x += PACE * protocol::TICK_DT;
                stage.put(at);
            }
        } else {
            stage.frames(1);
        }
        furthest = furthest.max(stage.smith().speed);
    }
    let speed = stage.smith().speed;
    assert!((speed - PACE).abs() < 0.35, "{speed}");
    assert!(furthest < 2.0, "{furthest}");
    assert_eq!(stage.smith().clip, "walk");
    stage.doing("hammer");
    stage.frames(1);
    assert_eq!(stage.smith().clip, "walk", "still under way");
    stage.frames(60);
    // The player's model has no clip for it.
    assert_eq!(stage.smith().clip, "idle");
    assert!(stage.smith().speed < 0.01);
}

#[test]
fn the_step_onto_a_bench_is_not_a_jump() {
    let mut stage = Stage::new();
    let bench = stage.world.data.people["town"].spots["seat_1"].clone();
    stage.spawn(bench.step, "walk");
    stage.frames(40);
    let [x, z] = bench.places[0];
    let place = Vec3::new(x, 0.0, z);
    stage.put(place);
    let mut before = stage.smith().at;
    for _ in 0..80 {
        stage.frames(1);
        let at = stage.smith().at;
        let speed = ground_distance(before, at) / FRAME;
        assert!(speed < 7.0, "{speed}");
        before = at;
    }
    assert!(ground_distance(before, place) < 0.01);
    let people = stage.world.data.people.by_key("town");
    assert!(on_seat(people, before));
    assert!(!on_seat(
        people,
        Vec3::new(bench.step[0], 0.0, bench.step[1])
    ));
}

#[test]
fn they_turn_smoothly_and_walk_on_bridges() {
    let mut stage = Stage::new();
    // The end of the pier: far above the bottom of the sea.
    stage.spawn([8.5, 68.8], "fish");
    stage.frames(1);
    let height = stage.world.collision.height_at(8.5, 68.8);
    let layout = scenery::layout::Layout::of(&testing::lands().maps["town"]);
    let bottom = layout.land.height(Vec2::new(8.5, 68.8));
    assert!(height > bottom + 0.5, "{height} over {bottom}");
    assert_eq!(stage.smith().at.y, height);
    let villager = stage.villagers.here.get_mut(&SMITH).unwrap();
    villager.follow(villager.at, 3.0, FRAME);
    assert!((0.1..1.0).contains(&villager.yaw), "{}", villager.yaw);
}

/// Somebody at the speed that the server has for them: the foot on the ground stays
/// where it is.
#[test]
fn feet_do_not_slide() {
    let assets = testing::assets();
    let looks = Looks::load(&testing::reader(), shared()).unwrap();
    let data = testing::data();
    let speeds = &data.game.townsfolk;
    for (person, speed, foot) in [
        ("smith", speeds.walk_speed, "toe_l"),
        ("weaver", speeds.walk_speed, "toe_l"),
        ("captain", speeds.walk_speed, "toe_l"),
        ("nils", speeds.child_speed, "toe_l"),
        ("pia", speeds.child_speed, "toe_l"),
        ("mouser", speeds.cat_speed, "front_paw_l"),
    ] {
        let chosen = looks.model(who(person), |path| assets.join(path).is_file());
        let model = load_animated_gltf(assets.join(&chosen.model)).unwrap();
        let mut animator = Animator::new(&model.rig);
        animator.play("walk", PlayMode::Loop, 0.0);
        // As `Villager::animate` does it.
        let rate = (speed / chosen.pace).min(2.5);
        assert!(rate < 2.5, "{person} walks faster than the clip can");
        animator.set_speed(rate);
        const STEP: f32 = 0.005;
        let places: Vec<Vec3> = (0..400)
            .map(|_| {
                animator.update(STEP);
                animator.joint(foot).unwrap().w_axis.truncate() * chosen.scale
            })
            .collect();
        let low = places.iter().map(|p| p.y).fold(f32::INFINITY, f32::min);
        let high = places.iter().map(|p| p.y).fold(f32::NEG_INFINITY, f32::max);
        let on_ground = |p: &Vec3| p.y < low + 0.12 * (high - low);
        let mut slides: Vec<f32> = places
            .iter()
            .zip(places.iter().skip(1))
            .filter(|(a, b)| on_ground(a) && on_ground(b))
            .map(|(a, b)| (b.z - a.z) / STEP + speed)
            .collect();
        slides.sort_by(f32::total_cmp);
        let slide = slides[slides.len() / 2];
        println!("{person}: {speed} m/s, clip at {rate:.2}, foot slides {slide:.2} m/s");
        assert!(slide.abs() < 0.12 * speed, "{person}: {slide}");
    }
}

#[test]
fn they_sit_as_high_as_their_seat() {
    let mut stage = Stage::new();
    let place = stage.world.data.people["town"].spots["seat_1"].places[0];
    let ground = stage.world.collision.height_at(place[0], place[1]);
    stage.seats = vec![Seat {
        at: place.into(),
        height: ground + 0.58,
    }];
    stage.spawn(place, "sit");
    stage.frames(1);
    // The player's model has no clip for it, and so stands.
    assert_eq!(stage.smith().raised, 0.0);
    let Stage {
        villagers,
        models,
        seats,
        ..
    } = &mut stage;
    let smith = villagers.here.get_mut(&SMITH).unwrap();
    smith.clip = "sit_drink".to_owned();
    smith.settle(models, seats, 1.0);
    assert!((smith.raised - 0.13).abs() < 1e-3, "{}", smith.raised);
    // And lower where there is a log; at a place without a seat as the clip has it.
    seats[0].height = ground + 0.34;
    smith.settle(models, seats, 1.0);
    assert!((smith.raised + 0.11).abs() < 1e-3, "{}", smith.raised);
    smith.settle(models, &[], 1.0);
    assert_eq!((smith.raised, smith.seated), (0.0, 1.0));
}

/// The people's own models, which the other tests do not need.
fn dressed(person: &str) -> (Animator, looks::Chosen) {
    let assets = testing::assets();
    let looks = Looks::load(&testing::reader(), shared()).unwrap();
    let chosen = looks.model(who(person), |path| assets.join(path).is_file());
    let model = load_animated_gltf(assets.join(&chosen.model)).unwrap();
    (Animator::new(&model.rig), chosen)
}

const OF_EVERY_KIND: [&str; 4] = ["porter", "fishwife", "netmaker", "nils"];

#[test]
fn a_load_stays_level_between_the_hands() {
    for person in OF_EVERY_KIND {
        let (mut animator, chosen) = dressed(person);
        animator.play(looks::CARRY, PlayMode::Loop, 0.0);
        for _ in 0..30 {
            animator.update(0.04);
            let place = carrying::between_hands(&animator, chosen.hold, 1.0).unwrap();
            let [x, y, z] = [place.x_axis, place.y_axis, place.z_axis].map(|a| a.truncate());
            assert!((x.length() - chosen.hold.size).abs() < 1e-3);
            assert!(place.determinant() > 0.0, "{person}: mirrored");
            assert!(y.normalize().y > 0.99, "{person} tilts it: {y}");
            assert!(z.normalize().z > 0.98, "{person} turns it: {z}");
            let hands = ["hand_l", "hand_r"].map(|j| animator.joint(j).unwrap().w_axis.truncate());
            let middle = (hands[0] + hands[1]) / 2.0;
            assert!(place.w_axis.truncate().distance(middle) < 0.1, "{person}");
        }
    }
}

#[test]
fn whoever_stands_with_a_load_has_both_feet_on_the_ground() {
    for person in OF_EVERY_KIND {
        let (mut animator, _) = dressed(person);
        let rest = ["toe_l", "toe_r"].map(|j| animator.joint(j).unwrap().w_axis.y);
        animator.play(looks::CARRY, PlayMode::Loop, 0.0);
        animator.seek(0.2);
        let standing = Standing::at_rest(&mut animator);
        assert!(standing.is_over(), "{person}: {standing:?}");
        let feet = ["toe_l", "toe_r"].map(|j| animator.joint(j).unwrap().w_axis);
        for (foot, rest) in feet.iter().zip(rest) {
            assert!((foot.y - rest).abs() < 0.02, "{person}: {} {rest}", foot.y);
        }
        assert!((feet[0].z - feet[1].z).abs() < 0.03, "{person} strides");
        let hands = ["hand_l", "hand_r"].map(|j| animator.joint(j).unwrap().w_axis);
        assert!(hands.iter().all(|h| h.z > 0.25), "{person} lets go");
        // And stays so.
        let mut later = standing;
        later.update(&mut animator, 1.0);
        assert_eq!(animator.joint("toe_l").unwrap().w_axis, feet[0]);
    }
}

#[test]
fn a_load_comes_with_the_arms_and_goes_with_them() {
    let mut stage = Stage::new();
    let (rig, chosen) = dressed("smith");
    let figure = Figure {
        shape: Shape::Unseen(rig.rig().clone(), 1.8),
        scale: chosen.scale,
        pace: chosen.pace,
        tools: chosen.tools,
        hold: chosen.hold,
    };
    stage.models.figures.insert(who("smith"), figure);
    let people = Arc::make_mut(&mut stage.world.data)
        .people
        .by_key_mut("town");
    let persons = &mut people.unwrap().persons;
    let smith = persons.by_key_mut("smith");
    smith.unwrap().carries = Some("coal".into());
    stage.spawn([2.0, -12.0], "carry");
    stage.frames(1);
    let smith = stage.smith();
    assert_eq!(smith.load.model.as_deref(), Some("models/load_coal.glb"));
    assert_eq!(smith.load.part, 1.0);
    assert!(smith.standing.is_some_and(Standing::is_over));

    // On the way they wait for somebody, and do not put it down.
    let mut at = Vec3::new(2.0, 0.0, -12.0);
    stage.doing("walk");
    let mut walk = |stage: &mut Stage, steps: u32| {
        for _ in 0..steps {
            at.x += 1.3 * 2.0 * FRAME;
            stage.put(at);
            stage.frames(2);
            assert_eq!(stage.smith().clip, "carry");
            assert_eq!(stage.smith().load.part, 1.0);
        }
    };
    walk(&mut stage, 30);
    assert_eq!(stage.smith().standing, None);
    for _ in 0..100 {
        stage.frames(1);
        assert_eq!(stage.smith().load.part, 1.0);
    }
    assert!(stage.smith().standing.is_some_and(Standing::is_over));
    walk(&mut stage, 30);
    assert_eq!(stage.smith().standing, None);

    // One thing goes, another one comes.
    stage.doing("fetch_water");
    stage.frames(9);
    let load = &stage.smith().load;
    assert_eq!(load.model.as_deref(), Some("models/load_coal.glb"));
    assert!((0.2..0.8).contains(&load.part), "{}", load.part);
    stage.frames(50);
    let load = &stage.smith().load;
    assert_eq!(load.model.as_deref(), Some("models/load_bucket.glb"));
    assert_eq!(load.part, 1.0);

    stage.doing("stand");
    stage.frames(50);
    let smith = stage.smith();
    assert_eq!((smith.clip.as_str(), &smith.load.model), ("idle", &None));
    assert_eq!(smith.standing, None);

    // From another clip into standing with it.
    stage.doing("carry");
    stage.frames(100);
    let smith = stage.smith();
    assert!(smith.standing.is_some_and(Standing::is_over));
    assert_eq!(smith.load.part, 1.0);
}

/// Along the lines of the people file, as the server walks them: they lean into curves
/// instead of jerking from one direction to the next, and go where they look.
#[test]
fn on_their_ways_they_turn_smoothly() {
    const FRAMES: u32 = 4;
    let dt = protocol::TICK_DT / FRAMES as f32;
    for (person, from, to) in [
        ("smith", "table_square", "anvil"),
        ("porter", "crane_quay", "drop_market"),
        ("watchman", "lamp_quay_west", "lamp_church"),
    ] {
        let mut stage = Stage::new();
        let people = stage.world.data.people["town"].clone();
        let spot = |key: &str| Stay::Spot(people.spots[key].id);
        let line = people.persons[person].way(spot(from), spot(to)).unwrap();
        stage.spawn(line[0], "walk");
        let (mut at, mut next, mut yaw) = (Vec2::from(line[0]), 1, 0.0);
        let mut before: Option<(Vec3, f32)> = None;
        let mut walked = 0.0;
        while next < line.len() {
            let mut left = PACE * protocol::TICK_DT;
            while let Some(goal) = line.get(next).copied().map(Vec2::from) {
                let way = goal - at;
                yaw = way.x.atan2(way.y);
                if way.length() > left {
                    at += way.normalize() * left;
                    break;
                }
                left -= way.length();
                at = goal;
                next += 1;
            }
            stage.turn_and_put(Vec3::new(at.x, 0.0, at.y), yaw);
            for _ in 0..FRAMES {
                stage.now += f64::from(dt);
                let (models, world) = (&stage.models, &stage.world);
                let villagers = &mut stage.villagers;
                villagers.advance(models, world, &stage.seats, stage.now, dt);
                let (now, turned) = (stage.smith().at, stage.smith().yaw);
                let last = before.replace((now, turned));
                let Some((last, last_yaw)) = last.filter(|_| walked > 2.0) else {
                    walked += PACE * dt;
                    continue;
                };
                let off = |a: f32, b: f32| (a - b).sin().atan2((a - b).cos()).abs().to_degrees();
                let rate = off(turned, last_yaw) / dt;
                assert!(rate < 130.0, "{person} at {now}: {rate} degrees per second");
                let way = now - last;
                if way.length() > 1e-3 {
                    let aside = off(way.x.atan2(way.z), turned);
                    assert!(aside < 25.0, "{person} at {now}: {aside} degrees aside");
                }
                let speed = stage.smith().speed;
                assert!((speed - PACE).abs() < 0.2, "{person} at {now}: {speed} m/s");
            }
        }
        assert!(walked > 2.0);
    }
}

/// Seconds at which the hammer strikes while the smith does something for a while.
fn blows(stage: &mut Stage, seconds: f32) -> Vec<f64> {
    let mut all = Vec::new();
    for _ in 0..(seconds / FRAME) as u32 {
        stage.frames(1);
        all.extend(stage.villagers.blows().map(|_| stage.now));
    }
    all
}

#[test]
fn the_hammer_is_heard_when_it_strikes_the_anvil() {
    let mut stage = Stage::new();
    let smith = load_animated_gltf(testing::assets().join("models/folk_smith.glb")).unwrap();
    let length = smith.rig.clip_duration(HAMMER).unwrap();
    assert!(STRIKES < length);
    stage.models.stranger.shape = Shape::Unseen(smith.rig, 1.8);
    stage.models.figures.clear();
    let place = stage.world.data.people["town"].spots["anvil"].places[0];
    stage.spawn(place, "hammer");
    let struck = blows(&mut stage, 10.0 * length);
    assert!((9..=11).contains(&struck.len()), "{struck:?}");
    for two in struck.windows(2) {
        let apart = (two[1] - two[0]) as f32;
        assert!((apart - length).abs() < 1.5 * FRAME, "{apart}");
    }
    let animator = stage.smith().animator.as_ref().unwrap();
    let since = (stage.now - struck.last().unwrap()) as f32;
    let expected = (animator.time() - STRIKES).rem_euclid(length);
    assert!((since - expected).abs() < 1.5 * FRAME, "{since} {expected}");
    // The same clip shows somebody who chops wood.
    for other in ["chop_wood", "stand"] {
        stage.doing(other);
        assert!(blows(&mut stage, 5.0).is_empty(), "{other}");
    }
}
