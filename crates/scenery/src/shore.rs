//! The beach and the sea of a [`Coast`], and what of the things of the map belongs to the
//! water: the pier, the boats, and what waves break at.

use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::sync::Arc;
use std::thread::JoinHandle;

use anyhow::Context as _;
use assets::{Maker, Reader};
use engine::glam::Vec3Swizzles;
use engine::{
    boat_rim, Color, Context, Detail, Floating, Hull, InlandWater, Mark, Mat4, Material, Mesh,
    MeshData, ModelError, Mooring, Quat, Shore, TextureData, Vec2, Vec3, Water, WaterObstacle,
    WaterQuality, Waves,
};
use gamedata::map::component::Behaviour;
use gamedata::map::place::Placed;
use serde::Deserialize;

use super::coast::Coast;
use super::lamps::{self, Lantern};
use super::things::transform;
use super::{rain_cover, Scatter};

/// How the height map of the beach is to be read, for the same place.
const HEIGHTS: &str = include_str!("../../../assets/models/beach.height.json");
/// A calm day: waves break gently and run up the sand.
const SEA_STATE: f32 = 0.35;
/// Where the waves go: to the beach, a little aslant.
const TOWARDS: Vec2 = Vec2::new(0.35, -1.0);
/// How deep the boats lie, and how high their sides stand out of the water.
const DRAFT: f32 = 0.2;
const RIM: f32 = 0.42;
/// How much foam there is around posts and boats: they give way, or are thin.
const POST_FOAM: f32 = 0.9;
const HULL_FOAM: f32 = 0.6;
/// Metres of rope that are more than needed.
const SLACK: f32 = 0.5;
/// The models of the beach, all seen from the middle of the land's edge.
const BEACH: [&str; 3] = ["beach_west", "beach_middle", "beach_east"];
/// The piece with the way over the sand.
const MIDDLE: &str = "beach_middle";
/// Plain coast, first this far to each side. More pieces of it go on beyond where the fog
/// ends, each so much farther out.
const OUTER: &str = "beach_outer";
const OUTER_FROM: f32 = 90.0;
const OUTER_LENGTH: f32 = 60.0;
const OUTER_PIECES: u32 = 5;
/// What the sea looks like without waves: water of some depth.
const FLAT: Color = Color::linear(0.035, 0.14, 0.17);
/// Pieces of a rope, and its thickness in metres.
const ROPE: usize = 10;
const ROPE_THICK: f32 = 0.035;
/// The sea's clock runs this much faster or slower to catch up with the
/// server's, and jumps if it is farther off than the second, in seconds.
const CATCH_UP: f64 = 0.05;
const JUMP: f64 = 2.0;

#[derive(Deserialize)]
struct HeightFile {
    min: [f32; 2],
    max: [f32; 2],
    height_min: f32,
    height_max: f32,
    water_level: f32,
}

struct Boat {
    mesh: Mesh,
    rim: Vec<Vec3>,
    /// For the foam around it.
    outline: Option<WaterObstacle>,
    floating: Floating,
    yaw: f32,
}

/// The pier, if there is one.
struct Pier {
    model: MeshData,
    at: Mat4,
    marks: Vec<Mark>,
}

impl Pier {
    fn marked(&self, begin: &str) -> Vec<Vec3> {
        let marks = self.marks.iter().filter(|m| m.name.starts_with(begin));
        let places = marks.map(|m| self.at.transform_point3(m.position()));
        places.collect()
    }
}

pub struct ShoreScene {
    things: Vec<(Mesh, Vec<Mat4>)>,
    /// The glass of the pier's lanterns.
    glass: Option<(Mesh, Mat4)>,
    lanterns: Vec<Lantern>,
    /// The shape of the pier, which keeps the rain off.
    roof: Option<(Arc<MeshData>, Mat4)>,
    boats: RefCell<Vec<Boat>>,
    /// The boats are finding their place in the waves, in the order of `boats`.
    settling: RefCell<Option<JoinHandle<Vec<Floating>>>>,
    rope: Mesh,
    water: Water,
    /// Instead of the water, for those who have switched it off.
    flat: Mesh,
    /// The same of streams and ponds, if the map has any.
    flat_inland: Option<Mesh>,
    time: Cell<Option<f64>>,
    /// The things that it was made of.
    made_of: Vec<Placed>,
    seaside: Seaside,
}

/// Where water meets land: for whoever wants to know what is heard of the sea.
pub struct Seaside {
    pub shore: Arc<Shore>,
    /// The part of the coast that somebody on the map can be near to, from the lowest
    /// corner to the highest.
    pub near: (Vec2, Vec2),
    /// The pier from its land end to the other.
    pub pier: Option<(Vec2, Vec2)>,
    /// Where boats float.
    pub boats: Vec<Vec2>,
    /// How rough the water is on a calm day, 0 to 1.
    pub sea_state: f32,
}

impl ShoreScene {
    /// `things`: all of the map.
    pub fn new(
        gpu: &dyn Maker,
        files: &Reader,
        coast: &Coast,
        things: &[Placed],
    ) -> anyhow::Result<Self> {
        let heights: HeightFile = serde_json::from_str(HEIGHTS)?;
        let level = heights.water_level;
        let load = |name: &str| files.shape(&format!("models/{name}.glb"));
        let that_do = |what: fn(Behaviour) -> bool| {
            let things = things.iter().filter(move |t| t.behaviour.is_some_and(what));
            things.filter_map(|thing| Some((thing, thing.model.as_deref()?)))
        };

        let pier = that_do(|b| b == Behaviour::Pier).next();
        let mut pier = pier
            .map(|(thing, model)| {
                anyhow::Ok(Pier {
                    model: files.shape(model)?,
                    at: transform(thing),
                    marks: files.marks(model)?,
                })
            })
            .transpose()?;
        let mut drawn = Vec::new();
        let mut obstacles = Vec::new();
        let mut roof = None;
        let mut glass = None;
        if let Some(pier) = &mut pier {
            roof = Some((Arc::new(rain_cover::shape(&pier.model)), pier.at));
            // The marks say where the lights are: both lanterns are one glass.
            if let Some(mesh) = lamps::split_glass(&mut pier.model) {
                glass = Some((gpu.create_mesh(&mesh)?, pier.at));
            }
            let at_posts = WaterObstacle::from_mesh(&pier.model, pier.at, level, POST_FOAM, 0.0);
            obstacles.extend(at_posts);
            drawn.push((gpu.create_mesh(&pier.model)?, vec![pier.at]));
        }
        let marked = |begin: &str| pier.as_ref().map_or_else(Vec::new, |p| p.marked(begin));
        let lanterns = marked("lantern_").into_iter().map(|place| Lantern {
            fire: false,
            place,
            strength: 1.0,
        });
        let posts = marked("moor_");
        // The planks to it are of the same wood.
        let walk = match &pier {
            Some(pier) => boardwalk(coast, &pier.model),
            None => boardwalk(coast, &load("pier")?),
        };
        drawn.push((gpu.create_mesh(&walk)?, vec![Mat4::IDENTITY]));
        let edge = Mat4::from_translation(Vec3::Z * coast.edge);
        drawn.push((gpu.create_mesh(&sea_floor())?, vec![edge]));
        for name in BEACH {
            let mut piece = load(name)?;
            if name == MIDDLE {
                make_way(&mut piece, coast);
            }
            drawn.push((gpu.create_mesh(&piece)?, vec![edge]));
        }
        let outer = (0..OUTER_PIECES).flat_map(|i| {
            let out = OUTER_FROM + OUTER_LENGTH * i as f32;
            [-out, out].map(|x| edge * Mat4::from_translation(Vec3::X * x))
        });
        drawn.push((gpu.create_mesh(&load(OUTER)?)?, outer.collect()));

        let mut in_waves: BTreeMap<&str, Vec<(Mat4, Breaking)>> = BTreeMap::new();
        for (thing, model) in that_do(|b| breaking(b).is_some()) {
            let place = thing.behaviour.and_then(breaking);
            let places = place.map(|breaking| (transform(thing), breaking));
            in_waves.entry(model).or_default().extend(places);
        }
        for (model, places) in in_waves {
            let model = files.shape(model)?;
            for (at, (foam, spray)) in places {
                obstacles.extend(WaterObstacle::from_mesh(&model, at, level, foam, spray));
            }
        }

        let mut hulls = Vec::new();
        let mut boats = Vec::new();
        for (thing, model) in that_do(|b| b == Behaviour::Boat) {
            if !is_afloat(thing, level) {
                continue;
            }
            let (place, yaw) = (Vec3::from(thing.at), thing.yaw.to_radians());
            let marks = files.marks(model)?;
            let model = files.shape(model)?;
            let floating = moored(&marks, place, yaw, &posts);
            let rim = boat_rim(&model);
            hulls.push(place.xz());
            boats.push(Boat {
                outline: WaterObstacle::from_rim(&rim, HULL_FOAM),
                rim,
                mesh: gpu.create_mesh(&model)?,
                floating,
                yaw,
            });
        }

        let picture = files.bytes("models/beach.height.png")?;
        let mut water = sea(coast, &heights, &picture)?;
        water.obstacles = obstacles.into();
        let shore = water.shore.clone().context("the sea has no shore")?;
        Ok(Self {
            seaside: Seaside {
                shore,
                near: within_reach(coast),
                pier: pier.as_ref().map(|pier| pier_line(pier.at)),
                boats: hulls,
                sea_state: water.sea_state,
            },
            things: drawn,
            glass,
            lanterns: lanterns.collect(),
            roof,
            boats: RefCell::new(boats),
            settling: RefCell::default(),
            rope: gpu.create_mesh(&rope_piece())?,
            water,
            flat: gpu.create_mesh(&flat_sea(level))?,
            flat_inland: None,
            time: Cell::new(None),
            made_of: things.iter().filter(|t| belongs(t)).cloned().collect(),
        })
    }

    /// Whether it would be the same if it were made of these things of the map.
    pub fn is_made_of(&self, things: &[Placed]) -> bool {
        let now = things.iter().filter(|t| belongs(t));
        let same = |(a, b): (&Placed, &Placed)| is_same(a, b);
        now.clone().count() == self.made_of.len() && now.zip(&self.made_of).all(same)
    }

    /// The streams and ponds of the one before.
    pub fn take_fresh_water(&mut self, before: &Self) {
        self.water.inland.clone_from(&before.water.inland);
        self.flat_inland.clone_from(&before.flat_inland);
        self.time.set(before.time.get());
    }

    /// Whether a thing is drawn here, and not with the others. One that was moved since is
    /// not.
    pub fn draws(&self, thing: &Placed) -> bool {
        let could = match thing.behaviour {
            Some(Behaviour::Pier) => true,
            Some(Behaviour::Boat) => is_afloat(thing, self.water.level),
            _ => false,
        };
        // Compared last: this is asked about every thing of a map in every picture of a drag.
        could && self.made_of.iter().any(|known| is_same(known, thing))
    }

    pub fn roof(&self) -> Option<(Arc<MeshData>, Mat4)> {
        self.roof.clone()
    }

    /// Streams and ponds of the map, which are drawn together with the sea. `flat`:
    /// what is seen of them without water.
    pub fn add_fresh_water(&mut self, water: InlandWater, flat: Mesh) {
        self.water.inland = Some(Arc::new(water));
        self.flat_inland = Some(flat);
    }

    pub fn seaside(&self) -> &Seaside {
        &self.seaside
    }

    /// What stands or lies there and does not move.
    pub fn things(&self) -> impl Iterator<Item = (Mesh, Mat4, Color)> + '_ {
        let things = self.things.iter();
        things.flat_map(|(mesh, places)| {
            let places = places.iter();
            places.map(|at| (mesh.clone(), *at, Color::WHITE))
        })
    }

    pub fn lanterns(&self) -> &[Lantern] {
        &self.lanterns
    }

    /// Lets a thread work out how the boats lie if they cannot just go on, which would hold up
    /// the frame. Returns whether they can; until then they lie still.
    fn settle(&self, waves: &Waves, time: f64) -> bool {
        let mut boats = self.boats.borrow_mut();
        let mut settling = self.settling.borrow_mut();
        if let Some(thread) = settling.take_if(|thread| thread.is_finished()) {
            for (boat, floating) in boats.iter_mut().zip(thread.join().unwrap_or_default()) {
                boat.floating = floating;
            }
            // If that took too long, once more and at once: it might always.
            return true;
        }
        if settling.is_none() {
            if boats.iter().all(|boat| boat.floating.goes_on(time)) {
                return true;
            }
            let mut all: Vec<_> = boats.iter().map(|boat| boat.floating.clone()).collect();
            let waves = waves.clone();
            *settling = Some(std::thread::spawn(move || {
                for floating in &mut all {
                    floating.follow(&waves, time);
                }
                all
            }));
        }
        false
    }

    /// Moves the boats as the waves have until now, on a calm day. That takes a tenth of a
    /// second, which the first picture of them would take longer otherwise.
    pub fn catch_up(&self, time: f64) {
        let sea_state = crate::weather::Shown::default().numbers.sea;
        let water = Water {
            sea_state,
            ..self.water.clone()
        };
        let waves = water.waves(TOWARDS);
        for boat in self.boats.borrow_mut().iter_mut() {
            boat.floating.follow(&waves, time);
        }
        self.time.set(Some(time));
    }

    /// `time`: the server's, so that everybody sees the same sea. `frozen`:
    /// takes it as it is. `lit`: of the lanterns, as for [`lamps::glass_look`].
    pub fn draw(
        &self,
        ctx: &mut Context,
        quality: WaterQuality,
        time: f64,
        frozen: bool,
        lit: Option<f32>,
    ) {
        let passed = f64::from(ctx.frame_dt());
        let time = match self.time.get() {
            Some(before) if !frozen => caught_up(before, time, passed),
            _ => time,
        };
        self.time.set(Some(time));
        let wet = quality != WaterQuality::Off;
        ctx.set_water(wet.then(|| Water {
            quality,
            time: Some(time),
            ..self.water.clone()
        }));
        if !wet {
            for flat in [Some(&self.flat), self.flat_inland.as_ref()]
                .into_iter()
                .flatten()
            {
                ctx.draw(flat, Mat4::IDENTITY, Color::WHITE);
            }
        }
        for (mesh, places) in &self.things {
            ctx.draw_instanced(mesh, places.iter().map(|at| (*at, Color::WHITE)));
        }
        if let Some((glass, at)) = &self.glass {
            let look = lamps::glass_look(ctx, lit);
            ctx.draw(glass, *at, look);
        }
        let waves = ctx.water_waves();
        // Scripts get the same picture every time.
        let settled = frozen || waves.as_ref().is_some_and(|w| self.settle(w, time));
        for boat in self.boats.borrow_mut().iter_mut() {
            let at = match &waves {
                Some(waves) if settled => boat.floating.follow(waves, time),
                _ => {
                    let place = boat.floating.place();
                    let place = Vec3::new(place.x, self.water.level, place.y);
                    Mat4::from_rotation_translation(Quat::from_rotation_y(boat.yaw), place)
                }
            };
            ctx.draw(&boat.mesh, at, Color::WHITE);
            if wet {
                ctx.keep_dry(&boat.rim, at);
                if let Some(outline) = &boat.outline {
                    ctx.water_obstacle(outline, at);
                }
            }
            if let Some(mooring) = boat.floating.mooring() {
                let ring = at.transform_point3(mooring.on_hull);
                let pieces = hanging(mooring.post, ring, mooring.rope);
                ctx.draw_instanced(&self.rope, pieces.map(|at| (at, Color::WHITE)));
            }
        }
    }
}

/// The part of the coast that somebody on the map can be near to. On both sides
/// the height map goes on as it ends.
fn within_reach(coast: &Coast) -> (Vec2, Vec2) {
    const SIDE: f32 = 100.0;
    const OUT: f32 = 60.0;
    (
        Vec2::new(-SIDE, coast.edge),
        Vec2::new(SIDE, coast.edge + OUT),
    )
}

/// From the land end of the pier to the other.
fn pier_line(at: Mat4) -> (Vec2, Vec2) {
    const LENGTH: f32 = 22.0;
    let end = |z: f32| at.transform_point3(Vec3::Z * z).xz();
    (end(0.0), end(LENGTH))
}

fn sea(coast: &Coast, heights: &HeightFile, picture: &[u8]) -> Result<Water, ModelError> {
    let edge = Vec2::new(0.0, coast.edge);
    let rectangle = (
        Vec2::from(heights.min) + edge,
        Vec2::from(heights.max) + edge,
    );
    let range = (heights.height_min, heights.height_max);
    let level = heights.water_level;
    let shore = Shore::from_height_map(picture, rectangle, range, level)?;
    Ok(Water {
        level,
        sea_state: SEA_STATE,
        direction: Some(TOWARDS),
        shore: Some(Arc::new(shore)),
        ..Water::default()
    })
}

/// A boat at its place, tied to the nearest post. `marks`: of its model.
fn moored(marks: &[Mark], place: Vec3, yaw: f32, posts: &[Vec3]) -> Floating {
    let floats = marks.iter().filter(|m| m.name.starts_with("float_"));
    let hull = Hull::on_floats(floats.map(Mark::position), DRAFT, DRAFT + RIM);
    let floating = Floating::new(hull, place.x, place.z, yaw);
    let Some(ring) = marks.iter().find(|m| m.name == "moor") else {
        return floating;
    };
    let on_hull = ring.position();
    let bow = Mat4::from_rotation_translation(Quat::from_rotation_y(yaw), place);
    let bow = bow.transform_point3(on_hull);
    let distance = |post: &&Vec3| post.distance(bow);
    let nearest = posts
        .iter()
        .min_by(|a, b| distance(a).total_cmp(&distance(b)));
    match nearest {
        Some(post) => floating.moored(Mooring {
            post: *post,
            on_hull,
            rope: post.distance(bow) + SLACK,
        }),
        None => floating,
    }
}

/// Follows the server's clock without ever going back: that would let the boats
/// begin anew.
fn caught_up(before: f64, server: f64, passed: f64) -> f64 {
    let off = server - (before + passed);
    if off.abs() > JUMP {
        return server;
    }
    let most = passed * CATCH_UP;
    before + passed + off.clamp(-most, most)
}

/// How much foam and spray waves make at something.
type Breaking = (f32, f32);

/// `None`: waves do not care about it.
fn breaking(what: Behaviour) -> Option<Breaking> {
    match what {
        Behaviour::Rock => Some((1.0, 1.0)),
        Behaviour::Stones => Some((0.6, 0.15)),
        Behaviour::Posts => Some((POST_FOAM, 0.0)),
        _ => None,
    }
}

/// Whether the shore has to know of a thing.
fn belongs(thing: &Placed) -> bool {
    let water = |b| matches!(b, Behaviour::Pier | Behaviour::Boat) || breaking(b).is_some();
    thing.behaviour.is_some_and(water)
}

fn is_same(a: &Placed, b: &Placed) -> bool {
    let numbers = |t: &Placed| (t.n, t.at, t.yaw, t.scale, t.slope, t.stretch);
    numbers(a) == numbers(b) && a.model == b.model && a.behaviour == b.behaviour
}

/// Whether a boat lies in the water, and not on a trailer or on the sand.
fn is_afloat(boat: &Placed, level: f32) -> bool {
    const ABOVE: f32 = 0.3;
    boat.at[1] < level + ABOVE
}

/// Where the models of the beach end, the ground sinks slowly out of sight.
/// Seen from the middle of the edge.
fn sea_floor() -> MeshData {
    const FROM: (f32, f32) = (75.5, -6.6);
    const TO: (f32, f32) = (700.0, -30.0);
    const HALF: f32 = 1500.0;
    let mut floor = MeshData::default();
    floor.push_quad([
        Vec3::new(-HALF, TO.1, TO.0),
        Vec3::new(HALF, TO.1, TO.0),
        Vec3::new(HALF, FROM.1, FROM.0),
        Vec3::new(-HALF, FROM.1, FROM.0),
    ]);
    floor.colored(Color::linear(0.42, 0.33, 0.21))
}

fn flat_sea(level: f32) -> MeshData {
    let mut material = Material::new(TextureData::white());
    material.detail = Detail {
        roughness: 0.25,
        ..Detail::default()
    };
    let sea = MeshData::plane(3000.0).colored(FLAT).textured(material);
    sea.transformed(Mat4::from_translation(Vec3::Y * level))
}

/// Lowers sand and grass a little under the [`boardwalk`], or blades stand out
/// of it. `beach`: seen from the middle of the edge.
fn make_way(beach: &mut MeshData, coast: &Coast) {
    const DEPTH: f32 = 0.12;
    /// Metres over which it goes back to its height at the sides.
    const SIDE: f32 = 0.8;
    let (half, length) = coast.way;
    for v in &mut beach.vertices {
        let [x, y, z] = &mut v.position;
        let off = ((*x - coast.gate.x).abs() - half).max(*z - length);
        // Not below the water: only the first metres are that high.
        *y -= DEPTH * (1.0 - off / SIDE).clamp(0.0, 1.0);
    }
}

/// Planks from the wall to the pier, level with both. `pier`: they are made of
/// its wood.
fn boardwalk(coast: &Coast, pier: &MeshData) -> MeshData {
    const WIDTH: f32 = 0.2;
    const THICK: f32 = 0.045;
    /// Metres that one repetition of the wood covers.
    const WOOD: f32 = 1.3;
    let (half, length) = coast.way;
    let gate = coast.gate;
    let mut random = Scatter(77);
    let count = (length / WIDTH).round() as u32;
    let mut planks = MeshData::default();
    // A beam where the land ends, because the sand beside the planks lies lower.
    let beam = Vec3::new(2.0 * (half + 0.95), 0.2, 0.08);
    let mut plank = MeshData::cuboid(beam);
    for v in &mut plank.vertices {
        let [x, y, z] = v.position;
        v.uv = (Vec2::new(x, z + y) / WOOD).to_array();
    }
    let below = Vec3::new(gate.x, -beam.y - 0.006, gate.y);
    planks.append(&plank.transformed(Mat4::from_translation(below)));
    for i in 0..count {
        let size = Vec3::new(
            2.0 * half + random.range(-0.12, 0.1),
            THICK,
            WIDTH - random.range(0.008, 0.02),
        );
        let middle = Vec3::new(
            gate.x + random.range(-0.04, 0.04),
            -THICK * 0.5 - random.range(0.0, 0.006),
            gate.y + (i as f32 + 0.5) * WIDTH,
        );
        let start = Vec2::new(random.unit(), random.unit());
        let light = random.range(0.78, 1.05);
        let mut plank = MeshData::cuboid(size).colored(Color::WHITE.scaled(light));
        // The grain goes along the plank.
        for v in &mut plank.vertices {
            let [x, y, z] = v.position;
            v.uv = (start + Vec2::new(x, z + y) / WOOD).to_array();
        }
        let turn = Mat4::from_rotation_y(random.range(-0.008, 0.008));
        // The middle of a cuboid's bottom is its origin.
        let low = middle - Vec3::Y * THICK * 0.5;
        planks.append(&plank.transformed(Mat4::from_translation(low) * turn));
    }
    // The pier's largest part is dry wood. Its colour is in the vertices.
    let Some(wood) = pier.textured.iter().max_by_key(|p| p.indices.len()) else {
        return planks;
    };
    let used = wood.indices.start as usize..wood.indices.end as usize;
    let used = pier.indices.get(used).unwrap_or_default();
    let mut mean = Vec3::ZERO;
    for v in used.iter().filter_map(|i| pier.vertices.get(*i as usize)) {
        mean += Vec3::from_slice(&v.color[..3]) / used.len() as f32;
    }
    for v in &mut planks.vertices {
        for (channel, mean) in v.color.iter_mut().zip(mean.to_array()) {
            *channel *= mean;
        }
    }
    planks.textured(wood.material.clone())
}

/// A piece of rope from the origin one metre along +Z.
fn rope_piece() -> MeshData {
    let along = Mat4::from_rotation_x(std::f32::consts::FRAC_PI_2);
    let rope = MeshData::cylinder(ROPE_THICK * 0.5, 1.0, 6);
    rope.transformed(along)
        .colored(Color::linear(0.30, 0.22, 0.12))
}

/// The pieces of a rope of this length between two points.
fn hanging(from: Vec3, to: Vec3, length: f32) -> impl Iterator<Item = Mat4> {
    let distance = from.distance(to);
    // Flat curves: how far the middle hangs follows from what is left over.
    let sag = (0.375 * distance * (length - distance).max(0.0)).sqrt();
    let point = move |i: usize| {
        let part = i as f32 / ROPE as f32;
        from.lerp(to, part) - Vec3::Y * 4.0 * sag * part * (1.0 - part)
    };
    (0..ROPE).map(move |i| {
        let (a, b) = (point(i), point(i + 1));
        let turn = Quat::from_rotation_arc(Vec3::Z, (b - a).normalize_or(Vec3::Z));
        Mat4::from_scale_rotation_translation(Vec3::new(1.0, 1.0, a.distance(b)), turn, a)
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing;

    #[test]
    fn the_models_of_the_beach_are_there() {
        let _: HeightFile = serde_json::from_str(HEIGHTS).unwrap();
        for name in BEACH.into_iter().chain([OUTER]) {
            let file = format!("models/{name}.glb");
            assert!(testing::reader().exists(&file), "{name}");
        }
    }

    #[test]
    fn the_clock_never_goes_back() {
        // A little behind, a little ahead, and in another world.
        assert!(caught_up(10.0, 10.5, 0.01) > 10.01);
        let slower = caught_up(10.0, 9.9, 0.01);
        assert!((10.0..10.01).contains(&slower));
        assert_eq!(caught_up(10.0, 500.0, 0.01), 500.0);
        // Seconds since 1970, a thousand pictures a second: it still goes on evenly.
        let mut time = 1.8e9;
        for i in 1..=10_000 {
            let next = caught_up(time, 1.8e9 + f64::from(i) * 0.001, 0.001);
            assert!((next - time - 0.001).abs() < 1e-5, "{i}");
            time = next;
        }
        assert!((time - 1.8e9 - 10.0).abs() < 1e-3);
    }

    #[test]
    fn boats_stay_at_the_pier_and_out_of_it() {
        let map = &testing::data().maps["town"];
        let coast = &Coast::of(map).unwrap();
        let files = testing::reader();
        let picture = files.bytes("models/beach.height.png").unwrap();
        let heights: HeightFile = serde_json::from_str(HEIGHTS).unwrap();
        let waves = sea(coast, &heights, &picture).unwrap().waves(Vec2::X);
        let place = |name: &str| {
            let mut things = map.scene.things.iter();
            let thing = things
                .find(|t| t.component.name == name && t.at[2] > coast.edge)
                .unwrap();
            (Vec3::from(thing.at), thing.yaw.to_radians())
        };
        let marks = |name: &str| files.marks(&format!("models/{name}.glb")).unwrap();
        let (pier, _) = place("pier");
        let posts = marks("pier");
        let posts = posts.iter().filter(|m| m.name.starts_with("moor_"));
        let posts: Vec<Vec3> = posts.map(|m| m.position() + pier).collect();
        // One is on its trailer.
        let boats = map.scene.things.iter();
        let boats = boats.filter(|t| t.behaviour == Some(Behaviour::Boat));
        let afloat = boats.filter(|boat| is_afloat(boat, heights.water_level));
        assert_eq!(afloat.count(), 2);
        for name in ["boat", "boat_sail"] {
            let (home, yaw) = place(name);
            let mut boat = moored(&marks(name), home, yaw, &posts);
            let (mut nearest, mut farthest) = (f32::INFINITY, 0.0f32);
            for i in 0..4_000 {
                let at = boat.follow(&waves, f64::from(i) * 0.1);
                farthest = farthest.max(boat.place().distance(Vec2::new(home.x, home.z)));
                for z in [-2.3, -1.2, 0.0, 1.2, 2.3f32] {
                    // Roughly a hull that gets narrower at both ends.
                    let half = 0.83 * (1.0 - (z / 2.5).powi(4));
                    for x in [-half, half] {
                        let side = at.transform_point3(Vec3::new(x, 0.2, z));
                        if side.z < pier.z + 22.0 {
                            nearest = nearest.min((side.x - pier.x).abs());
                        }
                    }
                }
            }
            println!("{name}: {nearest} m from the middle of the pier, {farthest} m away");
            assert!(
                nearest > 1.5 && farthest < 3.0,
                "{name} {nearest} {farthest}"
            );
        }
    }

    #[test]
    fn ropes_end_where_they_are_tied() {
        let (a, b) = (Vec3::new(1.0, 0.5, 2.0), Vec3::new(3.0, 0.0, 2.5));
        let pieces: Vec<Mat4> = hanging(a, b, 2.6).collect();
        assert!(pieces[0].transform_point3(Vec3::ZERO).distance(a) < 1e-4);
        assert!(pieces[ROPE - 1].transform_point3(Vec3::Z).distance(b) < 1e-4);
        let middle = pieces[ROPE / 2].transform_point3(Vec3::ZERO);
        assert!(middle.y < 0.0);
    }

    #[test]
    fn the_boardwalk_is_level_and_as_wide_as_the_pier() {
        let coast = &Coast::of(&testing::data().maps["town"]).unwrap();
        let pier = testing::reader().shape("models/pier.glb").unwrap();
        let walk = boardwalk(coast, &pier);
        walk.validate().unwrap();
        let (low, high) = walk.bounds().unwrap();
        assert!(high.y <= 0.0);
        assert!((low.z - 40.0).abs() < 0.05 && (high.z - 48.0).abs() < 0.05);
        // The beam at the land's end reaches lower and further than the planks.
        assert!(low.y > -0.25, "{low}");
        let planks: Vec<Vec3> = (walk.vertices.iter())
            .map(|v| Vec3::from(v.position))
            .filter(|p| p.z > 40.1)
            .collect();
        let low = planks.iter().copied().reduce(Vec3::min).unwrap();
        let high = planks.iter().copied().reduce(Vec3::max).unwrap();
        assert!(low.y > -0.06, "{low}");
        assert!((high.x - low.x - 3.0).abs() < 0.25);
    }
}
