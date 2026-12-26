//! A town that was designed by hand: what stands where, how high its ground is and
//! what lies on it. The files in `assets/maps/<map>/` are written by
//! `tools/blender/town_scene_export.py`; where one can walk is up to the map file. The
//! client reads them once, when somebody first comes to the map.

mod models;
mod scene;
mod seats;
mod stream;

use std::collections::BTreeMap;
use std::sync::Arc;

use anyhow::{bail, ensure, Context as _};
use engine::{Mat4, Vec2, Vec3};
use gamedata::{Heightfield, MapDef};
use serde::Deserialize;

use crate::assets::Reader;

pub use scene::{Moment, TownScene};
pub use seats::Seat;
pub use stream::fresh_water;

/// Maps that have such files.
const DESIGNED: [&str; 1] = ["town"];
const VERSION: u32 = 1;
/// How `surface.png` counts: its value at an edge, and steps for a metre.
const EDGE: f32 = 128.0;
const PER_METRE: f32 = 32.0;
const FREE_PER_METRE: f32 = 64.0;
/// Nothing in the files may be farther from the middle of the world.
const FARTHEST: f32 = 1000.0;

#[derive(Deserialize)]
struct LayoutFile {
    version: u32,
    heights: HeightsFile,
    wall: Vec<[f32; 2]>,
    stream: Stream,
    columns: Vec<String>,
    models: BTreeMap<String, ModelFile>,
    things: Vec<Thing>,
}

#[derive(Deserialize)]
struct HeightsFile {
    min: [f32; 2],
    max: [f32; 2],
    height_min: f32,
    height_max: f32,
}

#[derive(Deserialize)]
struct ModelFile {
    /// Strength, flutter and the height of what stands still, as [`engine::Sway`]
    /// has them.
    sway: Option<[f32; 3]>,
}

/// Columns of `things`, in this order.
const COLUMNS: [&str; 10] = [
    "model", "x", "y", "z", "yaw", "scale", "slope", "stretch", "group", "owner",
];

/// A model and where it stands.
#[derive(Deserialize, Debug, Clone)]
pub struct Thing(
    String,
    f32,
    f32,
    f32,
    f32,
    f32,
    f32,
    f32,
    serde::de::IgnoredAny,
    serde::de::IgnoredAny,
);

impl Thing {
    pub fn model(&self) -> &str {
        &self.0
    }

    pub fn place(&self) -> Vec3 {
        Vec3::new(self.1, self.2, self.3)
    }

    /// Fences climb: every metre along them they are higher by the slope, with their
    /// posts still upright, and a little longer.
    pub fn transform(&self) -> Mat4 {
        let Self(_, _, _, _, yaw, scale, slope, stretch, ..) = *self;
        let mut climb = Mat4::IDENTITY;
        climb.x_axis.y = slope;
        Mat4::from_translation(self.place())
            * Mat4::from_rotation_y(yaw.to_radians())
            * climb
            * Mat4::from_scale(Vec3::new(scale * stretch, scale, scale))
    }

    fn check(&self) -> anyhow::Result<()> {
        let Self(name, x, y, z, yaw, scale, slope, stretch, ..) = self;
        let numbers = [x, y, z, yaw, slope];
        let sound = numbers.iter().all(|n| n.abs() < FARTHEST)
            && [scale, stretch].iter().all(|n| (0.01..100.0).contains(*n));
        ensure!(sound, "a {name} stands nowhere: {self:?}");
        // It becomes the name of a file.
        let plain = |c: char| c.is_ascii_alphanumeric() || c == '_';
        ensure!(name.chars().all(plain), "{name:?} is no name of a model");
        Ok(())
    }
}

/// A stream that ends in a pond.
#[derive(Deserialize, Debug, Clone)]
pub struct Stream {
    /// Its middle from the spring on: x, z, and the height of its bed.
    line: Vec<[f32; 3]>,
    width: f32,
    /// Of the water.
    depth: f32,
    pond: Pond,
}

#[derive(Deserialize, Debug, Clone, Copy)]
struct Pond {
    x: f32,
    z: f32,
    /// Half its size along x and z.
    rx: f32,
    rz: f32,
    /// The height of the water.
    water: f32,
}

/// `surface.png`, on the places of the heights.
struct Surface {
    size: [usize; 2],
    pixels: Vec<[u8; 3]>,
}

pub struct Design {
    heights: Heightfield,
    surface: Surface,
    /// The town wall from the sea around the town and back to it, [x, z].
    wall: Vec<Vec2>,
    pub stream: Stream,
    pub things: Vec<Thing>,
    sways: BTreeMap<String, ModelFile>,
}

impl Design {
    /// `None` for a map without one. Also as long as its map file has no heights:
    /// then the characters would walk below the streets.
    pub fn of(map: &MapDef, files: &Reader) -> anyhow::Result<Option<Arc<Self>>> {
        if !DESIGNED.contains(&map.key.as_str()) || map.terrain.is_none() {
            return Ok(None);
        }
        let folder = format!("maps/{}", map.key);
        let design = Self::load(files, &folder)
            .with_context(|| format!("the design of {} in {folder}", map.key))?;
        Ok(Some(Arc::new(design)))
    }

    /// `folder`: below `assets`.
    fn load(files: &Reader, folder: &str) -> anyhow::Result<Self> {
        let read = |name: &str| {
            let file = files.bytes(&format!("{folder}/{name}"));
            file.with_context(|| format!("cannot read {name}"))
        };
        let layout = read("layout.json")?;
        let (ground, surface) = (read("ground.png")?, read("surface.png")?);
        Self::parse(&layout, &ground, &surface)
    }

    fn parse(layout: &[u8], ground: &[u8], surface: &[u8]) -> anyhow::Result<Self> {
        let file: LayoutFile = serde_json::from_slice(layout).context("layout.json")?;
        if file.version != VERSION {
            bail!(
                "layout.json has version {} instead of {VERSION}",
                file.version
            );
        }
        ensure!(file.columns == COLUMNS, "layout.json has other columns");
        for thing in &file.things {
            thing.check().context("layout.json")?;
        }
        let near = |v: &f32| v.abs() < FARTHEST;
        ensure!(
            file.wall.len() > 2 && file.wall.as_flattened().iter().all(near),
            "layout.json has no town wall"
        );
        file.stream.check().context("layout.json")?;
        let HeightsFile {
            min,
            max,
            height_min,
            height_max,
        } = file.heights;
        let heights = Heightfield::from_png(ground, min, max, [height_min, height_max])
            .map_err(|reason| anyhow::anyhow!("ground.png: {reason}"))?;
        let surface = Surface::parse(surface).context("surface.png")?;
        ensure!(
            surface.size == heights.size(),
            "surface.png and ground.png are not of the same size"
        );
        Ok(Self {
            heights,
            surface,
            wall: file.wall.into_iter().map(Vec2::from).collect(),
            stream: file.stream,
            things: file.things,
            sways: file.models,
        })
    }

    /// The ground, also under bridges. Around the town it goes over into gentle hills,
    /// which end at the beach.
    pub fn height(&self, at: Vec2) -> f32 {
        let (min, max) = self.heights.bounds();
        let edge = at.clamp(min.into(), max.into());
        let out = edge.distance(at);
        let height = self.heights.height_at(at.x, at.y);
        if out <= 0.0 {
            return height;
        }
        let from_sea = ((super::coast::BEACH - at.y) / 60.0).clamp(0.0, 1.0);
        let waves = (at.x * 0.031 + 1.0).sin() * (at.y * 0.027).sin();
        height + from_sea * (out.min(200.0) * 0.05 + 3.0 * waves * (out / 60.0).min(1.0))
    }

    /// The lowest and the highest ground at the places that `counts` picks.
    pub fn extent(&self, counts: impl Fn(Vec2) -> bool) -> (f32, f32) {
        let [columns, rows] = self.heights.size();
        let all = (0..rows).flat_map(|j| (0..columns).map(move |i| (i, j)));
        let counted = all.filter(|(i, j)| counts(self.heights.position(*i, *j).into()));
        counted.fold((f32::INFINITY, f32::NEG_INFINITY), |(low, high), (i, j)| {
            let height = self.heights.sample(i, j);
            (low.min(height), high.max(height))
        })
    }

    /// Metres inside the cobbles and inside bare earth, below 0 outside of them; not
    /// more than about 4 either way.
    pub fn depths(&self, at: Vec2) -> (f32, f32) {
        let [cobbles, earth, _] = self.surface_at(at);
        ((cobbles - EDGE) / PER_METRE, (earth - EDGE) / PER_METRE)
    }

    /// Metres to the next thing in which nothing grows, 0 in one; not more than about
    /// 4.
    pub fn free(&self, at: Vec2) -> f32 {
        self.surface_at(at)[2] / FREE_PER_METRE
    }

    /// Smooth between the places; beyond the picture as at its edge.
    fn surface_at(&self, at: Vec2) -> [f32; 3] {
        let (min, max) = self.heights.bounds();
        let (min, max) = (Vec2::from(min), Vec2::from(max));
        let [columns, rows] = self.surface.size;
        let last = Vec2::new((columns - 1) as f32, (rows - 1) as f32);
        let place = ((at - min) / (max - min) * last).clamp(Vec2::ZERO, last);
        let cell = place.floor();
        let part = place - cell;
        let pixel = |i: usize, j: usize| {
            let (x, z) = (cell.x as usize + i, cell.y as usize + j);
            let index = z.min(rows - 1) * columns + x.min(columns - 1);
            let found = self.surface.pixels.get(index).copied();
            found.unwrap_or_default().map(f32::from)
        };
        let [a, b, c, d] = [pixel(0, 0), pixel(1, 0), pixel(0, 1), pixel(1, 1)];
        [0, 1, 2].map(|i| {
            let (near, far) = (a[i] + part.x * (b[i] - a[i]), c[i] + part.x * (d[i] - c[i]));
            near + part.y * (far - near)
        })
    }

    /// Metres outside the town wall, below 0 in the town. The side towards the sea has
    /// no wall, but counts like one.
    pub fn outside(&self, at: Vec2) -> f32 {
        let ends = self.wall.iter().zip(self.wall.iter().cycle().skip(1));
        let (mut nearest, mut inside) = (f32::INFINITY, false);
        for (a, b) in ends {
            let along = *b - *a;
            let part = (at - *a).dot(along) / along.length_squared().max(1e-6);
            nearest = nearest.min((*a + along * part.clamp(0.0, 1.0)).distance(at));
            if (a.y > at.y) != (b.y > at.y) && at.x < a.x + along.x * (at.y - a.y) / along.y {
                inside = !inside;
            }
        }
        if inside {
            -nearest
        } else {
            nearest
        }
    }
}

impl Stream {
    fn check(&self) -> anyhow::Result<()> {
        let Self {
            line,
            width,
            depth,
            pond,
        } = self;
        let pond = [pond.x, pond.z, pond.rx, pond.rz, pond.water];
        let numbers = line
            .as_flattened()
            .iter()
            .chain([width, depth])
            .chain(&pond);
        let sound = line.len() > 1
            && numbers.into_iter().all(|n| n.abs() < FARTHEST)
            && [*width, pond[2], pond[3]].iter().all(|n| *n > 0.0);
        ensure!(sound, "the stream has no shape");
        Ok(())
    }
}

impl Surface {
    fn parse(png: &[u8]) -> anyhow::Result<Self> {
        let mut reader = png::Decoder::new(std::io::Cursor::new(png)).read_info()?;
        let info = reader.info();
        let kind = (info.color_type, info.bit_depth);
        let size = [info.width as usize, info.height as usize];
        ensure!(
            kind == (png::ColorType::Rgb, png::BitDepth::Eight),
            "it must have three colours with 8 bits"
        );
        let bytes = reader.output_buffer_size().context("it is too large")?;
        let mut data = vec![0; bytes];
        reader.next_frame(&mut data)?;
        Ok(Self {
            size,
            pixels: data.as_chunks::<3>().0.to_vec(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::game::testing;

    fn files() -> [Vec<u8>; 3] {
        let files = testing::reader();
        ["layout.json", "ground.png", "surface.png"]
            .map(|name| files.bytes(&format!("maps/town/{name}")).unwrap())
    }

    fn town() -> Design {
        Design::load(&testing::reader(), "maps/town").unwrap()
    }

    #[test]
    fn the_design_has_what_is_known_of_it() {
        let town = town();
        assert!(town.things.len() > 1500);
        // The gate is higher than the square, and that higher than the quay.
        let height = |x, z| town.height(Vec2::new(x, z));
        assert!(height(5.8, -95.0) > 9.0);
        assert!((5.0..6.0).contains(&height(2.0, -7.5)));
        assert!((0.5..1.0).contains(&height(0.0, 35.0)));
        // Cobbles on the square, earth on the farm lane, grass behind the houses.
        let depths = |x, z| town.depths(Vec2::new(x, z));
        assert!(depths(2.0, -7.5).0 > 1.0);
        assert!(depths(-20.0, -60.0).0 < 0.0);
        assert!(town.outside(Vec2::new(2.0, -7.5)) < -20.0);
        assert!(town.outside(Vec2::new(5.8, -112.0)) > 5.0);
        assert!(town.outside(Vec2::new(80.0, -20.0)) > 10.0);
    }

    #[test]
    fn the_ground_meets_the_beach_everywhere() {
        let town = town();
        for x in -300..300 {
            let height = town.height(Vec2::new(x as f32, super::super::coast::BEACH));
            assert!(height.abs() < 0.02, "{height} at {x}");
        }
        // And has no step where the hills begin.
        for z in -110..40 {
            let at = |x| town.height(Vec2::new(x, z as f32));
            assert!((at(72.01) - at(71.99)).abs() < 0.05);
        }
    }

    #[test]
    fn feet_are_on_the_ground_that_is_drawn() {
        let town = town();
        let data = testing::data();
        let world = collision::CollisionWorld::new(&data.maps["town"]);
        let radius = data.game.player.radius;
        // There feet are on planks and stones, which are models.
        let decks = [
            (Vec2::new(5.5, 40.0), Vec2::new(10.5, 72.0)),
            (Vec2::new(21.0, -76.0), Vec2::new(35.0, -71.0)),
            (Vec2::new(25.0, -17.5), Vec2::new(35.0, -14.5)),
        ];
        let (mut count, mut off) = (0, Vec::new());
        for (x, z) in (-134..134).flat_map(|x| (-226..140).map(move |z| (x, z))) {
            let at = Vec2::new(x as f32, z as f32) * 0.5;
            let place = protocol::Vec3 {
                x: at.x,
                y: 0.0,
                z: at.y,
            };
            let on_deck = decks
                .iter()
                .any(|(a, b)| at.cmpgt(*a).all() && at.cmplt(*b).all());
            if on_deck || !world.is_free(place, radius) {
                continue;
            }
            count += 1;
            let step = world.height_at(at.x, at.y) - town.height(at);
            if step.abs() > 0.1 {
                off.push((at, step));
            }
        }
        assert!(count > 30_000, "{count}");
        assert!(
            off.is_empty(),
            "{}: {:?}",
            off.len(),
            &off[..off.len().min(30)]
        );
    }

    #[test]
    fn broken_files_are_errors_that_say_which() {
        let [layout, ground, surface] = files();
        assert!(Design::parse(&layout, &ground, &surface).is_ok());
        let error = |layout: &[u8], ground: &[u8], surface: &[u8]| {
            format!(
                "{:#}",
                Design::parse(layout, ground, surface).err().unwrap()
            )
        };
        assert!(error(b"{}", &ground, &surface).contains("layout.json"));
        assert!(error(&layout, b"grey", &surface).contains("ground.png"));
        assert!(error(&layout, &ground, &surface[..900]).contains("surface.png"));
        assert!(error(&layout, &ground, &ground).contains("surface.png"));
        let text = String::from_utf8(layout).unwrap();
        for (from, to) in [
            ("\"version\":1", "\"version\":2"),
            ("\"town_gate\",", "\"../town_gate\","),
            ("\"width\":2.6", "\"width\":0"),
        ] {
            assert!(text.contains(from), "{from}");
            let broken = text.replacen(from, to, 1);
            assert!(error(broken.as_bytes(), &ground, &surface).contains("layout.json"));
        }
        let missing = Design::load(&testing::reader(), "nowhere").err().unwrap();
        assert!(format!("{missing:#}").contains("cannot read layout.json"));
    }
}
