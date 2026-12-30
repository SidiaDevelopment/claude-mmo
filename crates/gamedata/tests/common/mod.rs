//! Copies of the repository's data to make mistakes in.
#![allow(dead_code)] // Not every test uses all of it.

use std::path::{Path, PathBuf};

use gamedata::GameData;

pub fn repository_data() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../data")
}

/// A copy of the repository's data in a folder that is deleted afterwards.
pub struct Folder(pub PathBuf);

impl Folder {
    pub fn new(test: &str) -> Self {
        let name = format!("mmo-{test}-{}", std::process::id());
        let folder = std::env::temp_dir().join(name);
        copy(&repository_data(), &folder);
        // Not the large map: it repeats much of the others, and takes long to load.
        for ending in ["map", "ways", "height.png", "ground.png", "surface.png"] {
            std::fs::remove_file(folder.join(format!("maps/world.{ending}"))).unwrap();
        }
        let game = folder.join("game.toml");
        let text = std::fs::read_to_string(&game).unwrap();
        let text = text.replace("start_map = \"world\"", "start_map = \"town\"");
        std::fs::write(&game, text).unwrap();
        Self(folder)
    }

    /// What the loader says if one text in a file were another.
    pub fn error(&self, file: &str, old: &str, new: &str) -> String {
        let path = self.0.join(file);
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(text.contains(old), "{file}: {old}");
        std::fs::write(&path, text.replacen(old, new, 1)).unwrap();
        let error = GameData::load(&self.0).expect_err(new).to_string();
        std::fs::write(&path, text).unwrap();
        error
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

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}
