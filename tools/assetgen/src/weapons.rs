//! Weapons to be held in a hand.
//!
//! The origin is the middle of the grip. The blade points along **+Y**, its
//! flat sides face +X and -X, the cutting edge faces **+Z**. The joint `hand_r`
//! has the same axes, so a weapon drawn with the joint's transform sits in the
//! fist, edge away from the knuckles.

use engine::{Mat4, MeshData, Vec3};

use crate::shape::{at, cuboid, faceted, glow, loft, section, Material, Model, Plane};

const GRIP: f32 = 0.16;

/// A blade through (height, middle z, half depth, half thickness).
fn blade(sections: &[(f32, f32, f32, f32)]) -> MeshData {
    let sections: Vec<_> = sections
        .iter()
        .map(|(y, z, depth, thickness)| section([0.0, *y, *z], (*thickness, *depth)))
        .collect();
    loft(Plane::Level, &sections)
}

fn grip(m: &mut Model, leather: u32, pommel: impl Into<Material>) {
    m.put(
        leather,
        [0.0, -GRIP * 0.5, 0.0],
        faceted(&MeshData::cylinder(0.017, GRIP, 8)),
    );
    for i in 0..3 {
        let y = -0.055 + i as f32 * 0.045;
        m.put(
            0x2a1c12,
            [0.0, y, 0.0],
            faceted(&MeshData::cylinder(0.0195, 0.012, 8)),
        );
    }
    let knob = faceted(&MeshData::sphere(0.028, 8));
    m.put(pommel, [0.0, -GRIP * 0.5 - 0.045, 0.0], knob);
}

/// A plain straight sword, 1 m long.
pub fn sword() -> Model {
    let mut m = Model::default();
    grip(&mut m, 0x5b3d26, 0xb08d3e);
    m.put(0xb08d3e, [0.0, 0.080, 0.0], cuboid(0.040, 0.032, 0.240));
    m.put(0xb08d3e, [0.0, 0.070, 0.0], cuboid(0.050, 0.050, 0.060));
    m.add(
        0xc3cad3,
        Mat4::IDENTITY,
        blade(&[
            (0.11, 0.0, 0.032, 0.0085),
            (0.75, 0.0, 0.026, 0.0070),
            (0.90, 0.0, 0.002, 0.0015),
        ]),
    );
    // Fuller: a darker line down the middle of both sides.
    m.put(0x8f98a4, [0.0, 0.12, 0.0], cuboid(0.019, 0.52, 0.011));
    m
}

/// A curved sabre with a broad tip and a hand guard, 1.05 m long.
pub fn saber() -> Model {
    let mut m = Model::default();
    grip(&mut m, 0x23303f, 0xd8b04a);
    m.put(0xd8b04a, [0.0, 0.080, 0.012], cuboid(0.055, 0.022, 0.150));
    // The guard bows around the knuckles, on the side of the edge.
    let bow = [
        (-0.105, 0.030),
        (-0.060, 0.072),
        (0.020, 0.086),
        (0.085, 0.078),
    ];
    for pair in bow.windows(2) {
        let ((y0, z0), (y1, z1)) = (pair[0], pair[1]);
        let along = Vec3::new(0.0, y1 - y0, z1 - z0);
        let lean = along.z.atan2(along.y);
        m.add(
            0xd8b04a,
            at(0.0, y0, z0) * Mat4::from_rotation_x(lean),
            cuboid(0.022, along.length() + 0.008, 0.010),
        );
    }
    let curve = |y: f32| -0.16 * ((y - 0.10) / 0.85).powi(2);
    let sections: Vec<_> = [
        (0.10, 0.025, 0.0080),
        (0.25, 0.026, 0.0078),
        (0.40, 0.027, 0.0075),
        (0.55, 0.030, 0.0070),
        (0.68, 0.033, 0.0065),
        (0.80, 0.030, 0.0055),
        (0.90, 0.016, 0.0040),
        (0.96, 0.002, 0.0015),
    ]
    .map(|(y, depth, thickness)| (y, curve(y), depth, thickness))
    .to_vec();
    m.add(0xdfe6ee, Mat4::IDENTITY, blade(&sections));
    // Dark back of the blade.
    let back: Vec<_> = sections[..6]
        .iter()
        .map(|(y, z, depth, thickness)| (*y, z - depth * 0.78, depth * 0.26, thickness * 1.25))
        .collect();
    m.add(0x5d6f8c, Mat4::IDENTITY, blade(&back));
    m
}

/// A huge fang on a bone grip, glowing where it was carved. 1.05 m long.
pub fn fang_blade() -> Model {
    const BONE: u32 = 0xefe4c8;
    let mut m = Model::default();
    grip(&mut m, 0x3a2430, glow(0xff5a3c));
    m.put(0x4a3a40, [0.0, 0.072, 0.0], cuboid(0.070, 0.045, 0.120));
    // Two small fangs as the guard, pointing along the blade.
    for (z, lean) in [(0.060, 0.75), (-0.060, -0.75)] {
        m.add(
            BONE,
            at(0.0, 0.085, z) * Mat4::from_rotation_x(lean),
            MeshData::tapered_box((0.034, 0.040), (0.006, 0.006), 0.13),
        );
    }
    let curve = |y: f32| 0.05 - 0.05 * (1.0 - (y - 0.10) / 0.5).powi(2) - 0.20 * (y - 0.1).powi(3);
    let sections: Vec<_> = [
        (0.10, 0.044, 0.020),
        (0.22, 0.056, 0.019),
        (0.36, 0.060, 0.017),
        (0.52, 0.054, 0.015),
        (0.68, 0.042, 0.012),
        (0.82, 0.026, 0.008),
        (0.95, 0.003, 0.002),
    ]
    .map(|(y, depth, thickness)| (y, curve(y), depth, thickness))
    .to_vec();
    m.add(BONE, Mat4::IDENTITY, blade(&sections));
    // Teeth along the edge.
    for i in 0..5 {
        let y = 0.20 + 0.11 * i as f32;
        let z = curve(y) + 0.052 - 0.004 * i as f32;
        m.add(
            0xd9c9a2,
            at(0.0, y, z) * Mat4::from_rotation_x(1.15),
            MeshData::tapered_box((0.016, 0.050), (0.003, 0.005), 0.050),
        );
    }
    // Carved lines glow on both sides.
    for i in 0..4 {
        let y = 0.17 + 0.12 * i as f32;
        let place = at(0.0, y, curve(y) - 0.012) * Mat4::from_rotation_x(-0.25);
        m.add(
            glow(0xff5a3c),
            place,
            cuboid(0.043 - 0.003 * i as f32, 0.085, 0.012),
        );
    }
    m
}
