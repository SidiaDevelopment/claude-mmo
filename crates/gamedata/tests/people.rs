//! The people of a map: the town's, and files with mistakes.

use std::path::{Path, PathBuf};

use gamedata::{GameData, People, PersonKind, HOME};

fn repository_data() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../data")
}

fn town() -> People {
    GameData::load(repository_data()).unwrap().people["town"].clone()
}

#[test]
fn the_town_has_its_people_and_the_meadow_none() {
    let data = GameData::load(repository_data()).unwrap();
    assert_eq!(data.maps.len(), 2, "a people file is not a map");
    assert!(!data.people.contains_key("meadow"));
    let town = &data.people["town"];
    let count = |kind| town.persons.iter().filter(|p| p.kind == kind).count();
    let kinds = [PersonKind::Person, PersonKind::Child, PersonKind::Cat].map(count);
    assert_eq!(kinds, [23, 2, 1]);
    assert_eq!(town.spots.len(), 78 + 8, "the cat has its own");
    assert_eq!(data.game.world.day_minutes, 60);
}

#[test]
fn a_day_goes_on_after_midnight() {
    let town = town();
    let at = |who: &str, hour| town.person(who).unwrap().at(hour).unwrap().spot.clone();
    assert_eq!(at("smith", 6.0), "forge_water");
    assert_eq!(at("smith", 11.9), "anvil");
    assert_eq!(at("smith", 23.0), HOME);
    assert_eq!(at("smith", 2.0), HOME);
    assert_eq!(at("watchman", 2.0), "gate_arch");
    assert_eq!(at("watchman", 7.0), HOME);
    assert_eq!(at("mouser", 0.0), at("mouser", 23.9));
}

#[test]
fn rounds_begin_at_their_first_spot() {
    let town = town();
    let round = |who: &str, hour| town.person(who).unwrap().round_at(hour).map(<[_]>::len);
    let porter = [6.9, 7.0, 9.5, 12.0, 13.0, 17.9, 18.0].map(|hour| round("porter", hour));
    let three = Some(3);
    assert_eq!(porter, [None, three, three, None, three, three, None]);
    // Lights one lamp after another first, and goes round all night.
    let watchman = [18.5, 19.0, 20.5, 21.0, 2.0, 6.0].map(|hour| round("watchman", hour));
    assert_eq!(watchman, [None, None, None, Some(6), Some(6), None]);
    assert_eq!([0.0, 13.0].map(|h| round("mouser", h)), [Some(8), Some(8)]);
    assert_eq!(round("smith", 12.0), None);
}

#[test]
fn ways_can_be_used_in_both_directions() {
    let town = town();
    let smith = town.person("smith").unwrap();
    let there = smith.way(HOME, "forge_water").unwrap();
    let mut back = smith.way("forge_water", HOME).unwrap();
    assert_eq!(Some(there[0]), smith.home);
    assert_eq!(there.last().copied(), town.step(smith, "forge_water"));
    back.reverse();
    assert_eq!(there, back);
    assert!(smith.way(HOME, "pier_end").is_none());
}

/// A copy of the repository's data in a folder that is deleted afterwards.
struct Folder(PathBuf);

impl Folder {
    fn new() -> Self {
        let folder = std::env::temp_dir().join(format!("mmo-people-{}", std::process::id()));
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
key = "a"
places = [[0.0, -20.0]]
step = [0.0, -20.0]
yaw_degrees = 0.0
pose = "ground"
roof = false
doing = "stand"
[[spot]]
key = "b"
places = [[3.0, -20.0]]
step = [3.0, -20.0]
yaw_degrees = 90.0
pose = "seat"
roof = true
doing = "sit"
[[person]]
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
    let folder = Folder::new();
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
        ("places = [[3.0, -20.0]]", "places = []", "needs places"),
        ("step = [3.0, -20.0]", "step = [3.0, nan]", "walkable"),
    ] {
        assert!(TWO_SPOTS.contains(old), "{old}");
        let error = folder.load(&TWO_SPOTS.replacen(old, new, 1)).unwrap_err();
        assert!(error.contains(why), "{new}: {error}");
    }
    std::fs::write(folder.0.join("maps/nowhere.people.toml"), "").unwrap();
    let error = folder.load(TWO_SPOTS).unwrap_err();
    assert!(error.contains("nowhere"), "{error}");
}
