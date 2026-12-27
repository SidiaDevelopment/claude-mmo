//! Ways that are found on small maps.

use std::sync::Arc;

use collision::ways::{find, least_room};
use gamedata::map::component::Solid;
use gamedata::map::file::{Home, Hour, MapFile, Person, Spot, Water};
use gamedata::map::{Draft, MapFiles};
use gamedata::{GameData, MapSources, PersonKind, Pose};

/// One person who goes from the west to the east and home again.
fn yard() -> MapFile {
    let mut map = MapFile::new(ids::MapId(90), "yard", "Yard", 40.0);
    map.spawn.at = [0.0, 15.0];
    let spot = |id, key: &str, x| Spot {
        id: ids::SpotId(id),
        key: key.into(),
        name: format!("the {key}"),
        at: Some([x, 0.0]),
        yaw: 0.0,
        beside: vec![],
        of: None,
        mark: None,
        group: None,
        pose: Pose::Ground,
        roof: true,
        doing: "stand".into(),
    };
    map.spots = vec![spot(900, "west", -10.0), spot(901, "east", 10.0)];
    let hour = |from, spot: &str| Hour {
        from,
        spot: spot.into(),
        doing: "stand".into(),
    };
    map.people = vec![Person {
        id: ids::PersonId(900),
        key: "ann".into(),
        name: "Ann".into(),
        role: "nobody".into(),
        kind: PersonKind::Person,
        home: Some(Home {
            at: Some([-10.0, 5.0]),
            of: None,
            mark: None,
        }),
        day: vec![hour(6.0, "west"), hour(12.0, "east"), hour(20.0, "home")],
        round: vec![],
        rain: Some("home".into()),
        storm_at_night: None,
        carries: None,
    }];
    map
}

fn wall(center: [f32; 2], half: [f32; 2], soft: bool) -> Solid {
    Solid::Box {
        center,
        half,
        height: 2.0,
        yaw: 0.0,
        soft,
        rigid: false,
    }
}

struct Found {
    /// From west to east.
    line: Vec<[f32; 2]>,
    room: f32,
}

/// What is found, or why nothing is.
fn walk(file: MapFile) -> Result<Found, String> {
    let sources = GameData::load_map_sources(concat!(env!("CARGO_MANIFEST_DIR"), "/../../data"));
    let sources: MapSources = sources.unwrap();
    let files = MapFiles {
        components: Arc::clone(&sources.files.components),
        drafts: vec![Draft::new(file)],
    };
    let resolved = sources.data.check_maps(&files, &sources.retired);
    assert_eq!(resolved.problems, []);
    let (map, people) = (&resolved.maps["yard"], &resolved.people["yard"]);
    let (ways, problems) = find(map, people);
    if let Some(problem) = problems.first() {
        return Err(problem.to_string());
    }
    assert_eq!(find(map, people).0, ways, "always the same");
    let mut walking = people.clone();
    walking.walk(map, &ways).unwrap();
    let id = |key: &str| gamedata::Stay::Spot(walking.spots[key].id);
    let line = walking.persons["ann"].way(id("west"), id("east")).unwrap();
    let room = least_room(map, &line).map_or(f32::MAX, |(room, _)| room);
    Ok(Found { line, room })
}

fn long(line: &[[f32; 2]]) -> f32 {
    let pieces = line.windows(2);
    pieces
        .map(|w| (w[1][0] - w[0][0]).hypot(w[1][1] - w[0][1]))
        .sum()
}

#[test]
fn without_anything_in_the_way_one_goes_straight() {
    let found = walk(yard()).unwrap();
    assert!(long(&found.line) < 20.3, "{:?}", found.line);
}

#[test]
fn one_goes_around_walls_and_what_players_walk_through() {
    for soft in [false, true] {
        let mut map = yard();
        map.walls = vec![wall([0.0, 0.0], [1.0, 4.0], soft)];
        let found = walk(map).unwrap();
        assert!(found.room > 0.45, "{}", found.room);
        // The string around the corners would be 22 m.
        let long = long(&found.line);
        assert!((21.0..24.0).contains(&long), "{long}");
        // And no corner is sharp.
        for w in found.line.windows(3) {
            let [a, b] = [0, 1].map(|i| (w[i + 1][0] - w[i][0]).atan2(w[i + 1][1] - w[i][1]));
            assert!((b - a).abs().to_degrees() < 20.0, "{w:?}");
        }
    }
}

#[test]
fn one_crosses_water_on_a_bridge() {
    let stream = Water::Stream {
        line: vec![[0.0, -20.0, -0.5], [0.0, 20.0, -0.5]],
        width: 2.0,
        depth: 0.3,
    };
    let mut map = yard();
    // The spawn is not in the stream.
    map.spawn.at = [15.0, 15.0];
    map.waters = vec![stream];
    let error = walk(map.clone()).err().unwrap();
    assert!(
        error.contains("yard.map") && error.contains("walk"),
        "{error}"
    );
    map.bridges = vec![gamedata::map::file::Bridge {
        min: [-3.0, 8.0],
        max: [3.0, 11.0],
    }];
    let found = walk(map).unwrap();
    let on_it = |[x, z]: [f32; 2]| x.abs() > 1.0 || (z > 8.0 && z < 11.0);
    assert!(found.line.iter().all(|at| on_it(*at)), "{:?}", found.line);
}

#[test]
fn who_is_walled_in_is_reported() {
    let mut map = yard();
    let side = |x: f32, z: f32, half| wall([10.0 + x, z], half, false);
    map.walls = vec![
        side(-3.0, 0.0, [0.2, 3.0]),
        side(3.0, 0.0, [0.2, 3.0]),
        side(0.0, -3.0, [3.0, 0.2]),
        side(0.0, 3.0, [3.0, 0.2]),
    ];
    let error = walk(map).err().unwrap();
    assert!(error.contains("spot east"), "{error}");
}
