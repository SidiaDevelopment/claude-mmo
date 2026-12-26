//! The people of a map: the town's, and files with mistakes.

use std::path::{Path, PathBuf};

use gamedata::{GameData, People, Person, PersonKind, Stay};

fn repository_data() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../data")
}

fn town() -> People {
    GameData::load(repository_data()).unwrap().people["town"].clone()
}

/// The place of a day or a route by what it is called in the file.
fn stay(people: &People, key: &str) -> Stay {
    match key {
        "home" => Stay::Home,
        spot => Stay::Spot(people.spots[spot].id),
    }
}

#[test]
fn the_town_has_its_people_and_the_meadow_none() {
    let data = GameData::load(repository_data()).unwrap();
    assert_eq!(data.maps.len(), 2, "a people file is not a map");
    assert!(!data.people.contains(data.maps["meadow"].id));
    let town = &data.people["town"];
    let count = |kind| town.persons.iter().filter(|p| p.kind == kind).count();
    let kinds = [PersonKind::Person, PersonKind::Child, PersonKind::Cat].map(count);
    assert_eq!(kinds, [23, 2, 1]);
    assert_eq!(town.spots.len(), 80 + 9, "the cat has its own");
    assert_eq!(data.game.world.day_minutes, 60);
}

#[test]
fn a_day_goes_on_after_midnight() {
    let town = town();
    let at = |who: &str, hour| {
        let entry = town.persons[who].at(hour).unwrap();
        town.stay_label(entry.spot)
    };
    assert_eq!(at("smith", 6.0), "forge_water");
    assert_eq!(at("smith", 11.9), "anvil");
    assert_eq!(at("smith", 23.0), "home");
    assert_eq!(at("smith", 2.0), "home");
    assert_eq!(at("watchman", 2.0), "gate_arch");
    assert_eq!(at("watchman", 7.0), "home");
    assert_eq!(at("mouser", 0.0), at("mouser", 23.9));
}

#[test]
fn rounds_begin_at_their_first_spot() {
    let town = town();
    let round = |who: &str, hour| town.persons[who].round_at(hour).map(<[_]>::len);
    let porter = [6.9, 7.0, 9.5, 12.0, 13.0, 17.9, 18.0].map(|hour| round("porter", hour));
    let three = Some(3);
    assert_eq!(porter, [None, three, three, None, three, three, None]);
    // Lights one lamp after another first, and goes round all night.
    let watchman = [18.5, 19.0, 20.5, 21.0, 2.0, 6.0].map(|hour| round("watchman", hour));
    assert_eq!(watchman, [None, None, None, Some(6), Some(6), None]);
    assert_eq!([0.0, 13.0].map(|h| round("mouser", h)), [Some(8), Some(8)]);
    assert_eq!(round("smith", 12.0), None);
}

fn shortest(person: &Person, from: Stay, to: Stay) -> f32 {
    person.distances_to(to)[&from]
}

/// Nobody has a day that they can only run after.
#[test]
fn everybody_has_time_for_every_place_of_their_day() {
    const STAY: f64 = 15.0;
    let data = GameData::load(repository_data()).unwrap();
    let town = &data.people["town"];
    let hour = f64::from(data.game.world.day_minutes) * 60.0 / 24.0;
    for person in town.persons.iter().filter(|p| p.day.len() > 1) {
        let speed = data.game.townsfolk.speed(person.kind);
        for (i, now) in person.day.iter().enumerate() {
            let last = (i + person.day.len() - 1) % person.day.len();
            let before = person.day[last].spot;
            let after = &person.day[(i + 1) % person.day.len()];
            // A round ends wherever they just are.
            let ends = person.round.contains(&before) && !person.round.contains(&now.spot);
            let from = if ends { &person.round[..] } else { &[] };
            let way = from.iter().copied().chain([before]);
            let way = way.map(|from| shortest(person, from, now.spot));
            // Between the step and the place on both sides, and until they look at the clock.
            let walk = f64::from(way.fold(0.0, f32::max) / speed) + 3.0;
            let stay = (after.from - now.from).rem_euclid(24.0) * hour - walk;
            let (who, spot) = (&person.key, town.stay_label(now.spot));
            assert!(stay >= STAY, "{who} has {stay:.0} s at {spot}");
        }
    }
}

#[test]
fn shelters_have_a_roof() {
    let town = town();
    for person in &town.persons {
        for shelter in person.rain.into_iter().chain(person.storm_at_night) {
            let roof = |spot| town.spots.get(spot).unwrap().roof;
            let dry = shelter.spot().is_none_or(roof);
            assert!(dry, "{} at {}", person.key, town.stay_label(shelter));
        }
        assert!(person.rain.is_some(), "{}", person.key);
    }
}

#[test]
fn ways_can_be_used_in_both_directions() {
    let town = town();
    let smith = &town.persons["smith"];
    let water = stay(&town, "forge_water");
    let there = smith.way(Stay::Home, water).unwrap();
    let mut back = smith.way(water, Stay::Home).unwrap();
    assert_eq!(Some(there[0]), smith.home);
    assert_eq!(there.last().copied(), town.step(smith, water));
    back.reverse();
    assert_eq!(there, back);
    assert!(smith.way(Stay::Home, stay(&town, "pier_end")).is_none());
}

#[test]
fn stream_and_pond_are_wet_and_bridges_are_dry() {
    let town = town();
    // The stream, the pond, and the stream beside the footbridge.
    for wet in [[31.0, -94.5], [38.0, 20.0], [30.0, -19.0]] {
        assert!(town.is_in_water(wet), "{wet:?}");
    }
    for dry in [[28.0, -73.5], [30.0, -16.0], [2.0, -7.5], [38.0, 25.0]] {
        assert!(!town.is_in_water(dry), "{dry:?}");
    }
    for person in &town.persons {
        for at in person.routes.iter().flat_map(|r| &r.line) {
            assert!(!town.is_in_water(*at), "{} at {at:?}", person.key);
        }
    }
}

/// Metres from the start and turn to the left (or, below 0, to the right) in degrees of
/// every point between the ends of a line.
fn turns(line: &[[f32; 2]]) -> Vec<(f32, f32)> {
    let mut at = 0.0;
    let points = line.windows(3).map(|p| {
        let [before, after] = [0, 1].map(|i| [p[i + 1][0] - p[i][0], p[i + 1][1] - p[i][1]]);
        at += before[0].hypot(before[1]);
        let turn = after[0].atan2(after[1]) - before[0].atan2(before[1]);
        (at, (turn.to_degrees() + 540.0).rem_euclid(360.0) - 180.0)
    });
    points.collect()
}

/// Nobody walks as on a grid: corners are curves, and nobody sways to and fro.
#[test]
fn people_walk_in_smooth_lines() {
    const AT_ONCE: f32 = 20.0;
    // To both sides on the same few steps.
    const STEPS: f32 = 1.5;
    const SWAYING: f32 = 32.0;
    let mut wrong = Vec::new();
    let town = town();
    for person in &town.persons {
        for route in &person.routes {
            let name = {
                let [from, to] = [route.from, route.to].map(|end| town.stay_label(end));
                format!("{}, {from} to {to}", person.key)
            };
            let turns = turns(&route.line);
            for (i, (at, turn)) in turns.iter().enumerate() {
                if turn.abs() > AT_ONCE {
                    wrong.push(format!(
                        "{name}: turns by {turn:.0} degrees after {at:.1} m"
                    ));
                }
                let near = turns[i..].iter().take_while(|(far, _)| far - at < STEPS);
                let sides = near.fold([0.0f32; 2], |[left, right], (_, turn)| {
                    [left + turn.max(0.0), right - turn.min(0.0)]
                });
                if sides[0].min(sides[1]) > SWAYING {
                    wrong.push(format!("{name}: sways after {at:.1} m: {sides:?}"));
                }
            }
        }
    }
    assert!(wrong.is_empty(), "{} {wrong:#?}", wrong.len());
}

#[test]
fn without_a_direct_way_one_goes_over_other_spots() {
    let town = town();
    let smith = &town.persons["smith"];
    // Only its neighbours in the day and the shelters have a way to the well.
    let (seat, water) = (stay(&town, "seat_1"), stay(&town, "forge_water"));
    assert!(smith.way(seat, water).is_none());
    let (mut at, mut passed) = (seat, Vec::new());
    while let Some((next, line)) = smith.first_way(at, water) {
        assert_eq!(Some(line[0]), town.step(smith, at));
        passed.push(next);
        at = next;
    }
    assert_eq!(passed, [Stay::Home, water]);
    let far = smith.distances_to(water);
    assert!(far[&seat] > far[&Stay::Home] && far[&water] == 0.0);
    assert!(smith
        .first_way(stay(&town, "pier_end"), Stay::Home)
        .is_none());
}

#[test]
fn speeds_and_pauses_are_checked() {
    let folder = Folder::new("settings");
    let game = std::fs::read_to_string(repository_data().join("game.toml")).unwrap();
    for (old, new) in [
        ("walk_speed = 1.3", "walk_speed = 0.0"),
        ("cat_speed = 0.9", "cat_speed = nan"),
        ("round_pause_secs = [20, 40]", "round_pause_secs = [40, 20]"),
        ("cat_pause_secs = [60, 180]", "cat_pause_secs = [0, 180]"),
    ] {
        assert!(game.contains(old), "{old}");
        std::fs::write(folder.0.join("game.toml"), game.replace(old, new)).unwrap();
        let error = folder.load(TWO_SPOTS).unwrap_err();
        assert!(error.contains("[townsfolk]"), "{new}: {error}");
    }
}

/// A copy of the repository's data in a folder that is deleted afterwards.
struct Folder(PathBuf);

impl Folder {
    fn new(name: &str) -> Self {
        let folder = std::env::temp_dir().join(format!("mmo-people-{name}-{}", std::process::id()));
        std::fs::create_dir_all(folder.join("maps")).unwrap();
        for part in ["", "maps"] {
            for entry in std::fs::read_dir(repository_data().join(part)).unwrap() {
                let entry = entry.unwrap();
                if entry.file_type().unwrap().is_file() {
                    std::fs::copy(entry.path(), folder.join(part).join(entry.file_name())).unwrap();
                }
            }
        }
        Self(folder)
    }

    fn load(&self, people: &str) -> Result<GameData, String> {
        std::fs::write(self.0.join("maps/town.people.toml"), people).unwrap();
        GameData::load(&self.0).map_err(|e| e.to_string())
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

const TWO_SPOTS: &str = r#"
[[spot]]
id = 1
key = "a"
name = "the spot a"
places = [[0.0, -20.0]]
step = [0.0, -20.0]
yaw_degrees = 0.0
pose = "ground"
roof = false
doing = "stand"
[[spot]]
id = 2
key = "b"
name = "the spot b"
places = [[3.0, -20.0]]
step = [3.0, -20.0]
yaw_degrees = 90.0
pose = "seat"
roof = true
doing = "sit"
[[person]]
id = 1
key = "ann"
name = "Ann"
role = "nobody"
kind = "person"
home = [0.0, -23.0]
rain = "b"
storm_at_night = "home"
day = [{ from = 6.0, spot = "a", doing = "stand" }, { from = 20.0, spot = "home", doing = "sleep" }]
routes = [
    { from = "home", to = "a", line = [[0.0, -23.0], [0.0, -20.0]] },
    { from = "a", to = "b", line = [[0.0, -20.0], [3.0, -20.0]] },
    { from = "b", to = "home", line = [[3.0, -20.0], [0.0, -23.0]] },
]
"#;

#[test]
fn mistakes_are_refused() {
    let folder = Folder::new("mistakes");
    folder.load(TWO_SPOTS).unwrap();
    for (old, new, why) in [
        ("rain = \"b\"", "rain = \"c\"", "no spot \"c\""),
        ("spot = \"a\"", "spot = \"c\"", "no spot \"c\""),
        ("from = \"a\"", "from = \"c\"", "no spot \"c\""),
        ("home = [0.0, -23.0]\n", "", "no spot \"home\""),
        (
            "    { from = \"b\", to = \"home\", line = [[3.0, -20.0], [0.0, -23.0]] },\n",
            "",
            "missing: b - home",
        ),
        ("[3.0, -20.0]] },", "[2.0, -20.0]] },", "does not end at b"),
        (
            "[[0.0, -23.0], [0.0, -20.0]]",
            "[[0.0, -23.0], [0.0, 90.0], [0.0, -20.0]]",
            "leaves walkable ground",
        ),
        ("from = 20.0", "from = 5.0", "ascending"),
        ("from = 20.0", "from = 24.0", "ascending"),
        (
            "rain = \"b\"",
            "rain = \"b\"\nround = [\"b\", \"a\"]",
            "never begins",
        ),
        ("rain = \"b\"", "rian = \"b\"", "unknown field"),
        ("key = \"b\"", "key = \"a\"", "duplicate spot"),
        ("key = \"b\"", "key = \"home\"", "cannot be called"),
        ("id = 2", "id = 1", "duplicate spot id 1"),
        ("id = 2\n", "", "spot b: has no id"),
        (
            "\n[[spot]]",
            "retired_spots = [2]\n[[spot]]",
            "spot b: id 2 was that",
        ),
        (
            "\n[[spot]]",
            "retired_persons = [1]\n[[spot]]",
            "person ann: id 1 was that",
        ),
        ("name = \"the spot b\"", "name = \" \"", "spot b"),
        (
            "name = \"the spot b\"\n",
            "",
            "spot b: missing field `name`",
        ),
        ("doing = \"sit\"", "doing = \"sti\"", "no activity \"sti\""),
        ("places = [[3.0, -20.0]]", "places = []", "needs places"),
        ("step = [3.0, -20.0]", "step = [3.0, nan]", "walkable"),
        (
            "[[person]]",
            "[[water]]\nline = [[0.0, 0.0]]\nhalf_width = 1.0\n[[person]]",
            "water needs",
        ),
    ] {
        assert!(TWO_SPOTS.contains(old), "{old}");
        let error = folder.load(&TWO_SPOTS.replacen(old, new, 1)).unwrap_err();
        assert!(error.contains(why), "{new}: {error}");
    }
    std::fs::write(folder.0.join("maps/nowhere.people.toml"), "").unwrap();
    let error = folder.load(TWO_SPOTS).unwrap_err();
    assert!(error.contains("nowhere"), "{error}");
}
