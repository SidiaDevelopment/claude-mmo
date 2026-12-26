//! Notices files under `assets` that change while the client runs, and says
//! what has to be loaded again because of them. For whoever makes assets and
//! looks at them in the running game: players do not need it, so it is off
//! unless the client is started with `--watch` or `MMO_WATCH=1`.
//!
//! A thread of its own looks at the folder a few times a second, the same way
//! `crates/vfx` looks at its effects: by the time and the size of each file.
//! What changes in a burst (a tool that writes several files) is handed over
//! once, when the folder has been quiet for one look.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Component, Path, PathBuf};
use std::sync::mpsc::{self, Receiver};
use std::sync::{Arc, Weak};
use std::time::{Duration, SystemTime};

use super::files::Reader;

/// How often the folder is looked at. A change is handed over at the first
/// look after it that finds nothing new: after 0.25 to 0.5 seconds.
const INTERVAL: Duration = Duration::from_millis(250);

/// What a file was like when it was seen: it has changed when this differs.
type Stamp = (Option<SystemTime>, u64);
/// By the path under `assets`.
type Seen = BTreeMap<String, Stamp>;

/// The path of a file under `root` as the assets are named: with `/`, and
/// without `.` and `..`. `None` for a file that is not below it.
pub fn below(root: &Path, file: &Path) -> Option<String> {
    let mut parts: Vec<String> = Vec::new();
    for part in file.strip_prefix(root).ok()?.components() {
        match part {
            Component::Normal(name) => parts.push(name.to_string_lossy().into_owned()),
            Component::CurDir => {}
            Component::ParentDir => {
                parts.pop()?;
            }
            Component::RootDir | Component::Prefix(_) => return None,
        }
    }
    Some(parts.join("/"))
}

/// Every file below a folder as it is now.
fn look(root: &Path) -> Seen {
    let mut seen = Seen::new();
    let mut folders = vec![root.to_owned()];
    while let Some(folder) = folders.pop() {
        for entry in std::fs::read_dir(&folder).into_iter().flatten().flatten() {
            let Ok(data) = entry.metadata() else {
                continue;
            };
            if data.is_dir() {
                folders.push(entry.path());
            } else if let Some(asset) = below(root, &entry.path()) {
                seen.insert(asset, (data.modified().ok(), data.len()));
            }
        }
    }
    seen
}

/// The files that are new, gone or not as they were.
fn differing(before: &Seen, now: &Seen) -> BTreeSet<String> {
    let changed = now
        .iter()
        .filter(|(file, stamp)| before.get(*file) != Some(stamp));
    let gone = before.iter().filter(|(file, _)| !now.contains_key(*file));
    changed.chain(gone).map(|(file, _)| file.clone()).collect()
}

/// Changes that are kept back until nothing new comes.
#[derive(Default)]
struct Burst(BTreeSet<String>);

impl Burst {
    /// `changed`: what one look found. Returns everything since the last
    /// time, once a look has found nothing.
    fn after(&mut self, changed: BTreeSet<String>) -> Option<Vec<String>> {
        if changed.is_empty() && !self.0.is_empty() {
            return Some(std::mem::take(&mut self.0).into_iter().collect());
        }
        self.0.extend(changed);
        None
    }
}

/// Looks at the folder for as long as it lives.
pub struct Watch {
    changes: Receiver<Vec<String>>,
    /// The thread ends when this is gone.
    _alive: Arc<()>,
}

impl Watch {
    pub fn start(root: PathBuf) -> Self {
        let (found, changes) = mpsc::channel();
        let alive = Arc::new(());
        let wanted: Weak<()> = Arc::downgrade(&alive);
        let watch = move || {
            let mut seen = look(&root);
            let mut burst = Burst::default();
            while wanted.strong_count() > 0 {
                std::thread::sleep(INTERVAL);
                let now = look(&root);
                let changed = differing(&seen, &now);
                seen = now;
                if let Some(files) = burst.after(changed) {
                    if found.send(files).is_err() {
                        return;
                    }
                }
            }
        };
        // Without the thread nothing is loaded again, and that is all.
        if let Err(error) = std::thread::Builder::new()
            .name("watch".into())
            .spawn(watch)
        {
            tracing::warn!("cannot watch the assets: {error}");
        }
        Self {
            changes,
            _alive: alive,
        }
    }

    /// The files that have changed since the last call, by their paths under
    /// `assets`. Empty nearly always.
    pub fn changed(&self) -> Vec<String> {
        let mut all = BTreeSet::new();
        while let Ok(files) = self.changes.try_recv() {
            all.extend(files);
        }
        all.into_iter().collect()
    }
}

fn is_model(asset: &str) -> bool {
    asset.ends_with(".glb") || asset.ends_with(".gltf")
}

/// What changed in the folder at one time, and what of the files in use has
/// to be read again because of it.
#[derive(Debug, Default, Clone, PartialEq)]
pub struct Changed {
    /// As they were seen: also `.meta` files and `import.json`.
    files: BTreeSet<String>,
    /// The files in use that are not what was loaded any more.
    stale: BTreeSet<String>,
    /// How many models with a skeleton were loaded again behind their handles.
    figures: usize,
}

impl Changed {
    /// `in_use`: the files that somebody has read. `broken`: pictures that
    /// cannot be read as they are now; a model that names one is not read
    /// again, whatever changed, or it would lose the picture it has.
    /// `pictures`: the pictures a model names, by their paths under `assets`.
    pub(super) fn of(
        files: Vec<String>,
        in_use: &[String],
        broken: &BTreeSet<String>,
        mut pictures: impl FnMut(&str) -> Vec<String>,
    ) -> Self {
        let mut changed = Self {
            files: files.into_iter().collect(),
            ..Self::default()
        };
        for file in in_use {
            let named = if is_model(file) {
                pictures(file)
            } else {
                Vec::new()
            };
            if named.iter().any(|picture| broken.contains(picture)) {
                continue;
            }
            if changed.file(file) || named.iter().any(|p| changed.file(p)) {
                changed.stale.insert(file.clone());
            }
        }
        changed
    }

    /// Whether this file is another one now, or is imported in another way:
    /// it changed itself, or its `.meta`, or an `import.json` above it.
    pub fn file(&self, asset: &str) -> bool {
        if self.files.contains(asset) || self.files.contains(&format!("{asset}.meta")) {
            return true;
        }
        let mut folder = asset;
        loop {
            folder = folder.rsplit_once('/').map_or("", |(above, _)| above);
            let table = match folder {
                "" => engine::import::FOLDERS.to_owned(),
                folder => format!("{folder}/{}", engine::import::FOLDERS),
            };
            if self.files.contains(&table) {
                return true;
            }
            if folder.is_empty() {
                return false;
            }
        }
    }

    /// Whether a file in use has to be read again: it changed, or it is a
    /// model and one of its pictures did.
    pub fn stale(&self, asset: &str) -> bool {
        self.stale.contains(asset)
    }

    /// What of the files that this reader has read has to be read again.
    pub fn of_reader(&self, reader: &Reader) -> Vec<String> {
        let read = reader.files_read().into_iter();
        read.filter(|file| self.stale(file)).collect()
    }

    /// Whether what was made with this reader is out of date.
    pub fn touches(&self, reader: &Reader) -> bool {
        !self.of_reader(reader).is_empty()
    }

    /// How many models with a skeleton are others now: whoever animates one
    /// has to begin again.
    pub fn figures(&self) -> usize {
        self.figures
    }

    pub(super) fn set_figures(&mut self, figures: usize) {
        self.figures = figures;
    }

    /// For the log.
    pub fn summary(&self) -> String {
        let files: Vec<&str> = self.files.iter().map(String::as_str).collect();
        format!(
            "{} ({} files in use read again)",
            files.join(", "),
            self.stale.len()
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn folder(name: &str) -> PathBuf {
        let folder = std::env::temp_dir().join(format!("mmo-watch-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&folder);
        std::fs::create_dir_all(folder.join("models/textures")).unwrap();
        folder
    }

    fn set(files: &[&str]) -> BTreeSet<String> {
        files.iter().map(|file| (*file).to_owned()).collect()
    }

    #[test]
    fn paths_are_named_as_the_assets_are() {
        let root = Path::new("some/assets");
        let below = |file: &str| below(root, Path::new(file));
        assert_eq!(below("some/assets/models/a.glb").unwrap(), "models/a.glb");
        assert_eq!(
            below("some/assets/models/./x/../textures/a.png").unwrap(),
            "models/textures/a.png"
        );
        assert_eq!(below("some/assets\\models\\a.glb").unwrap(), "models/a.glb");
        assert_eq!(below("some/other/a.glb"), None);
        assert_eq!(below("some/assets/../other/a.glb"), None);
    }

    #[test]
    fn new_changed_and_removed_files_are_found() {
        let root = folder("look");
        let write = |file: &str, text: &str| std::fs::write(root.join(file), text).unwrap();
        write("models/a.glb", "one");
        write("models/textures/a.png", "picture");
        write("import.json", "{}");
        let before = look(&root);
        let names: Vec<&str> = before.keys().map(String::as_str).collect();
        assert_eq!(
            names,
            ["import.json", "models/a.glb", "models/textures/a.png"]
        );
        assert!(differing(&before, &look(&root)).is_empty());

        // Another size is enough: the time of a file is not always exact.
        write("models/a.glb", "another");
        write("models/b.glb", "new");
        std::fs::remove_file(root.join("import.json")).unwrap();
        let changed = differing(&before, &look(&root));
        assert_eq!(
            changed,
            set(&["import.json", "models/a.glb", "models/b.glb"])
        );
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn a_burst_is_handed_over_once_when_it_is_quiet() {
        let mut burst = Burst::default();
        assert_eq!(burst.after(set(&[])), None);
        assert_eq!(burst.after(set(&["a.png"])), None);
        assert_eq!(burst.after(set(&["b.png", "a.png"])), None);
        let all = burst.after(set(&[])).unwrap();
        assert_eq!(all, ["a.png", "b.png"]);
        assert_eq!(burst.after(set(&[])), None);
    }

    #[test]
    fn the_watch_tells_of_a_file_that_was_written() {
        let root = folder("watch");
        std::fs::write(root.join("models/a.glb"), "one").unwrap();
        let watch = Watch::start(root.clone());
        assert!(watch.changed().is_empty());
        // The first look is taken on the thread.
        std::thread::sleep(INTERVAL);
        std::fs::write(root.join("models/a.glb"), "another").unwrap();
        std::fs::write(root.join("models/a.glb.meta"), "{}").unwrap();
        let mut changed = Vec::new();
        for _ in 0..40 {
            std::thread::sleep(INTERVAL / 2);
            changed.extend(watch.changed());
            if !changed.is_empty() {
                break;
            }
        }
        assert_eq!(changed, ["models/a.glb", "models/a.glb.meta"]);
        drop(watch);
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn what_is_read_again_follows_from_what_changed() {
        let in_use: Vec<String> = [
            "models/barrel.glb",
            "models/house.glb",
            "models/textures/ground_grass.png",
            "sounds/hit.wav",
            "ui/hud.json",
        ]
        .map(str::to_owned)
        .into();
        let pictures = |model: &str| match model {
            "models/barrel.glb" => vec!["models/textures/wood.png".to_owned()],
            "models/house.glb" => vec!["models/textures/wall.png".to_owned()],
            _ => unreachable!("{model} is no model"),
        };
        let stale_with = |files: &[&str], broken: &[&str]| {
            let files = files.iter().map(|file| (*file).to_owned()).collect();
            let changed = Changed::of(files, &in_use, &set(broken), pictures);
            changed.stale.into_iter().collect::<Vec<_>>()
        };
        let stale = |files: &[&str]| stale_with(files, &[]);
        // A file itself, and nothing else.
        assert_eq!(stale(&["sounds/hit.wav"]), ["sounds/hit.wav"]);
        assert!(stale(&["models/unused.glb", "sounds/other.wav"]).is_empty());
        // A picture: the models that are painted with it.
        assert_eq!(stale(&["models/textures/wood.png"]), ["models/barrel.glb"]);
        // How a file is imported: as if it had changed.
        assert_eq!(stale(&["sounds/hit.wav.meta"]), ["sounds/hit.wav"]);
        assert_eq!(
            stale(&["models/textures/wall.png.meta"]),
            ["models/house.glb"]
        );
        // What a folder says: everything in it and below it.
        assert_eq!(
            stale(&["models/import.json"]),
            [
                "models/barrel.glb",
                "models/house.glb",
                "models/textures/ground_grass.png"
            ]
        );
        assert_eq!(stale(&["import.json"]), in_use);
        assert!(stale(&["vfx/import.json"]).is_empty());
        // A model keeps what it has while one of its pictures cannot be read.
        assert_eq!(
            stale_with(
                &["models/barrel.glb", "models/house.glb"],
                &["models/textures/wood.png"]
            ),
            ["models/house.glb"]
        );
    }

    #[test]
    fn a_reader_is_touched_by_what_it_read() {
        use crate::game::testing;
        let (one, two) = (testing::reader(), testing::reader());
        one.shape("models/barrel.glb").unwrap();
        two.picture("models/textures/ground_grass.png").unwrap();
        let in_use = ["models/barrel.glb".to_owned()];
        let none = BTreeSet::new();
        let changed = Changed::of(vec!["models/barrel.glb".into()], &in_use, &none, |_| {
            Vec::new()
        });
        assert!(changed.touches(&one) && !changed.touches(&two));
        assert_eq!(changed.of_reader(&one), ["models/barrel.glb"]);
        assert!(changed.file("models/barrel.glb") && !changed.file("models/loot.glb"));
    }
}
