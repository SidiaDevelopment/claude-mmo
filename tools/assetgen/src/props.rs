//! The loot chest and the portal. Every other thing in the world comes from the
//! Blender scripts in `tools/blender`.

use std::f32::consts::TAU;

use engine::{Mat4, MeshData, Vec3};

use crate::shape::{at, cuboid, glow, Model};

/// A small treasure chest, 0.6 m wide, lock at the front (+Z).
pub fn loot() -> Model {
    const WOOD: u32 = 0x8a5a2b;
    const DARK_WOOD: u32 = 0x5f3b1a;
    const GOLD: u32 = 0xe8b830;
    let mut m = Model::default();
    m.put(DARK_WOOD, [0.0, 0.0, 0.0], cuboid(0.60, 0.05, 0.42));
    m.put(WOOD, [0.0, 0.05, 0.0], cuboid(0.56, 0.23, 0.38));
    m.put(GOLD, [0.0, 0.27, 0.0], cuboid(0.59, 0.03, 0.41));
    m.put(
        WOOD,
        [0.0, 0.30, 0.0],
        MeshData::tapered_box((0.56, 0.38), (0.56, 0.28), 0.10),
    );
    m.put(
        WOOD,
        [0.0, 0.40, 0.0],
        MeshData::tapered_box((0.56, 0.28), (0.56, 0.12), 0.05),
    );
    // Bands following the outline of the lid.
    m.put_pair(GOLD, at(0.20, 0.05, 0.0), cuboid(0.05, 0.24, 0.40));
    m.put_pair(
        GOLD,
        at(0.20, 0.30, 0.0),
        MeshData::tapered_box((0.05, 0.40), (0.05, 0.30), 0.11),
    );
    m.put_pair(
        GOLD,
        at(0.20, 0.41, 0.0),
        MeshData::tapered_box((0.05, 0.30), (0.05, 0.13), 0.052),
    );
    m.put(GOLD, [0.0, 0.20, 0.20], cuboid(0.10, 0.13, 0.04));
    m.put(0x22222a, [0.0, 0.235, 0.221], cuboid(0.025, 0.05, 0.005));
    m
}

/// An upright stone ring on two steps, 3.2 m high and 3 m wide, filled with a
/// glowing whirl. Walk through it along Z.
pub fn portal() -> Model {
    const STONE: [u32; 3] = [0x8b8fa0, 0x767a8c, 0x9a9eae];
    const CENTER: f32 = 1.70;
    const INNER: f32 = 1.12;
    const OUTER: f32 = 1.48;
    const BLOCKS: u32 = 16;
    let mut m = Model::default();
    m.put(0x6a6d7b, [0.0, 0.0, 0.0], cuboid(2.9, 0.12, 1.5));
    m.put(0x7d8090, [0.0, 0.12, 0.0], cuboid(2.3, 0.12, 1.0));

    // The ring from separate blocks with thin joints.
    for i in 0..BLOCKS {
        let angle = (i as f32 + 0.5) / BLOCKS as f32 * TAU;
        let place = at(0.0, CENTER, 0.0) * Mat4::from_rotation_z(angle) * at(0.0, INNER, 0.0);
        let width = |radius: f32| 2.0 * radius * (TAU / BLOCKS as f32 * 0.5).tan() * 0.97;
        // Four larger blocks at the diagonals carry a rune.
        let rune = i % 4 == 1 || i % 4 == 2;
        let depth = if rune { 0.50 } else { 0.42 };
        m.add(
            STONE[i as usize % 3],
            place,
            MeshData::tapered_box((width(INNER), depth), (width(OUTER), depth), OUTER - INNER),
        );
        if rune {
            m.add(
                glow(0x6fe3ff),
                place * at(0.0, 0.10, 0.0),
                MeshData::tapered_box((0.05, depth + 0.02), (0.13, depth + 0.02), 0.16),
            );
        }
    }
    // Key stone.
    m.put(
        0x9a9eae,
        [0.0, CENTER + OUTER - 0.12, 0.0],
        MeshData::tapered_box((0.30, 0.56), (0.42, 0.56), 0.30),
    );
    m.put(
        glow(0xc9a2ff),
        [0.0, CENTER + OUTER - 0.05, 0.0],
        MeshData::tapered_box((0.08, 0.58), (0.16, 0.58), 0.16),
    );

    // The whirl: arms of light turning into a bright middle.
    let colors = [0x2a2f9e, 0x4450d8, 0x6f7cf5, 0x5fc8ff, 0xbff0ff];
    const RINGS: u32 = 12;
    const SPOKES: u32 = 60;
    // Spokes are bent, so that the edges between the colours are smooth curves.
    let point = |ring: u32, spoke: u32| {
        let share = ring as f32 / RINGS as f32;
        let radius = share * (INNER + 0.04);
        let angle = (spoke as f32 / SPOKES as f32 - share * 0.55) * TAU;
        Vec3::new(angle.sin() * radius, CENTER + angle.cos() * radius, 0.0)
    };
    for ring in 0..RINGS {
        for spoke in 0..SPOKES {
            let radius = (ring as f32 + 0.5) / RINGS as f32;
            let arm = 0.5 + 0.5 * (spoke as f32 / SPOKES as f32 * 3.0 * TAU).sin();
            let light = arm * (0.30 + 0.55 * radius) + (1.0 - radius).powi(3);
            let light = light.clamp(0.0, 0.999);
            let color = colors[(light * colors.len() as f32) as usize];
            let corners = [
                point(ring, spoke),
                point(ring + 1, spoke),
                point(ring + 1, spoke + 1),
                point(ring, spoke + 1),
            ];
            let mut front = MeshData::default();
            // The innermost quads are triangles.
            if ring > 0 {
                front.push_triangle([corners[0], corners[2], corners[1]]);
                front.push_triangle([corners[0], corners[3], corners[2]]);
            } else {
                front.push_triangle([corners[0], corners[2], corners[1]]);
            }
            let back = front.clone().transformed(Mat4::from_rotation_y(TAU / 2.0));
            m.add(glow(color), Mat4::IDENTITY, front);
            m.add(glow(color), Mat4::IDENTITY, back);
        }
    }
    m
}
