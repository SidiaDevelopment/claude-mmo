//! Static things in the world.

use std::f32::consts::TAU;

use engine::{Mat4, MeshData, Vec3};

use crate::shape::{at, cuboid, faceted, glow, Model};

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

/// A conifer, 5 m tall. The trunk (radius 0.22 m) is what blocks the way.
pub fn tree() -> Model {
    let mut m = Model::default();
    m.put(
        0x6b4a2c,
        [0.0, 0.0, 0.0],
        faceted(&MeshData::frustum(0.24, 0.16, 1.4, 8)),
    );
    for (rgb, y, radius, height) in [
        (0x2f6b35, 1.0, 1.45, 1.9),
        (0x3a7d3e, 2.1, 1.15, 1.6),
        (0x4a9148, 3.2, 0.80, 1.8),
    ] {
        m.add(
            rgb,
            at(0.0, y, 0.0) * Mat4::from_rotation_y(y),
            faceted(&MeshData::cone(radius, height, 9)),
        );
    }
    m
}

/// A boulder about 1.6 m wide and 1 m high.
pub fn rock() -> Model {
    let mut mesh = MeshData::sphere(0.8, 12);
    for v in &mut mesh.vertices {
        let p = Vec3::from(v.position) - Vec3::Y * 0.8;
        // Smooth in the position, so vertices sharing a corner stay together.
        let bump = 1.0
            + 0.13 * (p.x * 4.1 + p.y * 2.3).sin()
            + 0.11 * (p.z * 5.3 - p.x * 1.7).sin()
            + 0.07 * (p.y * 6.1 + p.z * 3.1).cos();
        let p = p * bump * Vec3::new(1.0, 0.72, 0.85);
        // Flat bottom resting on the ground.
        v.position = [p.x, (p.y + 0.42).max(0.0), p.z];
    }
    let mut m = Model::default();
    m.put(0x85868a, [0.0; 3], faceted(&mesh));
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

/// A half-timbered house. The walls stand on 10 by 8 m (x by z) and are 3 m
/// high; the ridge is at 5.6 m, the roof overhangs half a metre. The door is in
/// the front (+Z).
pub fn house() -> Model {
    const PLASTER: u32 = 0xe3d6b8;
    const TIMBER: u32 = 0x5a3c24;
    const STONE: u32 = 0x8a857c;
    const ROOF: [u32; 2] = [0xa6492f, 0x8f3b27];
    const GLASS: u32 = 0x8fb7c9;
    const DOOR: u32 = 0x7a4a24;
    let mut m = Model::default();
    m.put(STONE, [0.0, 0.0, 0.0], cuboid(10.0, 0.5, 8.0));
    m.put(PLASTER, [0.0, 0.5, 0.0], cuboid(9.84, 2.5, 7.84));

    // Timber: posts and a beam all around.
    for x in [-4.88, -2.45, 2.45, 4.88] {
        for z in [-3.88, 3.88] {
            m.put(TIMBER, [x, 0.5, z], cuboid(0.24, 2.5, 0.24));
        }
    }
    for x in [-4.88, 4.88] {
        for z in [-1.3, 1.3] {
            m.put(TIMBER, [x, 0.5, z], cuboid(0.24, 2.5, 0.24));
        }
        m.put(TIMBER, [x, 2.78, 0.0], cuboid(0.26, 0.24, 8.0));
    }
    for z in [-3.88, 3.88] {
        m.put(TIMBER, [0.0, 2.78, z], cuboid(10.0, 0.24, 0.26));
    }

    // Gables: triangles over the short sides, with a post and a small window.
    const EAVES: f32 = 3.0;
    const RIDGE: f32 = 5.4;
    for side in [-1.0f32, 1.0] {
        let x = 4.80 * side;
        let mut gable = MeshData::default();
        let (front, back, top) = (
            Vec3::new(x, EAVES, 3.95),
            Vec3::new(x, EAVES, -3.95),
            Vec3::new(x, RIDGE, 0.0),
        );
        if side > 0.0 {
            gable.push_triangle([front, back, top]);
        } else {
            gable.push_triangle([back, front, top]);
        }
        m.add(PLASTER, Mat4::IDENTITY, gable);
        m.put(TIMBER, [4.82 * side, EAVES, 0.0], cuboid(0.18, 2.3, 0.22));
        for z in [-1.0f32, 1.0] {
            m.put(
                TIMBER,
                [4.82 * side, EAVES, 1.9 * z],
                cuboid(0.16, 1.15, 0.18),
            );
        }
    }

    // Roof: rows of shingles, each a little above the one below it.
    const ROWS: u32 = 7;
    let slope = (RIDGE - EAVES).atan2(3.95);
    let length = 3.95 / slope.cos() + 0.62;
    for side in [0.0, TAU / 2.0] {
        // From the ridge down the front, z along the slope.
        let down =
            Mat4::from_rotation_y(side) * at(0.0, RIDGE + 0.05, 0.0) * Mat4::from_rotation_x(slope);
        let row = length / ROWS as f32;
        for i in 0..ROWS {
            let z = (i as f32 + 0.5) * row;
            let shingles = down * at(0.0, 0.0, z) * Mat4::from_rotation_x(0.05);
            m.add(
                ROOF[i as usize % 2],
                shingles,
                cuboid(10.9, 0.13, row + 0.10),
            );
        }
        for x in [-5.45, 5.45] {
            m.add(
                TIMBER,
                down * at(x, -0.13, length * 0.5),
                cuboid(0.12, 0.26, length),
            );
        }
    }
    m.put(ROOF[1], [0.0, RIDGE + 0.05, 0.0], cuboid(10.96, 0.20, 0.34));

    // Chimney.
    m.put(STONE, [2.9, 3.6, -1.5], cuboid(0.9, 2.5, 0.9));
    m.put(0x6f6b64, [2.9, 6.1, -1.5], cuboid(1.06, 0.18, 1.06));
    m.put(0x2b2826, [2.9, 6.27, -1.5], cuboid(0.55, 0.05, 0.55));

    // Door with frame, planks, handle and a step.
    m.put(TIMBER, [0.0, 0.18, 3.95], cuboid(1.60, 2.36, 0.22));
    m.put(DOOR, [0.0, 0.18, 4.00], cuboid(1.24, 2.18, 0.20));
    for x in [-0.31, 0.0, 0.31] {
        m.put(0x5f3818, [x, 0.18, 4.012], cuboid(0.03, 2.18, 0.20));
    }
    for y in [0.55, 1.75] {
        m.put(0x33302e, [0.0, y, 4.02], cuboid(1.24, 0.08, 0.20));
    }
    m.put(0xd8b04a, [0.45, 1.15, 4.06], cuboid(0.07, 0.14, 0.18));
    m.put(STONE, [0.0, 0.0, 4.25], cuboid(1.9, 0.18, 0.6));

    // Windows with frames, crosses, shutters and flower boxes.
    let mut window = |transform: Mat4, flowers: bool| {
        m.add(TIMBER, transform, cuboid(1.20, 1.10, 0.14));
        m.add(
            GLASS,
            transform * at(0.0, 0.08, 0.03),
            cuboid(1.02, 0.94, 0.12),
        );
        m.add(
            TIMBER,
            transform * at(0.0, 0.08, 0.04),
            cuboid(0.07, 0.94, 0.13),
        );
        m.add(
            TIMBER,
            transform * at(0.0, 0.52, 0.04),
            cuboid(1.02, 0.07, 0.13),
        );
        for x in [-0.86, 0.86] {
            m.add(
                0x4b7a5a,
                transform * at(x, 0.0, 0.02),
                cuboid(0.46, 1.10, 0.10),
            );
            for y in [0.15, 0.80] {
                m.add(
                    0x3a6147,
                    transform * at(x, y, 0.03),
                    cuboid(0.46, 0.08, 0.11),
                );
            }
        }
        if flowers {
            m.add(
                DOOR,
                transform * at(0.0, -0.24, 0.16),
                cuboid(1.20, 0.22, 0.28),
            );
            m.add(
                0x4d8c43,
                transform * at(0.0, -0.04, 0.16),
                cuboid(1.12, 0.10, 0.22),
            );
            for (i, color) in [0xd8475a, 0xf2d04e, 0xd8475a, 0xf0f0f0, 0xd8475a]
                .into_iter()
                .enumerate()
            {
                let x = (i as f32 - 2.0) * 0.23;
                m.add(
                    color,
                    transform * at(x, 0.03, 0.20),
                    cuboid(0.10, 0.10, 0.10),
                );
            }
        }
    };
    for x in [-3.45, 3.45] {
        window(at(x, 1.25, 3.92), true);
        window(at(x, 1.25, -3.92) * Mat4::from_rotation_y(TAU / 2.0), false);
    }
    for side in [-1.0, 1.0] {
        window(
            at(4.92 * side, 1.25, 0.0) * Mat4::from_rotation_y(TAU / 4.0 * side),
            false,
        );
    }
    m
}

/// A stone well with a roof, a windlass and a bucket. The wall has a radius of
/// 1.3 m; the ridge is at 3 m.
pub fn well() -> Model {
    const STONE: [u32; 3] = [0x8d8a83, 0x7b7871, 0x9c9991];
    const WOOD: u32 = 0x6b4a2c;
    const DARK_WOOD: u32 = 0x4c331d;
    let mut m = Model::default();
    const BLOCKS: u32 = 14;
    const ROWS: u32 = 3;
    let step = TAU / BLOCKS as f32;
    for row in 0..ROWS {
        for i in 0..BLOCKS {
            let angle = (i as f32 + 0.5 * (row % 2) as f32) * step;
            let place = Mat4::from_rotation_y(angle) * at(0.0, row as f32 * 0.27, 1.13);
            let color = STONE[(i * 5 + row * 2) as usize % 3];
            let width = 2.0 * 1.13 * (step * 0.5).tan();
            m.add(color, place, cuboid(width * 0.98, 0.26, 0.32));
        }
    }
    // Between the blocks, the rim, and the water.
    m.put(
        0x5d5a54,
        [0.0; 3],
        faceted(&MeshData::frustum(1.15, 1.15, 0.78, 14)),
    );
    for i in 0..BLOCKS {
        let place = Mat4::from_rotation_y((i as f32 + 0.5) * step) * at(0.0, 0.80, 1.12);
        m.add(
            0xa9a69d,
            place,
            cuboid(2.0 * 1.30 * (step * 0.5).tan(), 0.12, 0.40),
        );
    }
    m.put(
        0x2f6f96,
        [0.0, 0.77, 0.0],
        faceted(&MeshData::frustum(0.96, 0.96, 0.03, 14)),
    );

    // Posts, windlass with crank, rope and bucket.
    m.put_pair(WOOD, at(1.10, 0.85, 0.0), cuboid(0.16, 1.55, 0.18));
    let axle = at(-1.15, 1.75, 0.0) * Mat4::from_rotation_z(-TAU / 4.0);
    m.add(DARK_WOOD, axle, faceted(&MeshData::cylinder(0.09, 2.45, 8)));
    m.put(DARK_WOOD, [1.32, 1.50, 0.0], cuboid(0.05, 0.30, 0.06));
    m.put(WOOD, [1.42, 1.48, 0.0], cuboid(0.22, 0.05, 0.05));
    m.put(0xcdb88a, [0.0, 1.655, 0.0], cuboid(0.34, 0.19, 0.20));
    m.put(0xcdb88a, [0.0, 1.22, 0.0], cuboid(0.03, 0.48, 0.03));
    m.put(
        WOOD,
        [0.0, 0.95, 0.0],
        faceted(&MeshData::frustum(0.13, 0.17, 0.28, 8)),
    );
    m.put(
        0x55585c,
        [0.0, 1.08, 0.0],
        faceted(&MeshData::frustum(0.166, 0.172, 0.04, 8)),
    );

    // Roof.
    for side in [0.0, TAU / 2.0] {
        let slope = Mat4::from_rotation_y(side) * at(0.0, 2.92, 0.0) * Mat4::from_rotation_x(0.66);
        for i in 0..4 {
            let z = 0.17 + i as f32 * 0.32;
            let color = [0xa6492f, 0x8f3b27][i % 2];
            let row = slope * at(0.0, 0.0, z) * Mat4::from_rotation_x(0.05);
            m.add(color, row, cuboid(2.90, 0.07, 0.37));
        }
        for x in [-1.10, 1.10] {
            m.add(
                DARK_WOOD,
                slope * at(x, -0.10, 0.62),
                cuboid(0.10, 0.11, 1.20),
            );
        }
    }
    m.put(0x8f3b27, [0.0, 2.88, 0.0], cuboid(2.94, 0.12, 0.16));
    m
}
