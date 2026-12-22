//! Collects the draws of a frame. All draws of one mesh become one instanced
//! draw call, however the game ordered them.

use std::collections::HashMap;
use std::ops::Range;

use bytemuck::{Pod, Zeroable};
use glam::{Mat4, Vec3, Vec4, Vec4Swizzles};

use super::mesh::Mesh;
use crate::{AmbientLight, Appearance, LightmapRect};

/// How far beyond its bind pose an animated model may reach (a fallen body,
/// an outstretched arm), as a factor on its size.
const POSE_REACH: f32 = 2.2;

#[derive(Debug, Clone, Copy, PartialEq, Pod, Zeroable)]
#[repr(C)]
pub(super) struct Instance {
    pub model: [[f32; 4]; 4],
    pub tint: [f32; 4],
    /// Where the instance's joint matrices start in the palette.
    pub first_joint: u32,
    /// What `light` is: one of the constants below.
    pub light_kind: u32,
    /// The last two colours of the ambient cube.
    pub light_z: [u32; 2],
    /// Its other four, or offset and scale of the rectangle in the light map as
    /// floats.
    pub light: [u32; 4],
}

/// The shader has the same numbers.
const LIT_BY_SCENE: u32 = 0;
const LIT_BY_LIGHTMAP: u32 = 1;
const LIT_BY_CUBE: u32 = 2;

impl Instance {
    fn new(transform: Mat4, appearance: Appearance, first_joint: u32) -> Self {
        let (light_kind, light) = match appearance.ambient {
            AmbientLight::Scene => (LIT_BY_SCENE, [0; 6]),
            AmbientLight::Lightmap(LightmapRect { offset, scale }) => {
                let [x, y, w, h] = [offset.x, offset.y, scale.x, scale.y].map(f32::to_bits);
                (LIT_BY_LIGHTMAP, [x, y, w, h, 0, 0])
            }
            AmbientLight::Cube(cube) => (LIT_BY_CUBE, cube.packed()),
        };
        let [a, b, c, d, z, minus_z] = light;
        Self {
            model: transform.to_cols_array_2d(),
            tint: appearance.tint.to_array(),
            first_joint,
            light_kind,
            light_z: [z, minus_z],
            light: [a, b, c, d],
        }
    }
}

/// Something that may throw a shadow in a local light.
pub(super) struct Caster {
    batch: usize,
    instance: usize,
    /// The sphere around it.
    pub middle: Vec3,
    pub radius: f32,
    /// The same as long as its shadow is the same, apart from the wind.
    pub contents: u64,
}

struct Batch {
    mesh: Mesh,
    instances: Vec<Instance>,
}

/// Everything drawn in one frame.
#[derive(Default)]
pub(crate) struct DrawList {
    batches: Vec<Batch>,
    /// Position in `batches` by mesh id.
    index: HashMap<u64, usize>,
    palette: Vec<Mat4>,
    /// Where in `palette` the settings of meshes with [`Sway`](crate::Sway) are.
    sways: Vec<u32>,
    /// Beginnings and lengths of the skeletons in `palette`.
    skins: Vec<(u32, u32)>,
}

impl DrawList {
    /// Starts a new frame. Memory of meshes that are drawn every frame is kept.
    pub fn clear(&mut self) {
        self.palette.clear();
        self.sways.clear();
        self.skins.clear();
        self.batches.retain_mut(|batch| {
            let used = !batch.instances.is_empty();
            batch.instances.clear();
            used
        });
        self.index.clear();
        for (i, batch) in self.batches.iter().enumerate() {
            self.index.insert(batch.mesh.id(), i);
        }
    }

    pub fn add(
        &mut self,
        mesh: &Mesh,
        instances: impl IntoIterator<Item = (Mat4, impl Into<Appearance>)>,
    ) {
        self.push(mesh, 0, instances);
    }

    pub fn add_animated(
        &mut self,
        mesh: &Mesh,
        joints: impl Iterator<Item = Mat4>,
        transform: Mat4,
        appearance: Appearance,
    ) {
        let first_joint = self.palette.len() as u32;
        self.palette.extend(joints);
        let joints = self.palette.len() as u32 - first_joint;
        self.skins.push((first_joint, joints));
        self.push(mesh, first_joint, [(transform, appearance)]);
    }

    fn push(
        &mut self,
        mesh: &Mesh,
        first_joint: u32,
        instances: impl IntoIterator<Item = (Mat4, impl Into<Appearance>)>,
    ) {
        let index = *self.index.entry(mesh.id()).or_insert_with(|| {
            self.batches.push(Batch {
                mesh: mesh.clone(),
                instances: Vec::new(),
            });
            self.batches.len() - 1
        });
        let batch = &self.batches[index];
        let first_joint = match (mesh.sway(), batch.instances.first()) {
            (None, _) => first_joint,
            (Some(_), Some(other)) => other.first_joint,
            (Some(settings), None) => {
                let place = self.palette.len() as u32;
                self.palette.push(settings);
                self.sways.push(place);
                place
            }
        };
        let new = instances
            .into_iter()
            .map(|(at, appearance)| Instance::new(at, appearance.into(), first_joint));
        self.batches[index].instances.extend(new);
    }

    /// Instances, visible or not.
    pub(super) fn len(&self) -> usize {
        self.batches.iter().map(|b| b.instances.len()).sum()
    }

    pub(super) fn palette(&self) -> &[Mat4] {
        &self.palette
    }

    /// The first half of these matrices is for the wind of the frame.
    pub(super) fn sways(&self) -> &[u32] {
        &self.sways
    }

    /// Writes the instances inside a frustum to `out`, grouped by mesh, and
    /// returns the draw calls that show them.
    pub(super) fn visible<'a>(
        &'a self,
        frustum: &Frustum,
        out: &mut Vec<Instance>,
    ) -> Vec<Call<'a>> {
        self.chosen(|center, radius| frustum.touches(center, radius), out)
    }

    /// The same for any choice by the sphere around an instance.
    pub(super) fn chosen<'a>(
        &'a self,
        wanted: impl Fn(Vec3, f32) -> bool,
        out: &mut Vec<Instance>,
    ) -> Vec<Call<'a>> {
        let mut calls = Vec::new();
        for Batch { mesh, instances } in &self.batches {
            let sphere = sphere_of(mesh);
            let first = out.len() as u32;
            out.extend(instances.iter().filter(|i| {
                let (center, radius) = sphere(i);
                wanted(center, radius)
            }));
            let end = out.len() as u32;
            if end > first {
                calls.push(Call {
                    mesh,
                    instances: first..end,
                });
            }
        }
        calls
    }

    /// For each of these spheres what lies in it, sorted by mesh.
    pub(super) fn near(&self, spheres: &[(Vec3, f32)]) -> Vec<Vec<Caster>> {
        let mut near: Vec<_> = spheres.iter().map(|_| Vec::new()).collect();
        for (batch, Batch { mesh, instances }) in self.batches.iter().enumerate() {
            let sphere = sphere_of(mesh);
            for (i, instance) in instances.iter().enumerate() {
                let (middle, radius) = sphere(instance);
                // Only calculated for what lies in one of them.
                let mut contents = None;
                for (list, (at, reach)) in near.iter_mut().zip(spheres) {
                    let most = (reach + radius).max(0.0);
                    if *reach < 0.0 || middle.distance_squared(*at) > most * most {
                        continue;
                    }
                    list.push(Caster {
                        batch,
                        instance: i,
                        middle,
                        radius,
                        contents: *contents.get_or_insert_with(|| self.contents(mesh, instance)),
                    });
                }
            }
        }
        near
    }

    fn contents(&self, mesh: &Mesh, instance: &Instance) -> u64 {
        let mut sum = mesh.id() ^ 0x517c_c1b7_2722_0a95;
        let mut add = |numbers: &[f32]| {
            for number in numbers {
                sum = (sum.rotate_left(5) ^ u64::from(number.to_bits()))
                    .wrapping_mul(0x9e37_79b9_7f4a_7c15);
            }
        };
        add(instance.model.as_flattened());
        if mesh.is_skinned() {
            let skins = &self.skins;
            if let Ok(place) = skins.binary_search_by_key(&instance.first_joint, |s| s.0) {
                let (first, count) = skins[place];
                for joint in &self.palette[first as usize..(first + count) as usize] {
                    add(&joint.to_cols_array());
                }
            }
        }
        sum
    }

    /// Draw calls for what [`near`](Self::near) has found, in its order. Writes
    /// the instances to `out`.
    pub(super) fn calls<'a, 'b>(
        &'a self,
        casters: impl Iterator<Item = &'b Caster>,
        out: &mut Vec<Instance>,
    ) -> Vec<Call<'a>> {
        let mut calls: Vec<Call> = Vec::new();
        let mut last = None;
        for caster in casters {
            let Batch { mesh, instances } = &self.batches[caster.batch];
            let place = out.len() as u32;
            out.push(instances[caster.instance]);
            match calls.last_mut().filter(|_| last == Some(caster.batch)) {
                Some(call) => call.instances.end = place + 1,
                None => calls.push(Call {
                    mesh,
                    instances: place..place + 1,
                }),
            }
            last = Some(caster.batch);
        }
        calls
    }
}

/// Finds the sphere around an instance of a mesh.
fn sphere_of(mesh: &Mesh) -> impl Fn(&Instance) -> (Vec3, f32) {
    let (lo, hi) = mesh.bounds();
    let center = (lo + hi) * 0.5;
    let reach = if mesh.is_skinned() { POSE_REACH } else { 1.0 };
    let radius = (hi - lo).length() * 0.5 * reach;
    let (sway, reach) = (mesh.sway_reach(), mesh.reach());
    move |instance| {
        let model = Mat4::from_cols_array_2d(&instance.model);
        let scale =
            [model.x_axis, model.y_axis, model.z_axis].map(|axis| axis.xyz().length_squared());
        let scale = scale[0].max(scale[1]).max(scale[2]).sqrt();
        (
            model.transform_point3(center),
            (radius + sway) * scale + reach,
        )
    }
}

pub(super) struct Call<'a> {
    pub mesh: &'a Mesh,
    pub instances: Range<u32>,
}

/// The space a camera or a light sees, as planes pointing inwards.
pub(super) struct Frustum([Vec4; 6]);

impl Frustum {
    pub fn new(view_projection: Mat4) -> Self {
        let [x, y, z, w] = [0, 1, 2, 3].map(|i| view_projection.row(i));
        // Depth runs from 0 to w, the other axes from -w to w.
        Self([w + x, w - x, w + y, w - y, z, w - z].map(|plane| {
            let length = plane.xyz().length();
            if length > 0.0 {
                plane / length
            } else {
                plane
            }
        }))
    }

    /// May be wrong near the corners, but only by saying yes.
    pub fn touches(&self, center: Vec3, radius: f32) -> bool {
        let point = center.extend(1.0);
        self.0.iter().all(|plane| plane.dot(point) >= -radius)
    }

    /// The same for a sphere on its whole way along `path`.
    pub fn touches_on_the_way(&self, center: Vec3, radius: f32, path: Vec3) -> bool {
        let point = center.extend(1.0);
        self.0
            .iter()
            .all(|plane| plane.dot(point) + plane.xyz().dot(path).max(0.0) >= -radius)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use glam::Vec2;

    use crate::{AmbientCube, Camera, Color};

    #[test]
    fn baked_light_travels_with_the_instance() {
        let new = |look: Appearance| Instance::new(Mat4::IDENTITY, look, 7);
        let plain = new(Color::WHITE.into());
        assert_eq!((plain.first_joint, plain.light_kind), (7, LIT_BY_SCENE));
        let rect = LightmapRect {
            offset: Vec2::new(0.25, 0.5),
            scale: Vec2::new(0.125, 2.0),
        };
        let mapped = new(Color::WHITE.lit_by(rect));
        assert_eq!(mapped.light_kind, LIT_BY_LIGHTMAP);
        assert_eq!(mapped.light.map(f32::from_bits), [0.25, 0.5, 0.125, 2.0]);
        let cube = AmbientCube::new([1.0, 2.0, 3.0, 4.0, 5.0, 6.0].map(|c| Color::WHITE.scaled(c)));
        let lit = new(Color::WHITE.lit_by(cube));
        assert_eq!(lit.light_kind, LIT_BY_CUBE);
        assert_eq!([&lit.light[..], &lit.light_z].concat(), cube.packed());
    }

    #[test]
    fn frustum_keeps_what_is_visible() {
        let camera = Camera::look_at(Vec3::new(0.0, 0.0, 10.0), Vec3::ZERO);
        let frustum = Frustum::new(camera.view_projection(16.0 / 9.0));
        assert!(frustum.touches(Vec3::ZERO, 0.0));
        assert!(!frustum.touches(Vec3::Z * 12.0, 1.0), "behind");
        assert!(frustum.touches(Vec3::Z * 10.5, 1.0), "reaches into view");
        assert!(!frustum.touches(Vec3::NEG_Z * 1200.0, 1.0), "too far");
        // At distance 10 the view is 5.77 m high to each side.
        assert!(!frustum.touches(Vec3::Y * 7.5, 1.0));
        assert!(frustum.touches(Vec3::Y * 6.5, 1.0));
        // A shadow may fall into the view from something outside of it.
        let above = Vec3::Y * 30.0;
        assert!(!frustum.touches(above, 1.0));
        assert!(frustum.touches_on_the_way(above, 1.0, Vec3::NEG_Y * 40.0));
        assert!(!frustum.touches_on_the_way(above, 1.0, Vec3::X * 40.0));
        assert!(!frustum.touches_on_the_way(above, 1.0, Vec3::NEG_Y * 10.0));
    }
}
