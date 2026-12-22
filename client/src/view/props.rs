//! The models and textures the world is built from. Loaded once and shared by
//! all maps, so that walking through a portal does not read them again.

use std::fs::File;
use std::io::BufReader;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use anyhow::{bail, Context as _};
use engine::{Context, Grass, Mesh, TextureData, Vec3};

use super::grass;
use super::surface::Surfaces;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Prop {
    House,
    HouseStone,
    HouseThatched,
    Well,
    Conifer,
    Broadleaf,
    Oak,
    OakTrunk,
    OakCrown,
    Rock,
    RockFlat,
    RockTall,
    Bush,
    GrassTuft,
    GrassTall,
    FlowersRed,
    FlowersBlue,
    Fence,
    MarketStall,
    Barrel,
    Crate,
    LampPost,
    Signpost,
    HayBale,
}

impl Prop {
    pub const ALL: [Self; 24] = [
        Self::House,
        Self::HouseStone,
        Self::HouseThatched,
        Self::Well,
        Self::Conifer,
        Self::Broadleaf,
        Self::Oak,
        Self::OakTrunk,
        Self::OakCrown,
        Self::Rock,
        Self::RockFlat,
        Self::RockTall,
        Self::Bush,
        Self::GrassTuft,
        Self::GrassTall,
        Self::FlowersRed,
        Self::FlowersBlue,
        Self::Fence,
        Self::MarketStall,
        Self::Barrel,
        Self::Crate,
        Self::LampPost,
        Self::Signpost,
        Self::HayBale,
    ];

    pub fn path(self, assets: &Path) -> PathBuf {
        assets.join("models").join(format!("{}.gltf", self.name()))
    }

    /// Name of the model file without its ending.
    pub fn name(self) -> &'static str {
        match self {
            Self::House => "house",
            Self::HouseStone => "house_stone",
            Self::HouseThatched => "house_thatched",
            Self::Well => "well",
            Self::Conifer => "tree_conifer",
            Self::Broadleaf => "tree",
            Self::Oak => "tree_oak",
            Self::OakTrunk => "tree_oak_trunk",
            Self::OakCrown => "tree_oak_crown",
            Self::Rock => "rock",
            Self::RockFlat => "rock_flat",
            Self::RockTall => "rock_tall",
            Self::Bush => "bush",
            Self::GrassTuft => "grass_tuft",
            Self::GrassTall => "grass_tall",
            Self::FlowersRed => "flowers_red",
            Self::FlowersBlue => "flowers_blue",
            Self::Fence => "fence",
            Self::MarketStall => "market_stall",
            Self::Barrel => "barrel",
            Self::Crate => "crate",
            Self::LampPost => "lamp_post",
            Self::Signpost => "signpost",
            Self::HayBale => "hay_bale",
        }
    }
}

pub struct Props {
    /// In the order of [`Prop::ALL`].
    meshes: Vec<Mesh>,
    pub textures: Textures,
    pub surfaces: Surfaces,
    pub grass: Grass,
}

/// Textures of what the client builds itself.
pub struct Textures {
    pub grass: Arc<TextureData>,
    pub dirt: Arc<TextureData>,
    pub cobble: Arc<TextureData>,
    /// Masonry; one repetition is 2 m.
    pub stone: Arc<TextureData>,
    /// The surface of one stone; one repetition is 1.2 m.
    pub plain_stone: Arc<TextureData>,
}

impl Textures {
    pub const FILES: [&str; 5] = [
        "ground_grass.png",
        "ground_dirt.png",
        "ground_cobble.png",
        "prop_stone_wall.png",
        "prop_stone_plain.png",
    ];

    pub fn load(assets: &Path) -> anyhow::Result<Self> {
        let read = |name: &str| read_png(&assets.join("models/textures").join(name));
        let [grass, dirt, cobble, stone, plain_stone] = Self::FILES;
        Ok(Self {
            grass: read(grass)?,
            dirt: read(dirt)?,
            cobble: read(cobble)?,
            stone: read(stone)?,
            plain_stone: read(plain_stone)?,
        })
    }

    /// In the order of [`Self::FILES`].
    pub fn all(&self) -> [&Arc<TextureData>; Self::FILES.len()] {
        [
            &self.grass,
            &self.dirt,
            &self.cobble,
            &self.stone,
            &self.plain_stone,
        ]
    }
}

impl Props {
    pub fn load(ctx: &Context, assets: &Path) -> anyhow::Result<Self> {
        let model = |prop: Prop| ctx.load_model(prop.path(assets));
        let textures = Textures::load(assets)?;
        Ok(Self {
            meshes: Prop::ALL.into_iter().map(model).collect::<Result<_, _>>()?,
            grass: ctx.create_grass(&grass::style(&textures))?,
            textures,
            surfaces: Surfaces::load(assets),
        })
    }

    pub fn mesh(&self, prop: Prop) -> &Mesh {
        &self.meshes[prop as usize]
    }

    pub fn bounds(&self, prop: Prop) -> (Vec3, Vec3) {
        self.mesh(prop).bounds()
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
        Ok(TextureData::new(info.width, info.height, pixels)?)
    };
    let texture = read().with_context(|| format!("cannot read {}", path.display()))?;
    Ok(Arc::new(texture))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_list_is_complete_and_the_files_exist() {
        let assets = Path::new(env!("CARGO_MANIFEST_DIR")).join("../assets");
        for (i, prop) in Prop::ALL.into_iter().enumerate() {
            assert_eq!(prop as usize, i, "{prop:?}");
            let file = prop.path(&assets);
            assert!(file.is_file(), "{}", file.display());
        }
    }

    #[test]
    fn ground_textures_are_readable() {
        let textures = Path::new(env!("CARGO_MANIFEST_DIR")).join("../assets/models/textures");
        let grass = read_png(&textures.join("ground_grass.png")).unwrap();
        assert_eq!(grass.size(), (1024, 1024));
        assert!(read_png(&textures.join("no such file.png")).is_err());
    }
}
