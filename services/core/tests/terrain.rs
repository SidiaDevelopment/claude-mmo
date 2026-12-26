//! Players and monsters on ground that is not flat.

mod common;

use std::sync::Arc;

use common::harness::*;
use common::{data_dir, input};
use gamedata::{GameData, Heightfield, MapDef, Spawner, Terrain};
use protocol::{EntityKind, Vec3};
use uuid::Uuid;

const EAST: [f32; 2] = [1.0, 0.0];

/// The field of the other tests, 60 x 50 metres, with these heights.
fn hilly(water: Option<f32>, wolf: Option<[f32; 2]>, height: impl Fn(f32, f32) -> f32) -> Harness {
    hilly_around([10.0; 2], water, wolf, height)
}

/// The same with another spawn. Characters only enter where one can walk to
/// it.
fn hilly_around(
    spawn: [f32; 2],
    water: Option<f32>,
    wolf: Option<[f32; 2]>,
    height: impl Fn(f32, f32) -> f32,
) -> Harness {
    let mut data = GameData::load(data_dir()).unwrap();
    let size = [121, 101];
    let heights = (0..size[0] * size[1])
        .map(|n| height((n % size[0]) as f32 * 0.5, (n / size[0]) as f32 * 0.5))
        .collect();
    let field = Heightfield::new([0.0; 2], [60.0, 50.0], size, heights).unwrap();
    let terrain = Terrain::new(field, water, &data.game.terrain);
    let field = MapDef {
        id: common::FIELD,
        key: "field".into(),
        min: [0.0; 2],
        max: [60.0, 50.0],
        spawn,
        obstacle: vec![],
        npc: vec![],
        area: vec![],
        object: vec![],
        portal: vec![],
        spawner: wolf
            .map(|center| Spawner {
                monster: common::monster("wolf"),
                center,
                radius: 0.01,
                count: 1,
            })
            .into_iter()
            .collect(),
        terrain: Some(Arc::new(terrain)),
        ..data.maps["meadow"].clone()
    };
    data.maps.insert(field);
    let mut h = Harness::with_data(&data);
    h.open_link(1, 100_000);
    h
}

/// Walks and returns where the server says that the player is.
fn walk(h: &mut Harness, who: Uuid, dir: [f32; 2], steps: u32) -> Vec3 {
    h.events(1);
    for seq in 1..=steps {
        h.send_inputs(who, "a", vec![input(seq, dir)]);
        h.tick();
    }
    let ack = updates(&h.events(1), "a").last().unwrap().ack.unwrap();
    assert_eq!(ack.input_seq, steps);
    ack.position
}

/// Where the player's client sees the wolf in each of the next ticks.
fn watch_wolf(h: &mut Harness, ticks: usize) -> Vec<Vec3> {
    h.tick();
    let events = h.events(1);
    let wolf = spawned(&events, "a")
        .into_iter()
        .find(|s| matches!(s.kind, EntityKind::Monster { .. }))
        .expect("the wolf is in view");
    let mut seen = vec![wolf.position];
    for _ in 0..ticks {
        h.tick();
        for update in updates(&h.events(1), "a") {
            let moved = update.entities.iter().filter(|e| e.id == wolf.id);
            seen.extend(moved.map(|e| e.position));
        }
    }
    seen
}

#[test]
fn positions_carry_the_height_of_the_ground() {
    let mut h = hilly(None, None, |x, _| x * 0.25);
    // Whatever height was saved.
    let a = Uuid::new_v4();
    h.db.insert(a, "field", Vec3::new(20.0, -7.0, 10.0), 100);
    h.join(1, "a", a, 1);
    assert_eq!(
        entered(&h.events(1), "a").position,
        Vec3::new(20.0, 5.0, 10.0)
    );
    let p = walk(&mut h, a, EAST, 20);
    assert!(
        (p.x - 26.0).abs() < 1e-3 && (p.y - p.x * 0.25).abs() < 1e-4,
        "{p:?}"
    );
}

#[test]
fn a_player_cannot_climb_a_cliff() {
    let mut h = hilly(None, None, |x, _| if x > 30.0 { 5.0 } else { 0.0 });
    let a = h.enter(1, "a", 25.0, 10.0, 100);
    let p = walk(&mut h, a, EAST, 60);
    assert!((29.0..30.0).contains(&p.x) && p.y == 0.0, "{p:?}");
}

#[test]
fn a_position_that_became_unwalkable_is_left() {
    // Steep between x = 30 and x = 55.
    let mut h = hilly(None, None, |x, _| (x - 30.0).clamp(0.0, 25.0) * 2.0);
    h.enter(1, "a", 32.0, 10.0, 100);
    let p = entered(&h.events(1), "a").position;
    assert!(
        p.x < 29.7 && p.x > 28.5 && (p.z - 10.0).abs() < 1.0,
        "{p:?}"
    );
    // Too far from walkable ground: at the map's spawn.
    h.enter(1, "b", 42.5, 40.0, 100);
    let p = entered(&h.events(1), "b").position;
    assert!((p.x - 10.0).hypot(p.z - 10.0) <= 3.1 && p.y == 0.0, "{p:?}");
}

#[test]
fn a_position_that_was_built_around_is_left_for_the_spawn() {
    // A ring that cannot be climbed, with level ground inside.
    let ring = |x: f32, z: f32| (4.0..6.0).contains(&(x - 40.0).hypot(z - 30.0));
    let mut h = hilly(None, None, |x, z| if ring(x, z) { 5.0 } else { 0.0 });
    h.enter(1, "inside", 40.0, 30.0, 100);
    let p = entered(&h.events(1), "inside").position;
    assert!((p.x - 10.0).hypot(p.z - 10.0) <= 3.1, "{p:?}");
    h.enter(1, "beside", 40.0, 20.0, 100);
    let p = entered(&h.events(1), "beside").position;
    assert_eq!((p.x, p.z), (40.0, 20.0));
    // Outside of the map: far from any place on it.
    h.enter(1, "beyond", 500.0, 20.0, 100);
    let p = entered(&h.events(1), "beyond").position;
    assert!((p.x - 10.0).hypot(p.z - 10.0) <= 3.1, "{p:?}");
}

#[test]
fn a_wolf_goes_around_a_cliff() {
    // A ridge across the way, with an end at z = 14.
    let ridge = |x: f32, z: f32| (29.9..32.1).contains(&x) && z < 14.1;
    let mut h = hilly(None, Some([34.0, 10.0]), |x, z| {
        if ridge(x, z) {
            4.0
        } else {
            0.0
        }
    });
    h.enter(1, "a", 27.0, 10.0, 100);
    let seen = watch_wolf(&mut h, 120);
    assert!(seen.iter().all(|p| p.y == 0.0), "it climbed: {seen:?}");
    let last = seen.last().unwrap();
    assert!(last.x < 30.0 && (last.z - 10.0).abs() < 2.0, "{last:?}");
}

#[test]
fn a_wolf_does_not_climb_to_a_player_on_a_plateau() {
    let on_top = |x: f32, z: f32| (x - 25.0).abs() < 5.1 && (z - 25.0).abs() < 5.1;
    let mut h = hilly_around([25.0; 2], None, Some([33.0, 25.0]), |x, z| {
        if on_top(x, z) {
            4.0
        } else {
            0.0
        }
    });
    h.enter(1, "a", 26.0, 25.0, 100);
    assert_eq!(entered(&h.events(1), "a").position.y, 4.0);
    let seen = watch_wolf(&mut h, 200);
    assert!(seen.len() > 5, "it did not try");
    assert!(seen.iter().all(|p| p.y == 0.0), "it climbed: {seen:?}");
}

#[test]
fn a_wolf_does_not_swim() {
    // Half a metre deep at x = 31, and deeper to the west of it.
    let mut h = hilly_around([45.0, 10.0], Some(1.0), Some([36.0, 10.0]), |x, _| {
        ((x - 26.0) * 0.1).max(-1.0) + if x < 20.0 { 5.0 } else { 0.0 }
    });
    h.enter(1, "a", 28.0, 10.0, 100);
    // The player is put on dry ground as well.
    let p = entered(&h.events(1), "a").position;
    assert!(p.x >= 31.0 && p.y >= 0.5, "{p:?}");
    let seen = watch_wolf(&mut h, 60);
    assert!(seen.iter().all(|p| p.y >= 0.5), "{seen:?}");
}
