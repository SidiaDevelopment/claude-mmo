//! Collects the draws of a frame. All draws of one mesh become one instanced
//! draw call, however the game ordered them.

use std::collections::HashMap;
use std::ops::Range;

use bytemuck::{Pod, Zeroable};
use glam::{Mat4, Vec3, Vec4, Vec4Swizzles};

use super::mesh::Mesh;
use crate::{model_import, Camera, Color};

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
}

impl Instance {
    pub fn new(transform: Mat4, tint: Color, first_joint: u32) -> Self {
        Self {
            model: transform.to_cols_array_2d(),
            tint: tint.to_array(),
            first_joint,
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
    /// The radius of its bounds alone.
    own: f32,
    /// The same as long as its shadow is the same, apart from the wind.
    pub contents: u64,
    /// Somebody who walks, not a thing.
    pub animated: bool,
    /// It is likely to be somewhere else in the next frame: somebody who walks, or
    /// what they carry.
    pub moving: bool,
    /// The level of detail; see [`DrawList::choose_levels`].
    pub level: usize,
}

/// From where the picture is taken and how large it is, to choose the level
/// of detail of each mesh.
#[derive(Debug, Clone, Copy)]
pub(super) struct LevelView {
    eye: Vec3,
    fov_y: f32,
    /// Of the picture, in pixels. 0: everything in full detail.
    height: f32,
    /// For development: every mesh at this level, or at its coarsest.
    forced: Option<usize>,
}

impl LevelView {
    /// Everything in full detail.
    pub const FULL: Self = Self {
        eye: Vec3::ZERO,
        fov_y: 0.0,
        height: 0.0,
        forced: None,
    };

    /// Every mesh at this level, or at its coarsest.
    pub fn forced(level: usize) -> Self {
        Self {
            forced: Some(level),
            ..Self::FULL
        }
    }

    pub fn new(camera: &Camera, height: u32) -> Self {
        Self {
            eye: camera.position,
            fov_y: camera.fov_y,
            height: height as f32,
            forced: None,
        }
    }

    /// For the map of a light there, which is `half` as wide as it is far away and
    /// has so many texels. Levels are at most half a texel from the real shape, also
    /// in the corners, where a texel is 1.7 times smaller than straight ahead: less than
    /// how far above a surface its shadow is looked up.
    pub fn of_light(eye: Vec3, half: f32, resolution: u32) -> Self {
        Self {
            eye,
            fov_y: 2.0 * half.atan(),
            height: resolution as f32 * 2.0 * 1.75,
            forced: None,
        }
    }

    /// For a mesh whose bounds have this middle and radius in the world.
    fn level(&self, mesh: &Mesh, middle: Vec3, radius: f32) -> usize {
        if let Some(level) = self.forced {
            return level.min(mesh.levels().saturating_sub(1));
        }
        if self.height <= 0.0 {
            return 0;
        }
        let distance = self.eye.distance(middle);
        let pixels = model_import::radius_in_pixels(radius, distance, self.fov_y, self.height);
        mesh.level(pixels)
    }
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

    pub fn add(&mut self, mesh: &Mesh, instances: impl IntoIterator<Item = (Mat4, Color)>) {
        self.push(mesh, 0, instances);
    }

    pub fn add_animated(
        &mut self,
        mesh: &Mesh,
        joints: impl Iterator<Item = Mat4>,
        transform: Mat4,
        tint: Color,
    ) {
        let first_joint = self.palette.len() as u32;
        self.palette.extend(joints);
        let joints = self.palette.len() as u32 - first_joint;
        self.skins.push((first_joint, joints));
        self.push(mesh, first_joint, [(transform, tint)]);
    }

    fn push(
        &mut self,
        mesh: &Mesh,
        first_joint: u32,
        instances: impl IntoIterator<Item = (Mat4, Color)>,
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
            .map(|(at, tint)| Instance::new(at, tint, first_joint));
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
        view: &LevelView,
        out: &mut Vec<Instance>,
    ) -> Vec<Call<'a>> {
        let touches = |center, radius| frustum.touches(center, radius);
        self.chosen(|_| true, touches, view, out)
    }

    /// The same for any choice of meshes, and by the sphere around an instance. Instances of
    /// a mesh that are drawn at different levels of detail get a call each.
    pub(super) fn chosen<'a>(
        &'a self,
        of: impl Fn(&Mesh) -> bool,
        wanted: impl Fn(Vec3, f32) -> bool,
        view: &LevelView,
        out: &mut Vec<Instance>,
    ) -> Vec<Call<'a>> {
        let mut calls = Vec::new();
        let mut by_level: Vec<(usize, Instance)> = Vec::new();
        for Batch { mesh, instances } in &self.batches {
            if !of(mesh) {
                continue;
            }
            let sphere = sphere_of(mesh);
            let first = out.len() as u32;
            if mesh.levels() < 2 || (view.height <= 0.0 && view.forced.is_none()) {
                out.extend(instances.iter().filter(|i| {
                    let (center, radius, _) = sphere(i);
                    wanted(center, radius)
                }));
                let end = out.len() as u32;
                if end > first {
                    calls.push(Call {
                        mesh,
                        instances: first..end,
                        level: 0,
                    });
                }
                continue;
            }
            by_level.clear();
            by_level.extend(instances.iter().filter_map(|i| {
                let (center, radius, own) = sphere(i);
                wanted(center, radius).then(|| (view.level(mesh, center, own), *i))
            }));
            by_level.sort_by_key(|(level, _)| *level);
            for run in by_level.chunk_by(|a, b| a.0 == b.0) {
                let first = out.len() as u32;
                out.extend(run.iter().map(|(_, instance)| *instance));
                calls.push(Call {
                    mesh,
                    instances: first..out.len() as u32,
                    level: run[0].0,
                });
            }
        }
        calls
    }

    /// For each of these spheres what lies in it, sorted by mesh. `moves` is asked
    /// once for each thing: whether what has these contents moves, and the first
    /// sphere that it lies in.
    pub(super) fn near(
        &self,
        spheres: &[(Vec3, f32)],
        mut moves: impl FnMut(u64, usize) -> bool,
    ) -> Vec<Vec<Caster>> {
        let mut near: Vec<_> = spheres.iter().map(|_| Vec::new()).collect();
        if spheres.is_empty() {
            return near;
        }
        for (batch, Batch { mesh, instances }) in self.batches.iter().enumerate() {
            let sphere = sphere_of(mesh);
            for (i, instance) in instances.iter().enumerate() {
                let (middle, radius, own) = sphere(instance);
                // Only calculated for what lies in one of them.
                let mut known = None;
                for (place, (list, (at, reach))) in near.iter_mut().zip(spheres).enumerate() {
                    let most = reach + radius;
                    if middle.distance_squared(*at) > most * most {
                        continue;
                    }
                    let (contents, moving) = *known.get_or_insert_with(|| {
                        let contents = self.contents(mesh, instance);
                        (contents, mesh.is_skinned() || moves(contents, place))
                    });
                    list.push(Caster {
                        batch,
                        instance: i,
                        middle,
                        radius,
                        own,
                        animated: mesh.is_skinned(),
                        contents,
                        moving,
                        level: 0,
                    });
                }
            }
        }
        near
    }

    /// Chooses the levels of detail for what [`near`](Self::near) has found around a
    /// light, and sorts it by them.
    pub(super) fn choose_levels(&self, casters: &mut [Caster], view: &LevelView) {
        let mut any = false;
        for caster in casters.iter_mut() {
            let mesh = &self.batches[caster.batch].mesh;
            if mesh.levels() < 2 {
                continue;
            }
            // Of its closest point: a house is much closer than its middle.
            let distance = view.eye.distance(caster.middle) - caster.radius;
            let pixels =
                model_import::radius_in_pixels(caster.own, distance, view.fov_y, view.height);
            caster.level = mesh.level(pixels);
            any |= caster.level > 0;
        }
        if any {
            casters.sort_by_key(|c| (c.batch, c.level));
        }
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
            let kind = Some((caster.batch, caster.level));
            match calls.last_mut().filter(|_| last == kind) {
                Some(call) => call.instances.end = place + 1,
                // The map of a light is kept while nothing in it moves, wherever
                // the camera goes: its level must not follow from the camera.
                None => calls.push(Call {
                    mesh,
                    instances: place..place + 1,
                    level: caster.level,
                }),
            }
            last = kind;
        }
        calls
    }
}

/// Finds the sphere around an instance of a mesh: its middle, its radius with
/// everything that can move the mesh, and the radius of the bounds alone.
pub(super) fn sphere_of(mesh: &Mesh) -> impl Fn(&Instance) -> (Vec3, f32, f32) {
    let (lo, hi) = mesh.bounds();
    let center = (lo + hi) * 0.5;
    let reach = if mesh.is_skinned() { POSE_REACH } else { 1.0 };
    let own = (hi - lo).length() * 0.5;
    let radius = own * reach;
    let (sway, reach) = (mesh.sway_reach(), mesh.reach());
    move |instance| {
        let model = Mat4::from_cols_array_2d(&instance.model);
        let scale =
            [model.x_axis, model.y_axis, model.z_axis].map(|axis| axis.xyz().length_squared());
        let scale = scale[0].max(scale[1]).max(scale[2]).sqrt();
        (
            model.transform_point3(center),
            (radius + sway) * scale + reach,
            own * scale,
        )
    }
}

pub(super) struct Call<'a> {
    pub mesh: &'a Mesh,
    pub instances: Range<u32>,
    /// The level of detail; 0 is the full one.
    pub level: usize,
}

/// The space a camera or a light sees, as planes pointing inwards.
pub(crate) struct Frustum([Vec4; 6]);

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

    /// The same for a box, given by its middle and by the ways from there to its
    /// sides. There may be more than three of them: then it is everything that can
    /// be reached by going up to that far along each, there or back.
    pub fn touches_box(&self, center: Vec3, sides: &[Vec3]) -> bool {
        let point = center.extend(1.0);
        self.0.iter().all(|plane| {
            let reach: f32 = sides.iter().map(|side| plane.xyz().dot(*side).abs()).sum();
            // A little more, for what rounding does to the numbers.
            plane.dot(point) >= -reach - 1e-3
        })
    }

    /// The same for everything between these points, and up to `border` beside it.
    pub fn touches_between(&self, points: &[Vec3], border: f32) -> bool {
        let inside = |plane: &Vec4| {
            let mut points = points.iter();
            points.any(|point| plane.dot(point.extend(1.0)) >= -border)
        };
        self.0.iter().all(inside)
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
    use crate::Camera;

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
        // A box counts as far as it reaches towards the view.
        let flat = [Vec3::X * 50.0, Vec3::Z * 0.5];
        assert!(!frustum.touches_box(Vec3::Y * 7.5, &flat));
        assert!(frustum.touches_box(Vec3::Y * 7.5, &[flat[0], flat[1], Vec3::Y * 3.0]));
        assert!(frustum.touches_box(Vec3::X * 40.0, &flat));
        assert!(!frustum.touches_box(Vec3::Z * 12.0, &flat), "behind");
        // A shadow may fall into the view from something outside of it.
        let above = Vec3::Y * 30.0;
        assert!(!frustum.touches(above, 1.0));
        assert!(frustum.touches_on_the_way(above, 1.0, Vec3::NEG_Y * 40.0));
        assert!(!frustum.touches_on_the_way(above, 1.0, Vec3::X * 40.0));
        assert!(!frustum.touches_on_the_way(above, 1.0, Vec3::NEG_Y * 10.0));
        // Neither end is in view, but what is between them.
        let across = [Vec3::X * -50.0, Vec3::X * 50.0];
        assert!(frustum.touches_between(&across, 0.0));
        let beside = [Vec3::X * 20.0, Vec3::X * 50.0];
        assert!(!frustum.touches_between(&beside, 1.0));
        assert!(frustum.touches_between(&beside, 15.0));
    }
}
