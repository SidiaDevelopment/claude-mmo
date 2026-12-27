//! The models and textures of what follows from rules on every map: trees, plants, the
//! ground. Loaded once and shared by all maps, so that walking through a portal does not
//! read them again.

use std::sync::{Arc, PoisonError, RwLock};

use assets::{Files, Maker, Reader};
use engine::{Grass, Mesh, MeshData, ModelError, Sway, TextureData};

use super::grass;
use super::parallel::{joined, side_by_side};
use super::surface::Surfaces;
use super::things::Models;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Prop {
    Conifer,
    Broadleaf,
    Oak,
    Rock,
    RockFlat,
    RockTall,
    Bush,
    GrassTuft,
    GrassTall,
    FlowersRed,
    FlowersBlue,
    Fence,
}

impl Prop {
    pub const ALL: [Self; 12] = [
        Self::Conifer,
        Self::Broadleaf,
        Self::Oak,
        Self::Rock,
        Self::RockFlat,
        Self::RockTall,
        Self::Bush,
        Self::GrassTuft,
        Self::GrassTall,
        Self::FlowersRed,
        Self::FlowersBlue,
        Self::Fence,
    ];

    /// Its model, below `assets`.
    pub fn file(self) -> String {
        format!("models/{}.glb", self.name())
    }

    /// Name of the model file without its ending.
    pub fn name(self) -> &'static str {
        match self {
            Self::Conifer => "tree_conifer",
            Self::Broadleaf => "tree",
            Self::Oak => "tree_oak",
            Self::Rock => "rock",
            Self::RockFlat => "rock_flat",
            Self::RockTall => "rock_tall",
            Self::Bush => "bush",
            Self::GrassTuft => "grass_tuft",
            Self::GrassTall => "grass_tall",
            Self::FlowersRed => "flowers_red",
            Self::FlowersBlue => "flowers_blue",
            Self::Fence => "fence",
        }
    }

    /// How a plant moves in the wind. Trunks stand still, also those in one
    /// model with their crown.
    fn sway(self) -> Option<Sway> {
        let (strength, flutter) = match self {
            Self::GrassTuft | Self::GrassTall | Self::FlowersRed | Self::FlowersBlue => (0.5, 0.01),
            Self::Bush => (0.25, 0.015),
            Self::Broadleaf | Self::Oak => (0.12, 0.02),
            Self::Conifer => (0.08, 0.015),
            _ => return None,
        };
        Some(Sway {
            strength,
            flutter,
            ..Sway::default()
        })
    }
}

pub struct Props {
    /// In the order of [`Prop::ALL`].
    /// A model whose file changes is put here anew, and all maps draw the new one.
    meshes: RwLock<Vec<Mesh>>,
    pub textures: Textures,
    pub surfaces: Surfaces,
    pub grass: Grass,
    /// Of the things of all maps.
    pub models: Models,
    /// What all of this was made of.
    files: Reader,
    /// Where everything is read, for what only one map needs.
    all: Arc<Files>,
}

/// Textures of what the client builds itself.
pub struct Textures {
    pub grass: Arc<TextureData>,
    pub dirt: Arc<TextureData>,
    pub cobble: Arc<TextureData>,
}

impl Textures {
    pub const FILES: [&str; 3] = ["ground_grass.png", "ground_dirt.png", "ground_cobble.png"];

    pub fn load(files: &Reader) -> anyhow::Result<Self> {
        let read = |name: &&str| files.picture(&format!("models/textures/{name}"));
        let read: [_; Self::FILES.len()] = side_by_side(&Self::FILES, read)?
            .try_into()
            .map_err(|_| anyhow::anyhow!("a texture of the ground is missing"))?;
        let [grass, dirt, cobble] = read;
        Ok(Self {
            grass,
            dirt,
            cobble,
        })
    }

    /// In the order of [`Self::FILES`].
    pub fn all(&self) -> [&Arc<TextureData>; Self::FILES.len()] {
        [&self.grass, &self.dirt, &self.cobble]
    }
}

impl Props {
    pub fn load(gpu: &dyn Maker, all: &Arc<Files>) -> anyhow::Result<Self> {
        let files = Reader::new(all);
        let (shapes, textures, surfaces) = std::thread::scope(|scope| {
            let shapes = scope.spawn(|| side_by_side(&Prop::ALL, |prop| files.shape(&prop.file())));
            let surfaces = scope.spawn(|| Surfaces::load(&files));
            let textures = Textures::load(&files);
            (joined(shapes), textures, joined(surfaces))
        });
        let shapes = Prop::ALL.into_iter().zip(shapes?);
        let meshes = shapes.map(|(prop, shape)| upload(gpu, prop, &shape));
        let meshes = meshes.collect::<Result<_, ModelError>>()?;
        let textures = textures?;
        Ok(Self {
            meshes: RwLock::new(meshes),
            grass: gpu.create_grass(&grass::style(&textures))?,
            textures,
            surfaces,
            models: Models::default(),
            files,
            all: all.clone(),
        })
    }

    /// What all of this was made of.
    pub fn files(&self) -> &Reader {
        &self.files
    }

    /// For what only one map needs: who keeps it, keeps the files it read in use.
    pub fn reader(&self) -> Reader {
        Reader::new(&self.all)
    }

    pub fn mesh(&self, prop: Prop) -> Mesh {
        let meshes = self.meshes.read().unwrap_or_else(PoisonError::into_inner);
        meshes[prop as usize].clone()
    }

    /// Reads the models again whose files are `stale`, each by itself. Returns whether
    /// one was. A model that cannot be read stays as it is.
    pub fn reload(&self, gpu: &dyn Maker, stale: impl Fn(&str) -> bool) -> bool {
        let mut any = false;
        for prop in Prop::ALL.into_iter().filter(|prop| stale(&prop.file())) {
            match model(gpu, &self.files, prop) {
                Ok(mesh) => {
                    let mut meshes = self.meshes.write().unwrap_or_else(PoisonError::into_inner);
                    meshes[prop as usize] = mesh;
                    any = true;
                }
                Err(error) => tracing::warn!(file = prop.file(), %error, "kept the old one"),
            }
        }
        any
    }
}

fn model(gpu: &dyn Maker, files: &Reader, prop: Prop) -> Result<Mesh, ModelError> {
    upload(gpu, prop, &files.shape(&prop.file())?)
}

fn upload(gpu: &dyn Maker, prop: Prop, shape: &MeshData) -> Result<Mesh, ModelError> {
    let mesh = gpu.create_mesh(shape)?;
    Ok(match prop.sway() {
        Some(sway) => mesh.swaying(sway),
        None => mesh,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing;

    #[test]
    fn the_list_is_complete_and_the_files_exist() {
        let files = testing::reader();
        for (i, prop) in Prop::ALL.into_iter().enumerate() {
            assert_eq!(prop as usize, i, "{prop:?}");
            assert!(files.exists(&prop.file()), "{}", prop.file());
        }
    }

    #[test]
    fn ground_textures_are_readable() {
        let files = testing::reader();
        let grass = files.picture("models/textures/ground_grass.png").unwrap();
        assert_eq!(grass.size(), (1024, 1024));
        assert!(files.picture("models/textures/no such file.png").is_err());
    }
}
