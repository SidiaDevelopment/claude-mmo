//! Reading files that may not be files: a folder can be *mounted*, and then what
//! is asked for below it comes from memory or from a set of bundles and never
//! touches the disk. Everything else is read from the disk as `std::fs` does.
//!
//! The crates that read and list their folders by themselves (the interface, the
//! effects, the game data) read through this, so that a packed game needs none
//! of these folders and writes none. See `crates/bundle/BUNDLES.md`.
//!
//! A mounted folder is all there is below its path: the disk is not looked at
//! there. Mount only where no folder is.

use std::collections::BTreeSet;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Arc, PoisonError, RwLock};
use std::time::SystemTime;

/// Gives the contents of a file by its path below the mounted folder, with `/`.
pub type Read = Arc<dyn Fn(&str) -> io::Result<Vec<u8>> + Send + Sync>;

struct Mount {
    root: PathBuf,
    files: BTreeSet<String>,
    read: Read,
}

static MOUNTS: RwLock<Vec<Arc<Mount>>> = RwLock::new(Vec::new());

/// From now on `root` is a folder with these files (paths below it, with `/`),
/// whose contents `read` gives. Mounting the same path again replaces it.
pub fn mount(root: impl Into<PathBuf>, files: impl IntoIterator<Item = String>, read: Read) {
    let mount = Arc::new(Mount {
        root: root.into(),
        files: files.into_iter().collect(),
        read,
    });
    let mut mounts = MOUNTS.write().unwrap_or_else(PoisonError::into_inner);
    mounts.retain(|known| known.root != mount.root);
    mounts.push(mount);
}

/// Takes a mounted folder away again.
pub fn unmount(root: &Path) {
    let mut mounts = MOUNTS.write().unwrap_or_else(PoisonError::into_inner);
    mounts.retain(|known| known.root != root);
}

/// The mount a path is in, and the path below it with `/` ("" for the folder itself).
fn mounted(path: &Path) -> Option<(Arc<Mount>, String)> {
    let mounts = MOUNTS.read().unwrap_or_else(PoisonError::into_inner);
    mounts.iter().find_map(|mount| {
        let below = path.strip_prefix(&mount.root).ok()?;
        let mut parts = Vec::new();
        for part in below.components() {
            match part {
                std::path::Component::Normal(name) => parts.push(name.to_str()?),
                std::path::Component::CurDir => {}
                _ => return None,
            }
        }
        Some((mount.clone(), parts.join("/")))
    })
}

impl Mount {
    fn has_folder(&self, below: &str) -> bool {
        if below.is_empty() {
            return true;
        }
        let begin = format!("{below}/");
        let mut from = self.files.range(begin.clone()..);
        from.next().is_some_and(|file| file.starts_with(&begin))
    }
}

fn not_found(path: &Path) -> io::Error {
    io::Error::new(io::ErrorKind::NotFound, path.display().to_string())
}

/// Whether a path is below a mounted folder: such a file cannot be written,
/// and it never changes while the program runs.
pub fn is_mounted(path: &Path) -> bool {
    mounted(path).is_some()
}

pub fn read(path: impl AsRef<Path>) -> io::Result<Vec<u8>> {
    let path = path.as_ref();
    match mounted(path) {
        Some((mount, below)) if mount.files.contains(&below) => (mount.read)(&below),
        Some(_) => Err(not_found(path)),
        None => std::fs::read(path),
    }
}

pub fn read_to_string(path: impl AsRef<Path>) -> io::Result<String> {
    let path = path.as_ref();
    if !is_mounted(path) {
        return std::fs::read_to_string(path);
    }
    let invalid = |_| io::Error::new(io::ErrorKind::InvalidData, "the file is not UTF-8");
    String::from_utf8(read(path)?).map_err(invalid)
}

pub fn is_file(path: impl AsRef<Path>) -> bool {
    let path = path.as_ref();
    match mounted(path) {
        Some((mount, below)) => mount.files.contains(&below),
        None => path.is_file(),
    }
}

pub fn is_dir(path: impl AsRef<Path>) -> bool {
    let path = path.as_ref();
    match mounted(path) {
        Some((mount, below)) => mount.has_folder(&below),
        None => path.is_dir(),
    }
}

pub fn exists(path: impl AsRef<Path>) -> bool {
    let path = path.as_ref();
    match mounted(path) {
        Some((mount, below)) => mount.files.contains(&below) || mount.has_folder(&below),
        None => path.exists(),
    }
}

/// When a file was last changed and how long it is, to notice that it changed.
/// `None` if it is not there. A mounted file has the time zero and no length,
/// and never changes.
pub fn stamp(path: impl AsRef<Path>) -> Option<(Option<SystemTime>, u64)> {
    let path = path.as_ref();
    match mounted(path) {
        Some((mount, below)) => mount
            .files
            .contains(&below)
            .then_some((Some(SystemTime::UNIX_EPOCH), 0)),
        None => {
            let data = std::fs::metadata(path).ok()?;
            Some((data.modified().ok(), data.len()))
        }
    }
}

/// When a file was last changed. `None` if it is not there.
pub fn modified(path: impl AsRef<Path>) -> Option<SystemTime> {
    stamp(path)?.0
}

/// What is directly in a folder: each path, and whether it is a folder. In no
/// order for a folder of the disk, sorted for a mounted one.
pub fn read_dir(folder: impl AsRef<Path>) -> io::Result<Vec<(PathBuf, bool)>> {
    let folder = folder.as_ref();
    let Some((mount, below)) = mounted(folder) else {
        let mut found = Vec::new();
        for entry in std::fs::read_dir(folder)? {
            let entry = entry?;
            // A link to a folder is not one: following it could lead back here.
            found.push((entry.path(), entry.file_type()?.is_dir()));
        }
        return Ok(found);
    };
    if !mount.has_folder(&below) {
        return Err(not_found(folder));
    }
    let begin = if below.is_empty() {
        String::new()
    } else {
        format!("{below}/")
    };
    let mut found: Vec<(PathBuf, bool)> = Vec::new();
    let inside = mount.files.range(begin.clone()..);
    for file in inside.take_while(|file| file.starts_with(&begin)) {
        let rest = &file[begin.len()..];
        let (name, is_folder) = match rest.split_once('/') {
            Some((name, _)) => (name, true),
            None => (rest, false),
        };
        let path = folder.join(name);
        if found.last().is_none_or(|(last, _)| *last != path) {
            found.push((path, is_folder));
        }
    }
    found.sort();
    Ok(found)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_mounted_folder_is_read_and_listed_like_one() {
        let root = PathBuf::from("no/such/place/data");
        let files = [
            "game.toml",
            "maps/town.map",
            "maps/parts/a.json",
            "maps.txt",
        ];
        let read: Read = Arc::new(|path| Ok(path.as_bytes().to_vec()));
        mount(&root, files.map(str::to_owned), read);

        assert_eq!(read_to_string(root.join("game.toml")).unwrap(), "game.toml");
        assert_eq!(
            super::read(root.join("maps").join("town.map")).unwrap(),
            b"maps/town.map"
        );
        let missing = super::read(root.join("maps/none.map")).unwrap_err();
        assert_eq!(missing.kind(), io::ErrorKind::NotFound);
        assert!(is_file(root.join("maps/town.map")) && !is_dir(root.join("maps/town.map")));
        assert!(is_dir(root.join("maps")) && is_dir(root.join("maps/parts")) && is_dir(&root));
        assert!(!exists(root.join("map")) && exists(root.join("maps.txt")));
        assert_eq!(
            modified(root.join("game.toml")),
            Some(SystemTime::UNIX_EPOCH)
        );
        assert_eq!(stamp(root.join("none")), None);
        assert!(is_mounted(&root.join("anything")) && !is_mounted(Path::new("no/such/place")));

        let names = |folder: &Path| -> Vec<(String, bool)> {
            let listed = read_dir(folder).unwrap();
            let name = |path: &PathBuf| path.file_name().unwrap().to_string_lossy().into_owned();
            listed
                .iter()
                .map(|(path, folder)| (name(path), *folder))
                .collect()
        };
        let top = names(&root);
        let expected = [("game.toml", false), ("maps", true), ("maps.txt", false)];
        assert_eq!(
            top,
            expected.map(|(name, folder)| (name.to_owned(), folder))
        );
        assert_eq!(
            names(&root.join("maps")),
            [("parts".to_owned(), true), ("town.map".to_owned(), false)]
        );
        assert!(read_dir(root.join("none")).is_err());

        unmount(&root);
        assert!(!is_mounted(&root.join("game.toml")) && !exists(root.join("game.toml")));
    }

    #[test]
    fn what_is_not_mounted_comes_from_the_disk() {
        let folder = std::env::temp_dir().join(format!("mmo-vfs-{}", std::process::id()));
        std::fs::create_dir_all(folder.join("in")).unwrap();
        std::fs::write(folder.join("in/a.txt"), "a").unwrap();
        assert_eq!(read_to_string(folder.join("in/a.txt")).unwrap(), "a");
        assert!(is_dir(folder.join("in")) && is_file(folder.join("in/a.txt")));
        assert_eq!(stamp(folder.join("in/a.txt")).unwrap().1, 1);
        assert_eq!(read_dir(&folder).unwrap(), [(folder.join("in"), true)]);
        std::fs::remove_dir_all(folder).unwrap();
    }
}
