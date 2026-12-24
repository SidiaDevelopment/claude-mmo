//! The shapes of the stream and the pond for the engine's fresh water.

use engine::{Color, InlandVertex, InlandWater, MeshData, ModelError, Vec2, Vec3};

use super::{Design, Pond, Stream};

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
/// Where it falls by this much in a metre it begins to foam, and is white.
const RAPIDS: (f32, f32) = (0.10, 0.45);

/// Of the water when it is switched off.
const FLAT: Color = Color::linear(0.05, 0.13, 0.12);

/// The water of a town: for the engine, and as a plain mesh for those who have
/// switched it off.
pub fn fresh_water(design: &Design) -> Result<(InlandWater, MeshData), ModelError> {
    let (mut vertices, mut indices) = (Vec::new(), Vec::new());
    ribbon(&design.stream, &mut vertices, &mut indices);
    disc(&design.stream.pond, &mut vertices, &mut indices);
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
    Ok((InlandWater::new(vertices, indices)?, flat))
}

impl Stream {
    /// Points on its water less than a metre apart, from the spring to the pond.
    pub fn course(&self) -> Vec<Vec3> {
        middle(self).into_iter().map(|(at, _)| at).collect()
    }
}

/// A point of the middle of the stream: its place with the height of the water, and
/// metres from the spring.
type Row = (Vec3, f32);

/// The middle in equal steps, up to where it is in the pond.
fn middle(stream: &Stream) -> Vec<Row> {
    let pond = &stream.pond;
    let water = |p: &[f32; 3]| {
        let level = (p[2] + stream.depth).max(pond.water + 0.014);
        Vec3::new(p[0], level, p[1])
    };
    let points: Vec<Vec3> = stream.line.iter().map(water).collect();
    let mut rows: Vec<Row> = Vec::new();
    let (mut gone, mut next) = (0.0, 0.0);
    for pair in points.windows(2) {
        let [from, to] = [pair[0], pair[1]];
        let length = from.distance(to);
        while next <= gone + length {
            let at = from.lerp(to, ((next - gone) / length.max(1e-4)).clamp(0.0, 1.0));
            let off = Vec2::new((at.x - pond.x) / pond.rx, (at.z - pond.z) / pond.rz);
            if off.length() < 0.78 {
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
    let half = stream.width / 2.0 + INTO_BANK;
    let pond = &stream.pond;
    for (i, (at, along)) in rows.iter().enumerate() {
        let before = rows[i.saturating_sub(1)].0;
        let after = rows[(i + 1).min(rows.len() - 1)].0;
        let way = Vec2::new(after.x - before.x, after.z - before.z);
        let falls = (before.y - after.y) / way.length().max(1e-3);
        let way = way.normalize_or(Vec2::Y);
        let left = Vec2::new(-way.y, way.x);
        let white = super::super::turf::smooth(RAPIDS.0, RAPIDS.1, falls) * 0.8;
        // It comes to rest in the pond.
        let off = Vec2::new((at.x - pond.x) / pond.rx, (at.z - pond.z) / pond.rz);
        let calm = super::super::turf::smooth(0.85, 1.35, off.length());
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
            let a = j * row + k;
            // Its left is towards -x when it flows towards +z.
            indices.extend([a, a + 1, a + row, a + row, a + 1, a + row + 1]);
        }
    }
}

fn disc(pond: &Pond, vertices: &mut Vec<InlandVertex>, indices: &mut Vec<u32>) {
    let first = vertices.len() as u32;
    let mut point = |off: Vec2| {
        let place = Vec2::new(pond.x + off.x * pond.rx, pond.z + off.y * pond.rz);
        vertices.push(InlandVertex {
            position: Vec3::new(place.x, pond.water, place.y),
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
    use super::*;
    use crate::game::testing;

    #[test]
    fn the_water_lies_in_its_bed_and_looks_up() {
        let town = Design::load(&testing::assets().join("maps/town")).unwrap();
        let (water, flat) = fresh_water(&town).unwrap();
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
        // It never flows upwards.
        let rows = middle(&town.stream);
        assert!(rows.windows(2).all(|r| r[1].0.y <= r[0].0.y + 1e-4));
        assert!(rows.len() > 100);
    }
}
