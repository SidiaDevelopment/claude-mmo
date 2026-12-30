//! Maps: one file `data/maps/<key>.map` says all about a map. `docs/maps.md` describes it.
//!
//! [`file`] is that file as it is written; [`edit`] changes it. [`resolve`] makes of it what
//! the game goes by: a [`MapDef`](crate::MapDef) with its [`Scene`], and the
//! [`People`](crate::People) of the map. [`place`] is the one place that works out what is
//! in the way.

pub mod bare;
mod check;
pub mod component;
pub mod days;
pub mod edit;
pub mod file;
pub mod groups;
pub mod inland;
pub mod look;
pub mod painted;
pub mod pictures;
pub mod place;
pub mod problem;
pub mod resolve;
mod text;
pub mod uses;
pub mod ways;

use std::path::{Path, PathBuf};
use std::sync::Arc;

use crate::{Heightfield, Obstacle, Terrain, TerrainConfig};
use component::Components;
use file::MapFile;
use inland::Inland;
use look::Look;
use painted::{Painted, Surface};
use place::Placed;
use ways::Ways;

/// Nothing may be farther from the middle of the world, in metres.
pub const FARTHEST: f32 = 4000.0;

/// All of a map that has no part in the rules of the game.
#[derive(Debug, Clone, Default)]
pub struct Scene {
    pub look: Look,
    /// Everything that stands there, also beyond the edge of the map.
    pub things: Vec<Placed>,
    /// The number of the thing that each obstacle of the map belongs to; None for walls.
    pub hard_of: Vec<Option<u32>>,
    /// What only the people of the map go around.
    pub soft: Vec<Obstacle>,
    pub waters: Vec<file::Water>,
    /// The same, to ask how deep it is somewhere.
    pub inland: Arc<Inland>,
    pub bridges: Vec<file::Bridge>,
    pub painted: Option<Arc<Painted>>,
}

pub fn is_key(key: &str) -> bool {
    let allowed = |c: char| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_';
    !key.is_empty() && key.chars().all(allowed)
}

fn read(path: &Path) -> Result<String, String> {
    vfs::read_to_string(path).map_err(|e| format!("cannot read {}: {e}", path.display()))
}

/// A picture that a map may have.
fn picture(path: &Path) -> Result<Option<Vec<u8>>, String> {
    match vfs::read(path) {
        Ok(bytes) => Ok(Some(bytes)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(format!("cannot read {}: {e}", path.display())),
    }
}

/// The files with this ending in a folder and the folders in it, by path.
fn files_below(folder: &Path, ending: &str) -> Result<Vec<PathBuf>, String> {
    let files = ids::asset::files(folder, ending);
    files.map_err(|e| format!("cannot read {}: {e}", folder.display()))
}

/// The files with this ending in a folder, by name. None if there is no such folder.
fn files(folder: &Path, ending: &str) -> Result<Vec<PathBuf>, String> {
    let entries = match vfs::read_dir(folder) {
        Ok(entries) => entries,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(format!("cannot read {}: {e}", folder.display())),
    };
    let paths = entries.into_iter().map(|(path, _)| path);
    let mut paths: Vec<PathBuf> = paths
        .filter(|p| p.extension().is_some_and(|x| x == ending))
        .collect();
    paths.sort();
    Ok(paths)
}

/// A map file with the pictures of its ground, as they are on the disk or in an editor.
#[derive(Debug, Clone)]
pub struct Draft {
    pub file: MapFile,
    pub terrain: Option<Arc<Terrain>>,
    pub painted: Option<Arc<Painted>>,
    /// As they were last written, perhaps for another state of the map.
    pub ways: Option<Ways>,
}

impl Draft {
    /// Without pictures and ways.
    pub fn new(file: MapFile) -> Self {
        Self {
            file,
            terrain: None,
            painted: None,
            ways: None,
        }
    }

    /// Reads the pictures again, after the file has changed what they mean.
    pub fn read_pictures(&mut self, folder: &Path, rules: &TerrainConfig) -> Result<(), String> {
        let key = &self.file.key;
        let named = |ending: &str| format!("{key}.{ending}.png");
        let Some(ground) = &self.file.terrain else {
            (self.terrain, self.painted) = (None, None);
            return Ok(());
        };
        let heights = |name: &str, png: &[u8]| {
            let range = [ground.low, ground.high];
            let heights = Heightfield::from_png(png, ground.min, ground.max, range);
            heights.map_err(|e| format!("{name}: {e}"))
        };
        if !ground.water.is_none_or(f32::is_finite) {
            return Err(format!("{key}.map: terrain: water must be a number"));
        }
        let name = named("height");
        let png = picture(&folder.join(&name))?;
        let png = png.ok_or_else(|| format!("{key}.map has a terrain, but there is no {name}"))?;
        let terrain = Terrain::new(heights(&name, &png)?, ground.water, rules);
        let (drawn, surface) = (named("ground"), named("surface"));
        let pictures = (
            picture(&folder.join(&drawn))?,
            picture(&folder.join(&surface))?,
        );
        self.painted = match pictures {
            (Some(ground), Some(cover)) => {
                let cover = Surface::from_png(&cover).map_err(|e| format!("{surface}: {e}"))?;
                let painted = Painted::new(heights(&drawn, &ground)?, cover);
                Some(Arc::new(painted.map_err(|e| format!("{key}.map: {e}"))?))
            }
            (None, None) => None,
            (Some(_), None) => return Err(format!("there is {drawn}, but no {surface}")),
            (None, Some(_)) => return Err(format!("there is {surface}, but no {drawn}")),
        };
        self.terrain = Some(Arc::new(terrain));
        Ok(())
    }
}

/// All that is in the folder `maps`.
#[derive(Debug, Clone)]
pub struct MapFiles {
    pub components: Arc<Components>,
    /// By file name.
    pub drafts: Vec<Draft>,
}

impl MapFiles {
    /// Reads maps, components and ways, but not the pictures yet. `folder`: `data/maps`.
    pub fn read(folder: &Path) -> Result<Self, String> {
        if let Some(old) = files(folder, "toml")?.first() {
            let name = old.file_name().unwrap_or_default().to_string_lossy();
            return Err(format!(
                "maps/{name}: maps are .map files; no .toml belongs here"
            ));
        }
        let components = Components::load(&folder.join(component::FOLDER))?;
        let drafts = files(folder, "map")?.into_iter().map(|path| {
            let name = path.file_name().unwrap_or_default().to_string_lossy();
            let file = MapFile::parse(&name, &read(&path)?)?;
            if name.strip_suffix(".map") != Some(&file.key) {
                let key = &file.key;
                return Err(format!("{name}: a map must be in a file named {key}.map"));
            }
            // One that cannot be read is as good as none: it is made again.
            let ways = read(&path.with_extension("ways")).ok();
            let ways = ways.map(|text| Ways::parse(&format!("{}.ways", file.key), &text));
            Ok(Draft {
                ways: ways.and_then(Result::ok),
                ..Draft::new(file)
            })
        });
        Ok(Self {
            components: Arc::new(components),
            drafts: drafts.collect::<Result<_, String>>()?,
        })
    }

    pub fn read_pictures(&mut self, folder: &Path, rules: &TerrainConfig) -> Result<(), String> {
        let mut drafts = self.drafts.iter_mut();
        drafts.try_for_each(|draft| draft.read_pictures(folder, rules))
    }
}
