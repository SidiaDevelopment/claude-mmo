//! A map that is too large to be built as a whole ([`crate::is_large`]): it is cut into
//! square pieces of [`SIDE`] metres, and only those around whoever looks at it are built,
//! held and drawn.
//!
//! What there is of a piece comes in three layers, each by itself:
//!
//! * its **ground**, near the eye as fine as on any other map, farther away in two coarser
//!   levels, the last of which reaches as far as one sees;
//! * the **things** that stand on it, also as far as one sees, for houses and trees are what
//!   one sees from afar; small ones are left out by distance as everywhere;
//! * what is **green**: grass, flowers and bushes, only as far as those are drawn.
//!
//! [`Streamed::draw`] looks at where the camera is, asks a crew of threads for what is
//! missing (the nearest first, and what lies ahead before what lies behind), takes what they
//! have finished and lets go of what is far away. The thread of the window builds nothing: it
//! only puts finished pieces into a table, and gives those it does not need any more to the
//! crew as well, because freeing them takes a moment too. While a finer level is built, the
//! coarser one stays.
//!
//! All of a piece follows from the map and from where the piece is, so it looks the same
//! whenever it is built.
//!
//! **Light** that is worked out from the shape of the world (how much sky a place sees, the
//! baked shadows, where rain falls) is there for a window of [`WINDOW`] pieces along each
//! side, which follows the eye in steps. A new window is only begun when everything in it
//! stands, and the old one is used until it is finished.
//!
//! # For an editor
//!
//! * **These pieces are wanted now**: whoever draws ([`Scenery::draw_for`]) asks for them by
//!   doing so, around the camera. [`Scenery::is_there`] says whether what is near a place is
//!   built, [`Scenery::missing`] how much is still on its way.
//! * **This region changed**: [`Scenery::set_ground`] with the corners of what was touched,
//!   and [`Scenery::set_things`], which finds out by itself in which pieces things are
//!   others now. Both return at once. The pieces are built again before all others, and the
//!   old ones are drawn until then. [`Scenery::settling`] has next to nothing to do; after
//!   [`Scenery::settled`] what grows around the things and the light follow as well.
//! * What is under the mouse and around a thing: [`Scenery::first_on`],
//!   [`Scenery::boxes`], [`Scenery::balls`] and [`Scenery::is_bare`] ask all pieces that
//!   there are. (`scenery.things()` is empty here.)

use std::cell::{Cell, Ref, RefCell};
use std::collections::hash_map::DefaultHasher;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::hash::{Hash, Hasher};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use engine::{
    Camera, Color, Context, Mat4, Material, Mesh, MeshData, ModelError, SurfaceDetail,
    Surroundings, Uploads, Vec2, Vec3,
};
use gamedata::map::look::{Beyond, Border};
use gamedata::map::place::Placed;
use gamedata::map::Scene;
use gamedata::{MapDef, Obstacle};

use super::super::coast::Coast;
use super::super::cobbles::{sunk, Cobbles};
use super::super::dressing;
use super::super::forest;
use super::super::grass::{self, Field, GrassOptions};
use super::super::ground::{self, Block, Floor, BLOCK};
use super::super::lamps::Lantern;
use super::super::layout::Layout;
use super::super::plan::{self, Object, Role};
use super::super::props::{Prop, Props};
use super::super::rain_cover::Things as Roofs;
use super::super::skies::Ground as RainedOn;
use super::super::smoke::Rising;
use super::super::things::{self, AllModels, Moment, ThingScene};
use super::super::turf::{self, Turf};
use super::making::AtSea;
use super::{
    draw_forest, draw_plants, finish, light_of, patches, Cast, Patch, Touched, PLANTS_FADE,
};
use assets::Reader;

/// Metres along each side of a piece: a whole number of the squares in which ground and
/// grass are made.
pub const SIDE: f32 = 40.0;
const BLOCKS: i32 = (SIDE / BLOCK) as i32;
/// Pieces along each side of the window in which light is worked out; an odd number.
const WINDOW: i32 = 5;
/// The window moves when the eye is so many metres off its middle, along x or z: more than
/// half a piece, or it would go to and fro.
const OFF: f32 = 28.0;
/// Of the window: from below the lowest ground to above the highest, but in the mountains no
/// more than so far below and above the eye.
const LIT_AROUND: (f32, f32) = (-2.5, 15.0);
const LIT_FROM_EYE: (f32, f32) = (-24.0, 30.0);
/// Up to so many metres from the eye the ground is as fine as on small maps, and up to the
/// second it is of the first of the coarser levels.
const FINE: f32 = 60.0;
const MIDDLE: f32 = 140.0;
/// Metres between the vertices of the coarser levels.
const STEPS: [f32; 2] = [1.0, 4.0];
/// How deep the edges of each level hang down.
const HEMS: [f32; 3] = [0.2, 0.4, 1.5];
/// A piece stays until it is so many metres farther away than where it is wanted, and so
/// long is the finer ground kept.
const KEPT: f32 = 24.0;
const KEPT_FINE: f32 = 12.0;
/// The ground goes on so far beyond the border of the map: farther than one sees.
pub(crate) const BEYOND: f32 = 480.0;
/// However far the eye of an editor sees, no piece is farther away.
const FARTHEST: f32 = 440.0;
/// Things up to this far around are drawn whether the camera sees them or not: they throw
/// shadows into the picture.
const AROUND: f32 = 75.0;
/// Higher than any house, tree or hill of a piece is above its middle.
const TALL: f32 = 16.0;
/// On a large map one sees so many times as far as on others.
pub(super) const FARTHER: f32 = 1.6;
/// What has to be there around somebody before the world is shown, in metres.
const NEEDED: f32 = 50.0;
const NEEDED_GROUND: f32 = 160.0;
/// Of finished pieces that are taken in one frame.
const TAKEN: Duration = Duration::from_micros(700);
/// Large bins are emptied by the crew, so many pieces in a frame.
const LET_GO: usize = 6;

/// Which piece: how many come before it along x and z.
pub type At = (i32, i32);

pub(crate) fn corner_of((x, z): At) -> Vec2 {
    Vec2::new(x as f32, z as f32) * SIDE
}

pub(crate) fn piece_at(at: Vec2) -> At {
    let at = (at / SIDE).floor();
    (at.x as i32, at.y as i32)
}

/// Metres to the nearest place of a piece, seen from above.
fn distance(at: At, from: Vec2) -> f32 {
    let corner = corner_of(at);
    from.distance(from.clamp(corner, corner + SIDE))
}

/// The pieces that touch a rectangle.
pub(crate) fn between(low: Vec2, high: Vec2) -> impl Iterator<Item = At> {
    let (first, last) = (piece_at(low), piece_at(high));
    (first.0..=last.0).flat_map(move |x| (first.1..=last.1).map(move |z| (x, z)))
}

/// The map, sorted by pieces: what the crew builds from. Another one takes its place when
/// the map is changed.
struct Source {
    /// Without what is in pieces, and without what lies beyond its coast.
    bare: MapDef,
    /// All of it, as in its file.
    whole: Arc<Scene>,
    layout: Arc<Layout>,
    /// Which of the things stand on a piece, but not those that the shore draws.
    things: HashMap<At, Vec<u32>>,
    /// What is in the way of plants, on a piece or beside it.
    hard: HashMap<At, Vec<Obstacle>>,
    soft: HashMap<At, Vec<Obstacle>>,
    fence: HashMap<At, Vec<dressing::Placed>>,
    /// Says whether other things stand on a piece than before.
    digests: HashMap<At, u64>,
}

/// What does not change with the map.
struct Tools {
    props: Arc<Props>,
    files: Reader,
    /// The ground everywhere.
    floor: Floor,
    material: Material,
}

impl Source {
    fn new(
        map: &MapDef,
        layout: Arc<Layout>,
        at_shore: &dyn Fn(&Placed) -> bool,
        before: Option<&Self>,
    ) -> Self {
        let land = Coast::land(map);
        let mut bare = MapDef {
            obstacle: Vec::new(),
            scene: Arc::new(Scene {
                look: map.scene.look.clone(),
                ..Scene::default()
            }),
            ..land.clone().into_owned()
        };
        bare.terrain.clone_from(&map.terrain);
        // Farther than what grows looks for things around it.
        const NEAR: f32 = 8.0;
        let sorted = |obstacles: &mut dyn Iterator<Item = &Obstacle>| {
            let mut all: HashMap<At, Vec<Obstacle>> = HashMap::new();
            for obstacle in obstacles {
                let (center, radius) = match obstacle {
                    Obstacle::Box {
                        center,
                        half_extents,
                        ..
                    } => (center, Vec2::from(*half_extents).length()),
                    Obstacle::Cylinder { center, radius, .. } => (center, *radius),
                };
                let (center, reach) = (Vec2::from(*center), radius + NEAR);
                for at in between(center - reach, center + reach) {
                    all.entry(at).or_default().push(obstacle.clone());
                }
            }
            all
        };
        let hard = sorted(&mut land.obstacle.iter());
        let soft = sorted(&mut map.scene.soft.iter());
        let mut things: HashMap<At, Vec<u32>> = HashMap::new();
        let mut digests: HashMap<At, DefaultHasher> = HashMap::new();
        for (i, thing) in map.scene.things.iter().enumerate() {
            if at_shore(thing) {
                continue;
            }
            let at = piece_at(things::stands_at(thing));
            things.entry(at).or_default().push(i as u32);
            let digest = digests.entry(at).or_default();
            (thing.n, &thing.model).hash(digest);
            let [x, y, z] = thing.at;
            let numbers = [x, y, z, thing.yaw, thing.scale, thing.slope, thing.stretch];
            numbers.map(f32::to_bits).hash(digest);
        }
        let mut fence: HashMap<At, Vec<dressing::Placed>> = HashMap::new();
        if map.scene.look.border == Border::Fence {
            match before {
                Some(before) => fence.clone_from(&before.fence),
                None => {
                    for post in dressing::fence(&land, &layout) {
                        fence.entry(piece_at(post.at)).or_default().push(post);
                    }
                }
            }
        }
        Self {
            bare,
            whole: map.scene.clone(),
            layout,
            things,
            hard,
            soft,
            fence,
            digests: digests
                .into_iter()
                .map(|(at, d)| (at, d.finish()))
                .collect(),
        }
    }

    /// The same for another state of the map. Also returns where other things stand.
    fn followed_by(&self, change: &Change) -> (Self, Vec<At>) {
        // What the shore drew before it goes on drawing.
        let drawn: HashSet<u32> = self
            .things
            .values()
            .flatten()
            .filter_map(|i| Some(self.whole.things.get(*i as usize)?.n))
            .collect();
        let known: HashSet<u32> = self.whole.things.iter().map(|thing| thing.n).collect();
        let at_shore = |thing: &Placed| known.contains(&thing.n) && !drawn.contains(&thing.n);
        let new = Self::new(&change.map, change.layout.clone(), &at_shore, Some(self));
        let all: HashSet<At> = self
            .digests
            .keys()
            .chain(new.digests.keys())
            .copied()
            .collect();
        let differs = |at: &At| self.digests.get(at) != new.digests.get(at);
        let differ = all.into_iter().filter(differs).collect();
        (new, differ)
    }

    /// The map as if there were nothing in the way anywhere else than here.
    fn here(&self, at: At) -> MapDef {
        let mut map = self.bare.clone();
        map.obstacle = self.hard.get(&at).cloned().unwrap_or_default();
        let soft = self.soft.get(&at).cloned().unwrap_or_default();
        Arc::make_mut(&mut map.scene).soft = soft;
        map
    }

    fn exists(&self, at: At) -> bool {
        let corner = corner_of(at);
        let (min, max) = (Vec2::from(self.bare.min), Vec2::from(self.bare.max));
        corner.cmplt(max + BEYOND).all()
            && (corner + SIDE).cmpgt(min - BEYOND).all()
            && self.layout.coast.is_none_or(|coast| corner.y < coast.edge)
    }
}

/// The ground of a piece, in one of its levels.
#[derive(Default)]
struct Laid {
    /// 0: the finest.
    level: usize,
    meshes: Vec<Mesh>,
    /// The same below stones that stand out of it. Empty: as `meshes`.
    sunk: Vec<Mesh>,
    paved: Vec<Block>,
    /// Lowest and highest.
    heights: (f32, f32),
}

/// What stands on a piece.
#[derive(Default)]
struct Standing {
    things: ThingScene,
    /// Fences and rocks by rules, and the trees beyond the border.
    around: Vec<(Prop, Vec<(Mat4, Color)>)>,
    forest: Vec<Object>,
    rising: Vec<(Rising, Vec3)>,
    lanterns: Vec<Lantern>,
    casting: Arc<Vec<Cast>>,
    roofs: Arc<Roofed>,
}

#[derive(Default)]
struct Green {
    grass: Field,
    patches: Vec<Patch>,
    tufts: Vec<Patch>,
    /// Its bushes.
    casting: Arc<Vec<Cast>>,
}

/// The houses whose roofs keep the rain off.
type Roofed = Vec<(Arc<MeshData>, Mat4)>;

/// The light in a window.
pub(super) struct Lit {
    middle: At,
    pub surroundings: Surroundings,
    pub rained_on: RainedOn,
    pub lanterns: Vec<Lantern>,
}

#[derive(Default)]
struct Piece {
    ground: Option<Laid>,
    things: Option<Standing>,
    green: Option<Green>,
    /// What is still that of the map before it was changed.
    stale: HashSet<Layer>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum Layer {
    Ground,
    Things,
    Green,
}

enum Order {
    Ground(At, usize),
    Things(At),
    Green(At),
    Light {
        middle: At,
        corners: (Vec3, Vec3),
        casting: Vec<Arc<Vec<Cast>>>,
        ground: Vec<Mesh>,
        roofs: Vec<Arc<Roofed>>,
        lanterns: Vec<Lantern>,
        at_sea: Option<Arc<AtSea>>,
    },
    /// The map is another one now: sort it.
    Sort(Box<Change>),
    /// Nobody needs it any more.
    Bin(#[expect(dead_code)] Vec<Piece>),
    /// Neither this state of the map.
    Old(#[expect(dead_code)] Arc<Source>),
}

enum Done {
    Ground(At, Laid),
    Things(At, Box<Standing>),
    Green(At, Green),
    Light(Box<Lit>),
    Sorted(Box<Change>, Arc<Source>, Vec<At>),
}

/// Another state of the map, and what is known of where it differs.
struct Change {
    map: MapDef,
    layout: Arc<Layout>,
    ground: Vec<(Vec2, Vec2)>,
    grass: Vec<(Vec2, Vec2)>,
}

/// The threads that build.
struct Crew {
    orders: Option<Sender<(Arc<Source>, Order)>>,
    done: Receiver<Done>,
    threads: Vec<JoinHandle<()>>,
    over: Arc<AtomicBool>,
}

impl Crew {
    fn new(uploads: &Uploads, tools: &Arc<Tools>) -> Self {
        let cores = std::thread::available_parallelism().map_or(4, usize::from);
        // The game goes on beside them.
        let count = (cores / 3).clamp(2, 8);
        let (orders, coming) = channel::<(Arc<Source>, Order)>();
        let coming = Arc::new(Mutex::new(coming));
        let (finished, done) = channel();
        let over = Arc::<AtomicBool>::default();
        let threads = (0..count).filter_map(|i| {
            let (coming, finished, over) = (coming.clone(), finished.clone(), over.clone());
            let (uploads, tools) = (uploads.clone(), tools.clone());
            let work = move || loop {
                let next = coming.lock().unwrap_or_else(PoisonError::into_inner).recv();
                let Ok((source, order)) = next else {
                    return;
                };
                if over.load(Ordering::Relaxed) {
                    return;
                }
                let start = Instant::now();
                let Some((what, done)) = carry_out(&uploads, &tools, &source, order) else {
                    continue;
                };
                tracing::debug!(what, took = ?start.elapsed(), "built a piece");
                if finished.send(done).is_err() {
                    return;
                }
            };
            let thread = std::thread::Builder::new().name(format!("pieces {i}"));
            let thread = thread.spawn(work);
            thread
                .inspect_err(|problem| tracing::error!(%problem, "one less to build the world"))
                .ok()
        });
        Self {
            threads: threads.collect(),
            orders: Some(orders),
            done,
            over,
        }
    }

    fn ask(&self, source: &Arc<Source>, order: Order) {
        if let Some(orders) = &self.orders {
            // If nobody is left, everything stays as it is.
            let _ = orders.send((source.clone(), order));
        }
    }
}

impl Drop for Crew {
    /// Waits for what is being built: it uses the graphics card, which may be gone after this.
    fn drop(&mut self) {
        self.over.store(true, Ordering::Relaxed);
        self.orders = None;
        for thread in self.threads.drain(..) {
            let _ = thread.join();
        }
    }
}

fn carry_out(
    gpu: &Uploads,
    tools: &Tools,
    source: &Source,
    order: Order,
) -> Option<(&'static str, Done)> {
    // What cannot be built is left out, and not asked for again.
    let failed = |at: At, error: ModelError| {
        tracing::error!(?at, %error, "a piece of the world is missing");
    };
    Some(match order {
        Order::Ground(at, level) => {
            let laid = lay(gpu, tools, source, at, level);
            let laid = laid.map_err(|e| failed(at, e)).unwrap_or_else(|()| Laid {
                level,
                ..Laid::default()
            });
            let what = ["fine ground", "ground", "coarse ground"][level.min(2)];
            (what, Done::Ground(at, laid))
        }
        Order::Things(at) => {
            let things = stand(gpu, tools, source, at).map_err(|e| failed(at, e));
            (
                "things",
                Done::Things(at, Box::new(things.unwrap_or_default())),
            )
        }
        Order::Green(at) => {
            let green = grow(gpu, tools, source, at).map_err(|e| failed(at, e));
            ("green", Done::Green(at, green.unwrap_or_default()))
        }
        Order::Light {
            middle,
            corners: (low, high),
            casting,
            ground,
            roofs,
            lanterns,
            at_sea,
        } => {
            let ground = ground.into_iter();
            let mut all: Vec<Cast> = ground.map(|m| (m, Mat4::IDENTITY, Color::WHITE)).collect();
            all.extend(casting.iter().flat_map(|casting| casting.iter().cloned()));
            let mut roofs: Vec<_> = roofs.iter().flat_map(|r| r.iter().cloned()).collect();
            let shore = at_sea.as_ref().map(|sea| sea.shore.clone());
            // Far inland nothing of the sea is near.
            let edge = source.layout.coast.map_or(f32::INFINITY, |c| c.edge);
            if let Some(sea) = at_sea.filter(|_| high.z > edge) {
                all.extend(sea.casting.iter().cloned());
                roofs.extend(sea.roof.clone());
            }
            let map = MapDef {
                scene: source.whole.clone(),
                ..source.bare.clone()
            };
            let corners = (Vec2::new(low.x, low.z), Vec2::new(high.x, high.z));
            let roofs = Roofs::between(&map, source.layout.clone(), roofs.into_iter(), corners);
            let lit = Lit {
                middle,
                surroundings: Surroundings::new(low, high, all),
                rained_on: RainedOn::new(&roofs, shore.as_deref()),
                lanterns,
            };
            ("light", Done::Light(Box::new(lit)))
        }
        Order::Sort(change) => {
            let (sorted, differ) = source.followed_by(&change);
            ("order", Done::Sorted(change, Arc::new(sorted), differ))
        }
        Order::Bin(_) | Order::Old(_) => return None,
    })
}

fn lay(
    gpu: &Uploads,
    tools: &Tools,
    source: &Source,
    at: At,
    level: usize,
) -> Result<Laid, ModelError> {
    let square = (corner_of(at), SIDE);
    let mut laid = Laid {
        level,
        meshes: Vec::new(),
        sunk: Vec::new(),
        paved: Vec::new(),
        heights: (f32::INFINITY, f32::NEG_INFINITY),
    };
    let add = |laid: &mut Laid, mut mesh: MeshData, stones: bool| {
        ground::hem(&mut mesh, square, HEMS[level.min(HEMS.len() - 1)]);
        if let Some((low, high)) = mesh.bounds() {
            laid.heights = (laid.heights.0.min(low.y), laid.heights.1.max(high.y));
        }
        if stones {
            laid.sunk.push(gpu.create_mesh(&sunk(&mesh))?);
        }
        laid.meshes.push(gpu.create_mesh(&mesh)?);
        Ok::<_, ModelError>(())
    };
    if let Some(step) = level.checked_sub(1).and_then(|i| STEPS.get(i)) {
        let mesh = ground::coarse(&tools.material, &source.layout, &tools.floor, square, *step);
        if let Some(mesh) = mesh {
            add(&mut laid, mesh, false)?;
        }
        return Ok(laid);
    }
    let first = (at.0 * BLOCKS, at.1 * BLOCKS);
    let textures = &tools.props.textures;
    let square = (first, BLOCKS);
    let grounds = ground::lay_square(textures, &source.bare, &source.layout, BEYOND, square);
    let stones = grounds.iter().any(|ground| !ground.floor.paved.is_empty());
    for ground in grounds {
        laid.paved.extend(ground.floor.paved);
        if !ground.mesh.indices.is_empty() {
            let mut mesh = ground.mesh;
            finish(&tools.props, &mut mesh);
            add(&mut laid, mesh, stones)?;
        }
    }
    Ok(laid)
}

fn stand(gpu: &Uploads, tools: &Tools, source: &Source, at: At) -> Result<Standing, ModelError> {
    let numbers = source.things.get(&at).into_iter().flatten();
    let things = numbers.filter_map(|i| source.whole.things.get(*i as usize));
    let things: Vec<&Placed> = things.collect();
    let (layout, props) = (&source.layout, &tools.props);
    let from = (&**props, &tools.files);
    let things = ThingScene::new(gpu, from, &things, &layout.land, &[], &[])?;
    let mut around: BTreeMap<usize, (Prop, Vec<(Mat4, Color)>)> = BTreeMap::new();
    let mut add = |object: Object| {
        let (_, places) = around
            .entry(object.prop as usize)
            .or_insert_with(|| (object.prop, Vec::new()));
        places.push((object.transform, light_of(&object)));
    };
    for post in source.fence.get(&at).into_iter().flatten() {
        let post = plan::object(&layout.land, Role::Fence, post);
        if layout.keeps(&post) {
            add(post);
        }
    }
    let (forest, rocks) = beyond_the_border(source, at);
    rocks.into_iter().for_each(add);
    let around: Vec<_> = around.into_values().collect();
    let mut casting: Vec<Cast> = things.things().collect();
    for (prop, places) in &around {
        let mesh = props.mesh(*prop);
        casting.extend(places.iter().map(|(at, look)| (mesh.clone(), *at, *look)));
    }
    let trees = forest.iter();
    casting.extend(trees.map(|tree| (props.mesh(tree.prop), tree.transform, light_of(tree))));
    Ok(Standing {
        rising: things.rising(),
        lanterns: things.lanterns(),
        roofs: Arc::new(things.shelters().collect()),
        casting: Arc::new(casting),
        around,
        forest,
        things,
    })
}

/// The trees and the rocks where nobody gets to: outside of the map.
fn beyond_the_border(source: &Source, at: At) -> (Vec<Object>, Vec<Object>) {
    /// One try for each square of this many metres.
    const STEP: f32 = 5.0;
    /// The first trees stand this far from the border.
    const FROM: f32 = 7.0;
    let (mut trees, mut rocks) = (Vec::new(), Vec::new());
    let (corner, layout) = (corner_of(at), &*source.layout);
    let (min, max) = (Vec2::from(source.bare.min), Vec2::from(source.bare.max));
    let is_inside = corner.cmpge(min).all() && (corner + SIDE).cmple(max).all();
    if is_inside || source.bare.scene.look.beyond != Beyond::Forest {
        return (trees, rocks);
    }
    let mut random = layout.random_at(5, corner);
    let steps = (SIDE / STEP) as u32;
    for (x, z) in (0..steps).flat_map(|x| (0..steps).map(move |z| (x, z))) {
        let jitter = Vec2::new(random.range(0.15, 0.85), random.range(0.15, 0.85));
        let at = corner + (Vec2::new(x as f32, z as f32) + jitter) * STEP;
        let [keep, what, size] = [0; 3].map(|_| random.unit());
        let (yaw, light) = (random.angle(), random.range(0.82, 1.1));
        let outside = (min - at).max(at - max).max_element();
        if outside < FROM || layout.on_way(at) > -2.5 {
            continue;
        }
        // Dense near the border, sparse far away.
        let share = 0.16 + 0.2 * (1.0 - outside / 70.0).max(0.0);
        let (prop, role, scale) = if keep < share {
            (
                forest::kind(layout, at, what),
                Role::Forest,
                1.0 + 0.7 * size,
            )
        } else if keep > 0.985 {
            (Prop::Rock, Role::Beyond, 0.6 + 1.3 * size)
        } else {
            continue;
        };
        let placed = dressing::Placed {
            prop,
            at,
            lift: 0.0,
            yaw,
            scale,
            light,
        };
        let object = plan::object(&layout.land, role, &placed);
        if layout.keeps(&object) {
            let list = if role == Role::Forest {
                &mut trees
            } else {
                &mut rocks
            };
            list.push(object);
        }
    }
    (trees, rocks)
}

fn grow(gpu: &Uploads, tools: &Tools, source: &Source, at: At) -> Result<Green, ModelError> {
    /// How far outside the border plants grow.
    const PLANTS_BEYOND: f32 = 28.0;
    let (map, layout) = (source.here(at), &*source.layout);
    let square = (corner_of(at), SIDE);
    let plants = dressing::plants_on(&map, layout, PLANTS_BEYOND, square);
    let planted = |plants: &[dressing::Placed]| {
        let plants = plants.iter();
        let plants = plants.map(|p| plan::object(&layout.land, Role::Plant, p));
        patches(&plants.filter(|p| layout.keeps(p)).collect::<Vec<_>>())
    };
    let (_, rocks) = beyond_the_border(source, at);
    let turf = Turf::among(&map, layout, &tools.floor, turf::rooted(&rocks));
    let patches = planted(&plants.green);
    let bushes = patches.iter().flat_map(|patch| &patch.plants);
    let bushes = bushes.filter(|(prop, ..)| *prop == Prop::Bush);
    let casting = bushes.map(|(prop, _, at, look)| (tools.props.mesh(*prop), *at, *look));
    Ok(Green {
        casting: Arc::new(casting.collect()),
        grass: Field::on_square(gpu, &tools.props.grass, &turf, square)?,
        patches,
        tufts: planted(&plants.tufts),
    })
}

/// How far each layer is wanted from the eye, in metres.
#[derive(Debug, Clone, Copy)]
struct Reach {
    /// How far one sees.
    horizon: f32,
    green: f32,
}

/// The state of the world around the eye.
pub(super) struct Now {
    source: Arc<Source>,
    pieces: HashMap<At, Piece>,
    /// What the crew has been asked for, and whether the map is another one since.
    waiting: HashMap<(At, Layer), bool>,
    pub lit: Option<Box<Lit>>,
    /// The window that is being worked out.
    lighting: Option<At>,
    /// The light has to be worked out again although the eye has not moved.
    relight: bool,
    /// What rises on all pieces, as long as it is known.
    pub rising: Vec<(Rising, Vec3)>,
    stands_new: bool,
    /// The light or what rises is another one than in the picture before.
    changed: bool,
    /// The map was changed, and nobody was asked for the pieces since.
    unasked: bool,
    /// The last state of the map, as long as nobody sorts it.
    change: Option<Box<Change>>,
    /// Somebody sorts the one before.
    sorting: bool,
    /// What was changed since the last [`Scenery::settled`].
    touched: Vec<(Vec2, Vec2)>,
    /// Nothing is changed any more for now, but that has not been acted on.
    settles: bool,
    /// Where the eye was, and which way it goes: metres in a second.
    eye: Option<Vec2>,
    heading: Vec2,
    crew: Crew,
}

pub(super) struct Streamed {
    now: RefCell<Now>,
    tools: Arc<Tools>,
    cobbles: Cobbles,
    at_sea: Option<Arc<AtSea>>,
    /// Loaded once, so that no piece has to wait for a model.
    models: AllModels,
    /// Of the sails.
    angle: Cell<f32>,
}

/// How a picture is to be drawn.
pub(super) struct View<'a> {
    pub eye: Vec3,
    /// Metres.
    pub horizon: f32,
    pub options: &'a GrassOptions,
    /// Nothing of the pieces is drawn, so none are asked for.
    pub afar: bool,
    /// Everything has to be there, however long that takes.
    pub patient: bool,
}

impl Streamed {
    pub fn new(
        uploads: &Uploads,
        props: &Arc<Props>,
        map: &MapDef,
        layout: &Arc<Layout>,
        at_shore: &dyn Fn(&Placed) -> bool,
        at_sea: Option<AtSea>,
    ) -> Result<Self, ModelError> {
        let files = props.reader();
        let models = things::all_models(uploads, (props, &files), &map.scene.things)?;
        // As the squares of the grass lie, and so large that nothing is outside of it.
        let corner = corner_of(piece_at(Vec2::from(map.min) - BEYOND - SIDE));
        let high = corner_of(piece_at(Vec2::from(map.max) + BEYOND + 2.0 * SIDE));
        let has_cliffs = ground::has_cliffs(layout);
        // With all that a ground looks like from close by.
        let mut sample = MeshData::plane(1.0);
        sample = sample.textured(ground::material(&props.textures, has_cliffs));
        finish(props, &mut sample);
        let material = sample.textured.pop().map(|part| part.material);
        let material = material.ok_or_else(|| ModelError::InvalidMesh("no ground".into()))?;
        let tools = Arc::new(Tools {
            props: props.clone(),
            files,
            floor: Floor {
                corner,
                size: high - corner,
                paved: Vec::new(),
            },
            material: material.clone(),
        });
        let source = Source::new(map, layout.clone(), at_shore, None);
        let crew = Crew::new(uploads, &tools);
        Ok(Self {
            now: RefCell::new(Now {
                source: Arc::new(source),
                pieces: HashMap::new(),
                waiting: HashMap::new(),
                lit: None,
                lighting: None,
                relight: false,
                rising: Vec::new(),
                stands_new: false,
                changed: false,
                unasked: false,
                change: None,
                sorting: false,
                touched: Vec::new(),
                settles: false,
                eye: None,
                heading: Vec2::ZERO,
                crew,
            }),
            cobbles: Cobbles::alone(layout.clone(), material),
            tools,
            at_sea: at_sea.map(Arc::new),
            models,
            angle: Cell::new(0.35),
        })
    }

    pub fn forges(&self) -> Vec<Vec3> {
        self.models.forges.clone()
    }

    /// Waits until what somebody at this place sees first is there.
    pub fn wait_for(&self, at: Vec3) {
        let mut now = self.now.borrow_mut();
        let reach = Reach {
            horizon: NEEDED_GROUND,
            green: NEEDED,
        };
        let start = Instant::now();
        while !now.is_there(at) && start.elapsed() < Duration::from_secs(30) {
            now.order(at, reach);
            now.light(at, self.at_sea.as_ref());
            let Ok(done) = now.crew.done.recv_timeout(Duration::from_secs(5)) else {
                tracing::error!("nobody builds the world");
                return;
            };
            now.take(done);
        }
        tracing::info!(pieces = now.pieces.len(), took = ?start.elapsed(), "the world around the start");
    }

    pub fn is_there(&self, at: Vec3) -> bool {
        self.now.borrow().is_there(at)
    }

    /// Whether pieces of ground or things are being built because the map was changed.
    pub fn is_catching_up(&self) -> bool {
        let now = self.now.borrow();
        let is_changed = |(at, layer): &(At, Layer)| {
            let piece = now.pieces.get(at);
            *layer != Layer::Green && piece.is_some_and(|piece| piece.stale.contains(layer))
        };
        now.unasked || now.is_changing() || now.waiting.keys().any(is_changed)
    }

    pub fn is_laid(&self, at: Vec2) -> bool {
        let now = self.now.borrow();
        let piece = now.pieces.get(&piece_at(at));
        piece.is_some_and(|piece| piece.ground.is_some())
    }

    pub fn is_built(&self, at: Vec2) -> bool {
        let now = self.now.borrow();
        let piece = now.pieces.get(&piece_at(at));
        piece.is_some_and(|piece| piece.things.is_some())
    }

    pub fn missing(&self) -> usize {
        let now = self.now.borrow();
        now.waiting.len() + usize::from(now.lighting.is_some()) + usize::from(now.is_changing())
    }

    /// What there is now: the light, and what rises from the pieces.
    pub fn now(&self) -> Ref<'_, Now> {
        self.now.borrow()
    }

    /// Before anything is drawn: asks for what is missing around the eye, takes what is
    /// finished and lets go of what is far away. Returns whether the lanterns or what rises
    /// are others now.
    pub fn follow(&self, ctx: &Context, view: &View) -> bool {
        let now = &mut *self.now.borrow_mut();
        let eye = view.eye;
        let at = Vec2::new(eye.x, eye.z);
        let passed = ctx.frame_dt().max(1e-3);
        if let Some(before) = now.eye.replace(at) {
            let way = (at - before) / passed;
            // Whoever is elsewhere at once goes nowhere.
            let way = if way.length() > 400.0 {
                Vec2::ZERO
            } else {
                way
            };
            now.heading = now.heading.lerp(way, (passed * 4.0).min(1.0));
        }
        let plants = view.options.scene.view.plants();
        let reach = Reach {
            horizon: view.horizon.min(FARTHEST),
            green: grass::farthest(view.options).max(PLANTS_FADE.1 * plants) + 6.0,
        };
        let start = Instant::now();
        while start.elapsed() < TAKEN {
            let Ok(done) = now.crew.done.try_recv() else {
                break;
            };
            now.take(done);
        }
        now.go_on();
        if view.afar {
            return std::mem::take(&mut now.changed);
        }
        now.let_go(at, reach);
        now.order(eye, reach);
        now.light(eye, self.at_sea.as_ref());
        while view.patient
            && !(now.waiting.is_empty() && now.lighting.is_none() && !now.is_changing())
        {
            let Ok(done) = now.crew.done.recv_timeout(Duration::from_secs(20)) else {
                tracing::error!("nobody builds the world");
                break;
            };
            now.take(done);
            now.go_on();
            now.order(eye, reach);
            now.light(eye, self.at_sea.as_ref());
        }
        if std::mem::take(&mut now.stands_new) {
            let mut pieces: Vec<_> = now.pieces.iter().collect();
            pieces.sort_unstable_by_key(|(at, _)| **at);
            let standing = pieces.into_iter().filter_map(|(_, p)| p.things.as_ref());
            let rising: Vec<_> = standing.flat_map(|s| s.rising.iter().copied()).collect();
            now.changed |= rising != now.rising;
            now.rising = rising;
        }
        std::mem::take(&mut now.changed)
    }

    pub fn draw(&self, ctx: &mut Context, moment: &Moment, options: &GrassOptions) {
        let now = self.now.borrow();
        let props = &self.tools.props;
        let eye = moment.sight.origin;
        let here = Vec2::new(eye.x, eye.z);
        let viewport = ctx.viewport();
        let aspect = viewport.x / viewport.y.max(1.0);
        let camera = *ctx.camera();
        let mut seen: Vec<(&At, &Piece)> = now.pieces.iter().collect();
        seen.retain(|(at, piece)| {
            let far = distance(**at, here);
            far < AROUND || (far < moment.horizon && is_seen(&camera, aspect, **at, piece))
        });
        // The same order in every picture.
        seen.sort_unstable_by_key(|(at, _)| **at);

        let raised = ctx.effects().surface_detail == SurfaceDetail::Displacement;
        for ground in seen.iter().filter_map(|(_, piece)| piece.ground.as_ref()) {
            let meshes = if raised && !ground.sunk.is_empty() {
                &ground.sunk
            } else {
                &ground.meshes
            };
            for mesh in meshes {
                ctx.draw(mesh, Mat4::IDENTITY, Color::WHITE);
            }
        }
        if raised {
            let near = seen.iter().filter(|(at, _)| distance(**at, here) < 20.0);
            let near = near.filter_map(|(_, piece)| piece.ground.as_ref());
            let paved = near.flat_map(|ground| ground.paved.iter().copied());
            let floor = &self.tools.floor;
            self.cobbles.raise(ctx, paved.map(|block| (block, floor)));
        } else {
            self.cobbles.clear();
        }

        let angle = things::turned_on(self.angle.get(), moment);
        self.angle.set(angle);
        let standing = || seen.iter().filter_map(|(_, piece)| piece.things.as_ref());
        for standing in standing() {
            standing.things.draw_turned(ctx, moment, angle);
            for (prop, places) in &standing.around {
                ctx.draw_instanced(&props.mesh(*prop), places.iter().copied());
            }
        }
        let forest = standing().flat_map(|standing| &standing.forest);
        draw_forest(
            props,
            ctx,
            forest,
            &moment.sight,
            moment.distance,
            moment.horizon,
        );

        let view = options.scene.view;
        let green = || seen.iter().filter_map(|(_, piece)| piece.green.as_ref());
        draw_plants(
            props,
            ctx,
            eye,
            green().flat_map(|green| &green.patches),
            view,
        );
        match grass::begin(ctx, options) {
            Some(density) => green().for_each(|green| green.grass.draw_all(ctx, density)),
            None => draw_plants(
                props,
                ctx,
                eye,
                green().flat_map(|green| &green.tufts),
                view,
            ),
        }
    }

    pub fn has_roof(&self, ears: Vec3) -> bool {
        let now = self.now.borrow();
        now.lit
            .as_ref()
            .is_some_and(|lit| lit.rained_on.has_roof(ears))
    }

    /// Asks the things of all pieces that there are.
    pub fn each_things(&self, mut ask: impl FnMut(&ThingScene)) {
        let now = self.now.borrow();
        let standing = now
            .pieces
            .values()
            .filter_map(|piece| piece.things.as_ref());
        standing.for_each(|standing| ask(&standing.things));
    }

    /// The ground of the map is another one in these areas.
    pub fn set_ground(&mut self, map: &MapDef, layout: &Arc<Layout>, touched: &Touched) {
        let areas: Vec<_> = touched.heights.into_iter().chain(touched.cover).collect();
        self.cobbles.relaid(layout.clone(), &areas);
        self.now
            .get_mut()
            .change(map, layout, &areas, &touched.grass);
    }

    pub fn set_things(&mut self, map: &MapDef, layout: &Arc<Layout>) {
        self.now.get_mut().change(map, layout, &[], &[]);
    }

    /// Nothing is changed any more for now: what follows from the changes may be made.
    pub fn settle(&mut self) {
        self.now.get_mut().settles = true;
    }
}

/// Whether a camera may see something of a piece.
fn is_seen(camera: &Camera, aspect: f32, at: At, piece: &Piece) -> bool {
    let corner = corner_of(at) + SIDE * 0.5;
    let (low, high) = piece.ground.as_ref().map_or((0.0, 0.0), |g| g.heights);
    let (low, high) = if low <= high { (low, high) } else { (0.0, 0.0) };
    let middle = Vec3::new(corner.x, (low + high + TALL) * 0.5, corner.y);
    let radius = (SIDE * 0.71).hypot((high + TALL - low) * 0.5) + 4.0;
    let way = middle - camera.position;
    let away = way.length();
    if away < radius + 1.0 {
        return true;
    }
    let ahead = (camera.target - camera.position).normalize_or(Vec3::NEG_Z);
    // From the middle of the picture to its corner.
    let to_corner = ((camera.fov_y * 0.5).tan() * aspect.hypot(1.0)).atan();
    let off = (way / away).dot(ahead).clamp(-1.0, 1.0).acos();
    off < to_corner + (radius / away).asin()
}

/// Which level of the ground is wanted so far away. `now`: the one that is there.
fn level_for(distance: f32, now: Option<usize>) -> usize {
    let kept = |level: usize| {
        if now.is_some_and(|now| now <= level) {
            KEPT_FINE
        } else {
            0.0
        }
    };
    if distance < FINE + kept(0) {
        0
    } else if distance < MIDDLE + kept(1) {
        1
    } else {
        2
    }
}

impl Now {
    fn is_there(&self, at: Vec3) -> bool {
        /// The camera, around which the pieces are, stands beside whom it looks at.
        const ASIDE: f32 = 16.0;
        let here = Vec2::new(at.x, at.z);
        let near = between(here - NEEDED_GROUND, here + NEEDED_GROUND);
        let mut near = near.filter(|at| self.source.exists(*at));
        let stands = near.all(|at| {
            let far = distance(at, here);
            let piece = self.pieces.get(&at);
            let laid = piece.and_then(|p| p.ground.as_ref()).map(|g| g.level);
            far > NEEDED_GROUND
                || laid.is_some_and(|level| {
                    level <= level_for(far + ASIDE, None)
                        && piece.is_some_and(|p| {
                            p.things.is_some() && (far > NEEDED || p.green.is_some())
                        })
                })
        });
        let lit = self.lit.as_ref();
        let off = |middle: At| (here - corner_of(middle) - SIDE * 0.5).abs().max_element();
        stands && lit.is_some_and(|lit| off(lit.middle) < OFF + ASIDE)
    }

    /// Asks the crew for what is missing.
    fn order(&mut self, eye: Vec3, reach: Reach) {
        // Some more than there are threads, so that none waits for the next frame.
        let most = self.crew.threads.len() + 4;
        self.unasked &= self.waiting.len() >= most;
        if self.waiting.len() >= most {
            return;
        }
        let here = Vec2::new(eye.x, eye.z);
        let ahead = self.heading.normalize_or_zero() * (self.heading.length() / 12.0).min(1.0);
        let mut wanted: Vec<(f32, At, Layer, usize)> = Vec::new();
        // The window of the light has to be complete, whatever else is seen.
        let lit = SIDE * (WINDOW as f32 * 0.5 + 0.5) + OFF;
        let farthest = reach.horizon.max(lit);
        for at in between(here - farthest, here + farthest) {
            let far = distance(at, here);
            if far > farthest || !self.source.exists(at) {
                continue;
            }
            let none = Piece::default();
            let piece = self.pieces.get(&at).unwrap_or(&none);
            let way = (corner_of(at) + SIDE * 0.5 - here).normalize_or_zero();
            let urgent = |layer: Layer, much: f32| {
                let stale = piece.stale.contains(&layer);
                // What somebody has just changed comes before all.
                if stale {
                    far - 1000.0
                } else {
                    far * much * (1.0 - 0.45 * way.dot(ahead))
                }
            };
            let laid = piece.ground.as_ref().map(|ground| ground.level);
            let level = level_for(far, laid);
            match laid {
                // Something to stand on first, whatever it looks like.
                None if level == 0 && far > 1.0 => {
                    wanted.push((urgent(Layer::Ground, 0.3), at, Layer::Ground, 1));
                }
                None => wanted.push((urgent(Layer::Ground, 0.3), at, Layer::Ground, level)),
                Some(laid) if laid != level || piece.stale.contains(&Layer::Ground) => {
                    // One that is finer than needed can wait.
                    let much = if laid < level { 2.0 } else { 1.0 };
                    wanted.push((urgent(Layer::Ground, much), at, Layer::Ground, level));
                }
                Some(_) => {}
            }
            if piece.things.is_none() || piece.stale.contains(&Layer::Things) {
                wanted.push((urgent(Layer::Things, 0.6), at, Layer::Things, 0));
            }
            let is_green = piece.green.is_some() && !piece.stale.contains(&Layer::Green);
            if far < reach.green && !is_green {
                wanted.push((urgent(Layer::Green, 1.0) + 5.0, at, Layer::Green, 0));
            }
        }
        wanted.sort_by(|a, b| a.0.total_cmp(&b.0));
        for (_, at, layer, level) in wanted {
            if self.waiting.len() >= most {
                return;
            }
            if self.waiting.contains_key(&(at, layer)) {
                continue;
            }
            self.waiting.insert((at, layer), false);
            let order = match layer {
                Layer::Ground => Order::Ground(at, level),
                Layer::Things => Order::Things(at),
                Layer::Green => Order::Green(at),
            };
            self.crew.ask(&self.source, order);
        }
    }

    fn take(&mut self, done: Done) {
        let mut waited = |at: At, layer: Layer| self.waiting.remove(&(at, layer)).unwrap_or(false);
        let (at, layer, old) = match done {
            Done::Ground(at, laid) => {
                let old = waited(at, Layer::Ground);
                self.pieces.entry(at).or_default().ground = Some(laid);
                (at, Layer::Ground, old)
            }
            Done::Things(at, standing) => {
                let old = waited(at, Layer::Things);
                self.pieces.entry(at).or_default().things = Some(*standing);
                self.stands_new = true;
                (at, Layer::Things, old)
            }
            Done::Green(at, green) => {
                let old = waited(at, Layer::Green);
                self.pieces.entry(at).or_default().green = Some(green);
                (at, Layer::Green, old)
            }
            Done::Light(lit) => {
                self.lit = Some(lit);
                self.lighting = None;
                self.changed = true;
                tracing::debug!("new light");
                return;
            }
            Done::Sorted(change, source, differ) => {
                self.sorting = false;
                self.unasked = true;
                let old = std::mem::replace(&mut self.source, source);
                self.crew.ask(&self.source, Order::Old(old));
                self.is_other(&change, differ);
                return;
            }
        };
        let stale = &mut self.pieces.entry(at).or_default().stale;
        if old {
            stale.insert(layer);
        } else {
            stale.remove(&layer);
        }
    }

    fn let_go(&mut self, here: Vec2, reach: Reach) {
        let lit = SIDE * (WINDOW as f32 * 0.5 + 0.5) + OFF;
        let farthest = reach.horizon.max(lit) + KEPT;
        let gone = self
            .pieces
            .iter()
            .filter(|(at, _)| distance(**at, here) > farthest);
        let gone: Vec<At> = gone.map(|(at, _)| *at).take(LET_GO).collect();
        let mut bin: Vec<Piece> = Vec::new();
        for at in gone {
            self.stands_new = true;
            bin.extend(self.pieces.remove(&at));
        }
        for (at, piece) in &mut self.pieces {
            if bin.len() < LET_GO && distance(*at, here) > reach.green + KEPT {
                if let Some(green) = piece.green.take() {
                    bin.push(Piece {
                        green: Some(green),
                        ..Piece::default()
                    });
                }
            }
        }
        if !bin.is_empty() {
            self.crew.ask(&self.source, Order::Bin(bin));
        }
    }

    /// The piece in the middle of the window for an eye here. `now`: of the window there is.
    fn window(&self, eye: Vec3, now: Option<At>) -> At {
        let here = Vec2::new(eye.x, eye.z);
        let off = |at: At| (here - corner_of(at) - SIDE * 0.5).abs().max_element();
        now.filter(|at| off(*at) < OFF).unwrap_or(piece_at(here))
    }

    /// Lets the light be worked out again if the eye has left the middle of its window.
    fn light(&mut self, eye: Vec3, at_sea: Option<&Arc<AtSea>>) {
        if self.lighting.is_some() {
            return;
        }
        let before = self.lit.as_ref().map(|lit| lit.middle);
        let middle = self.window(eye, before);
        if before == Some(middle) && !self.relight {
            return;
        }
        let half = WINDOW / 2;
        let all = (-half..=half).flat_map(|x| (-half..=half).map(move |z| (x, z)));
        let all = all.map(|(x, z)| (middle.0 + x, middle.1 + z));
        let all: Vec<At> = all.filter(|at| self.source.exists(*at)).collect();
        let mut pieces = Vec::new();
        for at in &all {
            // Of a map that was changed nothing old may be in it.
            let changing = [Layer::Ground, Layer::Things];
            let piece = self.pieces.get(at);
            let piece = piece.filter(|p| !changing.iter().any(|layer| p.stale.contains(layer)));
            let whole = piece.and_then(|p| Some((p.ground.as_ref()?, p.things.as_ref()?, p)));
            let Some(whole) = whole else {
                return;
            };
            pieces.push(whole);
        }
        let (mut low, mut high) = (f32::INFINITY, f32::NEG_INFINITY);
        for (ground, ..) in &pieces {
            low = low.min(ground.heights.0);
            high = high.max(ground.heights.1);
        }
        if low > high {
            (low, high) = (0.0, 0.0);
        }
        let land = &self.source.layout.land;
        let feet = land.height(Vec2::new(eye.x, eye.z));
        // Whole metres: so the cells of two windows lie at the same places.
        let low = (low + LIT_AROUND.0).max(feet + LIT_FROM_EYE.0).floor();
        let high = (high + LIT_AROUND.1)
            .min(feet + LIT_FROM_EYE.1)
            .max(low + 10.0)
            .ceil();
        let corner = corner_of((middle.0 - half, middle.1 - half));
        let end = corner + SIDE * WINDOW as f32;
        let mut lanterns: Vec<Lantern> = Vec::new();
        for (_, standing, _) in &pieces {
            lanterns.extend(&standing.lanterns);
        }
        let on_shore = at_sea.into_iter().flat_map(|sea| &sea.lanterns);
        lanterns.extend(on_shore.filter(|lantern| {
            let at = Vec2::new(lantern.place.x, lantern.place.z);
            at.cmpge(corner).all() && at.cmplt(end).all()
        }));
        let green = pieces.iter().filter_map(|(.., piece)| piece.green.as_ref());
        let things = pieces
            .iter()
            .map(|(_, standing, _)| standing.casting.clone());
        let order = Order::Light {
            middle,
            corners: (
                Vec3::new(corner.x, low, corner.y),
                Vec3::new(end.x, high, end.y),
            ),
            casting: things.chain(green.map(|g| g.casting.clone())).collect(),
            ground: pieces
                .iter()
                .flat_map(|(g, ..)| g.meshes.iter().cloned())
                .collect(),
            roofs: pieces
                .iter()
                .map(|(_, standing, _)| standing.roofs.clone())
                .collect(),
            lanterns,
            at_sea: at_sea.cloned(),
        };
        self.lighting = Some(middle);
        self.relight = false;
        self.crew.ask(&self.source, order);
    }

    /// Another state of the map takes the place of the one before, as soon as it is sorted.
    fn change(
        &mut self,
        map: &MapDef,
        layout: &Arc<Layout>,
        ground: &[(Vec2, Vec2)],
        grass: &[(Vec2, Vec2)],
    ) {
        // What was not begun yet is not worth beginning.
        let before = self.change.take();
        let (mut all, mut grown) = before.map_or_else(Default::default, |c| (c.ground, c.grass));
        all.extend(ground);
        grown.extend(grass);
        self.change = Some(Box::new(Change {
            map: map.clone(),
            layout: layout.clone(),
            ground: all,
            grass: grown,
        }));
    }

    fn is_changing(&self) -> bool {
        self.sorting || self.change.is_some() || self.settles
    }

    /// With changes of the map, one after the other.
    fn go_on(&mut self) {
        if self.sorting {
            return;
        }
        if let Some(change) = self.change.take() {
            self.sorting = true;
            self.crew.ask(&self.source, Order::Sort(change));
        } else if std::mem::take(&mut self.settles) {
            for (low, high) in std::mem::take(&mut self.touched) {
                for at in between(low, high) {
                    self.stale(at, Layer::Green);
                    // Things stand on the ground, and trees beyond the border do as well.
                    self.stale(at, Layer::Things);
                }
            }
            self.relight = true;
        }
    }

    /// `differ`: where other things stand.
    fn is_other(&mut self, change: &Change, differ: Vec<At>) {
        for (low, high) in &change.ground {
            // Edges wander, light falls over a slope, and a block goes by those beside it.
            const MORE: f32 = BLOCK + 1.5;
            let grounds = between(*low - MORE, *high + MORE);
            grounds.for_each(|at| self.stale(at, Layer::Ground));
        }
        for (low, high) in &change.grass {
            between(*low, *high).for_each(|at| self.stale(at, Layer::Green));
        }
        self.touched.extend(&change.ground);
        for at in differ {
            self.stale(at, Layer::Things);
            let corner = corner_of(at);
            self.touched.push((corner + 1.0, corner + SIDE - 1.0));
        }
    }

    fn stale(&mut self, at: At, layer: Layer) {
        if let Some(piece) = self.pieces.get_mut(&at) {
            piece.stale.insert(layer);
        }
        if let Some(waiting) = self.waiting.get_mut(&(at, layer)) {
            *waiting = true;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing;

    #[test]
    fn pieces_and_places() {
        assert_eq!(piece_at(Vec2::new(-0.5, 40.0)), (-1, 1));
        assert_eq!(corner_of((-1, 1)), Vec2::new(-40.0, 40.0));
        assert_eq!(distance((0, 0), Vec2::new(20.0, 5.0)), 0.0);
        assert_eq!(distance((1, 0), Vec2::new(10.0, 5.0)), 30.0);
        let all: Vec<At> = between(Vec2::new(-1.0, 1.0), Vec2::new(41.0, 2.0)).collect();
        assert_eq!(all, [(-1, 0), (0, 0), (1, 0)]);
    }

    #[test]
    fn the_ground_does_not_go_to_and_fro_between_levels() {
        assert_eq!(level_for(FINE - 1.0, None), 0);
        assert_eq!(level_for(FINE + 1.0, None), 1);
        assert_eq!(level_for(FINE + 1.0, Some(0)), 0, "what is there is kept");
        assert_eq!(level_for(FINE + KEPT_FINE + 1.0, Some(0)), 1);
        assert_eq!(level_for(FINE - 1.0, Some(1)), 0);
        assert_eq!(level_for(MIDDLE + 1.0, Some(1)), 1);
        assert_eq!(level_for(MIDDLE + 1.0, Some(2)), 2);
    }

    #[test]
    fn a_piece_behind_the_camera_is_not_seen() {
        let camera = Camera::look_at(Vec3::new(20.0, 5.0, 20.0), Vec3::new(20.0, 5.0, -100.0));
        let piece = Piece::default();
        assert!(is_seen(&camera, 1.8, (0, -4), &piece));
        assert!(is_seen(&camera, 1.8, (0, 0), &piece), "the one it is in");
        assert!(!is_seen(&camera, 1.8, (0, 4), &piece));
        assert!(!is_seen(&camera, 1.8, (6, 0), &piece));
    }

    /// The sorted map, and what the shore would draw: nothing.
    fn source(map: &MapDef, before: Option<&Source>) -> Source {
        Source::new(map, Arc::new(Layout::of(map)), &|_| false, before)
    }

    #[test]
    fn each_thing_is_on_one_piece_and_a_moved_one_changes_two() {
        let data = testing::data();
        let mut map = data.maps["meadow"].clone();
        let before = source(&map, None);
        let count: usize = before.things.values().map(Vec::len).sum();
        assert_eq!(count, map.scene.things.len());

        let again = source(&map, Some(&before));
        assert_eq!(before.digests, again.digests);

        let scene = Arc::make_mut(&mut map.scene);
        let from = piece_at(things::stands_at(&scene.things[0]));
        scene.things[0].at[0] += SIDE;
        let to = (from.0 + 1, from.1);
        let after = source(&map, Some(&before));
        let differ = |at: &At| before.digests.get(at) != after.digests.get(at);
        let all: HashSet<At> = before
            .digests
            .keys()
            .chain(after.digests.keys())
            .copied()
            .collect();
        let differ: HashSet<At> = all.into_iter().filter(differ).collect();
        assert_eq!(differ, HashSet::from([from, to]));
    }

    #[test]
    fn a_piece_beyond_the_border_is_the_same_each_time() {
        let data = testing::data();
        let map = &data.maps["meadow"];
        let source = source(map, None);
        let at = piece_at(Vec2::from(map.min) - 30.0);
        let trees = |at| {
            let (trees, rocks) = beyond_the_border(&source, at);
            let all = trees.into_iter().chain(rocks);
            all.map(|tree| tree.transform).collect::<Vec<_>>()
        };
        assert!(!trees(at).is_empty());
        assert_eq!(trees(at), trees(at));
        assert_ne!(trees(at), trees((at.0 - 1, at.1)));
        let middle = (Vec2::from(map.min) + Vec2::from(map.max)) * 0.5;
        assert!(
            trees(piece_at(middle)).is_empty(),
            "nothing by rules on the map"
        );
    }
}
