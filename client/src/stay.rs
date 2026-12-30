//! Staying logged in: the login keys of this computer, one for each login
//! server (docs/architecture.md, section 9).
//!
//! The file is in the player's own folder and not beside the game, so that a
//! copy of the game for somebody else has no login in it. It never holds a
//! password. No message here repeats a key.

use std::path::{Path, PathBuf};

use serde_json::{json, Map, Value};

use crate::preferences::{read_document, write_document};

#[derive(Clone, PartialEq)]
pub struct Stay {
    pub user: String,
    pub key: String,
}

pub struct StayFile {
    /// `None`: nothing is read or written.
    path: Option<PathBuf>,
    /// Keys of other servers stay in the file.
    server: String,
    current: Option<Stay>,
}

impl StayFile {
    /// Where the file is if nobody says otherwise.
    pub fn usual_path() -> Option<PathBuf> {
        let folder = |name| std::env::var_os(name).filter(|v| !v.is_empty());
        let base = if cfg!(windows) {
            PathBuf::from(folder("LOCALAPPDATA")?)
        } else {
            let own = || Some(Path::new(&folder("HOME")?).join(".local/share"));
            folder("XDG_DATA_HOME").map(PathBuf::from).or_else(own)?
        };
        Some(base.join("mmo").join("login.json"))
    }

    /// Never fails: without a readable file the player has to log in.
    pub fn open(path: Option<PathBuf>, server: &str) -> Self {
        let mut file = Self {
            path,
            server: server.to_owned(),
            current: None,
        };
        file.current = file.document().get(server).and_then(|entry| {
            let word = |name| entry.get(name)?.as_str().map(str::to_owned);
            Some(Stay {
                user: word("user")?,
                key: word("key")?,
            })
        });
        file
    }

    /// Whether staying logged in is possible at all.
    pub fn works(&self) -> bool {
        self.path.is_some()
    }

    pub fn current(&self) -> Option<&Stay> {
        self.current.as_ref()
    }

    /// From now on this one, or none. Returns the one before, to be revoked.
    pub fn replace(&mut self, new: Option<Stay>) -> Option<Stay> {
        let old = std::mem::replace(&mut self.current, new);
        if old != self.current {
            self.write();
        }
        old
    }

    fn document(&self) -> Map<String, Value> {
        let Some(path) = &self.path else {
            return Map::new();
        };
        read_document(path).unwrap_or_else(|problem| {
            tracing::warn!("saved login in {}: {problem}", path.display());
            Map::new()
        })
    }

    fn write(&self) {
        let Some(path) = &self.path else {
            return;
        };
        // Read again: another client may have changed it for another server.
        let mut document = self.document();
        match &self.current {
            Some(Stay { user, key }) => {
                document.insert(self.server.clone(), json!({ "user": user, "key": key }));
            }
            None => {
                document.remove(&self.server);
            }
        }
        let folder = path.parent().map_or(Ok(()), std::fs::create_dir_all);
        let written = folder
            .and_then(|()| write_document(path, &document))
            .and_then(|()| only_for_the_owner(path));
        if let Err(error) = written {
            tracing::warn!("cannot save the login in {}: {error}", path.display());
        }
    }
}

/// On Windows the folder already belongs to the user alone.
#[cfg(not(unix))]
fn only_for_the_owner(_: &Path) -> std::io::Result<()> {
    Ok(())
}

#[cfg(unix)]
fn only_for_the_owner(path: &Path) -> std::io::Result<()> {
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn stay(user: &str, key: &str) -> Stay {
        Stay {
            user: user.into(),
            key: key.into(),
        }
    }

    #[test]
    fn every_server_has_its_own_login() {
        let folder = std::env::temp_dir().join(format!("mmo-stay-{}", std::process::id()));
        // The folder is made when it is needed.
        let path = folder.join("new").join("login.json");
        let open = |server| StayFile::open(Some(path.clone()), server);
        let (mut home, mut live) = (open("https://a"), open("https://b"));
        assert!(home.current().is_none() && home.works());
        assert!(home.replace(Some(stay("Ann", "1"))).is_none());
        assert!(live.replace(Some(stay("Bob", "2"))).is_none());
        assert!(open("https://a").current() == Some(&stay("Ann", "1")));
        assert!(open("https://b").current() == Some(&stay("Bob", "2")));
        // The one before is handed back, to be revoked.
        assert!(home.replace(Some(stay("Ann", "3"))) == Some(stay("Ann", "1")));
        assert!(home.replace(None) == Some(stay("Ann", "3")));
        assert!(open("https://a").current().is_none());
        assert!(open("https://b").current() == Some(&stay("Bob", "2")));

        std::fs::write(&path, "broken").unwrap();
        assert!(open("https://b").current().is_none());
        std::fs::write(&path, r#"{"https://b": {"user": "Bob"}}"#).unwrap();
        assert!(open("https://b").current().is_none());
        std::fs::remove_dir_all(&folder).unwrap();
    }

    #[test]
    fn without_a_file_nothing_is_kept() {
        let mut file = StayFile::open(None, "https://a");
        assert!(!file.works());
        assert!(file.replace(None).is_none());
    }
}
