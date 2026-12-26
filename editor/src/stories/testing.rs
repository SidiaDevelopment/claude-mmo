//! What the tests of this workspace share.

use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use gamedata::GameData;
use story::file::{parse, StoryFile};
use story::{parse_piece, PieceFile, StoryId};

use super::facts::{Facts, StoryFacts};
use super::library::{blank, Library};

pub const EXAMPLES: [&str; 6] = [
    "baker_greetings",
    "flour_for_the_baker",
    "merchant_shop",
    "the_men_behind_the_wolves",
    "the_scarred_pelt",
    "wolves_at_the_gate",
];

pub fn data() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../data")
}

pub fn example(key: &str) -> StoryFile {
    let path = data().join("stories").join(format!("{key}.json"));
    let text = std::fs::read_to_string(path).unwrap();
    parse(key, &text).story.unwrap()
}

/// The only piece that there is.
pub fn piece() -> PieceFile {
    let path = data().join("stories/pieces/pay_for_it.json");
    let text = std::fs::read_to_string(path).unwrap();
    parse_piece("pay_for_it", &text).piece.unwrap()
}

pub fn empty() -> StoryFile {
    blank(StoryId(99), "empty", "Empty").unwrap()
}

pub fn facts() -> Facts {
    static FACTS: OnceLock<Facts> = OnceLock::new();
    let make = || {
        let mut facts = Facts::of(&GameData::load(data()).unwrap());
        let stories = EXAMPLES.iter().map(|key| StoryFacts::of(&example(key)));
        facts.set_stories(stories.collect());
        facts.set_pieces(vec![std::sync::Arc::new(piece())]);
        facts
    };
    FACTS.get_or_init(make).clone()
}

/// A copy of the game data that a test can change. It is deleted at the end.
pub struct Folder {
    pub path: PathBuf,
}

impl Folder {
    pub fn new(name: &str) -> Self {
        let path = std::env::temp_dir().join(format!("mmo-stories-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&path);
        copy(&data(), &path);
        Self { path }
    }

    pub fn library(&self) -> Library {
        Library::load(&self.path).unwrap()
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.path);
    }
}

fn copy(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).unwrap();
    for entry in std::fs::read_dir(from).unwrap() {
        let entry = entry.unwrap();
        let to = to.join(entry.file_name());
        if entry.file_type().unwrap().is_dir() {
            copy(&entry.path(), &to);
        } else {
            std::fs::copy(entry.path(), to).unwrap();
        }
    }
}
