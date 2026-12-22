//! The ground: grass, the paved square and dirt paths.
//!
//! Large areas repeat the three textures. The engine draws one texture per
//! triangle, so where two materials meet, squares of the ground get their own
//! picture in which they are mixed: grass grows into the joints of the stones
//! instead of ending at a line.

use std::collections::HashMap;
use std::sync::Arc;

use engine::{Color, Material, MeshData, ModelError, TextureData, Vec2, Vertex};
use gamedata::MapDef;

use super::layout::Layout;
use super::props::Textures;

/// The ground is laid in squares of this many metres. A multiple of the
/// repetition of stones and dirt is not needed.
const BLOCK: f32 = 4.0;
/// One repetition of the textures in metres.
const GRASS: f32 = 5.0;
const PAVED: f32 = 4.0;
/// Squares outside the playable area that still count as near.
const NEAR: f32 = 2.0;
/// Size of a mixed square's picture. It shows [`MARGIN`] metres more on each
/// side, so that its neighbours in the texture do not shine in from afar.
const PIXELS: u32 = 384;
const MARGIN: f32 = 0.5;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    Grass,
    Dirt,
    Cobble,
    Mixed,
}

/// A part of the ground. Its light map lies flat over `size` metres from
/// `corner` on.
pub struct Ground {
    pub mesh: MeshData,
    pub size: Vec2,
}

/// The ground near the playable area, and what lies farther out. The two are
/// apart so that the near one can have the finer light map.
pub fn create(
    textures: &Textures,
    map: &MapDef,
    layout: &Layout,
    surroundings: f32,
) -> Result<[Ground; 2], ModelError> {
    let first = ((Vec2::from(map.min) - surroundings) / BLOCK).floor();
    let last = ((Vec2::from(map.max) + surroundings) / BLOCK).ceil();
    let mut blocks: Vec<(Kind, Vec2)> = Vec::new();
    for ix in first.x as i32..last.x as i32 {
        for iz in first.y as i32..last.y as i32 {
            let corner = Vec2::new(ix as f32, iz as f32) * BLOCK;
            blocks.push((kind(layout, corner), corner));
        }
    }
    let of = |kind: Kind| blocks.iter().filter(move |b| b.0 == kind).map(|b| b.1);
    let near = [
        (Vec2::from(map.min) / BLOCK).floor() - NEAR,
        (Vec2::from(map.max) / BLOCK).ceil() + NEAR,
    ];
    let is_near = |corner: Vec2| {
        let at = corner / BLOCK;
        at.cmpge(near[0]).all() && at.cmplt(near[1]).all()
    };
    let mut mixed_uv: HashMap<(i32, i32), Vec2> = HashMap::new();
    let key = |corner: Vec2| ((corner.x / BLOCK) as i32, (corner.y / BLOCK) as i32);
    let mixed: Vec<Vec2> = of(Kind::Mixed).collect();
    let columns = (mixed.len() as f32).sqrt().ceil().max(1.0) as u32;
    let rows = mixed.len().div_ceil(columns as usize);
    let cells = Vec2::new(columns as f32, rows as f32);
    for (i, corner) in mixed.iter().enumerate() {
        let cell = Vec2::new((i as u32 % columns) as f32, (i as u32 / columns) as f32);
        mixed_uv.insert(key(*corner), cell);
    }
    let painted = if mixed.is_empty() {
        None
    } else {
        let texture = Mixer::new(textures, layout).paint(&mixed, columns)?;
        Some(Arc::new(texture))
    };
    let build = |wanted: bool, corner: Vec2, end: Vec2| {
        let mut mesh = MeshData::default();
        for (kind, texture) in [
            (Kind::Grass, Some(&textures.grass)),
            (Kind::Dirt, Some(&textures.dirt)),
            (Kind::Cobble, Some(&textures.cobble)),
            (Kind::Mixed, painted.as_ref()),
        ] {
            let mut part = MeshData::default();
            for block in of(kind).filter(|c| is_near(*c) == wanted) {
                push_block(&mut part, layout, block, |at| match kind {
                    Kind::Grass => at / GRASS,
                    Kind::Dirt | Kind::Cobble => at / PAVED,
                    Kind::Mixed => {
                        let cell = mixed_uv[&key(block)];
                        (cell + (at - block + MARGIN) / (BLOCK + 2.0 * MARGIN)) / cells
                    }
                });
            }
            if let Some(texture) = texture {
                append(&mut mesh, part, texture.clone());
            }
        }
        let size = (end - corner) * BLOCK;
        for vertex in &mut mesh.vertices {
            let [x, _, z] = vertex.position;
            vertex.lightmap_uv = ((Vec2::new(x, z) - corner * BLOCK) / size).to_array();
        }
        Ground { mesh, size }
    };
    Ok([build(true, near[0], near[1]), build(false, first, last)])
}

fn append(mesh: &mut MeshData, part: MeshData, texture: Arc<TextureData>) {
    if !part.indices.is_empty() {
        mesh.append(&part.textured(Material::new(texture)));
    }
}

fn push_block(mesh: &mut MeshData, layout: &Layout, corner: Vec2, uv: impl Fn(Vec2) -> Vec2) {
    let base = mesh.vertices.len() as u32;
    for (x, z) in [(0.0, 1.0), (1.0, 1.0), (1.0, 0.0), (0.0, 0.0)] {
        let at = corner + Vec2::new(x, z) * BLOCK;
        mesh.vertices.push(Vertex {
            position: [at.x, 0.0, at.y],
            normal: [0.0, 1.0, 0.0],
            color: shade(layout, at).to_array(),
            uv: uv(at).to_array(),
            ..Default::default()
        });
    }
    mesh.indices.extend([0, 1, 2, 0, 2, 3].map(|i| base + i));
}

/// Large, faint spots: with them the eye does not find the repetition.
fn shade(layout: &Layout, at: Vec2) -> Color {
    let light = layout.noise(at, 17.0, 21) * 0.6 + layout.noise(at, 8.0, 22) * 0.4;
    let light = 0.80 + 0.34 * light;
    let warm = (layout.noise(at, 23.0, 23) - 0.5) * 0.16;
    Color::linear(light * (1.0 + warm), light, light * (1.0 - warm))
}

fn kind(layout: &Layout, corner: Vec2) -> Kind {
    // Farther than this from an edge nothing is mixed, see `shares`.
    const PURE: f32 = 0.65;
    const STEPS: u32 = 14;
    let mut found = None;
    for i in 0..=STEPS {
        for j in 0..=STEPS {
            let part = Vec2::new(i as f32, j as f32) / STEPS as f32;
            let at = corner - MARGIN + part * (BLOCK + 2.0 * MARGIN);
            let (square, path) = layout.depths(at);
            let kind = if square > PURE {
                Kind::Cobble
            } else if square > -PURE {
                return Kind::Mixed;
            } else if path > PURE {
                Kind::Dirt
            } else if path > -PURE {
                return Kind::Mixed;
            } else {
                Kind::Grass
            };
            if *found.get_or_insert(kind) != kind {
                return Kind::Mixed;
            }
        }
    }
    found.unwrap_or(Kind::Grass)
}

/// A ground texture at half its size: the mixed pictures have about that many
/// pixels per metre.
struct Halved {
    width: usize,
    height: usize,
    pixels: Vec<[f32; 3]>,
    /// Pixels per metre.
    scale: Vec2,
}

impl Halved {
    fn new(texture: &TextureData, metres: f32) -> Self {
        let (full_width, full_height) = texture.size();
        let (width, height) = (
            (full_width as usize / 2).max(1),
            (full_height as usize / 2).max(1),
        );
        let source = texture.pixels().as_chunks::<4>().0;
        let at = |x: usize, y: usize| {
            let x = x.min(full_width as usize - 1);
            let y = y.min(full_height as usize - 1);
            source[y * full_width as usize + x]
        };
        let mut pixels = Vec::with_capacity(width * height);
        for y in 0..height {
            for x in 0..width {
                let four = [(0, 0), (1, 0), (0, 1), (1, 1)];
                let four = four.map(|(dx, dy)| at(x * 2 + dx, y * 2 + dy));
                let sum = |c: usize| four.iter().map(|p| f32::from(p[c])).sum::<f32>();
                pixels.push([sum(0) / 1020.0, sum(1) / 1020.0, sum(2) / 1020.0]);
            }
        }
        Self {
            width,
            height,
            pixels,
            scale: Vec2::new(width as f32, height as f32) / metres,
        }
    }

    fn at(&self, metres: Vec2) -> [f32; 3] {
        let p = metres * self.scale - 0.5;
        let corner = p.floor();
        let part = p - corner;
        let pixel = |dx: i64, dy: i64| {
            let x = (corner.x as i64 + dx).rem_euclid(self.width as i64) as usize;
            let y = (corner.y as i64 + dy).rem_euclid(self.height as i64) as usize;
            self.pixels[y * self.width + x]
        };
        let top = mix(pixel(0, 0), pixel(1, 0), part.x);
        let bottom = mix(pixel(0, 1), pixel(1, 1), part.x);
        mix(top, bottom, part.y)
    }
}

struct Mixer<'a> {
    layout: &'a Layout,
    grass: Halved,
    dirt: Halved,
    cobble: Halved,
}

impl<'a> Mixer<'a> {
    fn new(textures: &Textures, layout: &'a Layout) -> Self {
        Self {
            layout,
            grass: Halved::new(&textures.grass, GRASS),
            dirt: Halved::new(&textures.dirt, PAVED),
            cobble: Halved::new(&textures.cobble, PAVED),
        }
    }

    /// The pictures of all mixed squares in rows of `columns`.
    fn paint(&self, corners: &[Vec2], columns: u32) -> Result<TextureData, ModelError> {
        let row_bytes = (columns * PIXELS * 4) as usize;
        let rows = corners.chunks(columns as usize);
        let mut pixels = vec![255; row_bytes * PIXELS as usize * rows.len()];
        let height = PIXELS * rows.len() as u32;
        let threads = std::thread::available_parallelism().map_or(4, usize::from);
        let lines: Vec<_> = pixels.chunks_mut(row_bytes).enumerate().collect();
        let share = lines.len().div_ceil(threads);
        std::thread::scope(|scope| {
            let mut lines = lines.into_iter();
            loop {
                let some: Vec<_> = lines.by_ref().take(share).collect();
                if some.is_empty() {
                    break;
                }
                scope.spawn(move || {
                    for (y, line) in some {
                        self.paint_line(corners, columns, y as u32, line);
                    }
                });
            }
        });
        TextureData::new(columns * PIXELS, height, pixels)
    }

    fn paint_line(&self, corners: &[Vec2], columns: u32, y: u32, line: &mut [u8]) {
        const METRES: f32 = (BLOCK + 2.0 * MARGIN) / PIXELS as f32;
        for (x, pixel) in line.as_chunks_mut::<4>().0.iter_mut().enumerate() {
            let x = x as u32;
            let index = (y / PIXELS * columns + x / PIXELS) as usize;
            let Some(corner) = corners.get(index) else {
                continue;
            };
            let inside = Vec2::new((x % PIXELS) as f32, (y % PIXELS) as f32) + 0.5;
            let color = self.color(*corner - MARGIN + inside * METRES);
            for (out, c) in pixel.iter_mut().zip(color) {
                *out = (c * 255.0).round() as u8;
            }
        }
    }

    fn color(&self, at: Vec2) -> [f32; 3] {
        let grass = self.grass.at(at);
        let (dirt, cobble) = (self.dirt.at(at), self.cobble.at(at));
        let (square, path) = self.layout.depths(at);
        let (dirt_share, cobble_share) = shares(
            path,
            square,
            brightness(dirt) - 1.5 * (brightness(grass) - GRASS_BRIGHTNESS),
            brightness(cobble),
        );
        mix(mix(grass, dirt, dirt_share), cobble, cobble_share)
    }
}

/// Average of the grass texture. Lighter blades reach over the dirt.
const GRASS_BRIGHTNESS: f32 = 0.43;

/// How much of the ground is dirt and how much of that is covered by stones.
/// What is high in a texture (light) wins over what is deep (dark), so stones
/// end one by one and their joints fill first.
fn shares(path: f32, square: f32, dirt: f32, cobble: f32) -> (f32, f32) {
    let step = |x: f32| {
        let x = x.clamp(0.0, 1.0);
        x * x * (3.0 - 2.0 * x)
    };
    let dirt = step((path + (dirt - 0.5).clamp(-0.25, 0.25) * 1.6) / 0.34 + 0.5);
    let cobble = step((square + (cobble - 0.5).clamp(-0.25, 0.2) * 1.6) / 0.24 + 0.5);
    (dirt, cobble)
}

fn brightness([r, g, b]: [f32; 3]) -> f32 {
    0.3 * r + 0.6 * g + 0.1 * b
}

fn mix(a: [f32; 3], b: [f32; 3], part: f32) -> [f32; 3] {
    [0, 1, 2].map(|i| a[i] + (b[i] - a[i]) * part)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::game::testing;

    #[test]
    fn away_from_the_edges_nothing_is_mixed() {
        // Otherwise a mixed square would not match its neighbour.
        for light in [0.0, 0.5, 1.0] {
            assert_eq!(shares(0.65, 0.65, light, light), (1.0, 1.0));
            assert_eq!(shares(-0.65, -0.65, light, light), (0.0, 0.0));
        }
    }

    #[test]
    fn each_kind_of_ground_is_where_it_belongs() {
        let data = testing::data();
        let layout = Layout::new(&data.maps["town"]);
        assert_eq!(kind(&layout, Vec2::ZERO), Kind::Cobble);
        assert_eq!(kind(&layout, Vec2::new(28.0, 28.0)), Kind::Grass);
        assert_eq!(kind(&layout, Vec2::new(0.0, -24.0)), Kind::Mixed);
    }
}
