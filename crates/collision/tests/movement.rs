use collision::{distance, CollisionWorld};
use gamedata::{MapDef, Obstacle};
use proptest::prelude::*;
use protocol::{Vec3, TICK_DT};

const RADIUS: f32 = 0.4;
const SPEED: f32 = 6.0;
const STEP: f32 = SPEED * TICK_DT;

fn map(obstacle: Vec<Obstacle>) -> MapDef {
    MapDef {
        id: gamedata::ids::MapId(1),
        key: "test".into(),
        name: "Test".into(),
        min: [-20.0, -20.0],
        max: [20.0, 20.0],
        spawn: [0.0, 0.0],
        spawn_radius: 1.0,
        obstacle,
        spawner: vec![],
        safe: false,
        portal: vec![],
        npc: vec![],
        area: vec![],
        object: vec![],
        terrain: None,
        scene: Default::default(),
    }
}

fn wall() -> Obstacle {
    // Occupies x 5..7, z -5..5.
    Obstacle::Box {
        center: [6.0, 0.0],
        half_extents: [1.0, 5.0],
        height: 2.0,
        rotation: 0.0,
    }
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

/// Distance from a point to an obstacle, written independently of the crate.
fn clearance(o: &Obstacle, p: Vec3) -> f32 {
    match o {
        Obstacle::Box {
            center,
            half_extents,
            rotation,
            ..
        } => {
            let (sin, cos) = rotation.to_radians().sin_cos();
            let (x, z) = (p.x - center[0], p.z - center[1]);
            let dx = (x * cos - z * sin).abs() - half_extents[0];
            let dz = (x * sin + z * cos).abs() - half_extents[1];
            if dx <= 0.0 && dz <= 0.0 {
                dx.max(dz)
            } else {
                dx.max(0.0).hypot(dz.max(0.0))
            }
        }
        Obstacle::Cylinder { center, radius, .. } => {
            (p.x - center[0]).hypot(p.z - center[1]) - radius
        }
    }
}

#[test]
fn open_ground_moves_exactly_one_step() {
    let world = CollisionWorld::new(&map(vec![]));
    let p = world.step(at(0.0, 0.0), [1.0, 0.0], SPEED, RADIUS, TICK_DT);
    assert!((p.x - STEP).abs() < 1e-6 && p.z == 0.0 && p.y == 0.0);
    let half = world.step(at(0.0, 0.0), [0.0, -0.5], SPEED, RADIUS, TICK_DT);
    assert!((half.z + STEP / 2.0).abs() < 1e-6);
}

#[test]
fn long_directions_are_shortened() {
    let world = CollisionWorld::new(&map(vec![]));
    for dir in [[3.0, 4.0], [3e30, 4e30], [f32::MAX, f32::MAX], [1.0, 1.0]] {
        let p = world.step(at(0.0, 0.0), dir, SPEED, RADIUS, TICK_DT);
        assert!(
            (distance(at(0.0, 0.0), p) - STEP).abs() < 1e-5,
            "{dir:?} -> {p:?}"
        );
    }
}

#[test]
fn unusable_input_means_no_movement() {
    let world = CollisionWorld::new(&map(vec![wall()]));
    let start = at(1.0, 2.0);
    for bad in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
        assert_eq!(world.step(start, [bad, 0.0], SPEED, RADIUS, TICK_DT), start);
        assert_eq!(world.step(start, [0.0, bad], SPEED, RADIUS, TICK_DT), start);
        assert_eq!(world.step(start, [1.0, 0.0], bad, RADIUS, TICK_DT), start);
        assert_eq!(world.step(start, [1.0, 0.0], SPEED, RADIUS, bad), start);
    }
    assert_eq!(world.step(start, [1.0, 0.0], -6.0, RADIUS, TICK_DT), start);
}

#[test]
fn walking_into_a_wall_stops_at_it() {
    let world = CollisionWorld::new(&map(vec![wall()]));
    let p = walk(&world, at(0.0, 0.0), [1.0, 0.0], 60);
    assert!(p.x <= 5.0 - RADIUS && p.x > 5.0 - RADIUS - 0.01, "{p:?}");
    assert!(p.z.abs() < 1e-3);
}

#[test]
fn walking_diagonally_into_a_wall_slides() {
    let world = CollisionWorld::new(&map(vec![wall()]));
    let against = walk(&world, at(0.0, 0.0), [1.0, 0.0], 60);
    let p = walk(&world, against, [1.0, 1.0], 10);
    let expected = 10.0 * STEP * std::f32::consts::FRAC_1_SQRT_2;
    assert!((p.z - expected).abs() < 0.02, "slid {} of {expected}", p.z);
    // Keeps going past the end of the wall.
    let past = walk(&world, p, [1.0, 1.0], 60);
    assert!(past.x > 7.0 && past.z > 5.0, "{past:?}");
}

/// Rounding must not eat up the gap to the wall over time.
#[test]
fn pressing_against_a_wall_for_a_long_time_keeps_sliding() {
    let mut def = map(vec![Obstacle::Box {
        center: [406.0, 0.0],
        half_extents: [1.0, 499.0],
        height: 2.0,
        rotation: 0.0,
    }]);
    def.min = [-500.0; 2];
    def.max = [500.0; 2];
    let world = CollisionWorld::new(&def);
    let mut p = walk(&world, at(404.0, 0.0), [1.0, 0.0], 20);
    for lap in 0..40 {
        let side = if lap % 2 == 0 { 0.8 } else { -0.8 };
        let end = walk(&world, p, [0.6, side], 1000);
        assert!(
            (end.z - p.z).abs() > 1000.0 * STEP * 0.79,
            "lap {lap}: {p:?} -> {end:?}"
        );
        p = end;
    }
}

/// A wall from (3, 7) to (7, 3) that stands across the diagonal.
fn turned_wall(rotation: f32) -> Obstacle {
    Obstacle::Box {
        center: [5.0, 5.0],
        half_extents: [8f32.sqrt(), 0.5],
        height: 2.0,
        rotation,
    }
}

#[test]
fn a_turned_wall_stops_and_deflects() {
    // The direction of a yaw: +x turns towards -z.
    let world = CollisionWorld::new(&map(vec![turned_wall(45.0)]));
    let d = 0.5f32.sqrt();
    let p = walk(&world, at(0.0, 0.0), [d, d], 100);
    let expected = 5.0 - (0.5 + RADIUS) * d;
    assert!(
        (p.x - expected).abs() < 0.01 && (p.z - expected).abs() < 0.01,
        "{p:?}"
    );
    // Walking east slides along it towards the north-east, past its end.
    let p = walk(&world, at(2.0, 5.5), [1.0, 0.0], 100);
    assert!(p.x > 15.0 && p.z < 2.5, "{p:?}");
    // The other way round it lies along the diagonal and lets pass beside.
    let world = CollisionWorld::new(&map(vec![turned_wall(-45.0)]));
    let p = walk(&world, at(-1.0, 1.0), [d, d], 60);
    assert!((p.x + 1.0 - 18.0 * d).abs() < 0.01, "{p:?}");
}

#[test]
fn a_quarter_turn_swaps_the_sides_to_the_last_bit() {
    let boxed = |half_extents, rotation| {
        CollisionWorld::new(&map(vec![Obstacle::Box {
            center: [6.0, 0.0],
            half_extents,
            height: 2.0,
            rotation,
        }]))
    };
    let (plain, turned) = (boxed([1.0, 5.0], 0.0), boxed([5.0, 1.0], 90.0));
    let (mut a, mut b) = (at(0.0, 0.3), at(0.0, 0.3));
    for n in 0..200 {
        let dir = [1.0, if n < 100 { 0.7 } else { -0.4 }];
        a = plain.step(a, dir, SPEED, RADIUS, TICK_DT);
        b = turned.step(b, dir, SPEED, RADIUS, TICK_DT);
        assert_eq!(a, b, "step {n}");
    }
}

#[test]
fn slides_around_a_cylinder() {
    let world = CollisionWorld::new(&map(vec![Obstacle::Cylinder {
        center: [6.0, 0.0],
        radius: 1.5,
        height: 2.0,
    }]));
    let p = walk(&world, at(0.0, 0.2), [1.0, 0.0], 80);
    assert!(p.x > 8.0, "{p:?}");
}

proptest! {
    /// Whatever cylinder is in the way, walking on gets past it.
    #[test]
    fn never_sticks_to_a_cylinder(
        x in -400f32..400.0, z in -400f32..400.0, radius in 0.2f32..5.0,
        offset in 0.2f32..0.9, angle in 0f32..std::f32::consts::TAU,
    ) {
        let mut def = map(vec![Obstacle::Cylinder { center: [x, z], radius, height: 2.0 }]);
        def.min = [-500.0; 2];
        def.max = [500.0; 2];
        let world = CollisionWorld::new(&def);
        let (dir, side) = ([angle.cos(), angle.sin()], [-angle.sin(), angle.cos()]);
        let (back, off) = (radius + 1.0, radius * offset);
        let start = at(x - dir[0] * back + side[0] * off, z - dir[1] * back + side[1] * off);
        let end = walk(&world, start, dir, 120);
        let progress = (end.x - x) * dir[0] + (end.z - z) * dir[1];
        prop_assert!(progress > radius, "stuck at {progress} of radius {radius}");
    }
}

#[test]
fn slides_along_the_map_border() {
    let world = CollisionWorld::new(&map(vec![]));
    let p = walk(&world, at(19.0, 0.0), [1.0, 1.0], 20);
    assert!((p.x - (20.0 - RADIUS)).abs() < 1e-5);
    assert!(p.z > 4.0);
}

#[test]
fn a_corner_between_two_walls_holds() {
    let a = Obstacle::Box {
        center: [6.0, 0.0],
        half_extents: [1.0, 5.0],
        height: 2.0,
        rotation: 0.0,
    };
    let b = Obstacle::Box {
        center: [0.0, 6.0],
        half_extents: [8.0, 1.0],
        height: 2.0,
        rotation: 0.0,
    };
    let world = CollisionWorld::new(&map(vec![a, b]));
    let p = walk(&world, at(0.0, 0.0), [1.0, 0.9], 100);
    assert!(
        (p.x - 4.6).abs() < 0.01 && (p.z - 4.6).abs() < 0.01,
        "{p:?}"
    );
}

#[test]
fn a_huge_step_does_not_tunnel() {
    let world = CollisionWorld::new(&map(vec![wall()]));
    let p = world.step(at(0.0, 0.0), [1.0, 0.0], 1e30, RADIUS, 1.0);
    assert!(p.x < 5.0, "{p:?}");
}

#[test]
fn blocked_positions_are_repaired_nearby() {
    let world = CollisionWorld::new(&map(vec![wall()]));
    assert!(!world.is_free(at(5.5, 0.0), RADIUS));
    assert!(!world.is_free(at(4.8, 0.0), RADIUS));
    assert!(!world.is_free(at(19.9, 0.0), RADIUS));
    assert!(world.is_free(at(4.5, 0.0), RADIUS));
    let p = world.nearest_free(at(5.5, 0.0), RADIUS).unwrap();
    assert!(
        world.is_free(p, RADIUS) && distance(p, at(5.5, 0.0)) < 1.0,
        "{p:?}"
    );
    let corner = world.nearest_free(at(500.0, -500.0), RADIUS).unwrap();
    assert!(world.is_free(corner, RADIUS) && corner.x > 19.0 && corner.z < -19.0);
    let nan = world.nearest_free(at(f32::NAN, 0.0), RADIUS).unwrap();
    assert!(distance(nan, at(0.0, 0.0)) < 1e-6);
}

#[test]
fn a_completely_blocked_map_is_reported() {
    let world = CollisionWorld::new(&map(vec![Obstacle::Box {
        center: [0.0, 0.0],
        half_extents: [30.0, 30.0],
        height: 1.0,
        rotation: 0.0,
    }]));
    assert_eq!(world.nearest_free(at(0.0, 0.0), RADIUS), None);
    let p = world.step(at(1.0, 1.0), [1.0, 0.0], SPEED, RADIUS, TICK_DT);
    assert!(p.is_finite());
}

/// Any `f32`, with the troublesome ones over-represented.
fn hostile() -> impl Strategy<Value = f32> {
    prop_oneof![
        4 => -1.5f32..1.5,
        1 => any::<f32>(),
        1 => prop::sample::select(vec![
            f32::NAN, f32::INFINITY, f32::NEG_INFINITY, f32::MAX, f32::MIN, f32::MIN_POSITIVE, 0.0, -0.0, 1e20,
        ]),
    ]
}

prop_compose! {
    fn random_map()(
        min in prop::array::uniform2(-500f32..500.0),
        size in prop::array::uniform2(10f32..200.0),
        spawn in prop::array::uniform2(0.05f32..0.95),
        solids in prop::collection::vec(
            (any::<bool>(), prop::array::uniform2(0.01f32..0.99), prop::array::uniform2(0.05f32..8.0),
             prop_oneof![Just(0f32), -360f32..360.0]), 0..40),
    ) -> MapDef {
        let point = |f: [f32; 2]| [min[0] + size[0] * f[0], min[1] + size[1] * f[1]];
        MapDef {
            id: gamedata::ids::MapId(1),
            key: "random".into(),
            name: "Random".into(),
            min,
            max: [min[0] + size[0], min[1] + size[1]],
            spawn: point(spawn),
            spawn_radius: 1.0,
            obstacle: solids.into_iter().map(|(cylinder, c, s, rotation)| {
                if cylinder {
                    Obstacle::Cylinder { center: point(c), radius: s[0], height: 1.0 }
                } else {
                    Obstacle::Box { center: point(c), half_extents: s, height: 1.0, rotation }
                }
            }).collect(),
            spawner: vec![],
            safe: false,
            portal: vec![],
            npc: vec![],
            area: vec![],
            object: vec![],
            terrain: None,
            scene: Default::default(),
        }
    }
}

fn assert_valid(map: &MapDef, p: Vec3, radius: f32) {
    assert!(p.is_finite(), "{p:?}");
    let eps = 2e-4;
    assert!(
        p.x >= map.min[0] + radius - eps && p.x <= map.max[0] - radius + eps,
        "outside: {p:?}"
    );
    assert!(
        p.z >= map.min[1] + radius - eps && p.z <= map.max[1] - radius + eps,
        "outside: {p:?}"
    );
    for o in &map.obstacle {
        assert!(
            clearance(o, p) >= radius - eps,
            "{p:?} overlaps {o:?} by {}",
            radius - clearance(o, p)
        );
    }
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(2000))]

    #[test]
    fn steps_stay_valid_and_within_speed(
        map in random_map(),
        start in prop::array::uniform2(-0.2f32..1.2),
        radius in 0.1f32..1.2,
        speed in 0.5f32..40.0,
        dirs in prop::collection::vec((prop::array::uniform2(hostile()), 1usize..12), 1..25),
    ) {
        let world = CollisionWorld::new(&map);
        let wish = at(
            map.min[0] + (map.max[0] - map.min[0]) * start[0],
            map.min[1] + (map.max[1] - map.min[1]) * start[1],
        );
        // A map can be so crowded that nothing fits.
        prop_assume!(world.nearest_free(wish, radius).is_some());
        let mut p = world.nearest_free(wish, radius).unwrap();
        assert_valid(&map, p, radius);
        for (dir, repeat) in dirs {
            for _ in 0..repeat {
                let next = world.step(p, dir, speed, radius, TICK_DT);
                assert_valid(&map, next, radius);
                prop_assert!(world.is_free(next, radius));
                prop_assert!(distance(p, next) <= speed * TICK_DT + 2e-4, "{p:?} -> {next:?}");
                p = next;
            }
        }
    }

    #[test]
    fn any_arguments_give_a_valid_position(
        map in random_map(),
        position in prop::array::uniform3(hostile()),
        dir in prop::array::uniform2(hostile()),
        speed in hostile(),
        dt in hostile(),
        radius in 0.1f32..1.2,
    ) {
        let world = CollisionWorld::new(&map);
        let position = Vec3::new(position[0], position[1], position[2]);
        prop_assume!(world.nearest_free(position, radius).is_some());
        assert_valid(&map, world.step(position, dir, speed, radius, dt), radius);
        let hostile_radius = world.step(position, dir, speed, f32::NAN, dt);
        prop_assert!(hostile_radius.is_finite());
    }

    /// A path reported free can be walked in a straight line, and one that is
    /// not touches an obstacle somewhere.
    #[test]
    fn free_paths_match_dense_sampling(
        map in random_map(),
        ends in prop::array::uniform4(0f32..1.0),
        radius in 0.1f32..1.0,
    ) {
        let world = CollisionWorld::new(&map);
        let point = |x: f32, z: f32| at(
            map.min[0] + (map.max[0] - map.min[0]) * x,
            map.min[1] + (map.max[1] - map.min[1]) * z,
        );
        let (from, to) = (point(ends[0], ends[1]), point(ends[2], ends[3]));
        let closest = (0..=4000).map(|i| {
            let t = i as f32 / 4000.0;
            let p = at(from.x + (to.x - from.x) * t, from.z + (to.z - from.z) * t);
            let border = (p.x - map.min[0]).min(map.max[0] - p.x).min(p.z - map.min[1]).min(map.max[1] - p.z);
            map.obstacle.iter().map(|o| clearance(o, p)).fold(border, f32::min)
        }).fold(f32::MAX, f32::min);
        // Too close to call for the samples.
        prop_assume!((closest - radius).abs() > 0.05);
        prop_assert_eq!(world.is_path_free(from, to, radius), closest > radius);
    }

    /// Pressing diagonally against a long wall keeps the full tangential speed.
    #[test]
    fn sliding_never_sticks(offset in -3f32..3.0, angle in 0.1f32..1.4, side in any::<bool>()) {
        let world = CollisionWorld::new(&map(vec![
            Obstacle::Box { center: [6.0, 0.0], half_extents: [1.0, 19.0], height: 2.0, rotation: 0.0 },
        ]));
        let sign = if side { 1.0 } else { -1.0 };
        let start = walk(&world, at(4.0, offset), [1.0, 0.0], 10);
        let end = walk(&world, start, [angle.cos(), sign * angle.sin()], 20);
        let expected = 20.0 * STEP * angle.sin();
        prop_assert!(((end.z - start.z) * sign - expected).abs() < 0.05, "moved {} of {expected}", end.z - start.z);
    }
}
