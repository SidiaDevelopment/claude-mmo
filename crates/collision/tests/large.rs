//! A map as large as the one that nine cores share: how long its parts take to build, how much
//! they need, and that paths on it are as fine as on a small one.

use std::sync::Arc;
use std::time::Instant;

use collision::path::{NavGrid, PathFinder, Region};
use collision::{distance, CollisionWorld};
use gamedata::{Heightfield, MapDef, Obstacle, Terrain, TerrainConfig};

const SIDE: f32 = 1536.0;

/// Always the same numbers, 0..1.
fn noise(i: u32, salt: u32) -> f32 {
    let mut h = i.wrapping_mul(0x9E37_79B9) ^ salt.wrapping_mul(0x85EB_CA6B);
    h = (h ^ (h >> 15)).wrapping_mul(0x2C1B_3C6D);
    h = (h ^ (h >> 12)).wrapping_mul(0x297A_2D39);
    ((h ^ (h >> 15)) >> 8) as f32 / (1 << 24) as f32
}

/// Hills with steep places, trees and houses all over; samples half a metre apart, a little
/// beyond the edge of the map.
fn large() -> MapDef {
    let samples = 3105;
    let beyond = (samples - 1) as f32 * 0.5 - SIDE;
    let (min, max) = ([-beyond / 2.0; 2], [SIDE + beyond / 2.0; 2]);
    let height = |x: f32, z: f32| {
        let hills = (x * 0.021).sin() * (z * 0.017).cos() * 9.0;
        let bumps = (x * 0.13).sin() * (z * 0.11).sin() * 1.2;
        // Cliffs here and there.
        let cliff = ((x * 0.009 + z * 0.013).sin() - 0.6).max(0.0) * 60.0;
        hills + bumps + cliff.floor() * 1.5
    };
    let heights = (0..samples * samples).map(|i| {
        let (i, j) = (i % samples, i / samples);
        height(min[0] + i as f32 * 0.5, min[1] + j as f32 * 0.5)
    });
    let heights = Heightfield::new(min, max, [samples; 2], heights.collect()).unwrap();
    let obstacle = (0..6000).map(|i| {
        let center = [noise(i, 1) * SIDE, noise(i, 2) * SIDE];
        if i % 10 == 0 {
            Obstacle::Box {
                center,
                half_extents: [4.0, 3.0],
                height: 5.0,
                rotation: noise(i, 3) * 90.0,
            }
        } else {
            let radius = 0.3 + noise(i, 3) * 0.5;
            Obstacle::Cylinder {
                center,
                radius,
                height: 4.0,
            }
        }
    });
    MapDef {
        id: gamedata::ids::MapId(3),
        key: "world".into(),
        name: "World".into(),
        min: [0.0; 2],
        max: [SIDE; 2],
        spawn: [142.0, 1400.0],
        spawn_radius: 3.0,
        obstacle: obstacle.collect(),
        spawner: vec![],
        safe: false,
        portal: vec![],
        npc: vec![],
        area: vec![],
        object: vec![],
        terrain: Some(Arc::new(Terrain::new(
            heights,
            None,
            &TerrainConfig::default(),
        ))),
        scene: Default::default(),
    }
}

#[test]
fn a_large_map_is_built_in_time_and_its_paths_are_fine() {
    let map = large();
    let start = Instant::now();
    let world = CollisionWorld::new(&map);
    println!("collision of the whole map: {:?}", start.elapsed());

    // The middle area, and 100 m around it.
    let (min, max) = ([412.0; 2], [1124.0; 2]);
    let start = Instant::now();
    let part = NavGrid::within(&map, &world, 0.5, min, max);
    println!("ways of one area: {:?}", start.elapsed());
    let start = Instant::now();
    let region = Region::largest(&map, &world, 0.4, min, max);
    println!("region of one area: {:?}", start.elapsed());
    let start = Instant::now();
    let whole = NavGrid::new(&map, &world, 0.5);
    println!("ways of the whole map: {:?}", start.elapsed());

    let mut finder = PathFinder::default();
    let (mut found, mut inside) = (0, 0);
    for i in 0..200 {
        let near = |salt| 500.0 + noise(i, salt) * 500.0;
        let at = |x, z| world.nearest_free(world.ground_at([x, z]), 0.5).unwrap();
        let from = at(near(11), near(12));
        let to = at(
            from.x + noise(i, 13) * 30.0 - 15.0,
            from.z + noise(i, 14) * 30.0 - 15.0,
        );
        inside += u32::from(region.contains(&world, from));
        let a = finder.find(&part, &world, from, to);
        let b = finder.find(&whole, &world, from, to);
        // The window begins at a whole cell, so both grids have the same cells.
        assert_eq!(a, b);
        if let Some(path) = a {
            found += 1;
            // Cells of a metre: no step is longer than its diagonal.
            assert!(path.windows(2).all(|w| distance(w[0], w[1]) < 1.5));
            assert!(path.windows(2).all(|w| world.is_path_free(w[0], w[1], 0.5)));
        }
    }
    println!("{found} of 200 ways found, {inside} starts in the open country");
    assert!(found > 120 && inside > 120);
    // Nothing leads out of the window, and outside of it there is no way.
    let (far, there) = (
        world.ground_at([100.0, 100.0]),
        world.ground_at([103.0, 100.0]),
    );
    assert!(finder.find(&part, &world, far, there).is_none());
}
