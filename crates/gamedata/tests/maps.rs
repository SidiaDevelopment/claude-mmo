//! The files of maps and components, and what an editor does with them.

mod common;

use std::sync::Arc;

use common::{repository_data, Folder};
use gamedata::map::bare::follow;
use gamedata::map::component::{Component, Components, Solid};
use gamedata::map::edit::{self, Entry, Head, Unfit};
use gamedata::map::file::{MapFile, Thing};
use gamedata::map::groups;
use gamedata::map::problem::At;
use gamedata::map::uses::{in_stories, of_component};
use gamedata::map::ways::Ways;
use gamedata::{GameData, MapSources, Obstacle};
use ids::AssetId;

fn sources() -> MapSources {
    GameData::load_map_sources(repository_data()).unwrap()
}

fn small() -> MapFile {
    let mut map = MapFile::new(ids::MapId(9), "yard", "Yard", 40.0);
    let (crate_, barrel) = (AssetId::new_random(), AssetId::new_random());
    for (is, name, at) in [
        (crate_, "crate", [1.0, 0.0]),
        (crate_, "crate", [3.0, 0.0]),
        (barrel, "barrel", [2.0, 5.0]),
    ] {
        edit::add(&map, Entry::Thing(Thing::new(0, is, name, at))).apply(&mut map);
    }
    map
}

/// Whoever saves a map without a change gets the same file.
#[test]
fn files_are_written_as_they_were() {
    let maps = repository_data().join("maps");
    let read = |path: &std::path::Path| {
        let text = std::fs::read_to_string(path).unwrap().replace("\r\n", "\n");
        (path.file_name().unwrap().to_str().unwrap().to_owned(), text)
    };
    let mut count = [0; 3];
    for folder in [maps.clone(), maps.join("components")] {
        for entry in std::fs::read_dir(folder).unwrap() {
            let path = entry.unwrap().path();
            let written = match path.extension().and_then(|e| e.to_str()) {
                Some("map") => {
                    count[0] += 1;
                    let (name, text) = read(&path);
                    (MapFile::parse(&name, &text).unwrap().to_text(), text)
                }
                Some("component") => {
                    count[1] += 1;
                    let (name, text) = read(&path);
                    (Component::parse(&name, &text).unwrap().to_text(), text)
                }
                Some("ways") => {
                    count[2] += 1;
                    let (name, text) = read(&path);
                    (Ways::parse(&name, &text).unwrap().to_text(), text)
                }
                _ => continue,
            };
            assert!(written.0 == written.1, "{}", path.display());
        }
    }
    assert!(
        count[0] >= 2 && count[1] > 200 && count[2] >= 1,
        "{count:?}"
    );
}

#[test]
fn a_new_map_can_be_played() {
    let mut map = small();
    let again = MapFile::parse("yard.map", &map.to_text()).unwrap();
    assert_eq!(again, map);
    let mut sources = sources();
    map.things.clear();
    sources.files.drafts.push(gamedata::map::Draft::new(map));
    let resolved = sources.data.check_maps(&sources.files, &sources.retired);
    assert_eq!(resolved.problems, []);
    assert!(resolved.maps["yard"].obstacle.is_empty());
}

#[test]
fn solids_follow_their_thing() {
    let component = r#"{ "component": 1, "id": "be4c0000-0000-4000-8000-000000000001", "kind": "map", "name": "bench", "category": "market",
        "model": "models/bench.glb",
        "solid": [{ "shape": "box", "center": [2, 0], "half": [1, 0.5], "yaw": 10, "height": 1.5 },
                  { "shape": "cylinder", "center": [0, 1], "radius": 0.5, "height": 1 }],
        "marks": [{ "key": "seat", "kind": "seat", "at": [0, 1], "yaw": 180 }] }"#;
    let component = match Component::parse("bench.component", component) {
        Ok(component) => component,
        Err(reason) => panic!("{reason}"),
    };
    let mut thing = Thing::new(1, component.id, "bench", [10.0, 20.0]);
    (thing.yaw, thing.scale) = (90.0, 2.0);
    let components = Components::new([("bench.component".into(), Arc::new(component))]).unwrap();
    let placed = gamedata::map::place::place(&thing, &components, None);
    let blockers = gamedata::map::place::blockers(&placed, &[], [0.0; 2], [40.0; 2]);
    let near = |a: [f32; 2], b: [f32; 2]| (a[0] - b[0]).abs() + (a[1] - b[1]).abs() < 1e-4;
    let [bench, post] = &blockers[..] else {
        panic!("{blockers:?}");
    };
    // Its own x points to -z of the map after a quarter turn, and its z to x.
    let Obstacle::Box {
        center,
        half_extents,
        rotation,
        height,
    } = &bench.obstacle
    else {
        panic!("{bench:?}");
    };
    assert!(
        near(*center, [10.0, 16.0]) && near(*half_extents, [2.0, 1.0]),
        "{bench:?}"
    );
    assert!(
        (rotation - 100.0).abs() < 1e-4 && *height == 3.0,
        "{bench:?}"
    );
    let Obstacle::Cylinder { center, radius, .. } = &post.obstacle else {
        panic!("{post:?}");
    };
    assert!(near(*center, [12.0, 20.0]) && *radius == 1.0, "{post:?}");
    let seat = placed[0].spots(&placed[0].component.marks[0]);
    assert!(near(seat[0].at, [12.0, 20.0]) && seat[0].yaw.rem_euclid(360.0) == 270.0);
}

#[test]
fn things_are_numbered_once() {
    let mut map = small();
    assert_eq!((map.next, map.things.len()), (4, 3));
    edit::remove(&map, &[At::Thing(3)]).unwrap().apply(&mut map);
    let crate_ = Entry::Thing(Thing::new(0, map.things[0].is, "crate", [0.0; 2]));
    let added = edit::add(&map, crate_).apply(&mut map);
    assert_eq!(added, [At::Thing(4)], "3 is not free again");
    assert_eq!(map.retired.things, [3]);
    assert_eq!(
        edit::next_id([2, 7, 4].map(ids::SpotId)),
        Some(ids::SpotId(8))
    );
    assert_eq!(edit::next_id([u16::MAX].map(ids::SpotId)), None);
}

#[test]
fn several_things_are_changed_together() {
    let mut map = small();
    let places = |map: &MapFile| map.things.iter().map(|t| t.at).collect::<Vec<_>>();
    let both = [1, 2];
    groups::group(&map, &both, &[], None)
        .unwrap()
        .apply(&mut map);
    assert_eq!(edit::with_groups(&map, &[2]), both);
    assert_eq!(edit::with_groups(&map, &[3]), [3]);
    edit::turn_things(&map, &both, 90.0)
        .unwrap()
        .apply(&mut map);
    assert_eq!(places(&map)[..2], [[2.0, 1.0], [2.0, -1.0]]);
    assert_eq!(map.things[0].yaw, 90.0);
    edit::move_things(&map, &both, [1.0, 0.0])
        .unwrap()
        .apply(&mut map);
    edit::scale_things(&map, &both, 2.0)
        .unwrap()
        .apply(&mut map);
    assert_eq!(places(&map)[..2], [[3.0, 2.0], [3.0, -2.0]]);
    let copies = edit::duplicate_things(&map, &[1, 2, 3], [0.0, 10.0]).unwrap();
    let copies = copies.apply(&mut map);
    assert_eq!(copies, [4, 5, 6].map(At::Thing));
    let group = |n| map.thing(n).unwrap().group;
    assert!(group(4) == group(5) && group(4) != group(1) && group(6).is_none());
    groups::ungroup(&map, &[1], None).unwrap().apply(&mut map);
    assert_eq!(edit::with_groups(&map, &[2]), [2]);
    assert_eq!(
        edit::move_things(&map, &[77], [0.0; 2]),
        Err(Unfit::Missing)
    );
}

#[test]
fn an_edit_is_undone_by_the_map_before() {
    let before = small();
    let mut map = before.clone();
    let mut head = Head::of(&map);
    head.name = "Court".into();
    edit::change_head(head).apply(&mut map);
    assert_eq!(
        (map.name.as_str(), map.things == before.things),
        ("Court", true)
    );
    let wall = Entry::Wall(Solid::Box {
        center: [0.0; 2],
        half: [1.0; 2],
        yaw: 0.0,
        height: 1.0,
        soft: false,
        rigid: false,
    });
    let at = edit::add(&map, wall.clone()).apply(&mut map)[0];
    assert_eq!(map.entry(at), Some(wall.clone()));
    assert_eq!(edit::change(&map, At::Thing(1), wall), Err(Unfit::Kind));
    edit::remove(&map, &[at]).unwrap().apply(&mut map);
    assert_eq!(map.walls, []);
}

#[test]
fn what_is_used_stays() {
    let mut town = {
        let sources = sources();
        let town = sources.files.drafts.iter().find(|d| d.file.key == "town");
        town.unwrap().file.clone()
    };
    let spot = town
        .spots
        .iter()
        .find(|s| s.key == "anvil")
        .unwrap()
        .clone();
    let smithy = At::Thing(spot.of.unwrap());
    assert!(edit::users(&town, smithy).contains(&(At::Spot(spot.id), "the spot anvil".into())));
    let refused = edit::remove(&town, &[smithy]).unwrap_err();
    assert!(refused.to_string().contains("anvil"), "{refused}");
    let refused = edit::remove(&town, &[At::Spot(spot.id)]).unwrap_err();
    assert!(matches!(refused, Unfit::Used(_)));
    // With everybody who needs it, it can go.
    let people = edit::users(&town, At::Spot(spot.id))
        .into_iter()
        .map(|(at, _)| at);
    let all: Vec<At> = people.chain([At::Spot(spot.id)]).collect();
    edit::remove(&town, &all).unwrap();

    edit::rename(&town, At::Spot(spot.id), "big_anvil")
        .unwrap()
        .apply(&mut town);
    let smith = town.people.iter().find(|p| p.key == "smith").unwrap();
    assert!(smith.day.iter().any(|h| h.spot == "big_anvil"));
    assert!(!smith.day.iter().any(|h| h.spot == "anvil"));
    for key in ["bellows", "home", "Big"] {
        let error = edit::rename(&town, At::Spot(spot.id), key).unwrap_err();
        assert!(matches!(error, Unfit::Taken(_) | Unfit::Key(_)), "{error}");
    }
}

#[test]
fn stories_say_what_they_need() {
    let sources = sources();
    let map = |key: &str| {
        let mut drafts = sources.files.drafts.iter();
        &drafts.find(|d| d.file.key == key).unwrap().file
    };
    let den = map("meadow")
        .areas
        .iter()
        .find(|a| a.key == "greyfangs_den")
        .unwrap();
    let found = in_stories(&sources.stories, At::Area(den.id), &den.key);
    assert!(!found.is_empty());
    assert!(
        found[0].to_string().contains("the_men_behind_the_wolves"),
        "{found:?}"
    );
    let spot = map("town")
        .spots
        .iter()
        .find(|s| s.key == "mouser_3")
        .unwrap();
    assert_eq!(
        in_stories(&sources.stories, At::Spot(spot.id), &spot.key),
        []
    );
}

const OAK: &str = "maps/components/oak.component";

#[test]
fn files_of_components_can_be_renamed_and_moved() {
    let folder = Folder::new("moved");
    let before = GameData::load_map_sources(&folder.0).unwrap();
    let maps = folder.0.join("maps");
    std::fs::create_dir_all(maps.join("components/plants/trees")).unwrap();
    let moved = maps.join("components/plants/trees/any name.component");
    std::fs::rename(folder.0.join(OAK), &moved).unwrap();
    let after = GameData::load_map_sources(&folder.0).unwrap();
    let obstacles = |sources: &MapSources| format!("{:?}", sources.data.maps["town"].obstacle);
    assert_eq!(obstacles(&before), obstacles(&after));
    let components = &after.files.components;
    let oak = components.iter().find(|c| c.name == "oak").unwrap();
    // Lists show the title, and the name of what has none.
    assert_eq!(oak.shown(), "Old oak");
    let bench = components.iter().find(|c| c.name == "bench").unwrap();
    assert_eq!(bench.shown(), "bench");
    let oak = oak.id;
    assert_eq!(
        components.file(oak),
        Some("plants/trees/any name.component")
    );

    // The other name in the file changes nothing either: labels only follow when a file
    // that has them is written.
    let text = std::fs::read_to_string(&moved).unwrap();
    std::fs::write(
        &moved,
        text.replace("\"name\": \"oak\"", "\"name\": \"old_oak\""),
    )
    .unwrap();
    let sources = GameData::load_map_sources(&folder.0).unwrap();
    let meadow = |sources: &MapSources| {
        let mut drafts = sources.files.drafts.iter();
        drafts
            .find(|d| d.file.key == "meadow")
            .unwrap()
            .file
            .clone()
    };
    let mut map = meadow(&sources);
    let names = |map: &MapFile| {
        let oaks = map.things.iter().filter(|t| t.is == oak);
        oaks.map(|t| t.name.clone()).collect::<Vec<_>>()
    };
    let count = names(&map).len();
    assert!(count > 0 && names(&map).iter().all(|name| name == "oak"));
    assert!(map.refresh_labels(&sources.files.components));
    assert!(!map.refresh_labels(&sources.files.components));
    assert!(names(&map).iter().all(|name| name == "old_oak"));

    // Everything that uses one is found, on maps and in other components.
    let used = of_component(&sources.files, oak);
    assert!(used
        .iter()
        .all(|u| u.file.ends_with(".map") && u.thing.is_some()));
    assert_eq!(
        used.iter().filter(|u| u.file == "meadow.map").count(),
        count
    );
    let crown = sources.files.components.get(oak).unwrap().parts[0].is;
    let used: Vec<String> = of_component(&sources.files, crown)
        .iter()
        .map(ToString::to_string)
        .collect();
    assert_eq!(used, ["components/plants/trees/any name.component: a part"]);
}

#[test]
fn copies_and_missing_components_are_told() {
    let folder = Folder::new("copies");
    let oak = folder.0.join(OAK);
    let copy = oak.with_file_name("oak - copy.component");
    std::fs::copy(&oak, &copy).unwrap();
    let error = GameData::load(&folder.0).unwrap_err().to_string();
    assert!(
        error.contains("oak - copy.component and oak.component have the same id"),
        "{error}"
    );
    // It does not matter that the other is of another kind.
    std::fs::remove_file(&copy).unwrap();
    let id = |path: &std::path::Path| {
        let text = std::fs::read_to_string(path).unwrap();
        let start = text.find("\"id\": \"").unwrap() + 7;
        text[start..start + 36].to_owned()
    };
    let piece = folder.0.join("stories/pieces/pay_for_it.json");
    let own = std::fs::read_to_string(&piece).unwrap();
    std::fs::create_dir_all(folder.0.join("stories/pieces/more")).unwrap();
    let other = folder.0.join("stories/pieces/more/other.json");
    std::fs::write(&other, own.replace(&id(&piece), &id(&oak))).unwrap();
    let error = GameData::load(&folder.0).unwrap_err().to_string();
    assert!(
        error.contains("oak.component and pieces/more/other.json have the same id"),
        "{error}"
    );
    std::fs::remove_file(&other).unwrap();

    std::fs::remove_file(folder.0.join("maps/components/oak_crown.component")).unwrap();
    let error = GameData::load(&folder.0).unwrap_err().to_string();
    assert!(
        error.contains("oak.component: its part: the component \"oak_crown\" ("),
        "{error}"
    );
}

/// The components, pieces and effects of the game itself, over all kinds.
#[test]
fn no_id_is_there_twice() {
    let data = repository_data();
    let assets = data.join("../assets");
    gamedata::assets::check(&data, &assets).unwrap();
    let folder = Folder::new("kinds");
    std::fs::create_dir_all(folder.0.join("vfx")).unwrap();
    let from = assets.join("vfx/campfire.vfx");
    std::fs::copy(&from, folder.0.join("vfx/a.vfx")).unwrap();
    gamedata::assets::check(&folder.0, &folder.0).unwrap();
    std::fs::copy(&from, folder.0.join("stories/pieces/b.json")).unwrap();
    let error = gamedata::assets::check(&folder.0, &folder.0).unwrap_err();
    assert!(
        error.contains("stories/pieces/b.json and vfx/a.vfx"),
        "{error}"
    );
}

#[test]
fn a_broken_map_can_still_be_opened_to_repair_it() {
    let folder = Folder::new("repair");
    let file = folder.0.join("maps/town.map");
    let text = std::fs::read_to_string(&file).unwrap();
    std::fs::write(
        &file,
        text.replace("\"map\": \"meadow\"", "\"map\": \"swamp\""),
    )
    .unwrap();
    assert!(GameData::load_map_sources(&folder.0).is_err());
    let sources = GameData::load_maps_to_repair(&folder.0).unwrap();
    let checked = sources.data.check_maps(&sources.files, &sources.retired);
    assert!(checked.problems.iter().any(|problem| !problem.is_warning));
    assert_eq!(sources.files.drafts.len(), 2);
}

#[test]
fn grass_goes_where_things_go() {
    let data = GameData::load(repository_data()).unwrap();
    let scene = &data.maps["town"].scene;
    let painted = scene.painted.as_ref().unwrap();
    // A cart is taken away from a meadow, and comes back.
    let cart = scene
        .things
        .iter()
        .find(|t| t.component.name == "wheelbarrow" && painted.depths([t.at[0], t.at[2]]).1 < -1.0);
    let cart = cart.unwrap();
    let at = [cart.at[0], cart.at[2]];
    assert!(painted.free(at) < 0.1);
    let others = || scene.things.iter().filter(|t| t.n != cart.n);
    let gone = follow(painted, [cart], [], others(), &scene.waters).unwrap();
    assert!(gone.free(at) > 0.5, "{}", gone.free(at));
    let again = follow(&gone, [], [cart], &scene.things, &scene.waters).unwrap();
    let pixels = again.surface.pixels().iter();
    let off = pixels
        .zip(painted.surface.pixels().iter())
        .filter(|(a, b)| a[2].abs_diff(b[2]) > 4);
    assert!(off.count() < 20);
    // What a person has painted bare beside it stays so.
    let mut trodden = (**painted).clone();
    let [columns, _] = trodden.surface.size();
    let (min, _) = trodden.ground.bounds();
    let cell = [0, 1].map(|i| ((at[i] - min[i]) * 4.0) as usize + 8);
    let index = cell[1] * columns + cell[0];
    let beside = trodden.ground.position(cell[0], cell[1]);
    assert!(trodden.free(beside) > 0.3);
    trodden.surface.pixels_mut()[index][2] = 0;
    let gone = follow(&trodden, [cart], [], others(), &scene.waters).unwrap();
    assert_eq!(gone.surface.pixels()[index][2], 0);
    // Nothing is painted for what covers nothing.
    let mut lamp = cart.clone();
    lamp.solid.clear();
    lamp.component = {
        let mut component = (*lamp.component).clone();
        component.bare = None;
        component.into()
    };
    assert!(follow(painted, [&lamp], [&lamp], &scene.things, &[]).is_none());
}

#[test]
fn groups_lie_in_each_other() {
    let mut map = small();
    let add = |map: &mut MapFile, at| {
        let new = Thing::new(0, map.things[0].is, "crate", at);
        edit::add(map, Entry::Thing(new)).apply(map);
    };
    add(&mut map, [6.0, 6.0]);
    add(&mut map, [7.0, 6.0]);
    let before = map.clone();
    // A house of 1 and 2, a garden of 3 and 4, and both together with 5.
    groups::group(&map, &[1, 2], &[], None)
        .unwrap()
        .apply(&mut map);
    groups::group(&map, &[3, 4], &[], None)
        .unwrap()
        .apply(&mut map);
    groups::name_group(&map, 2, "Garden").apply(&mut map);
    let all = [1, 2, 3, 4, 5];
    groups::group(&map, &all, &[], None)
        .unwrap()
        .apply(&mut map);
    assert_eq!(map.groups_around(map.thing(3).unwrap().group), [2, 3]);
    assert_eq!(map.things_in(3), all);
    assert_eq!(map.things_in(2), [3, 4]);
    assert_eq!(edit::with_groups(&map, &[1]), all);
    // One step farther inside at a time.
    assert_eq!(map.whole(3, None), Some(3));
    assert_eq!(map.whole(3, Some(3)), Some(2));
    assert_eq!(map.whole(3, Some(2)), None);
    assert_eq!(map.whole(5, Some(3)), None);
    let text = map.to_text();
    assert!(
        text.contains(r#""in": 3"#) && text.contains(r#""name": "Garden""#),
        "{text}"
    );
    assert_eq!(MapFile::parse("yard.map", &text).unwrap(), map);

    // Copies lie in each other in the same way.
    let mut copied = map.clone();
    edit::duplicate_things(&map, &all, [0.0, 10.0])
        .unwrap()
        .apply(&mut copied);
    let garden = copied.thing(8).unwrap().group.unwrap();
    assert_eq!(copied.things_in(garden), [8, 9]);
    assert_eq!(
        copied.group(garden).unwrap().name.as_deref(),
        Some("Garden")
    );
    assert_eq!(
        copied.things_in(copied.whole(8, None).unwrap()),
        [6, 7, 8, 9, 10]
    );
    assert_eq!(copied.things_in(3), all);

    // Taken apart, those in it are left; with its last thing a group is gone.
    groups::ungroup(&map, &all, None).unwrap().apply(&mut map);
    assert_eq!(edit::with_groups(&map, &[3]), [3, 4]);
    assert_eq!(map.thing(5).unwrap().group, None);
    assert_eq!(map.groups.len(), 1);
    groups::ungroup(&map, &[3, 4], None)
        .unwrap()
        .apply(&mut map);
    groups::ungroup(&map, &[1, 2], None)
        .unwrap()
        .apply(&mut map);
    assert_eq!(map, before);
}

/// The pieces of the town wall are stretched to fit, and what they block is not.
#[test]
fn a_rigid_shape_keeps_its_size_when_it_is_stretched() {
    let components = sources().files.components;
    let wall = components.iter().find(|c| c.name == "town_wall").unwrap();
    let half = |rigid: bool| {
        let mut thing = Thing::new(1, wall.id, "town_wall", [0.0; 2]);
        thing.stretch = 0.5;
        thing.set.solid = Some(vec![Solid::Box {
            center: [0.0; 2],
            half: [2.0, 0.6],
            height: 3.0,
            yaw: 0.0,
            soft: false,
            rigid,
        }]);
        let placed = gamedata::map::place::place(&thing, &components, None);
        let blocker = placed[0].obstacles().next().unwrap();
        match blocker.obstacle {
            Obstacle::Box { half_extents, .. } => half_extents,
            Obstacle::Cylinder { .. } => panic!("it is a box"),
        }
    };
    assert_eq!(half(true), [2.0, 0.6]);
    assert_eq!(half(false), [1.0, 0.6]);
}
