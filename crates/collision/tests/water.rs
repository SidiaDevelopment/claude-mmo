//! Streams and ponds: one wades through what is shallow, and deep water is a wall.

use std::sync::Arc;

use collision::{CollisionWorld, Touch};
use gamedata::map::file::Water;
use gamedata::map::inland::Inland;
use gamedata::map::Scene;
use gamedata::{GameData, Heightfield, MapDef, Terrain, TerrainConfig};
use protocol::{Vec3, TICK_DT};

const SPEED: f32 = 6.0;
const RADIUS: f32 = 0.4;

fn at(x: f32, z: f32) -> Vec3 {
    Vec3::new(x, 0.0, z)
}

fn walk(world: &CollisionWorld, mut p: Vec3, to: [f32; 2]) -> Vec3 {
    for _ in 0..400 {
        let way = [to[0] - p.x, to[1] - p.z];
        let length = way[0].hypot(way[1]);
        if length < 0.3 {
            break;
        }
        p = world.step(p, way.map(|v| v / length), SPEED, RADIUS, TICK_DT);
    }
    p
}

/// A river 6 m wide and 1 m deep along z = 0, with a ford around x = 0.
fn river() -> MapDef {
    let count = 81;
    let height = |x: f32, z: f32| {
        let bed = if x.abs() < 4.0 { -0.3 } else { -1.0 };
        (bed + (z.abs() - 1.5).max(0.0) * 0.66).min(0.0)
    };
    let place = |i: usize| i as f32 * 0.5 - 20.0;
    let heights = (0..count * count).map(|n| height(place(n % count), place(n / count)));
    let field = Heightfield::new([-20.0; 2], [20.0; 2], [count; 2], heights.collect()).unwrap();
    let waters = vec![Water::Stream {
        line: vec![[-20.0, 0.0, -1.0], [20.0, 0.0, -1.0]],
        width: 6.0,
        depth: 1.0,
    }];
    MapDef {
        id: gamedata::ids::MapId(1),
        key: "test".into(),
        name: "Test".into(),
        min: [-20.0; 2],
        max: [20.0; 2],
        spawn: [0.0, 10.0],
        spawn_radius: 1.0,
        obstacle: vec![],
        spawner: vec![],
        safe: false,
        portal: vec![],
        npc: vec![],
        area: vec![],
        object: vec![],
        terrain: Some(Arc::new(Terrain::new(
            field,
            None,
            &TerrainConfig::default(),
        ))),
        scene: Arc::new(Scene {
            inland: Arc::new(Inland::of(&waters)),
            waters,
            ..Scene::default()
        }),
    }
}

#[test]
fn a_river_is_crossed_at_its_ford_only() {
    let map = river();
    let world = CollisionWorld::new(&map);
    let stopped = walk(&world, at(10.0, 10.0), [10.0, -10.0]);
    assert!(stopped.z > 1.0 && stopped.z < 3.5, "{stopped:?}");
    assert!(!world.is_path_free(at(10.0, 10.0), at(10.0, -10.0), RADIUS));
    let over = walk(&world, at(0.0, 10.0), [0.0, -10.0]);
    assert!(over.z < -9.0, "{over:?}");
    assert!(map.is_walkable(0.0, 0.0) && !map.is_walkable(10.0, 0.0));
    // The bank is not too steep: it is the water that stops.
    let ground = map.terrain.as_ref().unwrap();
    assert!(ground.is_walkable(10.0, 0.0));
    let touch = world.touched(stopped, [0.0, -1.0], RADIUS);
    assert_eq!(touch, Some(Touch::Water));
}

#[test]
fn the_rivers_of_the_world_stop_and_its_fords_and_bridges_do_not() {
    let folder = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../data");
    let data = GameData::load(folder).unwrap();
    let whole = &data.maps["world"];
    // Only a part of it: all of it takes gigabytes.
    let part = |min: [f32; 2], max: [f32; 2]| {
        let mut map = whole.clone();
        (map.min, map.max) = (min, max);
        CollisionWorld::new(&map)
    };
    let world = part([870.0, 550.0], [930.0, 620.0]);
    let over = walk(&world, at(884.0, 577.0), [912.0, 574.0]);
    assert!(over.x > 911.0, "{over:?}");
    let stopped = walk(&world, at(880.0, 605.0), [912.0, 605.0]);
    assert!(stopped.x < 899.0, "{stopped:?}");
    let world = part([890.0, 840.0], [950.0, 880.0]);
    let over = walk(&world, at(905.0, 860.0), [935.0, 860.0]);
    assert!(over.x > 934.0, "{over:?}");
}
