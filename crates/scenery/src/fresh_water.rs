//! The shapes of the streams and ponds of a map for the engine's fresh water.

use engine::{Color, InlandVertex, InlandWater, MeshData, ModelError, Vec2, Vec3};

use gamedata::map::file::Water;

use super::turf::smooth;

/// Metres between two rows of points along the stream.
const STEP: f32 = 0.8;
/// How far the water goes into the banks on each side, so that they and not the edge
/// of the mesh end it.
const INTO_BANK: f32 = 0.7;
/// Points across the stream.
const ACROSS: usize = 7;
/// Rings and points around of the pond.
const RINGS: u32 = 4;
const AROUND: u32 = 40;
/// How much larger than its water the pond's surface is.
const PAST_RIM: f32 = 1.06;
/// So near a stream has at least the height of the pond, in parts of the pond's size.
const NEAR_POND: f32 = 4.0;
/// Where it falls by this much in a metre it begins to foam, and is white.
const RAPIDS: (f32, f32) = (0.10, 0.45);

/// Of the water when it is switched off.
const FLAT: Color = Color::linear(0.05, 0.13, 0.12);

#[derive(Debug, Clone, Copy)]
struct Pond {
    middle: Vec2,
    /// Half its size along x and z.
    half: Vec2,
    level: f32,
}

impl Pond {
    /// How far away a place is, 1 at its edge.
    fn off(&self, at: Vec3) -> f32 {
        ((Vec2::new(at.x, at.z) - self.middle) / self.half).length()
    }
}

struct Stream<'a> {
    /// Its middle from the spring on: x, z, and the height of its bed.
    line: &'a [[f32; 3]],
    width: f32,
    depth: f32,
    ponds: &'a [Pond],
}

fn ponds(waters: &[Water]) -> Vec<Pond> {
    let ponds = waters.iter().filter_map(|water| match water {
        Water::Pond { at, half, level } => Some(Pond {
            middle: (*at).into(),
            half: (*half).into(),
            level: *level,
        }),
        Water::Stream { .. } => None,
    });
    ponds.collect()
}

fn streams<'a>(waters: &'a [Water], ponds: &'a [Pond]) -> impl Iterator<Item = Stream<'a>> {
    waters.iter().filter_map(|water| match water {
        Water::Stream { line, width, depth } => Some(Stream {
            line,
            width: *width,
            depth: *depth,
            ponds,
        }),
        Water::Pond { .. } => None,
    })
}

/// The water of a map: for the engine, and as a plain mesh for those who have switched it
/// off. `None` if there is none.
pub fn fresh_water(waters: &[Water]) -> Result<Option<(InlandWater, MeshData)>, ModelError> {
    if waters.is_empty() {
        return Ok(None);
    }
    let (mut vertices, mut indices) = (Vec::new(), Vec::new());
    let ponds = ponds(waters);
    for stream in streams(waters, &ponds) {
        ribbon(&stream, &mut vertices, &mut indices);
    }
    for pond in &ponds {
        disc(pond, &mut vertices, &mut indices);
    }
    let mut flat = MeshData {
        vertices: vertices
            .iter()
            .map(|v| engine::Vertex {
                position: v.position.to_array(),
                normal: [0.0, 1.0, 0.0],
                color: [1.0; 4],
                ..Default::default()
            })
            .collect(),
        indices: indices.clone(),
        ..MeshData::default()
    };
    flat = flat.colored(FLAT);
    Ok(Some((InlandWater::new(vertices, indices)?, flat)))
}

/// Points on the water of the streams less than a metre apart.
pub fn courses(waters: &[Water]) -> Vec<Vec3> {
    let ponds = ponds(waters);
    let rows = streams(waters, &ponds).flat_map(|stream| middle(&stream));
    rows.map(|(at, _)| at).collect()
}

/// A point of the middle of the stream: its place with the height of the water, and
/// metres from the spring.
type Row = (Vec3, f32);

/// The middle in equal steps, up to where it is in a pond.
fn middle(stream: &Stream) -> Vec<Row> {
    let water = |p: &[f32; 3]| {
        let at = Vec3::new(p[0], p[2] + stream.depth, p[1]);
        // Never below the water that it flows into.
        let near = stream.ponds.iter().filter(|pond| pond.off(at) < NEAR_POND);
        let level = near.map(|pond| pond.level + 0.014).fold(at.y, f32::max);
        at.with_y(level)
    };
    let points: Vec<Vec3> = stream.line.iter().map(water).collect();
    let mut rows: Vec<Row> = Vec::new();
    let (mut gone, mut next) = (0.0, 0.0);
    for pair in points.windows(2) {
        let [from, to] = [pair[0], pair[1]];
        let length = from.distance(to);
        while next <= gone + length {
            let at = from.lerp(to, ((next - gone) / length.max(1e-4)).clamp(0.0, 1.0));
            if stream.ponds.iter().any(|pond| pond.off(at) < 0.78) {
                return rows;
            }
            rows.push((at, next));
            next += STEP;
        }
        gone += length;
    }
    rows
}

fn ribbon(stream: &Stream, vertices: &mut Vec<InlandVertex>, indices: &mut Vec<u32>) {
    let rows = middle(stream);
    let first = vertices.len() as u32;
    let half = stream.width / 2.0 + INTO_BANK;
    for (i, (at, along)) in rows.iter().enumerate() {
        let before = rows[i.saturating_sub(1)].0;
        let after = rows[(i + 1).min(rows.len() - 1)].0;
        let way = Vec2::new(after.x - before.x, after.z - before.z);
        let falls = (before.y - after.y) / way.length().max(1e-3);
        let way = way.normalize_or(Vec2::Y);
        let left = Vec2::new(-way.y, way.x);
        let white = smooth(RAPIDS.0, RAPIDS.1, falls) * 0.8;
        // It comes to rest in the pond.
        let off = stream.ponds.iter().map(|pond| pond.off(*at));
        let calm = smooth(0.85, 1.35, off.fold(f32::INFINITY, f32::min));
        for k in 0..ACROSS {
            let side = k as f32 / (ACROSS - 1) as f32 * 2.0 - 1.0;
            let place = Vec2::new(at.x, at.z) + left * side * half;
            // Slower at the banks.
            let flow = calm * (1.0 - 0.6 * side.abs().powi(3));
            vertices.push(InlandVertex {
                position: Vec3::new(place.x, at.y, place.y),
                along: Vec2::new(*along, side * half),
                way,
                flow,
                white: white * calm * (1.0 - side * side),
            });
        }
    }
    let row = ACROSS as u32;
    for j in 0..(rows.len() as u32).saturating_sub(1) {
        for k in 0..row - 1 {
            let a = first + j * row + k;
            // Its left is towards -x when it flows towards +z.
            indices.extend([a, a + 1, a + row, a + row, a + 1, a + row + 1]);
        }
    }
}

fn disc(pond: &Pond, vertices: &mut Vec<InlandVertex>, indices: &mut Vec<u32>) {
    let first = vertices.len() as u32;
    let mut point = |off: Vec2| {
        let place = pond.middle + off * pond.half;
        vertices.push(InlandVertex {
            position: Vec3::new(place.x, pond.level, place.y),
            along: place,
            way: Vec2::Y,
            flow: 0.0,
            white: 0.0,
        });
    };
    point(Vec2::ZERO);
    for ring in 1..=RINGS {
        for i in 0..AROUND {
            let angle = i as f32 / AROUND as f32 * std::f32::consts::TAU;
            point(Vec2::from_angle(angle) * (ring as f32 / RINGS as f32 * PAST_RIM));
        }
    }
    let at = |ring: u32, i: u32| first + 1 + (ring - 1) * AROUND + i % AROUND;
    for i in 0..AROUND {
        indices.extend([first, at(1, i + 1), at(1, i)]);
        for ring in 1..RINGS {
            let (a, b) = (at(ring, i), at(ring, i + 1));
            let (c, d) = (at(ring + 1, i), at(ring + 1, i + 1));
            indices.extend([a, b, c, c, b, d]);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::layout::Layout;
    use super::*;
    use crate::testing;

    #[test]
    fn the_water_lies_in_its_bed_and_looks_up() {
        let data = testing::data();
        let town = Layout::of(&data.maps["town"]).land;
        let waters = &data.maps["town"].scene.waters;
        let (water, flat) = fresh_water(waters).unwrap().unwrap();
        flat.validate().unwrap();
        for triangle in water.indices().as_chunks::<3>().0 {
            let [a, b, c] = triangle.map(|i| water.vertices()[i as usize].position);
            assert!((b - a).cross(c - a).y > 0.0, "{a} {b} {c}");
        }
        for v in water.vertices() {
            let ground = town.height(Vec2::new(v.position.x, v.position.z));
            let on_side = v.flow > 0.0 && (v.flow - 0.4).abs() < 0.01;
            if on_side {
                assert!(ground > v.position.y - 0.1, "open at {}", v.position);
            }
        }
        // A second one is drawn from its own points, not from those of the first.
        let two = [waters.clone(), waters.clone()].concat();
        let (two, _) = fresh_water(&two).unwrap().unwrap();
        let used: std::collections::HashSet<_> = two.indices().iter().collect();
        assert_eq!(used.len(), two.vertices().len());
        // It never flows upwards.
        let rows = courses(waters);
        assert!(rows.windows(2).all(|r| r[1].y <= r[0].y + 1e-4));
        assert!(rows.len() > 100);
    }
}
