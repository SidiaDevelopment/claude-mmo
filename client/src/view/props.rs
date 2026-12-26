//! The models and textures the world is built from. Loaded once and shared by
//! all maps, so that walking through a portal does not read them again.

use std::fs::File;
use std::io::BufReader;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use anyhow::{bail, Context as _};
use engine::{
    load_gltf_sharing, Context, Grass, Mesh, ModelError, Pictures, Sway, TextureData, Vec3,
};

use super::grass;
use super::lamps::{self, Glass};
use super::rain_cover::Shelters;
use super::smoke::chimney;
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

    /// How a plant moves in the wind. Trunks stand still, also those in one
    /// model with their crown.
    fn sway(self) -> Option<Sway> {
        let (strength, flutter) = match self {
            Self::GrassTuft | Self::GrassTall | Self::FlowersRed | Self::FlowersBlue => (0.5, 0.01),
            Self::Bush => (0.25, 0.015),
            Self::Broadleaf | Self::Oak | Self::OakCrown => (0.12, 0.02),
            Self::Conifer => (0.08, 0.015),
            _ => return None,
        };
        Some(Sway {
            strength,
            flutter,
            ..Sway::default()
        })
    }

    fn is_house(self) -> bool {
        matches!(self, Self::House | Self::HouseStone | Self::HouseThatched)
    }
}

pub struct Props {
    /// In the order of [`Prop::ALL`].
    meshes: Vec<Mesh>,
    /// Where smoke leaves each kind of house.
    chimneys: Vec<(Prop, Vec3)>,
    /// What glows of a model, which is not in its mesh.
    glasses: Vec<(Prop, Glass)>,
    /// The shape of what keeps the rain off.
    pub shelters: Shelters,
    pub textures: Textures,
    pub surfaces: Surfaces,
    pub grass: Grass,
    /// Those of the models, for others that are painted with the same.
    pub pictures: Pictures,
    /// The folder with everything, for what only one map needs.
    pub assets: PathBuf,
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
        let (mut chimneys, mut glasses) = (Vec::new(), Vec::new());
        let mut shelters = Shelters::default();
        let pictures = Pictures::default();
        let mut model = |prop: Prop| {
            let mut data = load_gltf_sharing(prop.path(assets), &pictures)?;
            let top = chimney(&data).filter(|_| prop.is_house());
            chimneys.extend(top.map(|top| (prop, top)));
            if let Some(glass) = lamps::split_glass(&mut data) {
                let mesh = ctx.create_mesh(&glass)?;
                let middle = lamps::middle(&glass);
                glasses.push((prop, Glass::new(mesh, middle, prop.is_house())));
            }
            shelters.add(prop, &data);
            let mesh = ctx.create_mesh(&data)?;
            Ok(prop
                .sway()
                .map_or_else(|| mesh.clone(), |s| mesh.swaying(s)))
        };
        let meshes = Prop::ALL.into_iter().map(&mut model);
        let meshes = meshes.collect::<Result<_, ModelError>>()?;
        let textures = Textures::load(assets)?;
        Ok(Self {
            meshes,
            chimneys,
            glasses,
            shelters,
            grass: ctx.create_grass(&grass::style(&textures))?,
            textures,
            surfaces: Surfaces::load(assets),
            pictures,
            assets: assets.to_owned(),
        })
    }

    pub fn mesh(&self, prop: Prop) -> &Mesh {
        &self.meshes[prop as usize]
    }

    pub fn glass(&self, prop: Prop) -> Option<&Glass> {
        let found = self.glasses.iter().find(|(lamp, _)| *lamp == prop);
        found.map(|(_, glass)| glass)
    }

    pub fn chimney(&self, prop: Prop) -> Option<Vec3> {
        let found = self.chimneys.iter().find(|(house, _)| *house == prop);
        found.map(|(_, top)| *top)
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
