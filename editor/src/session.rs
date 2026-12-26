//! What the editor remembers from one run to the next: the open files, and
//! how the window was laid out. It is in `.editor/session.json` beside the
//! assets, which is not checked in.

use std::path::{Path, PathBuf};

use serde_json::{json, Value};

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Session {
    /// The open files, from the folder above the assets, in the order of
    /// their tabs.
    pub tabs: Vec<String>,
    /// The file in front.
    pub current: Option<String>,
    pub show_project: bool,
    pub show_inspector: bool,
    /// How much of the left side the Project panel has.
    pub split: f32,
    /// How wide the left side is.
    pub left: f32,
    /// The size of the window, in pixels.
    pub size: Option<(u32, u32)>,
}

/// Where it is kept, for the game whose assets are in this folder.
pub fn file(assets: &Path) -> Option<PathBuf> {
    Some(assets.parent()?.join(".editor").join("session.json"))
}

impl Session {
    pub fn read(file: &Path) -> Option<Self> {
        let text = std::fs::read_to_string(file).ok()?;
        let value: Value = serde_json::from_str(&text).ok()?;
        let text = |v: &Value| v.as_str().map(str::to_owned);
        let tabs = value["tabs"].as_array()?.iter().filter_map(text).collect();
        let number = |name: &str, least: f64, most: f64| {
            let found = value[name].as_f64().filter(|n| (least..=most).contains(n));
            found.map(|n| n as f32)
        };
        let side = |index: usize| {
            let pixels = value["size"][index].as_u64()?;
            u32::try_from(pixels)
                .ok()
                .filter(|n| (360..=16_384).contains(n))
        };
        Some(Self {
            tabs,
            current: text(&value["current"]),
            show_project: value["show_project"].as_bool().unwrap_or(true),
            show_inspector: value["show_inspector"].as_bool().unwrap_or(true),
            split: number("split", 0.1, 0.9)?,
            left: number("left", 100.0, 2000.0)?,
            size: side(0).zip(side(1)),
        })
    }

    /// Errors are not told: the next run then starts as the first one did.
    pub fn write(&self, file: &Path) {
        let value = json!({
            "tabs": self.tabs,
            "current": self.current,
            "show_project": self.show_project,
            "show_inspector": self.show_inspector,
            "split": self.split,
            "left": self.left,
            "size": self.size.map(|(w, h)| [w, h]),
        });
        let Ok(text) = serde_json::to_string_pretty(&value) else {
            return;
        };
        if let Some(folder) = file.parent() {
            let _ = std::fs::create_dir_all(folder);
        }
        let _ = std::fs::write(file, text + "\n");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_is_written_is_read_again_and_nonsense_is_not_taken() {
        let folder = std::env::temp_dir().join(format!("mmo-session-{}", std::process::id()));
        let file = file(&folder.join("assets")).unwrap();
        let session = Session {
            tabs: vec![
                "assets/ui/hud.json".to_owned(),
                "assets/vfx/campfire.vfx".to_owned(),
            ],
            current: Some("assets/vfx/campfire.vfx".to_owned()),
            show_project: true,
            show_inspector: false,
            split: 0.5,
            left: 410.0,
            size: Some((2560, 1440)),
        };
        session.write(&file);
        assert_eq!(Session::read(&file), Some(session));
        std::fs::write(&file, "{\"tabs\": [], \"split\": 7, \"left\": 300}").unwrap();
        assert_eq!(Session::read(&file), None);
        std::fs::remove_dir_all(&folder).unwrap();
    }
}
