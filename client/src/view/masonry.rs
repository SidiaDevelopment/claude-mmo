//! Walls of stone with the texture that the stone house has: the low wall
//! around a town and the ruins in the wild. There is no model for them because
//! they take the size of the obstacle.

use std::sync::Arc;

use engine::{Color, Material, MeshData, TextureData, TexturedPart, Vec2, Vec3, Vertex};
use gamedata::MapDef;

use super::Scatter;

/// One repetition of the texture with many stones in metres, and of the one
/// that is the surface of a single stone.
const REPEAT: f32 = 2.0;
const PLAIN_REPEAT: f32 = 1.2;
const WARM: u32 = 0xf2ebdf;

#[derive(Clone, Copy)]
enum Side {
    PosZ,
    NegZ,
    PosX,
    NegX,
    Top,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Surface {
    /// Rows of stones.
    Masonry,
    /// One stone, or where the rows are seen from above.
    Plain,
}

/// Rectangles of stone.
#[derive(Default)]
pub struct Stones {
    /// Four vertices and six indices for each rectangle.
    mesh: MeshData,
    /// Of each rectangle.
    surfaces: Vec<Surface>,
}

impl Stones {
    /// The mesh with one part for each texture. The vertices keep their order:
    /// their places in the light map depend on it.
    pub fn textured(self, masonry: &Arc<TextureData>, plain: &Arc<TextureData>) -> MeshData {
        let mut mesh = self.mesh;
        let sides = mesh.indices.as_chunks::<6>().0.iter().zip(&self.surfaces);
        let mut indices = Vec::with_capacity(mesh.indices.len());
        for (surface, texture) in [(Surface::Masonry, masonry), (Surface::Plain, plain)] {
            let start = indices.len() as u32;
            let sides = sides.clone().filter(|(_, s)| **s == surface);
            indices.extend(sides.flat_map(|(side, _)| side));
            let end = indices.len() as u32;
            if start < end {
                mesh.textured.push(TexturedPart {
                    indices: start..end,
                    material: Material::new(texture.clone()),
                });
            }
        }
        mesh.indices = indices;
        mesh
    }

    /// Adds a box without its bottom.
    fn push_box(&mut self, surface: Surface, lo: Vec3, hi: Vec3, light: f32) {
        for side in [Side::PosZ, Side::NegZ, Side::PosX, Side::NegX, Side::Top] {
            self.push_side(surface, side, lo, hi, lo.y, light);
        }
    }

    /// Adds one side of a box, from the height `from` on.
    fn push_side(
        &mut self,
        surface: Surface,
        side: Side,
        lo: Vec3,
        hi: Vec3,
        from: f32,
        light: f32,
    ) {
        let repeat = match surface {
            Surface::Masonry => REPEAT,
            Surface::Plain => PLAIN_REPEAT,
        };
        push_side(&mut self.mesh, side, lo, hi, from, light, repeat);
        self.surfaces.push(surface);
    }
}

/// Adds one side of a box, from the height `from` on. Walls get darker towards
/// the ground.
fn push_side(
    mesh: &mut MeshData,
    side: Side,
    lo: Vec3,
    hi: Vec3,
    from: f32,
    light: f32,
    repeat: f32,
) {
    // From the lower left corner, counter-clockwise from outside.
    let (normal, corners) = match side {
        Side::PosZ => (
            Vec3::Z,
            [
                (lo.x, from, hi.z),
                (hi.x, from, hi.z),
                (hi.x, hi.y, hi.z),
                (lo.x, hi.y, hi.z),
            ],
        ),
        Side::NegZ => (
            Vec3::NEG_Z,
            [
                (hi.x, from, lo.z),
                (lo.x, from, lo.z),
                (lo.x, hi.y, lo.z),
                (hi.x, hi.y, lo.z),
            ],
        ),
        Side::PosX => (
            Vec3::X,
            [
                (hi.x, from, hi.z),
                (hi.x, from, lo.z),
                (hi.x, hi.y, lo.z),
                (hi.x, hi.y, hi.z),
            ],
        ),
        Side::NegX => (
            Vec3::NEG_X,
            [
                (lo.x, from, lo.z),
                (lo.x, from, hi.z),
                (lo.x, hi.y, hi.z),
                (lo.x, hi.y, lo.z),
            ],
        ),
        Side::Top => (
            Vec3::Y,
            [
                (lo.x, hi.y, hi.z),
                (hi.x, hi.y, hi.z),
                (hi.x, hi.y, lo.z),
                (lo.x, hi.y, lo.z),
            ],
        ),
    };
    let base = mesh.vertices.len() as u32;
    for (x, y, z) in corners {
        let uv = match side {
            Side::Top => Vec2::new(x, z),
            Side::PosZ | Side::NegZ => Vec2::new(x, -y),
            Side::PosX | Side::NegX => Vec2::new(z, -y),
        };
        let shade = if lo.y < 0.05 {
            0.62 + 0.38 * y / hi.y.max(0.01)
        } else {
            1.0
        };
        mesh.vertices.push(Vertex {
            position: [x, y, z],
            normal: normal.to_array(),
            color: Color::hex(WARM).scaled(light * shade).to_array(),
            uv: (uv / repeat).to_array(),
            ..Default::default()
        });
    }
    mesh.indices.extend([0, 1, 2, 0, 2, 3].map(|i| base + i));
}

/// A low wall with pillars just outside the playable rectangle.
pub fn border(map: &MapDef, random: &mut Scatter) -> Stones {
    const THICKNESS: f32 = 0.7;
    const HEIGHT: f32 = 1.0;
    /// Where the cover stones begin.
    const COVER: f32 = 0.86;
    const PILLAR: f32 = 1.35;
    const HALF_PILLAR: f32 = 0.45;
    /// How far cover stones and pillars stand out, away from the players.
    const LEDGE: f32 = 0.1;
    let (min, max) = (Vec2::from(map.min), Vec2::from(map.max));
    let mut stones = Stones::default();
    for (from, to, out) in [
        (min, Vec2::new(max.x, min.y), Vec2::NEG_Y),
        (Vec2::new(min.x, max.y), max, Vec2::Y),
        (min, Vec2::new(min.x, max.y), Vec2::NEG_X),
        (Vec2::new(max.x, min.y), max, Vec2::X),
    ] {
        let along = (to - from).normalize_or_zero();
        let length = from.distance(to);
        let mut piece = |start: f32, end: f32, thick: f32, low: f32, high: f32, light: f32| {
            let (a, b) = (from + along * start, from + along * end + out * thick);
            let (lo, hi) = (a.min(b), a.max(b));
            // What stands on the ground is built, what lies on it is one stone.
            let surface = if low > 0.0 {
                Surface::Plain
            } else {
                Surface::Masonry
            };
            stones.push_box(
                surface,
                Vec3::new(lo.x, low, lo.y),
                Vec3::new(hi.x, high, hi.y),
                light,
            );
        };
        let parts = (length / 8.0).round().max(1.0) as u32;
        let step = length / parts as f32;
        for i in 0..parts {
            let start = i as f32 * step;
            // From pillar to pillar; the corners are outside.
            let from = if i == 0 { 0.0 } else { start + HALF_PILLAR };
            let to = if i + 1 == parts {
                length
            } else {
                start + step - HALF_PILLAR
            };
            piece(from, to, THICKNESS, 0.0, COVER, 0.95);
            // Cover stones of different length and height.
            let mut at = from;
            while at < to - 0.01 {
                let left = to - at;
                let wanted = random.range(0.8, 1.5);
                let stone = if left < 1.6 { left } else { wanted };
                let high = HEIGHT + random.range(-0.03, 0.05);
                let light = random.range(1.0, 1.2);
                piece(
                    at + 0.015,
                    at + stone - 0.015,
                    THICKNESS + LEDGE,
                    COVER,
                    high,
                    light,
                );
                at += stone;
            }
        }
        // The corners belong to the walls along x.
        let (first, last) = if along.x > 0.0 {
            (0, parts)
        } else {
            (1, parts - 1)
        };
        for i in first..=last {
            let at = i as f32 * step;
            let (start, end) = if i == 0 {
                (-THICKNESS - LEDGE, 0.0)
            } else if i == parts {
                (length, length + THICKNESS + LEDGE)
            } else {
                (at - HALF_PILLAR, at + HALF_PILLAR)
            };
            let thick = THICKNESS + LEDGE;
            piece(start, end, thick, 0.0, PILLAR, 0.95);
            piece(
                start - 0.05,
                end + 0.05,
                thick + 0.05,
                PILLAR,
                PILLAR + 0.14,
                1.2,
            );
        }
    }
    stones
}

/// Makes an opening in the southern wall of a [`border`] from `from` to `to`
/// along x. `mesh`: with its place in the light map, which every stone keeps.
pub fn open(mesh: &mut MeshData, edge: f32, (from, to): (f32, f32)) {
    for side in mesh.vertices.as_chunks_mut::<4>().0 {
        if side.iter().any(|v| v.position[2] < edge - 0.01) {
            continue;
        }
        let x = |v: &Vertex| v.position[0];
        let low = side.iter().map(x).fold(f32::INFINITY, f32::min);
        let high = side.iter().map(x).fold(f32::NEG_INFINITY, f32::max);
        if high <= from || low >= to {
            continue;
        }
        if low >= from && high <= to {
            let first = side[0];
            side.fill(first);
            continue;
        }
        // Cut off: a stone reaches in from one end only, because there is a
        // pillar in the middle.
        let whole = *side;
        let limit = if low < from { from } else { to };
        for v in side.iter_mut() {
            let inside = if low < from {
                v.position[0] > from
            } else {
                v.position[0] < to
            };
            if !inside {
                continue;
            }
            // The corner at the same height and depth at the other end.
            let other = whole.iter().find(|o| {
                let same = |i: usize| (o.position[i] - v.position[i]).abs() < 1e-4;
                same(1) && same(2) && (o.position[0] - v.position[0]).abs() > 1e-4
            });
            let Some(other) = other else { continue };
            let part = (limit - v.position[0]) / (other.position[0] - v.position[0]);
            let mix = |a: [f32; 2], b: [f32; 2]| {
                (Vec2::from(a) + (Vec2::from(b) - Vec2::from(a)) * part).to_array()
            };
            v.uv = mix(v.uv, other.uv);
            v.lightmap_uv = mix(v.lightmap_uv, other.lightmap_uv);
            v.position[0] = limit;
        }
    }
}

/// The pillars at both sides of that opening, higher than those of the wall.
pub fn gate(edge: f32, (from, to): (f32, f32)) -> Stones {
    const WIDTH: f32 = 0.95;
    const HEIGHT: f32 = 1.75;
    let mut stones = Stones::default();
    for x in [from - WIDTH + 0.45, to - 0.45] {
        let lo = Vec3::new(x, -0.1, edge);
        let hi = Vec3::new(x + WIDTH, HEIGHT, edge + 0.85);
        stones.push_box(Surface::Masonry, lo, hi, 1.0);
        let lo = Vec3::new(lo.x - 0.07, HEIGHT, lo.z - 0.03);
        let hi = Vec3::new(hi.x + 0.07, HEIGHT + 0.16, hi.z + 0.07);
        stones.push_box(Surface::Plain, lo, hi, 1.15);
    }
    stones
}

/// What is left of a building: broken walls around a floor of rubble, never
/// larger than `size`, with every side of the obstacle where it blocks. It
/// stands on the origin.
pub fn ruin(size: Vec3, random: &mut Scatter) -> Stones {
    const WALL: f32 = 0.75;
    let cells = |length: f32| (length / 0.5).round().max(1.0) as u32;
    let (nx, nz) = (cells(size.x), cells(size.z));
    let cell = Vec2::new(size.x / nx as f32, size.z / nz as f32);
    let solid = size.x.min(size.z) < 4.0 * WALL;
    // Waves along the walls, down in steps of one row of stones.
    let phase = [random.angle(), random.angle(), random.angle()];
    let corner =
        |ix: u32, iz: u32| Vec2::new(ix as f32, iz as f32) * cell - Vec2::new(size.x, size.z) * 0.5;
    // Height and brightness of each cell.
    let mut columns = Vec::new();
    for ix in 0..nx {
        for iz in 0..nz {
            let middle = corner(ix, iz) + cell * 0.5;
            let edge = (size.x * 0.5 - middle.x.abs()).min(size.z * 0.5 - middle.y.abs());
            let wave = (middle.x * 1.1 + phase[0]).sin() + (middle.y * 0.9 + phase[1]).sin();
            let fine = ((middle.x + middle.y) * 2.3 + phase[2]).sin();
            let part = 0.72 + 0.16 * wave + 0.10 * fine + random.range(-0.05, 0.05);
            let height = if edge < WALL || solid {
                (size.y * part.clamp(0.4, 1.0) / 0.25).round() * 0.25
            } else {
                random.range(0.12, 0.3)
            };
            columns.push((height.min(size.y), random.range(0.9, 1.1)));
        }
    }
    let height_at = |ix: i64, iz: i64| {
        let inside = (0..i64::from(nx)).contains(&ix) && (0..i64::from(nz)).contains(&iz);
        let index = ix * i64::from(nz) + iz;
        if inside {
            columns[index as usize].0
        } else {
            0.0
        }
    };
    let mut stones = Stones::default();
    for ix in 0..nx {
        for iz in 0..nz {
            let (height, light) = columns[(ix * nz + iz) as usize];
            let (lo, hi) = (corner(ix, iz), corner(ix + 1, iz + 1));
            let lo = Vec3::new(lo.x, 0.0, lo.y);
            let hi = Vec3::new(hi.x, height, hi.y);
            // Of the sides only what rises above the neighbour.
            for (side, dx, dz) in [
                (Side::PosZ, 0, 1),
                (Side::NegZ, 0, -1),
                (Side::PosX, 1, 0),
                (Side::NegX, -1, 0),
                (Side::Top, 0, 0),
            ] {
                let (surface, from) = match side {
                    Side::Top => (Surface::Plain, 0.0),
                    _ => {
                        let next = height_at(i64::from(ix) + dx, i64::from(iz) + dz);
                        (Surface::Masonry, next)
                    }
                };
                if from < height - 1e-3 {
                    stones.push_side(surface, side, lo, hi, from, light);
                }
            }
        }
    }
    stones
}

#[cfg(test)]
mod tests {
    use super::super::unwrap::{tests::assert_no_overlap, unwrap};
    use super::*;

    #[test]
    fn the_wall_opens_and_its_stones_keep_their_light() {
        let data = crate::game::testing::lands();
        let whole = border(&data.maps["town"], &mut Scatter(7)).mesh;
        let mut open_wall = whole.clone();
        open(&mut open_wall, 40.0, (6.0, 10.0));
        let area = |m: &MeshData| -> f32 {
            let corner = |i: u32| Vec3::from(m.vertices[i as usize].position);
            let triangles = m.indices.as_chunks::<3>().0.iter();
            let area = triangles.map(|t| {
                let [a, b, c] = t.map(corner);
                let middle = (a + b + c) / 3.0;
                let gap = middle.z > 39.9 && (6.001..9.999).contains(&middle.x);
                let size = (b - a).cross(c - a).length() * 0.5;
                assert!(!std::ptr::eq(m, &open_wall) || !gap || size < 1e-6);
                size
            });
            area.sum()
        };
        let gone = area(&whole) - area(&open_wall);
        // Two sides of about a metre and the top, four metres long.
        assert!((10.0..20.0).contains(&gone), "{gone}");
    }

    #[test]
    fn ruins_fill_their_obstacle_and_not_more() {
        for size in [Vec3::new(4.0, 3.0, 6.0), Vec3::new(8.0, 2.0, 2.0)] {
            let (lo, hi) = ruin(size, &mut Scatter(7)).mesh.bounds().unwrap();
            assert!((lo + Vec3::new(size.x, 0.0, size.z) * 0.5).length() < 1e-4);
            assert!((hi.x - size.x * 0.5).abs() < 1e-4);
            assert!((hi.z - size.z * 0.5).abs() < 1e-4);
            assert!(hi.y <= size.y && hi.y > size.y * 0.7, "{hi}");
        }
    }

    #[test]
    fn the_border_starts_where_the_playable_area_ends() {
        let data = crate::game::testing::lands();
        let map = &data.maps["town"];
        for v in &border(map, &mut Scatter(7)).mesh.vertices {
            let [x, _, z] = v.position;
            let inside = x > map.min[0] + 1e-3
                && x < map.max[0] - 1e-3
                && z > map.min[1] + 1e-3
                && z < map.max[1] - 1e-3;
            assert!(!inside, "{x} {z}");
        }
    }

    #[test]
    fn light_maps_of_walls_do_not_overlap() {
        let data = crate::game::testing::lands();
        let mut wall = border(&data.maps["town"], &mut Scatter(7)).mesh;
        let mut ruin = ruin(Vec3::new(4.0, 3.0, 6.0), &mut Scatter(7)).mesh;
        for mesh in [&mut wall, &mut ruin] {
            unwrap(mesh);
            assert_no_overlap(mesh);
        }
    }

    #[test]
    fn plain_stones_change_the_picture_and_nothing_else() {
        let data = crate::game::testing::lands();
        let [rows, plain] = [TextureData::white(), TextureData::white()];
        for stones in [
            border(&data.maps["town"], &mut Scatter(7)),
            ruin(Vec3::new(4.0, 3.0, 6.0), &mut Scatter(7)),
        ] {
            let before = stones.mesh.clone();
            let mesh = stones.textured(&rows, &plain);
            assert!(mesh.vertices == before.vertices);
            let sorted = |mesh: &MeshData| {
                let mut sides = mesh.indices.as_chunks::<6>().0.to_vec();
                sides.sort_unstable();
                sides
            };
            assert_eq!(sorted(&mesh), sorted(&before));
            let [walls, tops] = &mesh.textured[..] else {
                panic!("{} parts", mesh.textured.len());
            };
            assert_eq!(walls.indices.end, tops.indices.start);
            assert_eq!(tops.indices.end as usize, mesh.indices.len());
        }
    }

    #[test]
    fn faces_look_outwards() {
        let mut stones = Stones::default();
        let (lo, hi) = (Vec3::splat(-1.0), Vec3::splat(1.0));
        stones.push_box(Surface::Masonry, lo, hi, 1.0);
        let mesh = stones.mesh;
        for t in mesh.indices.as_chunks::<3>().0 {
            let [a, b, c] = t.map(|i| Vec3::from(mesh.vertices[i as usize].position));
            let normal = Vec3::from(mesh.vertices[t[0] as usize].normal);
            assert!((b - a).cross(c - a).dot(normal) > 0.0, "{normal}");
        }
    }
}
