//! The models and textures of what follows from rules on every map: trees, plants, the
//! ground. Loaded once and shared by all maps, so that walking through a portal does not
//! read them again.

use std::fs::File;
use std::io::BufReader;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use anyhow::{bail, Context as _};
use engine::{load_gltf_sharing, Context, Grass, Mesh, ModelError, Pictures, Sway, TextureData};

use super::grass;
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

    pub fn path(self, assets: &Path) -> PathBuf {
        assets.join("models").join(format!("{}.gltf", self.name()))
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
    meshes: Vec<Mesh>,
    pub textures: Textures,
    pub surfaces: Surfaces,
    pub grass: Grass,
    /// Those of the models, for others that are painted with the same.
    pub pictures: Pictures,
    /// Of the things of all maps.
    pub models: Models,
    /// The folder with everything, for what only one map needs.
    pub assets: PathBuf,
}

/// Textures of what the client builds itself.
pub struct Textures {
    pub grass: Arc<TextureData>,
    pub dirt: Arc<TextureData>,
    pub cobble: Arc<TextureData>,
}

impl Textures {
    pub const FILES: [&str; 3] = ["ground_grass.png", "ground_dirt.png", "ground_cobble.png"];

    pub fn load(assets: &Path) -> anyhow::Result<Self> {
        let read = |name: &str| read_png(&assets.join("models/textures").join(name));
        let [grass, dirt, cobble] = Self::FILES;
        Ok(Self {
            grass: read(grass)?,
            dirt: read(dirt)?,
            cobble: read(cobble)?,
        })
    }

    /// In the order of [`Self::FILES`].
    pub fn all(&self) -> [&Arc<TextureData>; Self::FILES.len()] {
        [&self.grass, &self.dirt, &self.cobble]
    }
}

impl Props {
    pub fn load(ctx: &Context, assets: &Path) -> anyhow::Result<Self> {
        let pictures = Pictures::default();
        let model = |prop: Prop| {
            let mesh = ctx.create_mesh(&load_gltf_sharing(prop.path(assets), &pictures)?)?;
            Ok(match prop.sway() {
                Some(sway) => mesh.swaying(sway),
                None => mesh,
            })
        };
        let meshes = Prop::ALL.into_iter().map(model);
        let meshes = meshes.collect::<Result<_, ModelError>>()?;
        let textures = Textures::load(assets)?;
        Ok(Self {
            meshes,
            grass: ctx.create_grass(&grass::style(&textures))?,
            textures,
            surfaces: Surfaces::load(assets),
            pictures,
            models: Models::default(),
            assets: assets.to_owned(),
        })
    }

    pub fn mesh(&self, prop: Prop) -> &Mesh {
        &self.meshes[prop as usize]
    }
}

pub fn read_png(path: &Path) -> anyhow::Result<Arc<TextureData>> {
    let read = || -> anyhow::Result<TextureData> {
        let mut decoder = png::Decoder::new(BufReader::new(File::open(path)?));
        decoder.set_transformations(png::Transformations::normalize_to_color8());
        let mut reader = decoder.read_info()?;
        let size = reader.output_buffer_size().context("too large")?;
        let mut data = vec![0; size];
        let info = reader.next_frame(&mut data)?;
        data.truncate(info.buffer_size());
        let pixels = match info.color_type {
            png::ColorType::Rgba => data,
            png::ColorType::Rgb => {
                let pixels = data.as_chunks::<3>().0.iter();
                pixels.flat_map(|[r, g, b]| [*r, *g, *b, 255]).collect()
            }
            png::ColorType::Grayscale => data.iter().flat_map(|c| [*c, *c, *c, 255]).collect(),
            other => bail!("{other:?} instead of RGB or grey"),
        };
        Ok(TextureData::imported(
            info.width,
            info.height,
            pixels,
            path,
        )?)
    };
    let texture = read().with_context(|| format!("cannot read {}", path.display()))?;
    Ok(Arc::new(texture))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_list_is_complete_and_the_files_exist() {
        let assets = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets");
        for (i, prop) in Prop::ALL.into_iter().enumerate() {
            assert_eq!(prop as usize, i, "{prop:?}");
            let file = prop.path(&assets);
            assert!(file.is_file(), "{}", file.display());
        }
    }

    #[test]
    fn ground_textures_are_readable() {
        let textures = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets/models/textures");
        let grass = read_png(&textures.join("ground_grass.png")).unwrap();
        assert_eq!(grass.size(), (1024, 1024));
        assert!(read_png(&textures.join("no such file.png")).is_err());
    }
}
