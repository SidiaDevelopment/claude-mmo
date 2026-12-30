//! Stones that stand out of the ground near the camera.
//!
//! The engine moves vertices by the height maps, which needs a mesh of many
//! small triangles. Such tiles are laid over the normal ground wherever there
//! is path or paving, and only near the camera.
//!
//! They only ever rise above the ground they lie on. For that the ground under
//! them is sunk a little, by as much as the usual stone is high, so that feet
//! still stand on the stones. This way no tile needs a hole in the ground, there
//! is no seam to close, and a tile that is not there yet is hardly missed. So a
//! thread makes them, and no frame has to wait for one.

use std::cell::RefCell;
use std::collections::{BTreeMap, HashMap};
use std::sync::mpsc::{channel, Receiver, Sender, TryRecvError};
use std::sync::Arc;
use std::thread::JoinHandle;
use std::time::Instant;

use engine::{Color, Context, Displacement, Mat4, Material, Mesh, MeshData, ModelError};
use engine::{Uploads, Vec2, Vec3};

use super::ground::{self, Block, Floor, Ground, BLOCK, FINE};
use super::land::{self, Land};
use super::layout::Layout;
use assets::Maker;

/// Vertices along each of the ground's finer squares: 10 cm apart, four across a
/// stone. Twice as many cost 2 ms of a frame at night and look nearly the same:
/// triangles of a few pixels are shaded several times over.
const SPLIT: u32 = 4;
/// Metres from the camera between which the stones sink into the ground. With
/// the camera far above there are none at all, which nobody can see.
const FADE: (f32, f32) = (6.0, 9.0);
/// Tiles are made this many metres before they are needed, and thrown away
/// when they are farther away than that by the second number.
const AHEAD: f32 = 3.0;
const KEPT: f32 = 10.0;
/// Tiles the thread is asked for at a time. The rest waits, as others may be nearer by then.
const ORDERS: usize = 4;

/// How far the ground lies below its usual place, fully covered with dirt and
/// with stones.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Sink([f32; 2]);

impl Sink {
    fn of(material: &Material) -> Self {
        let depth = |i: usize| {
            let height = material
                .layers
                .get(i)
                .and_then(|l| l.detail.height.as_ref());
            height.map_or(0.0, |h| h.metres * h.level)
        };
        Self([depth(0), depth(1)])
    }

    /// `layers` as in [`engine::Vertex::layers`].
    fn at(self, layers: [f32; 2]) -> f32 {
        let [dirt, stones] = layers.map(|cover| {
            let x = cover.clamp(0.0, 1.0);
            x * x * (3.0 - 2.0 * x)
        });
        let below = self.0[0] * dirt;
        -(below + (self.0[1] - below) * stones)
    }

    fn apply(self, mesh: &mut MeshData) {
        for vertex in &mut mesh.vertices {
            vertex.position[1] += self.at(vertex.layers);
        }
    }
}

pub struct Cobbles {
    layout: Arc<Layout>,
    material: Material,
    sink: Sink,
    /// The sunk ground, and what is known about it. Also keeps the textures of
    /// the tiles on the graphics device: uploading them again would take long.
    grounds: Vec<(BTreeMap<Block, Mesh>, Floor)>,
    tiles: RefCell<HashMap<Block, Tile>>,
    /// There from the first time that a tile is missing.
    mason: RefCell<Option<Mason>>,
}

struct Tile {
    /// `None`: only grass after all.
    mesh: Option<Mesh>,
    /// It is shown until there is one of the ground as it is now.
    old: bool,
}

struct Order {
    layout: Arc<Layout>,
    /// Without its list of squares.
    floor: Floor,
    block: Block,
}

/// The thread that makes tiles.
struct Mason {
    /// `None`: there is no thread, or no longer.
    orders: Option<Sender<Order>>,
    done: Receiver<(Block, Option<Mesh>)>,
    thread: Option<JoinHandle<()>>,
    /// What it has been asked for, and whether the ground is another one since.
    waiting: HashMap<Block, bool>,
}

impl Mason {
    fn new(uploads: Uploads, material: Material, sink: Sink) -> Self {
        let (orders, coming) = channel::<Order>();
        let (finished, done) = channel();
        let work = move || {
            for order in coming {
                let start = Instant::now();
                let block = order.block;
                let tile = tile(&order.layout, &order.floor, block, sink);
                let mesh = (!tile.indices.is_empty())
                    .then(|| uploads.create_mesh(&tile.textured(material.clone())));
                let mesh = mesh.transpose().unwrap_or_else(|error| {
                    // The ground is still there without it.
                    tracing::error!("cannot raise the stones: {error}");
                    None
                });
                tracing::debug!(?block, took = ?start.elapsed(), "laid stones");
                if finished.send((block, mesh)).is_err() {
                    break;
                }
            }
        };
        let thread = std::thread::Builder::new().name("stones".into());
        let thread = thread
            .spawn(work)
            .inspect_err(|problem| tracing::error!(%problem, "no raised stones"))
            .ok();
        Self {
            orders: thread.is_some().then_some(orders),
            done,
            thread,
            waiting: HashMap::new(),
        }
    }

    /// Puts the finished tiles to the others.
    fn collect(&mut self, tiles: &mut HashMap<Block, Tile>) {
        loop {
            match self.done.try_recv() {
                Ok((block, mesh)) => {
                    let old = self.waiting.remove(&block).unwrap_or(false);
                    tiles.insert(block, Tile { mesh, old });
                }
                Err(TryRecvError::Empty) => return,
                Err(TryRecvError::Disconnected) => {
                    if self.orders.take().is_some() {
                        tracing::error!("nobody raises stones any more");
                    }
                    return;
                }
            }
        }
    }

    /// `missing`: the most urgent one first.
    fn order<'a>(
        &mut self,
        layout: &Arc<Layout>,
        missing: impl Iterator<Item = (Block, &'a Floor)>,
    ) {
        let Some(orders) = &self.orders else {
            return;
        };
        for (block, floor) in missing {
            if self.waiting.len() >= ORDERS {
                return;
            }
            if self.waiting.contains_key(&block) {
                continue;
            }
            let order = Order {
                layout: layout.clone(),
                floor: Floor {
                    paved: Vec::new(),
                    ..*floor
                },
                block,
            };
            if orders.send(order).is_err() {
                return;
            }
            self.waiting.insert(block, false);
        }
    }
}

impl Drop for Mason {
    /// Waits for the few tiles it still makes: it uses the graphics card, which may be
    /// gone right after this.
    fn drop(&mut self) {
        self.orders = None;
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

/// The sunk ground before it is on the graphics card.
pub struct Sunk {
    flat: Material,
    sink: Sink,
    grounds: Vec<(Vec<(Block, MeshData)>, Floor)>,
}

impl Sunk {
    /// `grounds`: with their maps, all with the same material.
    pub fn new(grounds: Vec<(MeshData, Floor)>) -> Option<Self> {
        let first = grounds.first().and_then(|(mesh, _)| mesh.textured.first());
        let flat = first?.material.clone();
        let sink = Sink::of(&flat);
        let grounds = grounds.into_iter().map(|(mut mesh, floor)| {
            sink.apply(&mut mesh);
            (ground::pieces(&mesh), floor)
        });
        Some(Self {
            grounds: grounds.collect(),
            flat,
            sink,
        })
    }
}

/// The same ground as far below its usual place as the stones on it are high.
pub fn sunk(mesh: &MeshData) -> MeshData {
    let mut mesh = mesh.clone();
    if let Some(part) = mesh.textured.first() {
        Sink::of(&part.material).apply(&mut mesh);
    }
    mesh
}

impl Cobbles {
    /// Without any ground, for whoever draws that himself: only for [`Self::raise`].
    /// `flat`: the material of the ground.
    pub fn alone(layout: Arc<Layout>, flat: Material) -> Self {
        Self {
            layout,
            sink: Sink::of(&flat),
            material: raised(flat),
            grounds: Vec::new(),
            tiles: RefCell::default(),
            mason: RefCell::default(),
        }
    }

    pub fn new(
        gpu: &dyn Maker,
        layout: Arc<Layout>,
        sunk: Option<Sunk>,
    ) -> Result<Option<Self>, ModelError> {
        let Some(Sunk {
            flat,
            sink,
            grounds,
        }) = sunk
        else {
            return Ok(None);
        };
        let grounds = grounds.into_iter().map(|(pieces, floor)| {
            let pieces = pieces.into_iter();
            let pieces = pieces.map(|(at, piece)| Ok((at, gpu.create_mesh(&piece)?)));
            Ok((pieces.collect::<Result<_, _>>()?, floor))
        });
        Ok(Some(Self {
            layout,
            material: raised(flat),
            sink,
            grounds: grounds.collect::<Result<_, ModelError>>()?,
            tiles: RefCell::default(),
            mason: RefCell::default(),
        }))
    }

    /// The ground is another one now, but it looks different only in these pieces.
    /// `pieces`: each for the grounds in their order. `areas`: where exactly it is another.
    pub fn replace(
        &mut self,
        gpu: &dyn Maker,
        layout: Arc<Layout>,
        pieces: &[(Block, [Ground; 2])],
        areas: &[(Vec2, Vec2)],
    ) -> Result<(), ModelError> {
        for (at, grounds) in pieces {
            for ((meshes, floor), ground) in self.grounds.iter_mut().zip(grounds) {
                floor.repave(*at, &ground.floor.paved);
                if ground.mesh.indices.is_empty() {
                    meshes.remove(at);
                    continue;
                }
                let mut mesh = ground.mesh.clone();
                self.sink.apply(&mut mesh);
                meshes.insert(*at, gpu.create_mesh(&mesh)?);
            }
        }
        self.relaid(layout, areas);
        Ok(())
    }

    /// The ground is another one between these corners: its stones are laid again.
    pub fn relaid(&mut self, layout: Arc<Layout>, areas: &[(Vec2, Vec2)]) {
        self.layout = layout;
        // Edges wander, and slopes are measured over a little distance.
        const MORE: f32 = 1.5;
        let mut tiles = self.tiles.borrow_mut();
        let mut mason = self.mason.borrow_mut();
        let made = tiles.iter_mut().map(|(block, tile)| (block, &mut tile.old));
        let waiting = mason.iter_mut().flat_map(|mason| &mut mason.waiting);
        for (block, old) in made.chain(waiting) {
            let corner = ground::corner_of(*block);
            *old |= areas.iter().any(|(low, high)| {
                corner.cmplt(*high + MORE).all() && (corner + BLOCK).cmpgt(*low - MORE).all()
            });
        }
    }

    /// Frees the memory of the tiles while nobody wants to see them.
    pub fn clear(&self) {
        self.tiles.borrow_mut().clear();
    }

    /// Draws the ground with its stones.
    pub fn draw(&self, ctx: &mut Context) {
        for (ground, _) in &self.grounds {
            for piece in ground.values() {
                ctx.draw(piece, Mat4::IDENTITY, Color::WHITE);
            }
        }
        let grounds = self.grounds.iter();
        self.raise(
            ctx,
            grounds.flat_map(|(_, floor)| floor.paved.iter().map(move |block| (*block, floor))),
        );
    }

    /// Draws the stones near the camera. `paved`: the squares that may have some, and the
    /// ground of each.
    pub fn raise<'a>(&self, ctx: &mut Context, paved: impl Iterator<Item = (Block, &'a Floor)>) {
        let eye = ctx.camera().position;
        let mut tiles = self.tiles.borrow_mut();
        let mut mason = self.mason.borrow_mut();
        if let Some(mason) = mason.as_mut() {
            mason.collect(&mut tiles);
        }
        tiles.retain(|block, _| distance(&self.layout.land, eye, *block) < FADE.1 + AHEAD + KEPT);
        let mut missing = Vec::new();
        for (block, floor) in paved {
            let distance = distance(&self.layout.land, eye, block);
            let tile = tiles.get(&block);
            if let Some(mesh) = tile.and_then(|tile| tile.mesh.as_ref()) {
                if distance < FADE.1 {
                    ctx.draw(mesh, Mat4::IDENTITY, Color::WHITE);
                }
            }
            if tile.is_none_or(|tile| tile.old) && distance < FADE.1 + AHEAD {
                missing.push((distance, block, floor));
            }
        }
        if missing.is_empty() {
            return;
        }
        missing.sort_by(|a, b| a.0.total_cmp(&b.0));
        let new = || Mason::new(ctx.uploads(), self.material.clone(), self.sink);
        let missing = missing.into_iter().map(|(_, block, floor)| (block, floor));
        mason.get_or_insert_with(new).order(&self.layout, missing);
    }
}

/// The ground's material for the tiles: never below the mesh.
fn raised(mut material: Material) -> Material {
    let details = material.layers.iter_mut().map(|layer| &mut layer.detail);
    for detail in details.chain([&mut material.detail]) {
        if let Some(height) = &mut detail.height {
            height.level = 0.0;
        }
    }
    material.displacement = Some(Displacement {
        spacing: ground::uv(Vec2::splat(BLOCK / (FINE * SPLIT) as f32)).x,
        fade_start: FADE.0,
        fade_end: FADE.1,
    });
    material
}

/// From a place to the nearest point of a block.
fn distance(land: &Land, from: Vec3, block: Block) -> f32 {
    let corner = ground::corner_of(block);
    let nearest = Vec2::new(from.x, from.z).clamp(corner, corner + BLOCK);
    from.distance(land.on(nearest))
}

/// Fine ground exactly in the plane of the coarse one: each of its triangles
/// lies in one of the coarse triangles, with the same mixture of layers. Empty
/// where only grass is.
fn tile(layout: &Layout, floor: &Floor, block: Block, sink: Sink) -> MeshData {
    const SIDE: usize = (FINE * SPLIT) as usize + 1;
    let corner = ground::corner_of(block);
    let shades = ground::shades(layout, corner);
    let at = |i: u32, j: u32| {
        let part = Vec2::new(i as f32, j as f32) / FINE as f32;
        let at = corner + part * BLOCK;
        let layers = ground::covers(layout, at);
        let height = layout.land.height(at) + sink.at(layers);
        let slope = layout.land.gradient(at);
        [layers[0], layers[1], height, slope.x, slope.y]
    };
    // Asking the land takes longest, and four squares meet at most corners.
    const CORNERS: u32 = FINE + 1;
    let known: Vec<_> = (0..CORNERS)
        .flat_map(|j| (0..CORNERS).map(move |i| (i, j)))
        .map(|(i, j)| at(i, j))
        .collect();
    let at = |i: u32, j: u32| known[(j * CORNERS + i) as usize];
    let mut mesh = MeshData::default();
    let mut known = vec![None; SIDE * SIDE];
    for (j, i) in (0..FINE).flat_map(|j| (0..FINE).map(move |i| (j, i))) {
        let corners = [at(i, j), at(i + 1, j), at(i, j + 1), at(i + 1, j + 1)];
        if corners
            .iter()
            .all(|[dirt, stone, ..]| dirt.max(*stone) <= 0.0)
        {
            continue;
        }
        let mut vertex = |x: u32, z: u32| {
            let (across, down) = (i * SPLIT + x, j * SPLIT + z);
            let slot = &mut known[down as usize * SIDE + across as usize];
            *slot.get_or_insert_with(|| {
                let inside = Vec2::new(x as f32, z as f32) / SPLIT as f32;
                let [dirt, stone, height, along_x, along_z] = between(&corners, inside);
                let part = Vec2::new(across as f32, down as f32) / (FINE * SPLIT) as f32;
                let color = ground::blend(&shades, part);
                let mut vertex = floor.vertex(corner + part * BLOCK, color, [dirt, stone]);
                land::raise(&mut vertex, height, Vec2::new(along_x, along_z));
                mesh.vertices.push(vertex);
                mesh.vertices.len() as u32 - 1
            })
        };
        for (z, x) in (0..SPLIT).flat_map(|z| (0..SPLIT).map(move |x| (z, x))) {
            let (a, b) = (vertex(x, z), vertex(x + 1, z));
            let (c, d) = (vertex(x, z + 1), vertex(x + 1, z + 1));
            mesh.indices.extend(ground::two_triangles(a, b, c, d));
        }
    }
    mesh
}

/// Between the corners of a square as [`ground::two_triangles`] has them.
fn between<const N: usize>([a, b, c, d]: &[[f32; N]; 4], at: Vec2) -> [f32; N] {
    std::array::from_fn(|i| {
        if at.x + at.y <= 1.0 {
            a[i] + at.x * (b[i] - a[i]) + at.y * (c[i] - a[i])
        } else {
            d[i] + (1.0 - at.x) * (c[i] - d[i]) + (1.0 - at.y) * (b[i] - d[i])
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::props::Textures;
    use crate::surface::Surfaces;
    use crate::testing;

    fn material(textures: &Textures) -> Material {
        let mut mesh = MeshData::cuboid(Vec3::ONE).textured(ground::material(textures, false));
        Surfaces::load(&testing::reader()).apply(textures, &mut mesh);
        mesh.textured.remove(0).material
    }

    #[test]
    fn tiles_lie_in_the_plane_of_the_ground_and_leave_out_only_grass() {
        let textures = Textures::load(&testing::reader()).unwrap();
        let sink = Sink::of(&material(&textures));
        assert!(sink.0[1] > sink.0[0] && sink.0[0] > 0.0);
        let map = &testing::lands().maps["town"];
        let layout = Layout::of(map);
        let [near, _] = ground::create(&textures, map, &layout, 70.0);
        let mut coarse = near.mesh;
        sink.apply(&mut coarse);
        // The triangles of a fine square on the path.
        let block = (0, -6);
        assert!(near.floor.paved.contains(&block));
        let tile = tile(&layout, &near.floor, block, sink);
        assert!(!tile.vertices.is_empty());
        let spacing = BLOCK / (FINE * SPLIT) as f32;
        for vertex in &tile.vertices {
            let place = Vec2::new(vertex.position[0], vertex.position[2]);
            let steps = (place - ground::corner_of(block)) / spacing;
            assert!((steps - steps.round()).length() < 1e-2);
            // Where the two have a vertex in common they are the same.
            let same = coarse.vertices.iter().filter(|v| {
                let other = Vec2::new(v.position[0], v.position[2]);
                other.distance(place) < 1e-3
            });
            for other in same {
                assert!((vertex.position[1] - other.position[1]).abs() < 1e-6);
                for i in 0..2 {
                    assert!((vertex.layers[i] - other.layers[i]).abs() < 1e-4);
                    assert!((vertex.lightmap_uv[i] - other.lightmap_uv[i]).abs() < 1e-6);
                    assert!((vertex.uv[i] - other.uv[i]).abs() < 1e-5);
                }
            }
        }
        // Whatever is not grass and not in a list would have no stones.
        for vertex in &coarse.vertices {
            let place = Vec2::new(vertex.position[0], vertex.position[2]);
            let sunk = vertex.position[1] < layout.land.height(place) - 1e-4;
            // Steep earth, which nobody laid, has no stones.
            if sunk && layout.on_way(place) > 0.0 {
                let touches = |b: &Block| {
                    let from = ground::corner_of(*b);
                    let (lo, hi) = (from - 1e-3, from + BLOCK + 1e-3);
                    place.cmpge(lo).all() && place.cmple(hi).all()
                };
                assert!(near.floor.paved.iter().any(touches), "{place}");
            }
        }
    }

    #[test]
    fn stones_stay_below_the_rings_on_the_ground() {
        let textures = Textures::load(&testing::reader()).unwrap();
        let material = material(&textures);
        for layer in &material.layers {
            let height = layer.detail.height.as_ref().unwrap();
            assert!(height.metres * (1.0 - height.level) < 0.02);
        }
        let raised = raised(material.clone());
        assert_eq!(Sink::of(&raised), Sink([0.0; 2]));
        let spacing = raised.displacement.unwrap().spacing;
        assert!((spacing - 0.02).abs() < 1e-6, "{spacing}");
    }

    #[test]
    fn without_height_maps_the_ground_stays_where_it_is() {
        let textures = Textures::load(&testing::reader()).unwrap();
        let sink = Sink::of(&ground::material(&textures, false));
        assert_eq!(sink.at([1.0, 1.0]), 0.0);
    }

    #[test]
    fn the_distance_is_to_the_nearest_point() {
        assert_eq!(
            distance(&Land::default(), Vec3::new(1.0, 3.0, 2.0), (0, 0)),
            3.0
        );
        assert_eq!(
            distance(&Land::default(), Vec3::new(-3.0, 0.0, 8.0), (0, 0)),
            5.0
        );
    }
}
