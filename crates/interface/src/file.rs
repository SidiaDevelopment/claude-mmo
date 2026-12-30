//! A screen in a file, read again whenever the file changes: what the editor
//! saves shows in the running game at once.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant, SystemTime};

use crate::component::Components;
use crate::screen::Screen;

/// How often the file is looked at.
const INTERVAL: Duration = Duration::from_millis(400);

pub struct ScreenFile {
    path: Option<PathBuf>,
    /// As it is in the file.
    stored: Screen,
    /// With the elements of its components in its instances: what is drawn.
    screen: Arc<Screen>,
    components: Components,
    changed: Option<SystemTime>,
    looked: Instant,
    /// Why the file could not be read the last time, if so.
    unread: Option<String>,
    /// Why the file or a part of it cannot be used, if so: also a component that is
    /// missing.
    pub problem: Option<String>,
}

impl ScreenFile {
    /// `path` is the file if there is one; without it, or as long as it
    /// cannot be read, the screen is `built_in`.
    pub fn open(path: Option<PathBuf>, built_in: Screen) -> Self {
        let mut file = Self {
            path,
            screen: Arc::new(built_in.clone()),
            components: Components::located(),
            stored: built_in,
            changed: None,
            looked: Instant::now(),
            unread: None,
            problem: None,
        };
        file.read();
        file.expand();
        file
    }

    /// The screen with its components, as it is drawn.
    pub fn screen(&self) -> &Screen {
        &self.screen
    }

    /// The same, to keep for a frame without a copy.
    pub fn shared(&self) -> Arc<Screen> {
        self.screen.clone()
    }

    /// Looks for the components in this folder instead of that of the game.
    pub fn with_components(mut self, folder: Option<PathBuf>) -> Self {
        self.components = Components::new(folder);
        self.expand();
        self
    }

    fn expand(&mut self) {
        self.screen = Arc::new(self.components.expand(&self.stored));
        let missing = || self.components.missing_in(&self.stored).into_iter().next();
        self.problem = self.unread.clone().or_else(missing);
    }

    /// Reads the file again if it has changed. Cheap; call every frame.
    pub fn refresh(&mut self) {
        if self.looked.elapsed() < INTERVAL {
            return;
        }
        self.looked = Instant::now();
        // A changed component updates what is made of it.
        let mut again = self.components.refresh();
        if let Some(path) = &self.path {
            let changed = vfs::modified(path);
            if changed.is_some() && changed != self.changed {
                self.read();
                again = true;
            }
        }
        if again {
            self.expand();
        }
    }

    fn read(&mut self) {
        let Some(path) = &self.path else {
            return;
        };
        self.changed = vfs::modified(path);
        self.unread = match load(path) {
            Ok(screen) => {
                self.stored = screen;
                None
            }
            Err(problem) => Some(problem),
        };
    }
}

/// Reads a screen and refuses one that is not sound.
pub fn load(path: &Path) -> Result<Screen, String> {
    let text = vfs::read_to_string(path)
        .map_err(|error| format!("cannot read {}: {error}", path.display()))?;
    let screen = Screen::parse(&text)
        .map_err(|error| format!("{} is not a screen: {error}", path.display()))?;
    match screen.problems().first() {
        Some(problem) => Err(format!("{}: {problem}", path.display())),
        None => Ok(screen),
    }
}

/// Folders that are somewhere else than [`locate`] would look, by the path they are
/// asked for with.
static ELSEWHERE: Mutex<Vec<(String, PathBuf)>> = Mutex::new(Vec::new());

/// From now on `relative` and what is below it is looked for in `folder`: for a game
/// that was told where its assets are, or whose files are read from bundles.
pub fn stand_for(relative: &str, folder: PathBuf) {
    let mut elsewhere = ELSEWHERE.lock().unwrap_or_else(PoisonError::into_inner);
    elsewhere.retain(|(known, _)| known != relative);
    elsewhere.push((relative.to_owned(), folder));
}

/// Finds a file or folder of the game: in the working directory, next to the
/// program or up to three folders above it.
pub fn locate(relative: &str) -> Option<PathBuf> {
    let elsewhere = ELSEWHERE.lock().unwrap_or_else(PoisonError::into_inner);
    for (known, folder) in elsewhere.iter() {
        let below = relative.strip_prefix(known.as_str());
        let below = below.filter(|rest| rest.is_empty() || rest.starts_with('/'));
        if let Some(rest) = below {
            let file = folder.join(rest.trim_start_matches('/'));
            return vfs::exists(&file).then_some(file);
        }
    }
    drop(elsewhere);
    let mut candidates = vec![PathBuf::from(relative)];
    if let Ok(exe) = std::env::current_exe() {
        candidates.extend(exe.ancestors().skip(1).take(4).map(|d| d.join(relative)));
    }
    candidates.into_iter().find(|c| vfs::exists(c))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hud;

    #[test]
    fn a_saved_file_is_read_again() {
        let folder = std::env::temp_dir().join(format!("mmo-screen-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let path = folder.join("hud.json");
        let mut screen = hud::built_in();
        std::fs::write(&path, screen.to_text()).unwrap();
        let mut file = ScreenFile::open(Some(path.clone()), hud::built_in());
        assert_eq!(file.screen(), &Components::located().expand(&screen));

        screen.find_mut("own").unwrap().offset = [300.0, 200.0];
        std::thread::sleep(INTERVAL + Duration::from_millis(100));
        std::fs::write(&path, screen.to_text()).unwrap();
        file.refresh();
        assert_eq!(file.screen().find("own").unwrap().offset, [300.0, 200.0]);

        // A broken file keeps the last good screen and says why.
        std::thread::sleep(INTERVAL + Duration::from_millis(100));
        std::fs::write(&path, "{").unwrap();
        file.refresh();
        assert_eq!(file.screen(), &Components::located().expand(&screen));
        assert!(file.problem.is_some());
        std::fs::remove_dir_all(&folder).unwrap();
    }
}
