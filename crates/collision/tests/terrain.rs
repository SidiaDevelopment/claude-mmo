//! Walking on ground that is not flat.

use std::sync::Arc;

use collision::{distance, CollisionWorld, Touch};
use gamedata::{Heightfield, MapDef, Obstacle, Terrain, TerrainConfig};
use protocol::{Vec3, TICK_DT};

const RADIUS: f32 = 0.4;
const SPEED: f32 = 6.0;
const STEP: f32 = SPEED * TICK_DT;
/// Half the width of the test maps.
const HALF: f32 = 20.0;

fn map(terrain: Option<Terrain>, obstacle: Vec<Obstacle>) -> MapDef {
    MapDef {
        id: gamedata::ids::MapId(1),
        key: "test".into(),
        name: "Test".into(),
        min: [-HALF; 2],
        max: [HALF; 2],
        spawn: [0.0, 0.0],
        spawn_radius: 1.0,
        obstacle,
        spawner: vec![],
        safe: false,
        portal: vec![],
        npc: vec![],
        area: vec![],
        object: vec![],
        terrain: terrain.map(Arc::new),
        scene: Arc::default(),
    }
}

/// Samples `cell` metres apart of a function of x and z.
fn terrain(cell: f32, water: Option<f32>, height: impl Fn(f32, f32) -> f32) -> Terrain {
    let count = (2.0 * HALF / cell).round() as usize + 1;
    let at = |i: usize| i as f32 * cell - HALF;
    let heights = (0..count * count)
        .map(|n| height(at(n % count), at(n / count)))
        .collect();
    let field = Heightfield::new([-HALF; 2], [HALF; 2], [count; 2], heights).unwrap();
    Terrain::new(field, water, &TerrainConfig::default())
}

fn world(cell: f32, water: Option<f32>, height: impl Fn(f32, f32) -> f32) -> CollisionWorld {
    CollisionWorld::new(&map(Some(terrain(cell, water, height)), vec![]))
}

fn at(x: f32, z: f32) -> Vec3 {
    Vec3::new(x, 0.0, z)
}

fn walk(world: &CollisionWorld, mut p: Vec3, dir: [f32; 2], steps: usize) -> Vec3 {
    for _ in 0..steps {
        p = world.step(p, dir, SPEED, RADIUS, TICK_DT);
    }
    p
}

/// Directions all around, changing in an irregular way.
fn wander(n: usize) -> [f32; 2] {
    let angle = (n / 25) as f32 * 2.4 + (n as f32 * 0.05).sin();
    [angle.cos(), angle.sin()]
}

#[test]
fn a_gentle_slope_changes_the_height_but_not_the_speed() {
    let world = world(0.5, None, |x, _| x * 0.5);
    let p = walk(&world, at(0.0, 0.0), [1.0, 0.0], 10);
    assert!((p.x - 10.0 * STEP).abs() < 1e-5 && p.z == 0.0);
    assert!((p.y - p.x * 0.5).abs() < 1e-5);
    assert_eq!(p.y, world.height_at(p.x, p.z));
}

#[test]
fn a_flat_height_file_and_none_at_all_are_the_same_to_the_last_bit() {
    let obstacles = || {
        vec![
            Obstacle::Box {
                center: [6.0, 0.0],
                half_extents: [1.0, 5.0],
                height: 2.0,
                rotation: 0.0,
            },
            Obstacle::Cylinder {
                center: [-5.0, 3.0],
                radius: 1.5,
                height: 2.0,
            },
        ]
    };
    let none = CollisionWorld::new(&map(None, obstacles()));
    let flat = CollisionWorld::new(&map(Some(terrain(1.0, Some(0.2), |_, _| 0.0)), obstacles()));
    let (mut a, mut b) = (at(0.0, 0.0), at(0.0, 0.0));
    for n in 0..5000 {
        a = none.step(a, wander(n), SPEED, RADIUS, TICK_DT);
        b = flat.step(b, wander(n), SPEED, RADIUS, TICK_DT);
        assert_eq!(
            [a.x, a.y, a.z].map(f32::to_bits),
            [b.x, b.y, b.z].map(f32::to_bits)
        );
        assert_eq!(a.y.to_bits(), 0);
    }
}

#[test]
fn a_cliff_is_a_wall_from_below_and_from_above() {
    // One metre up between x = 5 and x = 6.
    let world = world(1.0, None, |x, _| (x - 5.0).clamp(0.0, 1.0));
    let below = walk(&world, at(0.0, 0.3), [1.0, 0.0], 100);
    assert!((below.x - (5.0 - RADIUS)).abs() < 0.01, "{below:?}");
    let above = walk(&world, at(12.0, 0.3), [-1.0, 0.0], 100);
    assert!((above.x - (6.0 + RADIUS)).abs() < 0.01, "{above:?}");
    assert_eq!((below.y, above.y), (0.0, 1.0));
    // It slides along it, over all the cells, without losing speed.
    let along = walk(&world, below, [0.6, 0.8], 40);
    assert!(
        (along.z - below.z - 40.0 * 0.8 * STEP).abs() < 0.02,
        "{along:?}"
    );
    assert!(!world.is_path_free(at(0.0, 0.0), at(12.0, 0.0), RADIUS));
    // However fast.
    let far = world.step(at(0.0, 0.0), [1.0, 0.0], 1000.0, RADIUS, TICK_DT);
    assert!(far.x < 5.0);
}

#[test]
fn slides_along_cliffs_in_any_direction() {
    for cell in [0.25, 0.5, 1.0, 2.0] {
        for degrees in (0..360).step_by(15) {
            // A cliff through the origin whose edge runs along `edge`.
            let edge = (degrees as f32).to_radians();
            let (sin, cos) = edge.sin_cos();
            let world = world(cell, None, |x, z| {
                if z * cos - x * sin > 0.0 {
                    3.0 * cell
                } else {
                    0.0
                }
            });
            let start = at(-8.0 * cos + 3.0 * sin, -8.0 * sin - 3.0 * cos);
            // Up to 40 degrees into it.
            for into in [10.0f32, 25.0, 40.0] {
                let dir = edge + into.to_radians();
                let p = walk(&world, start, [dir.cos(), dir.sin()], 80);
                let along = p.x * cos + p.z * sin + 8.0;
                assert!(p.y == 0.0, "climbed at {degrees}");
                assert!(along > 7.0, "caught: {degrees} {into} {cell}: {along}");
            }
        }
    }
}

#[test]
fn wades_into_the_water_but_not_deeper() {
    // A beach: at z = 0 its ground is at 0; the water at -0.6.
    let world = world(0.25, Some(-0.6), |_, z| -z * 0.1);
    let p = walk(&world, at(0.0, 0.0), [0.0, 1.0], 200);
    // Half a metre deep is at z = 11.
    assert!((10.2..=11.0).contains(&p.z), "{p:?}");
    assert!((-1.1..-1.0).contains(&p.y));
}

#[test]
fn never_gets_onto_forbidden_ground() {
    let hills =
        |x: f32, z: f32| 2.0 * (x * 0.5).sin() * (z * 0.4).cos() + 0.4 * (x * 1.7 + z).sin();
    for cell in [0.3125, 1.0] {
        let map = map(Some(terrain(cell, Some(-1.2), hills)), vec![]);
        let ground = map.terrain.clone().unwrap();
        let world = CollisionWorld::new(&map);
        let mut p = world.nearest_free(at(0.0, 0.0), RADIUS).unwrap();
        let mut stopped = 0;
        for n in 0..20_000 {
            let next = world.step(p, wander(n), SPEED, RADIUS, TICK_DT);
            assert!(world.is_free(next, RADIUS));
            assert!(ground.is_walkable(next.x, next.z), "{next:?}");
            assert!(ground.heights().slope_at(next.x, next.z) <= ground.max_slope() * 1.0001);
            assert!(next.y >= -1.7001 && next.y == world.height_at(next.x, next.z));
            assert!(distance(p, next) <= STEP + 1e-4);
            stopped += usize::from(distance(p, next) < STEP * 0.5);
            p = next;
        }
        assert!(stopped > 0, "never met a wall");
    }
}

#[test]
fn blocked_places_are_left_for_the_nearest_free_one() {
    // Steep everywhere between x = 2 and x = 14.
    let world = world(0.5, None, |x, _| (x - 2.0).clamp(0.0, 12.0) * 2.0);
    for x in [2.5, 5.0, 11.0, 13.8] {
        let p = world.nearest_free(at(x, 1.0), RADIUS).unwrap();
        let nearest = (x - 1.6).min(14.4 - x);
        assert!(distance(p, at(x, 1.0)) < nearest + 0.5, "{x}: {p:?}");
        assert_eq!(p.y, world.height_at(p.x, p.z));
    }
}

#[test]
fn it_says_what_one_pushes_against() {
    let boxed = |x: f32| Obstacle::Box {
        center: [x, 0.0],
        half_extents: [1.0, 3.0],
        height: 2.0,
        rotation: 0.0,
    };
    // Up a cliff in the east, into a lake in the west.
    let ground = terrain(0.5, Some(-1.0), |x, _| {
        (x - 10.0).max(0.0) * 3.0 - (-10.0 - x).max(0.0) * 0.4
    });
    let world = CollisionWorld::new(&map(Some(ground), vec![boxed(-15.0), boxed(5.0)]));
    let against = |from: Vec3, dir: [f32; 2]| {
        let p = walk(&world, from, dir, 200);
        (world.touched(p, dir, RADIUS), p)
    };
    let (east, west, south) = ([1.0, 0.0], [-1.0, 0.0], [0.0, 1.0]);
    let (wall, p) = against(at(0.0, 0.0), east);
    assert_eq!(wall, Some(Touch::Obstacle(1)));
    assert_eq!(world.touched(p, west, RADIUS), None, "away from it");
    assert_eq!(world.touched(p, south, RADIUS), None, "along it");
    assert_eq!(world.touched(p, [0.0, 0.0], RADIUS), None);
    assert_eq!(world.touched(at(0.0, 0.0), east, RADIUS), None, "far away");
    assert_eq!(world.touched(p, [f32::NAN, 0.0], RADIUS), None);
    assert_eq!(against(at(0.0, 8.0), east).0, Some(Touch::Slope));
    assert_eq!(against(at(0.0, 8.0), west).0, Some(Touch::Water));
    assert_eq!(against(at(0.0, 8.0), south).0, Some(Touch::Border));
    // Into the corner of a wall and the edge: what is more in the way.
    let p = walk(&world, at(0.0, 8.0), [1.0, 1.0], 200);
    assert_eq!(world.touched(p, [1.0, 0.2], RADIUS), Some(Touch::Slope));
    assert_eq!(world.touched(p, [0.2, 1.0], RADIUS), Some(Touch::Border));
}
