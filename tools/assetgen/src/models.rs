//! The shapes. All sizes in metres; `at` is where a part's bottom centre goes.

use engine::{Mat4, MeshData, Vec3};

use crate::gltf_out::faceted;

/// Coloured parts, one entry per distinct colour (sRGB hex).
#[derive(Default)]
pub struct Model {
    pub parts: Vec<(u32, MeshData)>,
}

impl Model {
    pub fn triangles(&self) -> usize {
        self.parts.iter().map(|(_, m)| m.indices.len() / 3).sum()
    }

    fn add(&mut self, rgb: u32, transform: Mat4, mesh: MeshData) {
        let mesh = mesh.transformed(transform);
        match self.parts.iter_mut().find(|(c, _)| *c == rgb) {
            Some((_, existing)) => existing.append(&mesh),
            None => self.parts.push((rgb, mesh)),
        }
    }

    fn put(&mut self, rgb: u32, at: [f32; 3], mesh: MeshData) {
        self.add(rgb, Mat4::from_translation(at.into()), mesh);
    }

    /// Adds a part at `at` and its mirror image at the opposite x.
    fn put_pair(&mut self, rgb: u32, transform: Mat4, mesh: MeshData) {
        let mirror = Mat4::from_scale(Vec3::new(-1.0, 1.0, 1.0));
        self.add(rgb, transform, mesh.clone());
        self.add(rgb, mirror * transform, mesh);
    }
}

pub fn all() -> [(&'static str, Model); 5] {
    [
        ("player", player()),
        ("wolf", wolf()),
        ("loot", loot()),
        ("tree", tree()),
        ("rock", rock()),
    ]
}

fn at(x: f32, y: f32, z: f32) -> Mat4 {
    Mat4::from_translation(Vec3::new(x, y, z))
}

fn cuboid(x: f32, y: f32, z: f32) -> MeshData {
    MeshData::cuboid(Vec3::new(x, y, z))
}

/// A humanoid, 1.8 m tall, in a blue tunic.
fn player() -> Model {
    const SKIN: u32 = 0xe0ac7e;
    const HAIR: u32 = 0x5a3820;
    const TUNIC: u32 = 0x3b6fb5;
    const TROUSERS: u32 = 0x6b5a45;
    const LEATHER: u32 = 0x4a3222;
    const METAL: u32 = 0xd8b04a;
    const DARK: u32 = 0x22222a;
    let mut m = Model::default();

    // Boots with toes towards +Z, legs, skirt of the tunic.
    m.put_pair(LEATHER, at(0.11, 0.0, 0.035), cuboid(0.15, 0.10, 0.29));
    m.put_pair(
        LEATHER,
        at(0.11, 0.10, 0.0),
        MeshData::tapered_box((0.15, 0.18), (0.17, 0.20), 0.24),
    );
    m.put_pair(
        TROUSERS,
        at(0.11, 0.34, 0.0),
        MeshData::tapered_box((0.14, 0.16), (0.18, 0.20), 0.46),
    );
    m.put(
        TUNIC,
        [0.0, 0.68, 0.0],
        MeshData::tapered_box((0.46, 0.32), (0.36, 0.24), 0.24),
    );
    m.put(LEATHER, [0.0, 0.90, 0.0], cuboid(0.38, 0.07, 0.26));
    m.put(METAL, [0.0, 0.905, 0.13], cuboid(0.08, 0.06, 0.02));
    m.put(
        TUNIC,
        [0.0, 0.97, 0.0],
        MeshData::tapered_box((0.35, 0.23), (0.48, 0.27), 0.42),
    );
    // Shoulders, arms slightly away from the body, hands.
    m.put_pair(
        LEATHER,
        at(0.29, 1.27, 0.0),
        MeshData::tapered_box((0.18, 0.22), (0.12, 0.16), 0.15),
    );
    let arm = at(0.29, 1.32, 0.0) * Mat4::from_rotation_z(0.12) * at(0.0, -0.58, 0.0);
    m.put_pair(
        TUNIC,
        arm * at(0.0, 0.26, 0.0),
        MeshData::tapered_box((0.12, 0.14), (0.14, 0.16), 0.30),
    );
    m.put_pair(
        SKIN,
        arm * at(0.0, 0.06, 0.0),
        MeshData::tapered_box((0.09, 0.10), (0.11, 0.12), 0.20),
    );
    m.put_pair(SKIN, arm * at(0.0, -0.05, 0.01), cuboid(0.09, 0.11, 0.12));

    // Neck, head, face, hair.
    m.put(SKIN, [0.0, 1.38, 0.0], cuboid(0.12, 0.08, 0.12));
    m.put(
        SKIN,
        [0.0, 1.45, 0.0],
        MeshData::tapered_box((0.20, 0.21), (0.25, 0.25), 0.29),
    );
    m.put(SKIN, [0.0, 1.55, 0.13], cuboid(0.045, 0.07, 0.05));
    m.put_pair(DARK, at(0.06, 1.62, 0.12), cuboid(0.035, 0.04, 0.015));
    m.put(
        HAIR,
        [0.0, 1.69, 0.0],
        MeshData::tapered_box((0.29, 0.29), (0.25, 0.25), 0.11),
    );
    m.put(HAIR, [0.0, 1.47, -0.12], cuboid(0.27, 0.25, 0.06));
    m.put_pair(HAIR, at(0.13, 1.56, -0.03), cuboid(0.03, 0.16, 0.16));
    m
}

/// A grey wolf, about 0.9 m to the ear tips and 1.6 m long.
fn wolf() -> Model {
    const FUR: u32 = 0x74777f;
    const DARK_FUR: u32 = 0x4b4e57;
    const LIGHT_FUR: u32 = 0xb9b8b2;
    const BLACK: u32 = 0x1c1c20;
    const EYE: u32 = 0xf2c230;
    let mut m = Model::default();
    // Turns a part's upward axis to face forward (+Z).
    let forward = Mat4::from_rotation_x(std::f32::consts::FRAC_PI_2);

    // Body from the hips (back) to the deeper chest (front).
    m.add(
        FUR,
        at(0.0, 0.53, -0.48) * forward,
        MeshData::tapered_box((0.24, 0.26), (0.30, 0.34), 0.55),
    );
    m.add(
        FUR,
        at(0.0, 0.53, 0.07) * forward,
        MeshData::tapered_box((0.34, 0.40), (0.26, 0.32), 0.34),
    );
    // Dark stripe along the back, which rises towards the shoulders.
    m.add(
        DARK_FUR,
        at(0.0, 0.66, -0.205) * Mat4::from_rotation_x(-0.073),
        cuboid(0.15, 0.035, 0.56),
    );
    m.put(LIGHT_FUR, [0.0, 0.315, 0.20], cuboid(0.20, 0.06, 0.30));

    // Neck rising forward, head, muzzle.
    m.add(
        DARK_FUR,
        at(0.0, 0.52, 0.28) * Mat4::from_rotation_x(0.85),
        MeshData::tapered_box((0.27, 0.28), (0.20, 0.20), 0.30),
    );
    m.add(
        FUR,
        at(0.0, 0.70, 0.40) * forward,
        MeshData::tapered_box((0.23, 0.23), (0.18, 0.17), 0.24),
    );
    m.add(
        LIGHT_FUR,
        at(0.0, 0.66, 0.63) * forward,
        MeshData::tapered_box((0.12, 0.12), (0.08, 0.08), 0.19),
    );
    m.put(BLACK, [0.0, 0.675, 0.815], cuboid(0.05, 0.04, 0.03));
    m.put_pair(EYE, at(0.075, 0.725, 0.605), cuboid(0.035, 0.03, 0.04));
    m.put_pair(
        DARK_FUR,
        at(0.075, 0.78, 0.45),
        MeshData::tapered_box((0.08, 0.05), (0.01, 0.01), 0.14),
    );

    // Legs: front straight, back with a heavier thigh; paws forward.
    for (z, thigh) in [(0.26, 0.13), (-0.38, 0.18)] {
        m.put_pair(
            FUR,
            at(0.10, 0.28, z),
            MeshData::tapered_box((0.09, 0.10), (0.12, thigh + 0.04), 0.26),
        );
        m.put_pair(
            DARK_FUR,
            at(0.10, 0.05, z),
            MeshData::tapered_box((0.065, 0.07), (0.085, 0.09), 0.24),
        );
        m.put_pair(LIGHT_FUR, at(0.10, 0.0, z + 0.02), cuboid(0.09, 0.06, 0.14));
    }

    // Bushy tail hanging down behind.
    let tail = at(0.0, 0.60, -0.46) * Mat4::from_rotation_x(-2.2);
    m.add(
        DARK_FUR,
        tail,
        MeshData::tapered_box((0.08, 0.08), (0.14, 0.14), 0.24),
    );
    m.add(
        LIGHT_FUR,
        tail * at(0.0, 0.24, 0.0),
        MeshData::tapered_box((0.14, 0.14), (0.03, 0.03), 0.17),
    );
    m
}

/// A small treasure chest, 0.6 m wide, lock at the front (+Z).
fn loot() -> Model {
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
fn tree() -> Model {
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
fn rock() -> Model {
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
    m.put(0x85868a, [0.0; 3], without_empty_triangles(&faceted(&mesh)));
    m
}

/// Flattening the bottom of the rock collapses some triangles to nothing.
fn without_empty_triangles(mesh: &MeshData) -> MeshData {
    let mut out = MeshData::default();
    for t in mesh.indices.as_chunks::<3>().0 {
        let [a, b, c] = [0, 1, 2].map(|i| Vec3::from(mesh.vertices[t[i] as usize].position));
        if (b - a).cross(c - a).length() > 1e-6 {
            out.push_triangle([a, b, c]);
        }
    }
    out
}
