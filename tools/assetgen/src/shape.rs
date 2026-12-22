//! Building blocks shared by all models.

use engine::{Mat4, MeshData, Vec3};

/// A cross-section of a [`loft`]: a rectangle with cut-off corners.
#[derive(Debug, Clone, Copy)]
pub struct Section {
    pub center: Vec3,
    /// Half the width (x) and half the size along the plane's other axis.
    pub half: (f32, f32),
}

pub fn section(center: [f32; 3], half: (f32, f32)) -> Section {
    Section {
        center: center.into(),
        half,
    }
}

/// How cross-sections lie in space.
#[derive(Debug, Clone, Copy)]
pub enum Plane {
    /// In XZ: for limbs and trunks, along Y.
    Level,
    /// In XY: for bodies and snouts, along Z.
    Upright,
}

/// Corner cut: how much of each side stays straight.
const STRAIGHT: f32 = 0.52;

impl Plane {
    fn axis(self) -> Vec3 {
        match self {
            Self::Level => Vec3::Y,
            Self::Upright => Vec3::Z,
        }
    }

    /// Corners, counter-clockwise seen from the end the axis points to.
    fn corners(self, s: &Section) -> [Vec3; 8] {
        let c = STRAIGHT;
        [
            (1.0, -c),
            (1.0, c),
            (c, 1.0),
            (-c, 1.0),
            (-1.0, c),
            (-1.0, -c),
            (-c, -1.0),
            (c, -1.0),
        ]
        .map(|(a, b)| {
            let (a, b) = (a * s.half.0, b * s.half.1);
            s.center
                + match self {
                    Self::Level => Vec3::new(a, 0.0, -b),
                    Self::Upright => Vec3::new(a, b, 0.0),
                }
        })
    }
}

/// The surface between two sections, flat shaded, and for every vertex
/// whether it belongs to the second one.
pub fn band(plane: Plane, a: &Section, b: &Section) -> (MeshData, Vec<bool>) {
    let forward = (b.center - a.center).dot(plane.axis()) >= 0.0;
    let (low, high) = if forward { (a, b) } else { (b, a) };
    let (low, high) = (plane.corners(low), plane.corners(high));
    let mut mesh = MeshData::default();
    let mut second = Vec::new();
    for i in 0..8 {
        let j = (i + 1) % 8;
        for (corners, tops) in [
            ([low[i], low[j], high[j]], [false, false, true]),
            ([low[i], high[j], high[i]], [false, true, true]),
        ] {
            if push_solid(&mut mesh, corners) {
                second.extend(tops.map(|top| top == forward));
            }
        }
    }
    (mesh, second)
}

/// Closes a section. `up`: visible from the side the plane's axis points to.
pub fn cap(plane: Plane, s: &Section, up: bool) -> MeshData {
    let corners = plane.corners(s);
    let mut mesh = MeshData::default();
    for i in 1..7 {
        let [b, c] = if up { [i, i + 1] } else { [i + 1, i] };
        push_solid(&mut mesh, [corners[0], corners[b], corners[c]]);
    }
    mesh
}

/// A closed body through a row of sections.
pub fn loft(plane: Plane, sections: &[Section]) -> MeshData {
    let mut mesh = MeshData::default();
    for pair in sections.windows(2) {
        mesh.append(&band(plane, &pair[0], &pair[1]).0);
    }
    if let [first, .., last] = sections {
        let forward = (last.center - first.center).dot(plane.axis()) >= 0.0;
        mesh.append(&cap(plane, first, !forward));
        mesh.append(&cap(plane, last, forward));
    }
    mesh
}

/// Leaves out triangles without area. Returns whether it was added.
fn push_solid(mesh: &mut MeshData, [a, b, c]: [Vec3; 3]) -> bool {
    let solid = (b - a).cross(c - a).length() > 1e-8;
    if solid {
        mesh.push_triangle([a, b, c]);
    }
    solid
}

/// Rebuilds a mesh with one normal per triangle, for a faceted look, leaving
/// out triangles without area.
pub fn faceted(mesh: &MeshData) -> MeshData {
    let mut out = MeshData::default();
    for t in mesh.indices.as_chunks::<3>().0 {
        let corners = t.map(|i| Vec3::from(mesh.vertices[i as usize].position));
        push_solid(&mut out, corners);
    }
    out
}

pub fn at(x: f32, y: f32, z: f32) -> Mat4 {
    Mat4::from_translation(Vec3::new(x, y, z))
}

pub fn cuboid(x: f32, y: f32, z: f32) -> MeshData {
    MeshData::cuboid(Vec3::new(x, y, z))
}

/// Coloured parts of a static model, one entry per distinct material.
#[derive(Default)]
pub struct Model {
    pub parts: Vec<(Material, MeshData)>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Material {
    /// sRGB
    pub rgb: u32,
    /// Shows its colour regardless of light.
    pub glows: bool,
}

pub fn lit(rgb: u32) -> Material {
    Material { rgb, glows: false }
}

pub fn glow(rgb: u32) -> Material {
    Material { rgb, glows: true }
}

impl From<u32> for Material {
    fn from(rgb: u32) -> Self {
        lit(rgb)
    }
}

impl Model {
    pub fn add(&mut self, material: impl Into<Material>, transform: Mat4, mesh: MeshData) {
        let material = material.into();
        let mesh = mesh.transformed(transform);
        match self.parts.iter_mut().find(|(m, _)| *m == material) {
            Some((_, existing)) => existing.append(&mesh),
            None => self.parts.push((material, mesh)),
        }
    }

    /// `position`: where the bottom centre of the part goes.
    pub fn put(&mut self, material: impl Into<Material>, position: [f32; 3], mesh: MeshData) {
        self.add(material, Mat4::from_translation(position.into()), mesh);
    }

    /// Adds a part and its mirror image at the opposite x.
    pub fn put_pair(&mut self, material: impl Into<Material>, transform: Mat4, mesh: MeshData) {
        let material = material.into();
        let mirror = Mat4::from_scale(Vec3::new(-1.0, 1.0, 1.0));
        self.add(material, transform, mesh.clone());
        self.add(material, mirror * transform, mesh);
    }

    pub fn triangles(&self) -> usize {
        self.parts.iter().map(|(_, m)| m.indices.len() / 3).sum()
    }
}
