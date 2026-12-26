//! Play: the game in a window of its own beside the editor, without a
//! server, straight in the world.

use std::path::{Path, PathBuf};
use std::process::{Child, Command};

/// The game that Play started.
#[derive(Default)]
pub struct Play {
    game: Option<Child>,
}

/// The keys of the maps there are, sorted: the files `data/maps/<key>.toml`.
pub fn maps(base: &Path) -> Vec<String> {
    let files = std::fs::read_dir(base.join("data/maps"))
        .into_iter()
        .flatten();
    let mut maps: Vec<String> = files
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| path.extension().is_some_and(|e| e == "toml"))
        .filter_map(|path| Some(path.file_stem()?.to_str()?.to_owned()))
        // `town.people.toml` belongs to `town`.
        .filter(|name| !name.contains('.'))
        .collect();
    maps.sort();
    maps
}

/// What the game is started with.
fn arguments(base: &Path, map: Option<&str>) -> Vec<String> {
    let folder = |name: &str| base.join(name).display().to_string();
    let mut arguments = vec!["--play".to_owned()];
    arguments.extend(map.map(str::to_owned));
    arguments.extend(["--assets".to_owned(), folder("assets")]);
    arguments.extend(["--data".to_owned(), folder("data")]);
    // What is changed in the editor shows in the game.
    arguments.push("--watch".to_owned());
    arguments.extend(["--title".to_owned(), "MMO - Play".to_owned()]);
    arguments
}

/// The game's program: beside the editor's.
fn program() -> Result<PathBuf, String> {
    let editor = std::env::current_exe().map_err(|e| e.to_string())?;
    let name = format!("mmo-client{}", std::env::consts::EXE_SUFFIX);
    let game = editor.with_file_name(name);
    if game.is_file() {
        Ok(game)
    } else {
        Err(format!("{} is not built", game.display()))
    }
}

impl Play {
    /// Whether the game runs. Notices when its window was closed.
    pub fn running(&mut self) -> bool {
        let ended = |game: &mut Child| !matches!(game.try_wait(), Ok(None));
        if self.game.as_mut().is_some_and(ended) {
            self.game = None;
        }
        self.game.is_some()
    }

    /// Starts the game on a map, or where it begins; one that runs is
    /// stopped first.
    pub fn start(&mut self, base: &Path, map: Option<&str>) -> Result<(), String> {
        self.stop();
        let game = Command::new(program()?)
            .args(arguments(base, map))
            .current_dir(base)
            .spawn()
            .map_err(|e| format!("the game did not start: {e}"))?;
        self.game = Some(game);
        Ok(())
    }

    pub fn stop(&mut self) {
        if let Some(mut game) = self.game.take() {
            let _ = game.kill();
            let _ = game.wait();
        }
    }
}

impl Drop for Play {
    fn drop(&mut self) {
        self.stop();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_game_is_started_in_the_world_with_the_files_of_the_editor() {
        let base = Path::new("base");
        let with = arguments(base, Some("meadow"));
        assert_eq!(with[..2], ["--play", "meadow"]);
        assert!(with.contains(&base.join("assets").display().to_string()));
        assert!(with.contains(&"--watch".to_owned()));
        // Without a map the next argument is an option: the game begins where it does.
        assert_eq!(arguments(base, None)[..2], ["--play", "--assets"]);
    }

    #[test]
    fn the_maps_are_the_files_that_describe_one() {
        let base = std::env::temp_dir().join(format!("mmo-play-{}", std::process::id()));
        let folder = base.join("data/maps");
        std::fs::create_dir_all(&folder).unwrap();
        for name in [
            "town.toml",
            "town.people.toml",
            "meadow.toml",
            "town.height.png",
        ] {
            std::fs::write(folder.join(name), b"").unwrap();
        }
        assert_eq!(maps(&base), ["meadow", "town"]);
        std::fs::remove_dir_all(base).unwrap();
        assert!(Play::default().game.is_none() && !Play::default().running());
    }
}
