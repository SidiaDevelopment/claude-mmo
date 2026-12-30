//! The large map `world.map`: what others rely on. `tools/worldgen` makes it.

use gamedata::areas::AreaGrid;
use gamedata::map::problem::At;
use gamedata::{GameData, Obstacle};

fn folder() -> std::path::PathBuf {
    std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../data")
}

#[test]
fn the_town_is_safe_and_monsters_are_in_every_area() {
    let data = GameData::load(folder()).unwrap();
    let (world, town) = (&data.maps["world"], &data.maps["town"]);
    assert_eq!((world.min, world.max), ([0.0; 2], [1536.0; 2]));
    assert!(world.portal.is_empty() && !world.safe);

    // Safe in the town and nowhere else; a safe map is safe everywhere.
    let [x, z] = world.spawn;
    assert!(world.is_safe_at(x, z) && !world.is_safe_at(512.0, 512.0));
    assert!(!world.is_safe_at(x, 1300.0) && town.is_safe_at(0.0, 0.0));
    assert!(!data.maps["meadow"].is_safe_at(0.0, 0.0));

    // The same people as in the town, with their ways, at their new places.
    let (new, old) = (&data.people["world"], &data.people["town"]);
    assert_eq!(new.persons.len(), old.persons.len());
    for spot in &old.spots {
        let [x, z] = new.spots.get(spot.id).unwrap().places[0];
        let [a, b] = spot.places[0];
        assert!((x - a - 140.0).abs() < 0.01 && (z - b - 1464.0).abs() < 0.01);
        assert!(world.is_safe_at(x, z), "{}", spot.key);
    }

    let grid = AreaGrid::of(world).unwrap();
    let terrain = world.terrain.as_ref().unwrap();
    for index in 0..grid.count() {
        let of_area = |s: &&gamedata::Spawner| grid.index_at(s.center[0], s.center[1]) == index;
        let spawners: Vec<_> = world.spawner.iter().filter(of_area).collect();
        let near = |s: &&&gamedata::Spawner| grid.depth_inside(s.center[0], s.center[1]) <= 40.0;
        assert!(spawners.len() > 10 && spawners.iter().filter(near).count() >= 8);
        for spawner in spawners {
            let [x, z] = spawner.center;
            // A group begins on one side of a line only.
            assert!(grid.depth_inside(x, z) >= spawner.radius, "{x}, {z}");
            assert!(terrain.is_walkable(x, z) && !world.is_safe_at(x, z));
        }
    }
}

#[test]
fn no_monsters_in_a_safe_area() {
    let mut sources = GameData::load_map_sources(folder()).unwrap();
    let mut drafts = sources.files.drafts.iter_mut();
    let world = drafts.find(|d| d.file.key == "world").unwrap();
    world.file.spawners[0].at = world.file.spawn.at;
    let found = sources.data.check_maps(&sources.files, &sources.retired);
    let errors: Vec<_> = found.problems.iter().filter(|p| !p.is_warning).collect();
    assert_eq!(errors.len(), 1, "{errors:?}");
    assert_eq!(errors[0].at, At::Spawner(0));
}

#[test]
fn ways_depend_only_on_what_is_near_the_people() {
    let data = GameData::load(folder()).unwrap();
    let (mut world, people) = (data.maps["world"].clone(), &data.people["world"]);
    let print = |map: &gamedata::MapDef| gamedata::map::ways::fingerprint(map, people);
    let before = print(&world);
    assert_eq!(
        before,
        print(&gamedata::map::ways::around_people(&world, people))
    );
    let post = |center| Obstacle::Cylinder {
        center,
        radius: 1.0,
        height: 2.0,
    };
    world.obstacle.push(post([1200.0, 300.0]));
    assert_eq!(before, print(&world));
    world.obstacle.push(post(world.spawn));
    assert_ne!(before, print(&world));
}
