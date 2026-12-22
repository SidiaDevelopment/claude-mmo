//! Walls of stone with the texture that the stone house has: the low wall
//! around a town and the ruins in the wild. There is no model for them because
//! they take the size of the obstacle.

use std::sync::Arc;

use engine::{Color, Material, MeshData, TextureData, Vec2, Vec3, Vertex};
use gamedata::MapDef;

use super::Scatter;

/// One repetition of the texture in metres.
const REPEAT: f32 = 2.0;
const WARM: u32 = 0xf2ebdf;

pub fn material(texture: &Arc<TextureData>) -> Material {
    Material {
        texture: texture.clone(),
        alpha_cutoff: None,
    }
}

/// Adds a box without its bottom. Walls get darker towards the ground.
fn push_box(mesh: &mut MeshData, lo: Vec3, hi: Vec3, light: f32) {
    let corner = |x: f32, y: f32, z: f32| {
        Vec3::new(
            if x > 0.0 { hi.x } else { lo.x },
            if y > 0.0 { hi.y } else { lo.y },
            if z > 0.0 { hi.z } else { lo.z },
        )
    };
    // Each side from its lower left corner, counter-clockwise from outside.
    let sides = [
        (
            Vec3::Z,
            [(-1., -1., 1.), (1., -1., 1.), (1., 1., 1.), (-1., 1., 1.)],
        ),
        (
            Vec3::NEG_Z,
            [
                (1., -1., -1.),
                (-1., -1., -1.),
                (-1., 1., -1.),
                (1., 1., -1.),
            ],
        ),
        (
            Vec3::X,
            [(1., -1., 1.), (1., -1., -1.), (1., 1., -1.), (1., 1., 1.)],
        ),
        (
            Vec3::NEG_X,
            [
                (-1., -1., -1.),
                (-1., -1., 1.),
                (-1., 1., 1.),
                (-1., 1., -1.),
            ],
        ),
        (
            Vec3::Y,
            [(-1., 1., 1.), (1., 1., 1.), (1., 1., -1.), (-1., 1., -1.)],
        ),
    ];
    for (normal, corners) in sides {
        let base = mesh.vertices.len() as u32;
        for (x, y, z) in corners {
            let p = corner(x, y, z);
            let uv = if normal.y > 0.0 {
                Vec2::new(p.x, p.z)
            } else if normal.x == 0.0 {
                Vec2::new(p.x, -p.y)
            } else {
                Vec2::new(p.z, -p.y)
            };
            let depth = if p.y < 0.05 { 0.62 } else { 1.0 };
            mesh.vertices.push(Vertex {
                position: p.to_array(),
                normal: normal.to_array(),
                color: Color::hex(WARM).scaled(light * depth).to_array(),
                uv: (uv / REPEAT).to_array(),
                ..Default::default()
            });
        }
        mesh.indices.extend([0, 1, 2, 0, 2, 3].map(|i| base + i));
    }
}

/// A low wall with pillars just outside the playable rectangle.
pub fn border(map: &MapDef, random: &mut Scatter) -> MeshData {
    const THICKNESS: f32 = 0.7;
    const HEIGHT: f32 = 1.0;
    const PILLAR: f32 = 1.35;
    /// How far cover stones and pillars stand out, away from the players.
    const LEDGE: f32 = 0.1;
    let (min, max) = (Vec2::from(map.min), Vec2::from(map.max));
    let mut mesh = MeshData::default();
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
            push_box(
                &mut mesh,
                Vec3::new(lo.x, low, lo.y),
                Vec3::new(hi.x, high, hi.y),
                light,
            );
        };
        let parts = (length / 8.0).round().max(1.0) as u32;
        let step = length / parts as f32;
        for i in 0..parts {
            let start = i as f32 * step;
            piece(start, start + step, THICKNESS, 0.0, HEIGHT - 0.14, 0.95);
            // Cover stones of different length and height.
            let mut at = start;
            while at < start + step - 0.01 {
                let left = start + step - at;
                let wanted = random.range(0.8, 1.5);
                let stone = if left < 1.6 { left } else { wanted };
                let high = HEIGHT + random.range(-0.03, 0.05);
                let light = random.range(1.0, 1.2);
                piece(
                    at + 0.015,
                    at + stone - 0.015,
                    THICKNESS + LEDGE,
                    0.8,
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
                (at - 0.45, at + 0.45)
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
    mesh
}

/// What is left of a building: broken walls around a floor of rubble, never
/// larger than `size`, with every side of the obstacle where it blocks. It
/// stands on the origin.
pub fn ruin(size: Vec3, random: &mut Scatter) -> MeshData {
    const WALL: f32 = 0.75;
    let cells = |length: f32| (length / 0.5).round().max(1.0) as u32;
    let (nx, nz) = (cells(size.x), cells(size.z));
    let cell = Vec2::new(size.x / nx as f32, size.z / nz as f32);
    let solid = size.x.min(size.z) < 4.0 * WALL;
    // Waves along the walls, down in steps of one row of stones.
    let phase = [random.angle(), random.angle(), random.angle()];
    let mut mesh = MeshData::default();
    for ix in 0..nx {
        for iz in 0..nz {
            let lo = Vec2::new(ix as f32, iz as f32) * cell - Vec2::new(size.x, size.z) * 0.5;
            let middle = lo + cell * 0.5;
            let edge = (size.x * 0.5 - middle.x.abs()).min(size.z * 0.5 - middle.y.abs());
            let wave = (middle.x * 1.1 + phase[0]).sin() + (middle.y * 0.9 + phase[1]).sin();
            let fine = ((middle.x + middle.y) * 2.3 + phase[2]).sin();
            let part = 0.72 + 0.16 * wave + 0.10 * fine + random.range(-0.05, 0.05);
            let height = if edge < WALL || solid {
                (size.y * part.clamp(0.4, 1.0) / 0.25).round() * 0.25
            } else {
                random.range(0.12, 0.3)
            };
            push_box(
                &mut mesh,
                Vec3::new(lo.x, 0.0, lo.y),
                Vec3::new(lo.x + cell.x, height.min(size.y), lo.y + cell.y),
                random.range(0.9, 1.1),
            );
        }
    }
    mesh
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ruins_fill_their_obstacle_and_not_more() {
        for size in [Vec3::new(4.0, 3.0, 6.0), Vec3::new(8.0, 2.0, 2.0)] {
            let (lo, hi) = ruin(size, &mut Scatter(7)).bounds().unwrap();
            assert!((lo + Vec3::new(size.x, 0.0, size.z) * 0.5).length() < 1e-4);
            assert!((hi.x - size.x * 0.5).abs() < 1e-4);
            assert!((hi.z - size.z * 0.5).abs() < 1e-4);
            assert!(hi.y <= size.y && hi.y > size.y * 0.7, "{hi}");
        }
    }

    #[test]
    fn the_border_starts_where_the_playable_area_ends() {
        let data = crate::game::testing::data();
        let map = &data.maps["town"];
        for v in &border(map, &mut Scatter(7)).vertices {
            let [x, _, z] = v.position;
            let inside = x > map.min[0] + 1e-3
                && x < map.max[0] - 1e-3
                && z > map.min[1] + 1e-3
                && z < map.max[1] - 1e-3;
            assert!(!inside, "{x} {z}");
        }
    }

    #[test]
    fn faces_look_outwards() {
        let mut mesh = MeshData::default();
        push_box(&mut mesh, Vec3::splat(-1.0), Vec3::splat(1.0), 1.0);
        for t in mesh.indices.as_chunks::<3>().0 {
            let [a, b, c] = t.map(|i| Vec3::from(mesh.vertices[i as usize].position));
            let normal = Vec3::from(mesh.vertices[t[0] as usize].normal);
            assert!((b - a).cross(c - a).dot(normal) > 0.0, "{normal}");
        }
    }
}
