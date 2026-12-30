//! The ground: grass, the paved square and dirt paths.
//!
//! One material with three textures. Every vertex says how much of the ground
//! is dirt and how much is stone, and the engine mixes the textures so that
//! grass grows into the joints of the stones instead of ending at a line.

use std::collections::{BTreeMap, HashMap, HashSet};

use engine::{Color, Layer, Material, MeshData, TextureData, Vec2, Vertex};
use gamedata::MapDef;

use super::layout::Layout;
use super::parallel::all_side_by_side;
use super::props::Textures;

/// The ground is laid in squares of this many metres.
pub const BLOCK: f32 = 4.0;
/// Squares with an edge of path or paving have this many smaller ones on each
/// side, so that the edge can bend, and so have the most uneven ones of a hill.
pub const FINE: u32 = 10;
/// One repetition of the textures in metres.
const GRASS: f32 = 5.0;
const PAVED: f32 = 4.0;
/// Of the earth on steep banks.
const CLIFF: f32 = 3.4;
const CLIFF_DIMMED: f32 = 0.35;
/// How far the ground may be from where the heights have it, in metres. Less than
/// the raised stones and the grass hide.
const CLOSE: f32 = 0.01;
/// In a town with hundreds of small slopes: that is as deep as things stand in it.
const CLOSE_PAINTED: f32 = 0.025;
/// Squares outside the playable area that still count as near.
const NEAR: f32 = 2.0;

/// How a layer begins at its edge.
struct Edge {
    /// Of the engine's layers: how far bright parts are ahead of dark ones.
    relief: f32,
    /// How much more of it there is with every metre.
    slope: f32,
}

/// Earth breaks through the grass where it gets too steep.
const BARE: Edge = Edge {
    relief: 1.6,
    slope: 1.0,
};
/// Dirt frays over about a metre.
const DIRT: Edge = Edge {
    relief: 2.35,
    slope: 0.52,
};
/// Stones end one by one, each quite sharply.
const COBBLE: Edge = Edge {
    relief: 3.0,
    slope: 0.6,
};
/// Farther than this from an edge there is no mixture.
const PURE: f32 = 1.0;

impl Edge {
    /// [`Vertex::layers`] at `depth` metres inside the edge.
    fn cover(&self, depth: f32) -> f32 {
        (0.5 + depth * self.slope).clamp(-1.0, 2.0)
    }
}

/// A square of the ground: how many come before it along x and z.
pub type Block = (i32, i32);

/// Where a part of the ground is. Its light map lies flat over it.
#[derive(Clone)]
pub struct Floor {
    pub corner: Vec2,
    pub size: Vec2,
    /// The squares with something else than grass.
    pub paved: Vec<Block>,
}

pub struct Ground {
    pub mesh: MeshData,
    pub floor: Floor,
}

/// The ground near the playable area, and what lies farther out. The two are
/// apart so that the near one can have the finer light map.
pub fn create(
    textures: &Textures,
    map: &MapDef,
    layout: &Layout,
    surroundings: f32,
) -> [Ground; 2] {
    lay(textures, map, layout, surroundings, None)
}

/// The same, but only one of the squares that [`pieces`] makes of it.
pub fn lay_piece(
    textures: &Textures,
    map: &MapDef,
    layout: &Layout,
    surroundings: f32,
    piece: Block,
) -> [Ground; 2] {
    let first = (piece.0 * PIECE, piece.1 * PIECE);
    lay(textures, map, layout, surroundings, Some((first, PIECE)))
}

/// The same, but only a square of blocks: the first one, and how many there are along each
/// side.
pub fn lay_square(
    textures: &Textures,
    map: &MapDef,
    layout: &Layout,
    surroundings: f32,
    square: (Block, i32),
) -> [Ground; 2] {
    lay(textures, map, layout, surroundings, Some(square))
}

fn lay(
    textures: &Textures,
    map: &MapDef,
    layout: &Layout,
    surroundings: f32,
    only: Option<(Block, i32)>,
) -> [Ground; 2] {
    let first = ((Vec2::from(map.min) - surroundings) / BLOCK).floor();
    let last = ((Vec2::from(map.max) + surroundings) / BLOCK).ceil();
    let near = [
        (Vec2::from(map.min) / BLOCK).floor() - NEAR,
        (Vec2::from(map.max) / BLOCK).ceil() + NEAR,
    ];
    let mut blocks = Vec::new();
    let mut paved = HashSet::new();
    let mut splits = HashMap::new();
    // The blocks beside a piece say how its edge has to be divided.
    let range = |first: f32, last: f32, only: Option<(i32, i32)>| {
        let (first, last) = (first as i32, last as i32);
        only.map_or(first..last, |(from, side)| {
            first.max(from - 1)..last.min(from + side + 1)
        })
    };
    for ix in range(first.x, last.x, only.map(|((x, _), side)| (x, side))) {
        for iz in range(first.y, last.y, only.map(|((_, z), side)| (z, side))) {
            if layout
                .coast
                .is_some_and(|c| corner_of((ix, iz)).y >= c.edge)
            {
                continue;
            }
            blocks.push((ix, iz));
        }
    }
    let look = |block: &Block| {
        let edge = has_edge(layout, corner_of(*block));
        let middle = laid(layout, corner_of(*block) + BLOCK / 2.0);
        let is_paved = edge || middle.iter().any(|cover| *cover > 0.0);
        (is_paved, split(layout, *block, edge, is_paved))
    };
    // A single piece is one of many that are laid at the same time anyway.
    let looks = match only {
        Some(_) => blocks.iter().map(look).collect(),
        None => all_side_by_side(&blocks, look),
    };
    for (block, (is_paved, split)) in blocks.iter().zip(looks) {
        if is_paved {
            paved.insert(*block);
        }
        splits.insert(*block, split);
    }
    // The same for both parts, so that it is stored once.
    let material = material(textures, has_cliffs(layout));
    let build = |wanted: bool, from: Vec2, to: Vec2| {
        let mut here = blocks.clone();
        here.retain(|block| {
            let at = corner_of(*block) / BLOCK;
            let is_near = at.cmpge(near[0]).all() && at.cmplt(near[1]).all();
            is_near == wanted
                && only.is_none_or(|((x, z), side)| {
                    (x..x + side).contains(&block.0) && (z..z + side).contains(&block.1)
                })
        });
        let mut floor = Floor {
            corner: from * BLOCK,
            size: (to - from) * BLOCK,
            paved: Vec::new(),
        };
        let push = |share: &&[Block]| {
            let mut part = Part {
                mesh: MeshData::default(),
                layout,
                floor: &floor,
            };
            share.iter().for_each(|block| part.push(*block, &splits));
            part.mesh
        };
        let shares: Vec<&[Block]> = here.chunks(SHARE).collect();
        let parts = match only {
            Some(_) => shares.iter().map(push).collect(),
            None => all_side_by_side(&shares, push),
        };
        // One after the other, as if they had never been apart.
        let mut mesh = MeshData::default();
        for part in parts {
            let first = mesh.vertices.len() as u32;
            mesh.vertices.extend(part.vertices);
            mesh.indices.extend(part.indices.iter().map(|i| first + i));
        }
        here.retain(|block| paved.contains(block));
        floor.paved = here;
        Ground {
            mesh: mesh.textured(material.clone()),
            floor,
        }
    };
    [build(true, near[0], near[1]), build(false, first, last)]
}

/// So many blocks are laid at once by one processor core.
const SHARE: usize = 48;

/// Blocks along each side of a piece.
const PIECE: i32 = 5;

pub fn piece_of((x, z): Block) -> Block {
    (x.div_euclid(PIECE), z.div_euclid(PIECE))
}

/// The pieces that look different after something was changed between these corners.
pub fn pieces_around(low: Vec2, high: Vec2) -> Vec<Block> {
    // Edges wander, light falls over a slope, and a block goes by those beside it.
    const MORE: f32 = BLOCK + 1.5;
    let first = ((low - MORE) / BLOCK).floor().as_ivec2();
    let last = ((high + MORE) / BLOCK).floor().as_ivec2();
    let (first, last) = (piece_of(first.into()), piece_of(last.into()));
    let all = (first.0..=last.0).flat_map(|x| (first.1..=last.1).map(move |z| (x, z)));
    all.collect()
}

/// Cuts a ground into squares, so that only those that are seen have to be drawn, and only
/// those that change have to be made again.
pub fn pieces(mesh: &MeshData) -> Vec<(Block, MeshData)> {
    const SIDE: f32 = PIECE as f32 * BLOCK;
    let [part] = mesh.textured.as_slice() else {
        return vec![((0, 0), mesh.clone())];
    };
    let mut squares: BTreeMap<Block, (MeshData, HashMap<u32, u32>)> = BTreeMap::new();
    for triangle in mesh.indices.as_chunks::<3>().0 {
        let corners = triangle.map(|i| mesh.vertices[i as usize].position);
        let middle = |axis: usize| (corners[0][axis] + corners[1][axis] + corners[2][axis]) / 3.0;
        let square = (
            (middle(0) / SIDE).floor() as i32,
            (middle(2) / SIDE).floor() as i32,
        );
        let (piece, known) = squares.entry(square).or_default();
        for index in triangle {
            let new = *known.entry(*index).or_insert_with(|| {
                piece.vertices.push(mesh.vertices[*index as usize]);
                piece.vertices.len() as u32 - 1
            });
            piece.indices.push(new);
        }
    }
    let pieces = squares.into_iter();
    pieces
        .map(|(at, (piece, _))| (at, piece.textured(part.material.clone())))
        .collect()
}

/// The ground of a square seen from farther away: with a vertex every so many metres, `step`,
/// and nothing finer. `None` where there is only sea.
pub fn coarse(
    material: &Material,
    layout: &Layout,
    floor: &Floor,
    (corner, side): (Vec2, f32),
    step: f32,
) -> Option<MeshData> {
    // The land may end within it.
    let end = layout.coast.map_or(f32::INFINITY, |coast| coast.edge);
    let deep = side.min(end - corner.y);
    if deep <= 0.0 {
        return None;
    }
    let (columns, rows) = ((side / step).ceil() as u32, (deep / step).ceil() as u32);
    let mut mesh = MeshData::default();
    for iz in 0..=rows {
        for ix in 0..=columns {
            let off = Vec2::new(ix as f32, iz as f32) * step;
            let at = corner + off.min(Vec2::new(side, deep));
            let block = (at / BLOCK).floor();
            let shades = shades(layout, block * BLOCK);
            let color = blend(&shades, at / BLOCK - block);
            let mut vertex = floor.vertex(at, color, covers(layout, at));
            vertex.tangent = TANGENT;
            layout.land.raise(&mut vertex);
            mesh.vertices.push(vertex);
            if ix < columns && iz < rows {
                let a = iz * (columns + 1) + ix;
                let quad = two_triangles(a, a + 1, a + columns + 1, a + columns + 2);
                mesh.indices.extend(quad);
            }
        }
    }
    Some(mesh.textured(material.clone()))
}

/// Lets the edges of a square of ground hang down by so many metres: beside one that is
/// coarser or finer there would be gaps.
pub fn hem(mesh: &mut MeshData, (corner, side): (Vec2, f32), depth: f32) {
    let high = corner + side;
    // Bits: on which of the four edges a vertex is.
    let edges = |i: u32| {
        let [x, _, z] = mesh.vertices[i as usize].position;
        let near = |a: f32, b: f32| (a - b).abs() < 1e-3;
        let on = [
            near(x, corner.x),
            near(x, high.x),
            near(z, corner.y),
            near(z, high.y),
        ];
        (0..4).filter(|e| on[*e]).fold(0u32, |all, e| all | 1 << e)
    };
    let mut along = Vec::new();
    for [a, b, c] in mesh.indices.as_chunks::<3>().0 {
        for (from, to) in [(*a, *b), (*b, *c), (*c, *a)] {
            if edges(from) & edges(to) != 0 {
                along.push((from, to));
            }
        }
    }
    let mut lowered: HashMap<u32, u32> = HashMap::new();
    let mut more = Vec::new();
    for (from, to) in along {
        let [a, b] = [from, to].map(|i| {
            *lowered.entry(i).or_insert_with(|| {
                let mut vertex = mesh.vertices[i as usize];
                vertex.position[1] -= depth;
                mesh.vertices.push(vertex);
                mesh.vertices.len() as u32 - 1
            })
        });
        more.extend([from, a, to, to, a, b]);
    }
    mesh.indices.extend(&more);
    // All of it is of one material.
    if let [part] = mesh.textured.as_mut_slice() {
        part.indices.end += more.len() as u32;
    }
}

/// `has_cliffs`: as of [`has_cliffs`].
pub fn material(textures: &Textures, has_cliffs: bool) -> Material {
    let layer = |texture: &_, metres, relief| Layer {
        texture: std::sync::Arc::clone(texture),
        scale: GRASS / metres,
        relief,
        detail: engine::Detail::default(),
    };
    // The engine has two layers. In a town the slopes are as bare as its paths.
    let second = if !has_cliffs {
        layer(&textures.cobble, PAVED, COBBLE.relief)
    } else {
        layer(&textures.dirt, CLIFF, BARE.relief)
    };
    Material {
        layers: vec![layer(&textures.dirt, PAVED, DIRT.relief), second],
        cliff: has_cliffs.then_some(1.0 / GRASS),
        ..Material::new(textures.grass.clone())
    }
}

/// Whether steep ground is bare rock instead of stones being laid somewhere.
pub fn has_cliffs(layout: &Layout) -> bool {
    !layout.land.is_flat() && layout.painted.is_none()
}

pub fn corner_of((ix, iz): (i32, i32)) -> Vec2 {
    Vec2::new(ix as f32, iz as f32) * BLOCK
}

/// Whether an edge of a path or of the square runs through a block.
fn has_edge(layout: &Layout, corner: Vec2) -> bool {
    const STEPS: u32 = 12;
    let steps = (0..=STEPS).flat_map(|i| (0..=STEPS).map(move |j| (i, j)));
    let mut depths = steps.map(|(i, j)| {
        let part = Vec2::new(i as f32, j as f32) / STEPS as f32;
        layout.depths(corner + part * BLOCK)
    });
    let Some(first) = depths.next() else {
        return false;
    };
    // On the same side of both edges as the first corner, and not near them.
    // Under the stones nobody sees where a path ends.
    let kind = |(square, path): (f32, f32)| {
        if square > PURE {
            Some(2)
        } else if square > -PURE || path.abs() < PURE {
            None
        } else {
            Some(i32::from(path > 0.0))
        }
    };
    kind(first).is_none() || depths.any(|d| kind(d) != kind(first))
}

/// Into how many squares along each side a block is divided. Each number is a
/// multiple of those before it, or neighbours would not fit together.
fn split(layout: &Layout, block: Block, edge: bool, paved: bool) -> u32 {
    let land = &layout.land;
    if edge || (paved && !land.is_flat()) {
        // Raised stones are laid on squares of this size.
        return FINE;
    }
    if land.is_flat() {
        return 1;
    }
    let corner = corner_of(block);
    let places = |n: u32| (0..=n).flat_map(move |j| (0..=n).map(move |i| (i, j)));
    let at =
        |(i, j): (u32, u32), n: u32| corner + Vec2::new(i as f32, j as f32) * (BLOCK / n as f32);
    if places(4).any(|place| land.bare(at(place, 4)) > -0.5) {
        return FINE;
    }
    let close = if layout.painted.is_some() {
        CLOSE_PAINTED
    } else {
        CLOSE
    };
    // Twice as fine as the heights.
    const PLACES: u32 = 16;
    let fits = |n: u32| {
        let side = BLOCK / n as f32;
        places(PLACES).all(|place| {
            let at = at(place, PLACES);
            let square = ((at - corner) / side)
                .floor()
                .min(Vec2::splat(n as f32 - 1.0));
            let part = (at - corner) / side - square;
            let height = |x: f32, z: f32| land.height(corner + (square + Vec2::new(x, z)) * side);
            // As `two_triangles` has them.
            let (b, c) = (height(1.0, 0.0), height(0.0, 1.0));
            let laid = if part.x + part.y <= 1.0 {
                let a = height(0.0, 0.0);
                a + part.x * (b - a) + part.y * (c - a)
            } else {
                let d = height(1.0, 1.0);
                d + (1.0 - part.x) * (c - d) + (1.0 - part.y) * (b - d)
            };
            (laid - land.height(at)).abs() < close
        })
    };
    [1, FINE / 2].into_iter().find(|n| fits(*n)).unwrap_or(FINE)
}

struct Part<'a> {
    mesh: MeshData,
    layout: &'a Layout,
    floor: &'a Floor,
}

impl Part<'_> {
    fn push(&mut self, block: Block, splits: &HashMap<Block, u32>) {
        let corner = corner_of(block);
        let shades = shades(self.layout, corner);
        let split = |block: Block| splits.get(&block).copied().unwrap_or(1);
        let n = split(block);
        let base = self.mesh.vertices.len() as u32;
        for iz in 0..=n {
            for ix in 0..=n {
                let part = Vec2::new(ix as f32, iz as f32) / n as f32;
                self.push_vertex(corner, part, &shades);
            }
        }
        // Along a finer neighbour with its vertices, or there would be gaps.
        let (x, z) = block;
        let steps = |neighbour| (split(neighbour) / n).max(1);
        let sides = [(x, z + 1), (x + 1, z), (x, z - 1), (x - 1, z)].map(steps);
        for iz in 0..n {
            for ix in 0..n {
                let a = base + iz * (n + 1) + ix;
                let (b, c, d) = (a + 1, a + n + 1, a + n + 2);
                let on_side = [iz + 1 == n, ix + 1 == n, iz == 0, ix == 0];
                let steps = [0, 1, 2, 3].map(|i| if on_side[i] { sides[i] } else { 1 });
                if steps == [1; 4] {
                    self.mesh.indices.extend(two_triangles(a, b, c, d));
                    continue;
                }
                // Around the square, each corner with what follows it.
                let ways = [
                    (c, (0, 1), (1, 0)),
                    (d, (1, 1), (0, -1)),
                    (b, (1, 0), (-1, 0)),
                    (a, (0, 0), (0, 1)),
                ];
                let mut around = Vec::new();
                for ((first, start, way), steps) in ways.into_iter().zip(steps) {
                    around.push(first);
                    // Counted in whole steps: exactly where the neighbour has it.
                    let place = |square: u32, start: i32, way: i32, i: u32| {
                        let steps_before = (square as i32 + start) * steps as i32;
                        (steps_before + way * i as i32) as f32 / (n * steps) as f32
                    };
                    for i in 1..steps {
                        let part =
                            Vec2::new(place(ix, start.0, way.0, i), place(iz, start.1, way.1, i));
                        around.push(self.push_vertex(corner, part, &shades));
                    }
                }
                let middle = (Vec2::new(ix as f32, iz as f32) + 0.5) / n as f32;
                let middle = self.push_vertex(corner, middle, &shades);
                let next = around.iter().cycle().skip(1);
                for (from, to) in around.iter().zip(next) {
                    self.mesh.indices.extend([middle, *from, *to]);
                }
            }
        }
    }

    /// `part`: 0 to 1 within the block.
    fn push_vertex(&mut self, block: Vec2, part: Vec2, shades: &[Color; 4]) -> u32 {
        let at = block + part * BLOCK;
        let layers = covers(self.layout, at);
        let mut color = blend(shades, part);
        // Trodden and dry it is a path; as a wall it is darker.
        let dimmed = 1.0 - CLIFF_DIMMED * self.layout.land.bare(at).clamp(0.0, 1.0);
        color[..3].iter_mut().for_each(|c| *c *= dimmed);
        let mut vertex = self.floor.vertex(at, color, layers);
        self.layout.land.raise(&mut vertex);
        self.mesh.vertices.push(vertex);
        self.mesh.vertices.len() as u32 - 1
    }
}

impl Floor {
    /// The squares of a piece have something else on them now.
    pub fn repave(&mut self, piece: Block, paved: &[Block]) {
        self.paved.retain(|block| piece_of(*block) != piece);
        self.paved.extend_from_slice(paved);
    }

    pub fn contains(&self, at: Vec2) -> bool {
        let inside = at - self.corner;
        inside.cmpge(Vec2::ZERO).all() && inside.cmplt(self.size).all()
    }

    /// Where a place on the ground is in the light map.
    fn lightmap_uv(&self, at: Vec2) -> Vec2 {
        (at - self.corner) / self.size
    }

    pub fn vertex(&self, at: Vec2, color: [f32; 4], layers: [f32; 2]) -> Vertex {
        Vertex {
            position: [at.x, 0.0, at.y],
            normal: [0.0, 1.0, 0.0],
            color,
            uv: uv(at).to_array(),
            lightmap_uv: self.lightmap_uv(at).to_array(),
            layers,
            ..Default::default()
        }
    }
}

/// [`Vertex::tangent`] everywhere on level ground. The engine could calculate it,
/// but that takes longer than making a tile.
pub const TANGENT: [f32; 4] = [1.0, 0.0, 0.0, 1.0];

/// [`Vertex::uv`] at a place.
pub fn uv(at: Vec2) -> Vec2 {
    at / GRASS
}

/// Seen from above. `a` is the corner with the smallest coordinates, `b` the
/// next along x and `c` the next along z.
pub fn two_triangles(a: u32, b: u32, c: u32, d: u32) -> [u32; 6] {
    [c, d, b, c, b, a]
}

/// The colours at the corners of a block. In it they are [`blend`]ed, or finer
/// squares would have finer spots.
pub fn shades(layout: &Layout, corner: Vec2) -> [Color; 4] {
    [(0.0, 0.0), (1.0, 0.0), (0.0, 1.0), (1.0, 1.0)]
        .map(|(x, z)| shade(layout, corner + Vec2::new(x, z) * BLOCK))
}

/// `part`: 0 to 1 within the block.
pub fn blend(shades: &[Color; 4], part: Vec2) -> [f32; 4] {
    let weights = [
        (1.0 - part.x) * (1.0 - part.y),
        part.x * (1.0 - part.y),
        (1.0 - part.x) * part.y,
        part.x * part.y,
    ];
    let mut color = [0.0, 0.0, 0.0, 1.0];
    for (shade, weight) in shades.iter().zip(weights) {
        color[0] += shade.r * weight;
        color[1] += shade.g * weight;
        color[2] += shade.b * weight;
    }
    color
}

/// [`Vertex::layers`] at a place: dirt, and stones on top of it, or bare earth on a
/// map with hills.
pub fn covers(layout: &Layout, at: Vec2) -> [f32; 2] {
    let [dirt, stones] = laid(layout, at);
    if layout.land.is_flat() {
        return [dirt, stones];
    }
    if layout.painted.is_some() {
        let bare = BARE.cover(layout.land.bare(at) - 0.5);
        return [dirt.max(bare), stones];
    }
    // The edge is not a line of the same slope.
    let wander = 1.1 * (layout.noise(at, 1.9, 31) - 0.5) + 0.7 * (layout.noise(at, 0.8, 32) - 0.5);
    [dirt, BARE.cover(layout.land.bare(at) - 0.5 + wander)]
}

/// Of these, what people have laid or worn.
fn laid(layout: &Layout, at: Vec2) -> [f32; 2] {
    let (square, path) = layout.depths(at);
    [DIRT.cover(path), COBBLE.cover(square)]
}

/// Large, faint spots: with them the eye does not find the repetition.
fn shade(layout: &Layout, at: Vec2) -> Color {
    let light = layout.noise(at, 17.0, 21) * 0.6 + layout.noise(at, 8.0, 22) * 0.4;
    let light = 0.80 + 0.34 * light;
    let warm = (layout.noise(at, 23.0, 23) - 0.5) * 0.16;
    Color::linear(light * (1.0 + warm), light, light * (1.0 - warm))
}

/// The colour of a texture from far away.
pub fn mean_color(texture: &TextureData) -> Color {
    let linear = |c: u8| {
        let c = f32::from(c) / 255.0;
        if c <= 0.04045 {
            c / 12.92
        } else {
            ((c + 0.055) / 1.055).powf(2.4)
        }
    };
    let table: Vec<f64> = (0..=255).map(|c| linear(c).into()).collect();
    let pixels = texture.pixels().as_chunks::<4>().0;
    let mut sum = [0.0; 3];
    for pixel in pixels {
        sum = [0, 1, 2].map(|i| sum[i] + table[usize::from(pixel[i])]);
    }
    let [r, g, b] = sum.map(|c| (c / pixels.len().max(1) as f64) as f32);
    Color::linear(r, g, b)
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use super::*;
    use crate::testing;

    /// How much of a layer is seen: the same as `layer_share` in the engine's
    /// `mesh.wgsl`.
    fn share([r, g, b]: [f32; 3], cover: f32, relief: f32) -> f32 {
        let height = (0.3 * r + 0.6 * g + 0.1 * b).sqrt();
        let x = cover * (1.0 + 2.0 * relief) + (height * 2.0 - 2.0) * relief;
        let x = x.clamp(0.0, 1.0);
        x * x * (3.0 - 2.0 * x)
    }

    #[test]
    fn away_from_the_edges_nothing_is_mixed() {
        // Otherwise the large squares would look different from the small ones.
        for edge in [DIRT, COBBLE] {
            for light in [0.0, 0.2, 1.0] {
                let seen = |depth| share([light; 3], edge.cover(depth), edge.relief);
                assert_eq!(seen(PURE), 1.0);
                assert_eq!(seen(-PURE), 0.0);
            }
        }
    }

    #[test]
    fn each_kind_of_ground_is_where_it_belongs() {
        let data = testing::lands();
        let layout = Layout::of(&data.maps["town"]);
        assert!(covers(&layout, Vec2::new(2.0, -7.5))[1] > 1.0, "the square");
        let layout = Layout::of(&data.maps["meadow"]);
        assert!(!has_edge(&layout, Vec2::new(28.0, 28.0)));
        let [dirt, rock] = covers(&layout, Vec2::new(30.0, 30.0));
        assert!(dirt < 0.0 && rock < 0.0, "grass");
        assert!(has_edge(&layout, Vec2::new(0.0, -24.0)));
        let [dirt, rock] = covers(&layout, Vec2::new(0.0, -22.0));
        assert!(dirt > 0.9 && rock < 0.0, "the path");
    }

    #[test]
    fn there_are_no_gaps_and_every_side_has_a_neighbour() {
        let textures = Textures::load(&testing::reader()).unwrap();
        let data = testing::lands();
        for map in &data.maps {
            let parts = create(&textures, map, &Layout::of(map), 70.0);
            // Every inner edge of a triangle is used once in each direction.
            let mut edges: HashMap<_, i32> = HashMap::new();
            let mut area = 0.0f64;
            for Ground { mesh, floor } in &parts {
                let lo = Vec2::new(mesh.bounds().unwrap().0.x, mesh.bounds().unwrap().0.z);
                for triangle in mesh.indices.as_chunks::<3>().0 {
                    let corners = triangle.map(|i| {
                        let v = &mesh.vertices[i as usize];
                        let at = Vec2::new(v.position[0], v.position[2]);
                        let uv = (at - lo) / floor.size;
                        assert!((uv - Vec2::from(v.lightmap_uv)).length() < 1e-5);
                        at
                    });
                    let (a, b) = (corners[1] - corners[0], corners[2] - corners[0]);
                    let up = a.y * b.x - a.x * b.y;
                    assert!(up > 0.0, "seen from below: {corners:?}");
                    area += f64::from(up) * 0.5;
                    let key = corners.map(|c| (c * 100.0).round().as_ivec2());
                    for (i, j) in [(0, 1), (1, 2), (2, 0)] {
                        *edges.entry((key[i], key[j])).or_default() += 1;
                    }
                }
            }
            let mut whole = parts[1].floor.size;
            if let Some(coast) = Layout::of(map).coast {
                whole.y = coast.edge - parts[1].floor.corner.y;
            }
            assert!((area - f64::from(whole.x * whole.y)).abs() < 1.0, "{area}");
            let lonely = edges.keys().filter(|(a, b)| !edges.contains_key(&(*b, *a)));
            // By length: the path to the sea has finer pieces at the edge.
            let length: f32 = lonely.map(|(a, b)| (a - b).as_vec2().length()).sum();
            let around = 2.0 * (whole.x + whole.y);
            assert!(
                (length / 100.0 - around).abs() < 0.1,
                "{} {length}",
                map.key
            );
            assert!(edges.values().all(|n| *n == 1));
        }
    }

    #[test]
    fn a_piece_that_is_laid_again_is_the_same() {
        let textures = Textures::load(&testing::reader()).unwrap();
        let data = testing::lands();
        for map in &data.maps {
            let layout = Layout::of(map);
            let all = create(&textures, map, &layout, 70.0);
            // Around the spawn, and at the edge of both grounds.
            let edge = Vec2::from(map.min) + 1.0;
            let mut places = pieces_around(Vec2::from(map.spawn), Vec2::from(map.spawn));
            places.extend(pieces_around(edge, edge));
            for place in places {
                let again = lay_piece(&textures, map, &layout, 70.0, place);
                for (all, again) in all.iter().zip(&again) {
                    let paved = |floor: &Floor| {
                        let paved = floor.paved.iter().filter(|b| piece_of(**b) == place);
                        paved.copied().collect::<Vec<_>>()
                    };
                    assert_eq!(paved(&all.floor), again.floor.paved);
                    let old = pieces(&all.mesh).into_iter().find(|(at, _)| *at == place);
                    let new = pieces(&again.mesh).into_iter().next();
                    let old = old.map(|(_, mesh)| (mesh.vertices, mesh.indices));
                    let new = new.map(|(_, mesh)| (mesh.vertices, mesh.indices));
                    assert!(old == new, "{} {place:?}", map.key);
                }
            }
        }
    }
}
