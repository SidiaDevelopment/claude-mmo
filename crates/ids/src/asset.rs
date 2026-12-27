//! What identifies the assets that are made in the editor or by hand and that never reach
//! the network or the database: components of the interface and of maps, effects, and
//! pieces of stories. Decision 24 in `docs/decisions.md` says why these have no numbers.
//!
//! The id is random, stands in the file of the asset itself and never changes. Whatever
//! uses the asset names that id, and the name beside it only for people. So a file can be
//! renamed and moved between folders by any program.

use std::collections::HashMap;
use std::fmt;
use std::io;
use std::path::{Path, PathBuf};
use std::str::FromStr;

use serde::{Deserialize, Serialize};
use uuid::Uuid;

/// `3f9c2a71-0b5e-4d1c-9a57-6f3e2b8d4c10`: a random uuid (version 4), written with small
/// letters and hyphens and in no other way, so that a search for it finds every use.
#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct AssetId(Uuid);

/// A text that is no id of an asset.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InvalidAssetId(pub String);

impl fmt::Display for InvalidAssetId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "{:?} is no id: it must be a random uuid (version 4) in small letters, like \
             3f9c2a71-0b5e-4d1c-9a57-6f3e2b8d4c10",
            self.0
        )
    }
}

impl std::error::Error for InvalidAssetId {}

impl AssetId {
    pub fn new_random() -> Self {
        Self(Uuid::new_v4())
    }

    /// For an id that is written in the code. A wrong one is an error of the compiler if
    /// the result is a constant.
    pub const fn known(text: &str) -> Self {
        match Uuid::try_parse(text) {
            Ok(id) => Self(id),
            Err(_) => panic!("not the id of an asset"),
        }
    }
}

impl FromStr for AssetId {
    type Err = InvalidAssetId;

    fn from_str(text: &str) -> Result<Self, InvalidAssetId> {
        let wrong = || InvalidAssetId(text.to_owned());
        let id = Uuid::try_parse(text).map_err(|_| wrong())?;
        let id = Self(id);
        // Not in capitals, in braces or without hyphens either.
        if id.0.get_version_num() != 4 || id.to_string() != text {
            return Err(wrong());
        }
        Ok(id)
    }
}

impl TryFrom<String> for AssetId {
    type Error = InvalidAssetId;

    fn try_from(text: String) -> Result<Self, InvalidAssetId> {
        text.parse()
    }
}

impl From<AssetId> for String {
    fn from(id: AssetId) -> String {
        id.to_string()
    }
}

impl fmt::Display for AssetId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.as_hyphenated().fmt(f)
    }
}

impl fmt::Debug for AssetId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{self}")
    }
}

/// `the component "town_gate" (3f9c2a71-…) is missing`: for a use of an asset that is
/// nowhere. `label` is the name that the use has for people.
pub fn missing(kind: &str, id: AssetId, label: &str) -> String {
    if label.is_empty() {
        format!("the {kind} {id} is missing")
    } else {
        format!("the {kind} {label:?} ({id}) is missing")
    }
}

/// Brings the name beside an id up to date. `name`: what the asset is called now; None if
/// it is missing, and then the old name is the only trace of it and stays. Says whether
/// something changed.
pub fn refresh_label(label: &mut String, name: Option<&str>) -> bool {
    match name {
        Some(name) if name != label => {
            name.clone_into(label);
            true
        }
        _ => false,
    }
}

/// What is said of two files with one id.
pub fn same_id(id: AssetId, one: &str, other: &str) -> String {
    format!(
        "{one} and {other} have the same id {id}: one is a copy of the other and needs a new id"
    )
}

/// Which file has which id, over all kinds of assets.
#[derive(Debug, Clone, Default)]
pub struct Claimed(HashMap<AssetId, String>);

impl Claimed {
    /// Err if another file has this id already.
    pub fn claim(&mut self, id: AssetId, file: &str) -> Result<(), String> {
        match self.0.get(&id) {
            Some(other) => Err(same_id(id, other, file)),
            None => {
                self.0.insert(id, file.to_owned());
                Ok(())
            }
        }
    }
}

/// The files with this ending in a folder and all folders in it, in the order of their
/// paths. None if there is no such folder.
pub fn files(folder: &Path, ending: &str) -> io::Result<Vec<PathBuf>> {
    let mut found = Vec::new();
    let mut open = vec![folder.to_owned()];
    while let Some(folder) = open.pop() {
        let entries = match std::fs::read_dir(&folder) {
            Ok(entries) => entries,
            Err(e) if e.kind() == io::ErrorKind::NotFound => continue,
            Err(e) => return Err(e),
        };
        for entry in entries {
            let entry = entry?;
            let path = entry.path();
            // A link to a folder is not followed: it could lead back here.
            if entry.file_type()?.is_dir() {
                open.push(path);
            } else if path.extension().is_some_and(|x| x == ending) {
                found.push(path);
            }
        }
    }
    found.sort();
    Ok(found)
}

/// The path of a file from a folder on, with `/` on every system: "trees/oak.component".
pub fn file_in(folder: &Path, path: &Path) -> String {
    let inner = path.strip_prefix(folder).unwrap_or(path);
    let parts = inner.iter().map(|part| part.to_string_lossy());
    parts.collect::<Vec<_>>().join("/")
}

#[cfg(test)]
mod tests {
    use super::*;

    const TEXT: &str = "3f9c2a71-0b5e-4d1c-9a57-6f3e2b8d4c10";

    #[test]
    fn an_id_reads_back_as_it_was_written() {
        const KNOWN: AssetId = AssetId::known(TEXT);
        assert_eq!(TEXT.parse(), Ok(KNOWN));
        assert_eq!(KNOWN.to_string(), TEXT);
        assert_eq!(String::from(KNOWN), TEXT);
        let (a, b) = (AssetId::new_random(), AssetId::new_random());
        assert_ne!(a, b);
        assert_eq!(a.to_string().parse(), Ok(a));
    }

    #[test]
    fn there_is_one_way_to_write_an_id() {
        for wrong in [
            "",
            "town_gate",
            "7",
            "3F9C2A71-0B5E-4D1C-9A57-6F3E2B8D4C10",
            "3f9c2a710b5e4d1c9a576f3e2b8d4c10",
            "{3f9c2a71-0b5e-4d1c-9a57-6f3e2b8d4c10}",
            "00000000-0000-0000-0000-000000000000",
            // Of the time, not random.
            "3f9c2a71-0b5e-1d1c-9a57-6f3e2b8d4c10",
        ] {
            let error = wrong.parse::<AssetId>().unwrap_err();
            assert!(error.to_string().contains("is no id"), "{wrong}");
        }
    }

    #[test]
    fn a_copy_is_told_with_both_files() {
        let mut claimed = Claimed::default();
        let id = AssetId::known(TEXT);
        assert_eq!(claimed.claim(id, "oak.component"), Ok(()));
        assert_eq!(
            claimed.claim(AssetId::new_random(), "elm.component"),
            Ok(())
        );
        let error = claimed.claim(id, "trees/oak copy.component").unwrap_err();
        assert!(error.contains("oak.component and trees/oak copy.component"));
        assert!(error.contains(TEXT));
    }

    #[test]
    fn labels_follow_names_but_not_into_nothing() {
        let mut label = "gate".to_owned();
        assert!(refresh_label(&mut label, Some("town_gate")));
        assert!(!refresh_label(&mut label, Some("town_gate")));
        assert!(!refresh_label(&mut label, None));
        assert_eq!(
            missing("component", AssetId::known(TEXT), &label),
            format!("the component \"town_gate\" ({TEXT}) is missing")
        );
    }

    #[test]
    fn files_are_found_in_all_folders() {
        let folder = std::env::temp_dir().join(format!("mmo-ids-{}", std::process::id()));
        std::fs::create_dir_all(folder.join("b/c")).unwrap();
        for file in ["z.vfx", "b/a.vfx", "b/c/d.vfx", "b/other.txt"] {
            std::fs::write(folder.join(file), "").unwrap();
        }
        let found = files(&folder, "vfx").unwrap();
        let found: Vec<String> = found.iter().map(|path| file_in(&folder, path)).collect();
        std::fs::remove_dir_all(&folder).unwrap();
        assert_eq!(found, ["b/a.vfx", "b/c/d.vfx", "z.vfx"]);
        assert!(files(&folder, "vfx").unwrap().is_empty());
    }
}
