//! The ground: grass, the paved square and dirt paths.
//!
//! One material with three textures. Every vertex says how much of the ground
//! is dirt and how much is stone, and the engine mixes the textures so that
//! grass grows into the joints of the stones instead of ending at a line.

use std::collections::HashSet;

use engine::{
    Color, GroundLightmap, Layer, LightmapRect, Material, MeshData, ModelError, TextureData, Vec2,
    Vertex,
};
use gamedata::MapDef;

use super::layout::Layout;
use super::props::Textures;

/// The ground is laid in squares of this many metres.
pub const BLOCK: f32 = 4.0;
/// Squares with an edge of path or paving have this many smaller ones on each
/// side, so that the edge can bend.
pub const FINE: u32 = 10;
/// One repetition of the textures in metres.
const GRASS: f32 = 5.0;
const PAVED: f32 = 4.0;
/// Squares outside the playable area that still count as near.
const NEAR: f32 = 2.0;

/// How a layer begins at its edge.
struct Edge {
    /// Of the engine's layers: how far bright parts are ahead of dark ones.
    relief: f32,
    /// How much more of it there is with every metre.
    slope: f32,
}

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
    let first = ((Vec2::from(map.min) - surroundings) / BLOCK).floor();
    let last = ((Vec2::from(map.max) + surroundings) / BLOCK).ceil();
    let near = [
        (Vec2::from(map.min) / BLOCK).floor() - NEAR,
        (Vec2::from(map.max) / BLOCK).ceil() + NEAR,
    ];
    let mut blocks = Vec::new();
    let mut fine = HashSet::new();
    for ix in first.x as i32..last.x as i32 {
        for iz in first.y as i32..last.y as i32 {
            if layout
                .coast
                .is_some_and(|c| corner_of((ix, iz)).y >= c.edge)
            {
                continue;
            }
            blocks.push((ix, iz));
            if has_edge(layout, corner_of((ix, iz))) {
                fine.insert((ix, iz));
            }
        }
    }
    // The same for both parts, so that it is stored once.
    let material = material(textures);
    let build = |wanted: bool, from: Vec2, to: Vec2| {
        let mut part = Part {
            mesh: MeshData::default(),
            layout,
            floor: Floor {
                corner: from * BLOCK,
                size: (to - from) * BLOCK,
                paved: Vec::new(),
            },
        };
        for block in &blocks {
            let at = corner_of(*block) / BLOCK;
            let is_near = at.cmpge(near[0]).all() && at.cmplt(near[1]).all();
            if is_near == wanted {
                part.push(*block, &fine);
                let middle = covers(layout, corner_of(*block) + BLOCK / 2.0);
                if fine.contains(block) || middle.iter().any(|cover| *cover > 0.0) {
                    part.floor.paved.push(*block);
                }
            }
        }
        Ground {
            mesh: part.mesh.textured(material.clone()),
            floor: part.floor,
        }
    };
    [build(true, near[0], near[1]), build(false, first, last)]
}

pub fn material(textures: &Textures) -> Material {
    let layer = |texture: &_, relief| Layer {
        texture: std::sync::Arc::clone(texture),
        scale: GRASS / PAVED,
        relief,
        detail: engine::Detail::default(),
    };
    Material {
        layers: vec![
            layer(&textures.dirt, DIRT.relief),
            layer(&textures.cobble, COBBLE.relief),
        ],
        ..Material::new(textures.grass.clone())
    }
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

struct Part<'a> {
    mesh: MeshData,
    layout: &'a Layout,
    floor: Floor,
}

impl Part<'_> {
    fn push(&mut self, block: Block, fine: &HashSet<Block>) {
        let corner = corner_of(block);
        let shades = shades(self.layout, corner);
        let base = self.mesh.vertices.len() as u32;
        if fine.contains(&block) {
            for iz in 0..=FINE {
                for ix in 0..=FINE {
                    let part = Vec2::new(ix as f32, iz as f32) / FINE as f32;
                    self.push_vertex(corner, part, &shades);
                }
            }
            for iz in 0..FINE {
                for ix in 0..FINE {
                    let a = base + iz * (FINE + 1) + ix;
                    let (b, c, d) = (a + 1, a + FINE + 1, a + FINE + 2);
                    self.mesh.indices.extend(two_triangles(a, b, c, d));
                }
            }
            return;
        }
        // Along a finer neighbour with its vertices, or there would be gaps.
        let (x, z) = block;
        let sides = [
            ((x, z + 1), Vec2::new(0.0, 1.0), Vec2::X),
            ((x + 1, z), Vec2::ONE, Vec2::NEG_Y),
            ((x, z - 1), Vec2::X, Vec2::NEG_X),
            ((x - 1, z), Vec2::ZERO, Vec2::Y),
        ];
        let mut count = 0;
        for (neighbour, start, along) in sides {
            let steps = if fine.contains(&neighbour) { FINE } else { 1 };
            for i in 0..steps {
                let part = start + along * (i as f32 / steps as f32);
                self.push_vertex(corner, part, &shades);
                count += 1;
            }
        }
        if count == 4 {
            let quad = [0, 1, 2, 0, 2, 3].map(|i| base + i);
            self.mesh.indices.extend(quad);
            return;
        }
        self.push_vertex(corner, Vec2::splat(0.5), &shades);
        for i in 0..count {
            let next = base + (i + 1) % count;
            self.mesh.indices.extend([base + count, base + i, next]);
        }
    }

    /// `part`: 0 to 1 within the block.
    fn push_vertex(&mut self, block: Vec2, part: Vec2, shades: &[Color; 4]) {
        let at = block + part * BLOCK;
        let layers = covers(self.layout, at);
        let vertex = self.floor.vertex(at, blend(shades, part), layers);
        self.mesh.vertices.push(vertex);
    }
}

impl Floor {
    pub fn contains(&self, at: Vec2) -> bool {
        let inside = at - self.corner;
        inside.cmpge(Vec2::ZERO).all() && inside.cmplt(self.size).all()
    }

    /// Where a place on the ground is in the light map.
    fn lightmap_uv(&self, at: Vec2) -> Vec2 {
        (at - self.corner) / self.size
    }

    /// The same for what stands on it.
    pub fn lightmap(&self, rect: LightmapRect) -> GroundLightmap {
        GroundLightmap {
            at_origin: self.lightmap_uv(Vec2::ZERO),
            per_x: Vec2::new(1.0 / self.size.x, 0.0),
            per_z: Vec2::new(0.0, 1.0 / self.size.y),
            rect,
        }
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

/// [`Vertex::tangent`] everywhere on the ground. The engine could calculate it,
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

/// [`Vertex::layers`] at a place: dirt, and stones on top of it.
pub fn covers(layout: &Layout, at: Vec2) -> [f32; 2] {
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
    let pixels = Linear::new(texture, 1.0).pixels;
    let mut sum = [0.0; 3];
    for pixel in &pixels {
        sum = [0, 1, 2].map(|i| sum[i] + f64::from(pixel[i]));
    }
    let [r, g, b] = sum.map(|c| (c / pixels.len().max(1) as f64) as f32);
    Color::linear(r, g, b)
}

/// The surface colour of the ground from `corner` on over `size` metres, seen
/// from above, without [`Vertex::color`]. Only for the light computation in
/// Blender, which has no material like ours: coarse, but with the right colour
/// everywhere.
pub fn picture(
    textures: &Textures,
    layout: &Layout,
    corner: Vec2,
    size: Vec2,
    pixels: u32,
) -> Result<TextureData, ModelError> {
    // Each pixel is the average of this many places in a row.
    const PLACES: u32 = 4;
    let grass = Linear::new(&textures.grass, GRASS);
    let dirt = Linear::new(&textures.dirt, PAVED);
    let cobble = Linear::new(&textures.cobble, PAVED);
    let color_at = |at: Vec2| {
        let (dirt, cobble) = (dirt.at(at), cobble.at(at));
        let [dirt_cover, cobble_cover] = covers(layout, at);
        let ground = mix(grass.at(at), dirt, share(dirt, dirt_cover, DIRT.relief));
        mix(ground, cobble, share(cobble, cobble_cover, COBBLE.relief))
    };
    let paint_line = |y: u32, line: &mut [u8]| {
        for (x, out) in line.as_chunks_mut::<4>().0.iter_mut().enumerate() {
            let mut sum = [0.0; 3];
            for i in 0..PLACES * PLACES {
                let inside = Vec2::new((i % PLACES) as f32, (i / PLACES) as f32) + 0.5;
                let pixel = Vec2::new(x as f32, y as f32) + inside / PLACES as f32;
                let color = color_at(corner + pixel / pixels as f32 * size);
                sum = [0, 1, 2].map(|c| sum[c] + color[c]);
            }
            let color = sum.map(|c| to_srgb(c / (PLACES * PLACES) as f32));
            *out = [color[0], color[1], color[2], 255];
        }
    };
    let row = (pixels * 4) as usize;
    let mut bytes = vec![0; row * pixels as usize];
    let threads = std::thread::available_parallelism().map_or(4, usize::from);
    let lines = (pixels as usize).div_ceil(threads);
    std::thread::scope(|scope| {
        for (i, some) in bytes.chunks_mut(row * lines).enumerate() {
            let paint_line = &paint_line;
            scope.spawn(move || {
                for (y, line) in some.chunks_mut(row).enumerate() {
                    paint_line((i * lines + y) as u32, line);
                }
            });
        }
    });
    TextureData::new(pixels, pixels, bytes)
}

/// A repeating texture in linear light.
struct Linear {
    size: (u32, u32),
    pixels: Vec<[f32; 3]>,
    metres: f32,
}

impl Linear {
    fn new(texture: &TextureData, metres: f32) -> Self {
        let linear = |c: u8| {
            let c = f32::from(c) / 255.0;
            if c <= 0.04045 {
                c / 12.92
            } else {
                ((c + 0.055) / 1.055).powf(2.4)
            }
        };
        let table: Vec<f32> = (0..=255).map(linear).collect();
        let pixels = texture.pixels().as_chunks::<4>().0.iter();
        Self {
            size: texture.size(),
            pixels: pixels
                .map(|[r, g, b, _]| [r, g, b].map(|c| table[usize::from(*c)]))
                .collect(),
            metres,
        }
    }

    fn at(&self, metres: Vec2) -> [f32; 3] {
        let part = (metres / self.metres).rem_euclid(Vec2::ONE);
        let (width, height) = self.size;
        let x = ((part.x * width as f32) as u32).min(width - 1);
        let y = ((part.y * height as f32) as u32).min(height - 1);
        self.pixels[(y * width + x) as usize]
    }
}

/// How much of a layer is seen: the same as `layer_share` in the engine's
/// `mesh.wgsl`.
fn share([r, g, b]: [f32; 3], cover: f32, relief: f32) -> f32 {
    let height = (0.3 * r + 0.6 * g + 0.1 * b).sqrt();
    let x = cover * (1.0 + 2.0 * relief) + (height * 2.0 - 2.0) * relief;
    let x = x.clamp(0.0, 1.0);
    x * x * (3.0 - 2.0 * x)
}

fn mix(a: [f32; 3], b: [f32; 3], part: f32) -> [f32; 3] {
    [0, 1, 2].map(|i| a[i] + (b[i] - a[i]) * part)
}

fn to_srgb(c: f32) -> u8 {
    let c = if c <= 0.003_130_8 {
        c * 12.92
    } else {
        c.powf(1.0 / 2.4) * 1.055 - 0.055
    };
    (c * 255.0).round() as u8
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use super::*;
    use crate::game::testing;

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
        let layout = Layout::new(&data.maps["town"]);
        assert!(!has_edge(&layout, Vec2::ZERO));
        assert!(covers(&layout, Vec2::ONE)[1] > 1.0, "the square");
        assert!(!has_edge(&layout, Vec2::new(28.0, 28.0)));
        let [dirt, cobble] = covers(&layout, Vec2::new(30.0, 30.0));
        assert!(dirt < 0.0 && cobble < 0.0, "grass");
        assert!(has_edge(&layout, Vec2::new(0.0, -24.0)));
        let [dirt, cobble] = covers(&layout, Vec2::new(0.0, -22.0));
        assert!(dirt > 0.9 && cobble < 0.0, "the path");
    }

    #[test]
    fn there_are_no_gaps_and_every_side_has_a_neighbour() {
        let textures = Textures::load(&testing::assets()).unwrap();
        let data = testing::lands();
        for map in data.maps.values() {
            let parts = create(&textures, map, &Layout::new(map), 70.0);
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
            if let Some(coast) = Layout::new(map).coast {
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
}
