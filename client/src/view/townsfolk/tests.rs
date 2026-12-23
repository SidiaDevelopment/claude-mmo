use engine::load_animated_gltf;
use protocol::{EntityKind, EntitySpawn, GameEvent};

use super::*;
use crate::game::{testing, to_wire};

const SMITH: EntityId = EntityId(7);
const FRAME: f32 = 0.02;

/// As drawn, but without a graphics card.
fn models() -> Townsfolk {
    let figure = || {
        let model = load_animated_gltf(testing::assets().join("models/player.gltf")).unwrap();
        Figure {
            shape: Shape::Unseen(model.rig, 1.8),
            scale: 1.0,
            pace: PACE,
            tools: 1.0,
        }
    };
    Townsfolk {
        looks: Looks::load(&testing::assets()).unwrap(),
        figures: HashMap::new(),
        stranger: figure(),
        tools: HashMap::new(),
    }
}

struct Stage {
    models: Townsfolk,
    world: World,
    villagers: Villagers,
    now: f64,
    tick: u32,
}

impl Stage {
    fn new() -> Self {
        let mut stage = Self {
            models: models(),
            world: testing::world_on("town"),
            villagers: Villagers::default(),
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
                .advance(&self.models, &self.world, self.now, FRAME);
        }
    }

    fn spawn(&mut self, at: [f32; 2], doing: &str) {
        let kind = EntityKind::Townsperson {
            person: "smith".into(),
            doing: doing.into(),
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
        self.tick += 1;
        let update = protocol::MoveUpdate {
            tick: self.tick,
            ack: None,
            entities: vec![protocol::EntityMove {
                id: SMITH,
                position: to_wire(at),
                yaw: 0.0,
            }],
        };
        self.world.on_moves(&update, self.now);
    }

    fn doing(&mut self, doing: &str) {
        let doing = doing.to_owned();
        let event = GameEvent::Doing { id: SMITH, doing };
        self.world.on_event(event, self.now);
    }

    fn smith(&self) -> &Villager {
        &self.villagers.here[&SMITH]
    }

    fn home(&self) -> [f32; 2] {
        let people = &self.world.data.people["town"];
        people.person("smith").unwrap().home.unwrap()
    }
}

#[test]
fn everybody_has_a_door_to_go_through() {
    let world = testing::world_on("town");
    for person in &world.data.people["town"].persons {
        let Some(home) = person.home else { continue };
        let at = Vec3::new(home[0], 0.0, home[1]);
        let door = Door::of(&world, &person.key, at);
        let door = door.unwrap_or_else(|| panic!("{} has no house", person.key));
        // Behind the wall, and not farther than a room.
        assert!((0.5..=TO_WALL + INSIDE).contains(&door.length));
        let inside = at + door.into_house * door.length;
        let depth = to_house(&world.map, Vec2::new(inside.x, inside.z));
        assert_eq!(depth, Some(Vec2::ZERO), "{}", person.key);
        let away = at + Vec3::X * 3.0;
        assert!(Door::of(&world, &person.key, away).is_none());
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
    let people = stage.world.data.people.get("town");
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
    let layout = testing::layout(&testing::designed());
    let bottom = layout.land.height(Vec2::new(8.5, 68.8));
    assert!(height > bottom + 0.5, "{height} over {bottom}");
    assert_eq!(stage.smith().at.y, height);
    let villager = stage.villagers.here.get_mut(&SMITH).unwrap();
    villager.follow(villager.at, 3.0, FRAME);
    assert!((0.1..1.0).contains(&villager.yaw), "{}", villager.yaw);
}
