use std::collections::HashMap;
use std::ops::Range;

use bytemuck::{Pod, Zeroable};
use glam::{Mat3, Mat4, Vec3};

use crate::{Color, Material, ModelError, TexturedPart};

/// Vertex of a mesh.
#[derive(Debug, Clone, Copy, Default, PartialEq, Pod, Zeroable)]
#[repr(C)]
pub struct Vertex {
    pub position: [f32; 3],
    /// Length 1.
    pub normal: [f32; 3],
    /// Linear RGBA, multiplied by the tint given when drawing.
    pub color: [f32; 4],
    /// 0: lit by the scene's light. 1: always shows its colour as it is (lamps,
    /// magic, eyes in the dark). It does not light anything else. More than 1
    /// is that many times brighter, on top of
    /// [`Context::set_emissive_strength`](crate::Context::set_emissive_strength).
    pub glow: f32,
    /// Position in the texture; (0, 0) is its top left corner.
    pub uv: [f32; 2],
    /// For normal maps: direction in which `uv[0]` grows along the surface, and
    /// 1 or -1 so that `cross(normal, tangent) * tangent[3]` points up in the
    /// texture, as in glTF. All zero: calculated when the mesh is uploaded, if a
    /// normal map needs it.
    pub tangent: [f32; 4],
    /// How much the [`Material::layers`] cover here, the first one and the
    /// second one on top of it: 0 not at all, 1 completely. May go beyond both,
    /// for a border that is narrower than a triangle.
    pub layers: [f32; 2],
    /// A second position in a texture, (0, 0) at the top left, where no two
    /// triangles share a place. The engine does not draw with it; it is for tools
    /// that calculate something for each place of a surface.
    pub lightmap_uv: [f32; 2],
}

/// Triangle mesh in main memory: built by hand, by the primitive builders
/// below, or loaded with [`load_gltf`](crate::load_gltf). Turn it into
/// something drawable with [`Context::create_mesh`](crate::Context::create_mesh).
///
/// Triangles are counter-clockwise seen from outside; back faces are not drawn.
///
/// All solid primitives **stand on the origin** (lowest point at y = 0,
/// centred on x and z), the same convention the models use. They are white:
/// colour them with [`colored`](Self::colored) or with the tint when drawing.
#[derive(Debug, Clone, Default)]
pub struct MeshData {
    pub vertices: Vec<Vertex>,
    pub indices: Vec<u32>,
    /// The triangles that have a texture, in the order of `indices`. The others
    /// only have their vertex colours.
    pub textured: Vec<TexturedPart>,
    /// The file of the model it was read from, as long as it is that model:
    /// what is imported of it is packed with that file.
    pub source: Option<std::sync::Arc<std::path::Path>>,
}

/// The same mesh, wherever it was read from.
impl PartialEq for MeshData {
    fn eq(&self, other: &Self) -> bool {
        self.vertices == other.vertices
            && self.indices == other.indices
            && self.textured == other.textured
    }
}

/// Point of a [`MeshData::revolve`] outline.
#[derive(Clone, Copy)]
struct Outline {
    radius: f32,
    y: f32,
    /// Normal as (outward, up).
    normal: (f32, f32),
}

impl MeshData {
    /// Box with the given full size.
    pub fn cuboid(size: Vec3) -> Self {
        Self::tapered_box((size.x, size.z), (size.x, size.z), size.y)
    }

    /// Box whose bottom and top differ in size (x, z): legs, torsos, roofs.
    pub fn tapered_box(bottom: (f32, f32), top: (f32, f32), height: f32) -> Self {
        let corner =
            |(w, d): (f32, f32), y: f32, sx: f32, sz: f32| Vec3::new(sx * w * 0.5, y, sz * d * 0.5);
        let b = |sx, sz| corner(bottom, 0.0, sx, sz);
        let t = |sx, sz| corner(top, height, sx, sz);
        let mut mesh = Self::default();
        mesh.push_quad([b(-1., 1.), b(1., 1.), t(1., 1.), t(-1., 1.)]); // +Z
        mesh.push_quad([b(1., -1.), b(-1., -1.), t(-1., -1.), t(1., -1.)]); // -Z
        mesh.push_quad([b(1., 1.), b(1., -1.), t(1., -1.), t(1., 1.)]); // +X
        mesh.push_quad([b(-1., -1.), b(-1., 1.), t(-1., 1.), t(-1., -1.)]); // -X
        mesh.push_quad([t(-1., 1.), t(1., 1.), t(1., -1.), t(-1., -1.)]); // top
        mesh.push_quad([b(-1., -1.), b(1., -1.), b(1., 1.), b(-1., 1.)]); // bottom
        mesh
    }

    /// `segments` is the number of sides (at least 3).
    pub fn cylinder(radius: f32, height: f32, segments: u32) -> Self {
        Self::frustum(radius, radius, height, segments)
    }

    pub fn cone(radius: f32, height: f32, segments: u32) -> Self {
        Self::frustum(radius, 0.0, height, segments)
    }

    /// Cylinder with different bottom and top radii.
    pub fn frustum(bottom: f32, top: f32, height: f32, segments: u32) -> Self {
        let len = height.hypot(bottom - top);
        let side = (height / len, (bottom - top) / len);
        let p = |radius, y, normal| Outline { radius, y, normal };
        Self::revolve(
            &[
                [p(0.0, 0.0, (0.0, -1.0)), p(bottom, 0.0, (0.0, -1.0))],
                [p(bottom, 0.0, side), p(top, height, side)],
                [p(top, height, (0.0, 1.0)), p(0.0, height, (0.0, 1.0))],
            ],
            segments,
        )
    }

    /// Smooth sphere. Rests on the ground: its centre is at y = `radius`.
    pub fn sphere(radius: f32, segments: u32) -> Self {
        Self::capsule(radius, radius * 2.0, segments)
    }

    /// Upright capsule. `height` is the total height including both round
    /// ends (raised to `2 * radius` if smaller).
    pub fn capsule(radius: f32, height: f32, segments: u32) -> Self {
        let rings = (segments / 4).max(2);
        let straight = (height - 2.0 * radius).max(0.0);
        let mut points = Vec::new();
        for (half, center) in [(0, radius), (1, radius + straight)] {
            for i in 0..=rings {
                let quarter = (i + half * rings) as f32 / rings as f32 - 1.0;
                let (sin, cos) = (quarter * std::f32::consts::FRAC_PI_2).sin_cos();
                let at_pole = (half == 0 && i == 0) || (half == 1 && i == rings);
                let cos = if at_pole { 0.0 } else { cos };
                points.push(Outline {
                    radius: radius * cos,
                    y: center + radius * sin,
                    normal: (cos, sin),
                });
            }
        }
        // Without a straight part the two equators coincide: no band there.
        let bands: Vec<_> = points
            .windows(2)
            .map(|w| [w[0], w[1]])
            .filter(|[low, high]| low.y != high.y)
            .collect();
        Self::revolve(&bands, segments)
    }

    /// Flat square on the ground, `size` metres wide, facing up.
    pub fn plane(size: f32) -> Self {
        Self::checker_plane(size, 1, Color::WHITE, Color::WHITE)
    }

    /// Ground made of `cells` x `cells` squares in two alternating colours, so
    /// movement over it is visible.
    pub fn checker_plane(size: f32, cells: u32, a: Color, b: Color) -> Self {
        let cells = cells.max(1);
        let edge = |i: u32| (i as f32 / cells as f32 - 0.5) * size;
        let mut mesh = Self::default();
        for z in 0..cells {
            for x in 0..cells {
                let (x0, x1, z0, z1) = (edge(x), edge(x + 1), edge(z), edge(z + 1));
                mesh.push_quad([
                    Vec3::new(x0, 0.0, z1),
                    Vec3::new(x1, 0.0, z1),
                    Vec3::new(x1, 0.0, z0),
                    Vec3::new(x0, 0.0, z0),
                ]);
                let color = if (x + z) % 2 == 0 { a } else { b };
                for v in mesh.vertices.iter_mut().rev().take(4) {
                    v.color = color.to_array();
                }
            }
        }
        mesh
    }

    /// Flat ring on the ground facing up, for selection markers. Draw it a
    /// few centimetres above the ground so the two do not flicker.
    pub fn ring(inner: f32, outer: f32, segments: u32) -> Self {
        let up = |radius| Outline {
            radius,
            y: 0.0,
            normal: (0.0, 1.0),
        };
        Self::revolve(&[[up(outer), up(inner)]], segments)
    }

    /// Adds a flat triangle, counter-clockwise from its visible side.
    pub fn push_triangle(&mut self, corners: [Vec3; 3]) {
        self.push_flat(&corners, &[0, 1, 2]);
    }

    /// Adds a flat quad, counter-clockwise from its visible side.
    pub fn push_quad(&mut self, corners: [Vec3; 4]) {
        self.push_flat(&corners, &[0, 1, 2, 0, 2, 3]);
    }

    fn push_flat(&mut self, corners: &[Vec3], indices: &[u32]) {
        let normal = (corners[1] - corners[0])
            .cross(corners[2] - corners[0])
            .normalize_or(Vec3::Y);
        let base = self.vertices.len() as u32;
        self.vertices.extend(corners.iter().map(|c| Vertex {
            position: c.to_array(),
            normal: normal.to_array(),
            color: Color::WHITE.to_array(),
            ..Default::default()
        }));
        self.indices.extend(indices.iter().map(|i| base + i));
    }

    /// Sweeps outline bands around the Y axis. Bands run bottom to top along
    /// the outside. Separate bands get separate vertices, giving hard edges.
    fn revolve(bands: &[[Outline; 2]], segments: u32) -> Self {
        let segments = segments.max(3);
        let mut mesh = Self::default();
        for band in bands {
            let base = mesh.vertices.len() as u32;
            for i in 0..=segments {
                let angle = (i % segments) as f32 / segments as f32 * std::f32::consts::TAU;
                let (sin, cos) = angle.sin_cos();
                for p in band {
                    mesh.vertices.push(Vertex {
                        position: [p.radius * sin, p.y, p.radius * cos],
                        normal: [p.normal.0 * sin, p.normal.1, p.normal.0 * cos],
                        color: Color::WHITE.to_array(),
                        ..Default::default()
                    });
                }
            }
            for i in 0..segments {
                let (low, high) = (base + i * 2, base + i * 2 + 1);
                let (next_low, next_high) = (low + 2, high + 2);
                // At radius 0 one edge collapses and its triangle is empty.
                if band[0].radius > 0.0 {
                    mesh.indices.extend([low, next_low, next_high]);
                }
                if band[1].radius > 0.0 {
                    mesh.indices.extend([low, next_high, high]);
                }
            }
        }
        mesh
    }

    /// Sets every vertex to one colour.
    pub fn colored(mut self, color: Color) -> Self {
        for v in &mut self.vertices {
            v.color = color.to_array();
        }
        self
    }

    /// Sets [`Vertex::glow`] of every vertex to 1.
    pub fn glowing(mut self) -> Self {
        for v in &mut self.vertices {
            v.glow = 1.0;
        }
        self
    }

    /// Gives all triangles the same texture. Set [`Vertex::uv`] as well.
    pub fn textured(mut self, material: Material) -> Self {
        self.textured = vec![TexturedPart {
            indices: 0..self.indices.len() as u32,
            material,
        }];
        self
    }

    /// Applies a transform to positions and normals. Mirroring is handled.
    pub fn transformed(mut self, transform: Mat4) -> Self {
        let normals = normal_matrix(transform);
        for v in &mut self.vertices {
            v.position = transform
                .transform_point3(Vec3::from(v.position))
                .to_array();
            v.normal = (normals * Vec3::from(v.normal))
                .normalize_or(Vec3::Y)
                .to_array();
            let [x, y, z, side] = v.tangent;
            let along = transform.transform_vector3(Vec3::new(x, y, z));
            v.tangent = along
                .normalize_or_zero()
                .extend(side * transform.determinant().signum())
                .to_array();
        }
        if transform.determinant() < 0.0 {
            for triangle in self.indices.as_chunks_mut::<3>().0 {
                triangle.swap(1, 2);
            }
        }
        self
    }

    /// Adds another mesh to this one.
    pub fn append(&mut self, other: &Self) {
        let base = self.vertices.len() as u32;
        let first = self.indices.len() as u32;
        self.vertices.extend_from_slice(&other.vertices);
        self.textured
            .extend(other.textured.iter().map(|part| TexturedPart {
                indices: first + part.indices.start..first + part.indices.end,
                material: part.material.clone(),
            }));
        self.indices.extend(other.indices.iter().map(|i| base + i));
    }

    /// Calculates [`Vertex::tangent`] from the texture coordinates for all
    /// triangles in these parts of the indices whose vertices have none.
    pub(crate) fn add_tangents(&mut self, parts: impl Iterator<Item = Range<u32>>) {
        let mut sums: HashMap<u32, (Vec3, Vec3)> = HashMap::new();
        for part in parts {
            let indices = &self.indices[part.start as usize..part.end as usize];
            for triangle in indices.as_chunks::<3>().0 {
                let [a, b, c] = triangle.map(|i| self.vertices[i as usize]);
                let edge = |v: Vertex| Vec3::from(v.position) - Vec3::from(a.position);
                let across = |v: Vertex| (v.uv[0] - a.uv[0], v.uv[1] - a.uv[1]);
                let ((e1, e2), ((u1, v1), (u2, v2))) = ((edge(b), edge(c)), (across(b), across(c)));
                let area = u1 * v2 - u2 * v1;
                // Without the division larger triangles count more, but the
                // directions still need its sign.
                let sign = if area == 0.0 { 0.0 } else { area.signum() };
                let right = (e1 * v2 - e2 * v1) * sign;
                // V runs down in the texture.
                let up = (e1 * u2 - e2 * u1) * sign;
                for i in triangle {
                    if self.vertices[*i as usize].tangent == [0.0; 4] {
                        let sum = sums.entry(*i).or_default();
                        *sum = (sum.0 + right, sum.1 + up);
                    }
                }
            }
        }
        for (i, (right, up)) in sums {
            let vertex = &mut self.vertices[i as usize];
            let normal = Vec3::from(vertex.normal);
            let tangent = (right - normal * normal.dot(right)).normalize_or_zero();
            let tangent = if tangent == Vec3::ZERO {
                normal.any_orthogonal_vector().normalize_or(Vec3::X)
            } else {
                tangent
            };
            let side = if normal.cross(tangent).dot(up) < 0.0 {
                -1.0
            } else {
                1.0
            };
            vertex.tangent = tangent.extend(side).to_array();
        }
    }

    /// Smallest and largest corner, or `None` for an empty mesh.
    pub fn bounds(&self) -> Option<(Vec3, Vec3)> {
        self.vertices.iter().fold(None, |acc, v| {
            let p = Vec3::from(v.position);
            Some(acc.map_or((p, p), |(lo, hi): (Vec3, Vec3)| (lo.min(p), hi.max(p))))
        })
    }

    /// Checks everything the graphics device relies on.
    pub fn validate(&self) -> Result<(), ModelError> {
        let fail = |reason: &str| Err(ModelError::InvalidMesh(reason.to_owned()));
        if self.indices.is_empty() || !self.indices.len().is_multiple_of(3) {
            return fail("the index count must be a positive multiple of 3");
        }
        if self
            .indices
            .iter()
            .any(|&i| i as usize >= self.vertices.len())
        {
            return fail("an index points past the last vertex");
        }
        if self
            .vertices
            .iter()
            .any(|v| !v.position.iter().chain(&v.normal).all(|c| c.is_finite()))
        {
            return fail("a position or normal is not a finite number");
        }
        let mut end = 0;
        for TexturedPart { indices, .. } in &self.textured {
            let whole = indices.start.is_multiple_of(3) && indices.end.is_multiple_of(3);
            if !whole || indices.start < end || indices.end < indices.start {
                return fail("the textured parts overlap or cut triangles");
            }
            end = indices.end;
        }
        if end as usize > self.indices.len() {
            return fail("a textured part reaches past the last index");
        }
        Ok(())
    }
}

/// Matrix that keeps normals perpendicular under non-uniform scaling.
fn normal_matrix(transform: Mat4) -> Mat3 {
    let linear = Mat3::from_mat4(transform);
    if linear.determinant().abs() < 1e-12 {
        return linear; // Squashed flat: there is no correct answer.
    }
    linear.inverse().transpose()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn all_primitives() -> Vec<(&'static str, MeshData)> {
        vec![
            ("cuboid", MeshData::cuboid(Vec3::new(1.0, 2.0, 3.0))),
            (
                "tapered_box",
                MeshData::tapered_box((1.0, 2.0), (0.5, 0.7), 2.0),
            ),
            ("cylinder", MeshData::cylinder(0.5, 2.0, 16)),
            ("cone", MeshData::cone(0.5, 2.0, 5)),
            ("sphere", MeshData::sphere(1.0, 16)),
            ("capsule", MeshData::capsule(0.4, 1.8, 12)),
        ]
    }

    #[test]
    fn tangents_follow_the_texture() {
        // Two triangles in the xy plane whose texture is upright; V runs down.
        let mut mesh = MeshData::default();
        mesh.push_quad([Vec3::ZERO, Vec3::X, Vec3::X + Vec3::Y, Vec3::Y]);
        for vertex in &mut mesh.vertices {
            vertex.uv = [vertex.position[0], -vertex.position[1]];
        }
        let up_of = |v: &Vertex| {
            let [x, y, z, side] = v.tangent;
            Vec3::from(v.normal).cross(Vec3::new(x, y, z)) * side
        };
        let calculate = |mesh: &MeshData| {
            let mut mesh = mesh.clone();
            let all = 0..mesh.indices.len() as u32;
            mesh.add_tangents(std::iter::once(all));
            mesh
        };
        let upright = calculate(&mesh);
        for v in &upright.vertices {
            assert_eq!((v.tangent, up_of(v)), ([1.0, 0.0, 0.0, 1.0], Vec3::Y));
        }
        // A mirrored texture.
        let mut other = mesh.clone();
        other.vertices.iter_mut().for_each(|v| v.uv[0] *= -1.0);
        for v in &calculate(&other).vertices {
            assert_eq!((v.tangent, up_of(v)), ([-1.0, 0.0, 0.0, -1.0], Vec3::Y));
        }
        // A mirrored mesh: the texture is mirrored with it.
        let mirror = Mat4::from_scale(Vec3::new(-1.0, 2.0, 1.0));
        for v in &upright.clone().transformed(mirror).vertices {
            assert_eq!((v.tangent, up_of(v)), ([-1.0, 0.0, 0.0, -1.0], Vec3::Y));
        }
        // Those that are there are kept.
        assert_eq!(calculate(&upright), upright);
        // Without texture coordinates there is no right answer, but there is one.
        mesh.vertices.iter_mut().for_each(|v| v.uv = [0.0; 2]);
        for v in &calculate(&mesh).vertices {
            assert!(up_of(v).is_normalized());
        }
    }

    fn corners(mesh: &MeshData, triangle: &[u32]) -> [Vec3; 3] {
        [0, 1, 2].map(|i| Vec3::from(mesh.vertices[triangle[i] as usize].position))
    }

    fn check_normals(name: &str, mesh: &MeshData) {
        mesh.validate().unwrap();
        for v in &mesh.vertices {
            let len = Vec3::from(v.normal).length();
            assert!((len - 1.0).abs() < 1e-4, "{name}: normal length {len}");
        }
        for t in mesh.indices.as_chunks::<3>().0 {
            let [a, b, c] = corners(mesh, t);
            let face = (b - a).cross(c - a);
            assert!(face.length() > 1e-6, "{name}: empty triangle");
            for &i in t {
                let normal = Vec3::from(mesh.vertices[i as usize].normal);
                assert!(face.dot(normal) > 0.0, "{name}: winding against normal");
            }
        }
    }

    #[test]
    fn primitives_are_valid_closed_and_face_outwards() {
        for (name, mesh) in all_primitives() {
            check_normals(name, &mesh);
            // Positive signed volume: closed and wound counter-clockwise.
            let volume: f32 = mesh
                .indices
                .as_chunks::<3>()
                .0
                .iter()
                .map(|t| {
                    let [a, b, c] = corners(&mesh, t);
                    a.dot(b.cross(c)) / 6.0
                })
                .sum();
            assert!(volume > 0.1, "{name}: volume {volume}");
            let (lo, _) = mesh.bounds().unwrap();
            assert!(lo.y.abs() < 1e-5, "{name} does not stand on the ground");
        }
    }

    #[test]
    fn flat_primitives_face_up() {
        let up = |m: &MeshData| m.vertices.iter().all(|v| v.normal == [0.0, 1.0, 0.0]);
        let checker = MeshData::checker_plane(10.0, 4, Color::WHITE, Color::BLACK);
        for mesh in [MeshData::plane(3.0), checker, MeshData::ring(0.8, 1.0, 24)] {
            check_normals("flat", &mesh);
            assert!(up(&mesh));
        }
    }

    #[test]
    fn sizes_are_as_requested() {
        let size = |m: MeshData| m.bounds().map(|(lo, hi)| hi - lo).unwrap();
        assert_eq!(
            size(MeshData::cuboid(Vec3::new(1., 2., 3.))),
            Vec3::new(1., 2., 3.)
        );
        assert!((size(MeshData::capsule(0.4, 1.8, 16)) - Vec3::new(0.8, 1.8, 0.8)).length() < 1e-4);
        assert!((size(MeshData::sphere(1.0, 16)) - Vec3::splat(2.0)).length() < 1e-4);
    }

    #[test]
    fn transforms_keep_normals_and_winding_consistent() {
        let squash = Mat4::from_scale(Vec3::new(3.0, 0.2, 1.0));
        let mirror = Mat4::from_scale(Vec3::new(-1.0, 1.0, 1.0));
        for (name, mesh) in all_primitives() {
            check_normals(name, &mesh.clone().transformed(squash));
            check_normals(name, &mesh.transformed(mirror));
        }
    }

    #[test]
    fn append_offsets_indices() {
        let mut mesh = MeshData::plane(1.0);
        mesh.append(&MeshData::plane(2.0));
        mesh.validate().unwrap();
        assert_eq!(mesh.indices[6..], [4, 5, 6, 4, 6, 7]);
    }

    #[test]
    fn textured_parts_move_with_their_triangles() {
        let texture = crate::TextureData::new(1, 1, vec![255; 4]).unwrap();
        let material = Material::new(std::sync::Arc::new(texture));
        let mut mesh = MeshData::plane(1.0);
        let textured = MeshData::plane(1.0).textured(material);
        mesh.append(&textured);
        mesh.append(&MeshData::plane(1.0));
        mesh.append(&textured);
        mesh.validate().unwrap();
        let parts: Vec<_> = mesh.textured.iter().map(|p| p.indices.clone()).collect();
        assert_eq!(parts, [6..12, 18..24]);
        for broken in [6..13, 0..9, 18..27] {
            let mut mesh = mesh.clone();
            mesh.textured[1].indices = broken;
            assert!(mesh.validate().is_err());
        }
    }

    #[test]
    fn invalid_meshes_are_rejected() {
        assert!(MeshData::default().validate().is_err());
        let mut mesh = MeshData::plane(1.0);
        mesh.indices[0] = 99;
        assert!(mesh.validate().is_err());
        let mut mesh = MeshData::plane(1.0);
        mesh.vertices[0].position[0] = f32::NAN;
        assert!(mesh.validate().is_err());
    }
}
