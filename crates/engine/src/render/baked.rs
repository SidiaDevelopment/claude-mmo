//! Light and shadows that are worked out once for a place instead of in every frame. Each of
//! the two can be had without the other:
//!
//! 1. Everything that stands still ([`Surroundings`]) is drawn into one shadow map of the
//!    whole place, as the sun or the moon sees it. Again only when that has moved: at once for
//!    [`ShadowQuality::still`](crate::ShadowQuality::still); in pieces into a second map,
//!    which then fades in, for [`ShadowQuality::live`](crate::ShadowQuality::live).
//! 2. For [`LocalLighting::still`](crate::LocalLighting::still):
//!    around each lamp that stands still ([`PointLight::still`]) the same things are drawn
//!    into six small maps. Each cell of the place then adds up what arrives from all lamps
//!    (`baked.wgsl`): how much, and from where. The maps are not needed after that.
//!    Lamps that are turned up together have cells of their own, so that nothing is
//!    worked out again at dusk. All this is done in pieces, over many frames; until it is
//!    finished the lamps shine as without it, or what was there before is still used.
//!
//! `shadow.wgsl` and `lights.wgsl` read the results. Who moves is not in them: they are lit
//! by both, but only throw a shadow of the sun, in the usual map around the camera.

use std::collections::HashSet;
use std::f32::consts::FRAC_PI_2;
use std::ops::Range;

use bytemuck::{Pod, Zeroable};
use glam::camera::rh;
use glam::{Mat4, UVec3, Vec3};
use wgpu::util::DeviceExt;

use super::batch::{sphere_of, Call, Frustum, Instance};
use super::gpu_timer::{GpuTimer, Pass};
use super::mesh::Mesh;
use super::stats::texture_bytes;
use super::targets::DEPTH_FORMAT;
use crate::lights::STILL_GROUPS;
use crate::{PointLight, Surroundings};

/// Texels along each side of the shadow map of the whole place.
const RESOLUTION: u32 = 4096;
/// Cosine of how far the sun moves before that is drawn again (0.25 degrees).
const TURN: f32 = 0.999_990_5;
/// The same for a map that is drawn in pieces (0.1 degrees)...
const SMALL_TURN: f32 = 0.999_998_5;
/// ...in so many frames...
const PIECES: usize = 24;
/// ...and fades in during so many.
const FADE: f32 = 30.0;
/// A light that turned farther than this (2 degrees) is another one, such as a flash of
/// lightning: its map is needed at once.
const JUMP: f32 = 0.999_39;
/// Metres around the place that a map for what is far away covers too: one sees trees
/// there.
const AROUND: f32 = 24.0;
/// Of the picture of the place from above.
const TOPS: u32 = 2048;
/// Metres above the place from which things still throw shadows into it.
const ABOVE: f32 = 40.0;
/// Side of a cell in metres, unless the place is too large for it.
const CELL: f32 = 0.4;
/// Of 8 bytes each.
const MOST_CELLS: u64 = 8_000_000;
const FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba16Float;
/// Of the shader, along each side.
const GROUP: u32 = 4;
/// More lamps than that get coarser maps.
const FINE_LAMPS: usize = 64;
/// Directions of the maps of a lamp and what is up in them; the same are in the shader.
const SIDES: [(Vec3, Vec3); 6] = [
    (Vec3::X, Vec3::Y),
    (Vec3::NEG_X, Vec3::Y),
    (Vec3::Y, Vec3::Z),
    (Vec3::NEG_Y, Vec3::Z),
    (Vec3::Z, Vec3::Y),
    (Vec3::NEG_Z, Vec3::Y),
];

/// The end of `Globals`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Pod, Zeroable)]
#[repr(C)]
pub(super) struct Settings {
    sun_view: [Mat4; 2],
    /// Size of a texel in metres, 1 / depth range, 1 / texels per side.
    sun: [[f32; 4]; 2],
    /// See `still_sun_now` in `common.wgsl`.
    sun_now: [f32; 4],
    /// From above.
    tops_view: Mat4,
    /// Lowest corner of the cells, how many groups have some; 0 without any.
    low: [f32; 4],
    /// 1 / their size in metres along x, z and y, side of a cell.
    scale: [f32; 4],
    /// Of the lamps of each group; how much daylight counts.
    colors: [[f32; 4]; STILL_GROUPS],
}

/// What draws only the shape of meshes.
pub(super) struct Tools<'a> {
    pub timer: &'a GpuTimer,
    pub sampler: &'a wgpu::Sampler,
    /// Draws calls of these instances.
    pub draw: &'a dyn Fn(&mut wgpu::RenderPass<'_>, &wgpu::Buffer, &[Call<'_>]),
    /// Makes the globals for a view.
    pub view: &'a dyn Fn(Mat4) -> wgpu::BindGroup,
}

/// Everything of a place, ready to be drawn.
struct Things {
    place: u64,
    instances: wgpu::Buffer,
    /// Neighbours with the same mesh.
    runs: Vec<(Mesh, Range<u32>)>,
    spheres: Vec<(Vec3, f32)>,
    meshes: HashSet<u64>,
}

impl Things {
    fn new(device: &wgpu::Device, place: &Surroundings) -> Self {
        let mut runs: Vec<(Mesh, Range<u32>)> = Vec::new();
        let (mut instances, mut spheres) = (Vec::new(), Vec::new());
        for (mesh, at, tint) in place.things() {
            if mesh.is_skinned() {
                continue;
            }
            let instance = Instance::new(*at, *tint, 0);
            let (middle, radius, _) = sphere_of(mesh)(&instance);
            let here = instances.len() as u32;
            instances.push(instance);
            spheres.push((middle, radius));
            match runs.last_mut() {
                Some((last, range)) if last.id() == mesh.id() => range.end = here + 1,
                _ => runs.push((mesh.clone(), here..here + 1)),
            }
        }
        // A buffer cannot be empty.
        if instances.is_empty() {
            instances.push(Instance::zeroed());
        }
        Self {
            place: place.id(),
            instances: device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some("still instances"),
                contents: bytemuck::cast_slice(&instances),
                usage: wgpu::BufferUsages::VERTEX,
            }),
            meshes: runs.iter().map(|(mesh, _)| mesh.id()).collect(),
            runs,
            spheres,
        }
    }

    fn calls(&self, wanted: impl Fn(Vec3, f32) -> bool) -> Vec<Call<'_>> {
        let mut calls: Vec<Call> = Vec::new();
        for (mesh, range) in &self.runs {
            let mut open = false;
            for i in range.clone() {
                let (middle, radius) = self.spheres[i as usize];
                if !wanted(middle, radius) {
                    open = false;
                    continue;
                }
                match calls.last_mut().filter(|_| open) {
                    Some(call) => call.instances.end = i + 1,
                    None => calls.push(Call {
                        mesh,
                        instances: i..i + 1,
                        level: 0,
                    }),
                }
                open = true;
            }
        }
        calls
    }
}

/// How the map of the sun is kept.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum SunMaps {
    /// One, for everything; see [`ShadowQuality::still`](crate::ShadowQuality::still).
    Single,
    /// Two, for what is far away; see [`ShadowQuality::live`](crate::ShadowQuality::live).
    Smooth,
}

/// What has to be done with the two maps in a frame.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Work {
    Nothing,
    /// This map, for the light as it is now.
    Whole(usize),
    /// This map, for this light; one of the [`PIECES`].
    Piece(usize, Vec3, usize),
}

/// Which light the two maps were drawn for, and which of them counts.
#[derive(Debug, Clone, Copy, Default)]
struct Turns {
    drawn: [Option<Vec3>; 2],
    now: usize,
    /// How much the other one still counts.
    old: f32,
    /// The other one is being drawn for this light; pieces that are finished.
    next: Option<(Vec3, usize)>,
}

impl Turns {
    fn step(&mut self, light: Vec3) -> Work {
        let is_near = |of: Option<Vec3>, most: f32| of.is_some_and(|of| of.dot(light) > most);
        let other = 1 - self.now;
        if !is_near(self.drawn[self.now], JUMP) {
            (self.old, self.next) = (0.0, None);
            self.now = other;
            // After a flash the one from before it is still there.
            if is_near(self.drawn[other], JUMP) {
                return Work::Nothing;
            }
            self.drawn[other] = Some(light);
            return Work::Whole(other);
        }
        if self.old > 0.0 {
            self.old = (self.old - 1.0 / FADE).max(0.0);
            return Work::Nothing;
        }
        if self.next.is_none() && is_near(self.drawn[self.now], SMALL_TURN) {
            return Work::Nothing;
        }
        self.drawn[other] = None;
        let (of, piece) = self.next.unwrap_or((light, 0));
        self.next = Some((of, piece + 1));
        if piece + 1 == PIECES {
            self.next = None;
            self.drawn[other] = Some(of);
            (self.now, self.old) = (other, 1.0);
        }
        Work::Piece(other, of, piece)
    }
}

struct SunMap {
    /// All, for reading.
    view: wgpu::TextureView,
    /// One or two.
    layers: Vec<wgpu::TextureView>,
    resolution: u32,
    bytes: u64,
    place: u64,
    turns: Turns,
}

struct LampLight {
    view: wgpu::TextureView,
    bytes: u64,
    /// Of the place.
    id: u64,
    lamps: Vec<PointLight>,
    /// What is highest at each spot: no light gets through that from below.
    tops: wgpu::TextureView,
    /// As in the [`Settings`].
    tops_view: Mat4,
    low: [f32; 4],
    scale: [f32; 4],
}

/// See `Place` in the shader.
#[derive(Clone, Copy, Pod, Zeroable)]
#[repr(C)]
struct Cells {
    low: [f32; 4],
    count: [u32; 4],
    piece: [u32; 4],
}

/// See `Lamp` in the shader.
#[derive(Clone, Copy, Pod, Zeroable)]
#[repr(C)]
struct Lamp {
    place: [f32; 4],
    numbers: [f32; 4],
}

pub(super) struct Baked {
    pub settings: Settings,
    things: Option<Things>,
    sun: Option<SunMap>,
    lamps: Option<LampLight>,
    baking: Option<Baking>,
    pipeline: Option<wgpu::ComputePipeline>,
    /// While there is nothing.
    no_sun: wgpu::TextureView,
    no_tops: wgpu::TextureView,
    no_lamps: wgpu::TextureView,
}

/// What a frame asks for.
pub(super) struct Wanted<'a> {
    pub place: &'a Surroundings,
    pub sun: Option<SunMaps>,
    /// In which the light of the sun or moon travels; `None` if it throws no shadows.
    pub direction: Option<Vec3>,
    /// Fully on, and which part of that they are. `None` if they shine as all others.
    pub lamps: Option<Vec<(PointLight, f32)>>,
    /// How much daylight counts beside a lamp.
    pub daylight: f32,
    /// Nobody sees this frame.
    pub hurry: bool,
}

impl Baked {
    pub fn new(device: &wgpu::Device) -> Self {
        let map = depth_maps(device, 1, 1);
        let cells = cells_texture(device, UVec3::ONE);
        Self {
            settings: Settings::default(),
            things: None,
            sun: None,
            lamps: None,
            baking: None,
            pipeline: None,
            no_sun: all_layers(&map),
            no_tops: flat(&map, 0),
            no_lamps: cells.create_view(&Default::default()),
        }
    }

    pub fn sun_map(&self) -> &wgpu::TextureView {
        self.sun.as_ref().map_or(&self.no_sun, |sun| &sun.view)
    }

    pub fn lamp_light(&self) -> &wgpu::TextureView {
        let lamps = self.lamps.as_ref();
        lamps.map_or(&self.no_lamps, |lamps| &lamps.view)
    }

    pub fn tops(&self) -> &wgpu::TextureView {
        let lamps = self.lamps.as_ref();
        lamps.map_or(&self.no_tops, |lamps| &lamps.tops)
    }

    /// Number and bytes.
    pub fn textures(&self) -> (usize, u64) {
        let sun = self.sun.as_ref().map(|sun| sun.bytes);
        let baking = self.baking.as_ref().map(|baking| &baking.result);
        let lamps = [self.lamps.as_ref(), baking].into_iter().flatten();
        let lamps = lamps.map(|lamps| lamps.bytes);
        let all = sun.into_iter().chain(lamps);
        (all.clone().count(), all.sum())
    }

    /// Whether the lamps that stand still are in [`Self::lamp_light`].
    pub fn has_lamps(&self) -> bool {
        self.lamps.is_some()
    }

    /// Whether nothing is left to do.
    pub fn is_finished(&self) -> bool {
        self.baking.is_none()
    }

    /// Whether this mesh is in the map of what stands still.
    pub fn has(&self, mesh: &Mesh) -> bool {
        let things = self.things.as_ref();
        things.is_some_and(|things| things.meshes.contains(&mesh.id()))
    }

    /// Call before anything else of a frame. `None`: nothing is kept. Returns whether one
    /// of the pictures is another one.
    pub fn prepare(
        &mut self,
        device: &wgpu::Device,
        encoder: &mut wgpu::CommandEncoder,
        tools: &Tools<'_>,
        wanted: Option<Wanted<'_>>,
    ) -> bool {
        let Some(wanted) = wanted else {
            let had = self.sun.is_some() || self.lamps.is_some();
            self.settings = Settings::default();
            (self.things, self.sun, self.lamps) = (None, None, None);
            self.baking = None;
            return had;
        };
        let id = wanted.place.id();
        if self.things.as_ref().is_none_or(|things| things.place != id) {
            self.things = Some(Things::new(device, wanted.place));
        }
        let new_sun = self.prepare_sun(device, encoder, tools, &wanted);
        self.prepare_lamps(device, encoder, tools, &wanted) | new_sun
    }

    fn prepare_sun(
        &mut self,
        device: &wgpu::Device,
        encoder: &mut wgpu::CommandEncoder,
        tools: &Tools<'_>,
        wanted: &Wanted<'_>,
    ) -> bool {
        let Some(kind) = wanted.sun else {
            self.settings.sun_now = [0.0; 4];
            return self.sun.take().is_some();
        };
        let (Some(direction), Some(things)) = (wanted.direction, &self.things) else {
            // It is kept for when the light comes back.
            self.settings.sun_now = [0.0; 4];
            return false;
        };
        let count = match kind {
            SunMaps::Single => 1,
            SunMaps::Smooth => 2,
        };
        self.sun = self.sun.take().filter(|sun| sun.layers.len() == count);
        let new = self.sun.is_none();
        let sun = self.sun.get_or_insert_with(|| {
            let resolution = RESOLUTION.min(device.limits().max_texture_dimension_2d);
            let map = depth_maps(device, resolution, count as u32);
            SunMap {
                view: all_layers(&map),
                layers: (0..count as u32).map(|layer| flat(&map, layer)).collect(),
                resolution,
                bytes: texture_bytes(&map),
                place: things.place,
                turns: Turns::default(),
            }
        });
        if sun.place != things.place {
            (sun.place, sun.turns) = (things.place, Turns::default());
        }
        let turns = &mut sun.turns;
        let work = match kind {
            SunMaps::Smooth => turns.step(direction),
            SunMaps::Single if turns.drawn[0].is_some_and(|old| old.dot(direction) > TURN) => {
                Work::Nothing
            }
            SunMaps::Single => {
                turns.drawn[0] = Some(direction);
                Work::Whole(0)
            }
        };
        let (low, high) = wanted.place.corners();
        let around = match kind {
            SunMaps::Single => Vec3::ZERO,
            SunMaps::Smooth => Vec3::new(AROUND, 0.0, AROUND),
        };
        let see = |light| sun_view((low - around, high + around), light, sun.resolution);
        let work = match work {
            Work::Nothing => None,
            Work::Whole(map) => Some((map, direction, 0, 1)),
            Work::Piece(map, light, piece) => Some((map, light, piece, PIECES)),
        };
        if let Some((map, light, piece, pieces)) = work {
            let view = see(light).0;
            let seen = Frustum::new(view);
            let calls = things.calls(|middle, radius| seen.touches(middle, radius));
            let load = match piece {
                0 => wgpu::LoadOp::Clear(1.0),
                _ => wgpu::LoadOp::Load,
            };
            let target = Target {
                view: &sun.layers[map],
                load,
                times: tools.timer.writes(Pass::Shadows),
            };
            let calls = part_of(calls, piece, pieces);
            draw(encoder, target, tools, &things.instances, view, &calls);
        }
        for (map, drawn) in sun.turns.drawn.into_iter().enumerate() {
            if let Some(light) = drawn {
                let (view, texel, depth) = see(light);
                self.settings.sun_view[map] = view;
                self.settings.sun[map] = [texel, 1.0 / depth, 1.0 / sun.resolution as f32, 0.0];
            }
        }
        let now = sun.turns.now;
        self.settings.sun_now = [
            now as f32,
            (1 - now) as f32,
            1.0 - sun.turns.old,
            count as f32,
        ];
        new
    }

    fn prepare_lamps(
        &mut self,
        device: &wgpu::Device,
        encoder: &mut wgpu::CommandEncoder,
        tools: &Tools<'_>,
        wanted: &Wanted<'_>,
    ) -> bool {
        let Some(wanted_lamps) = &wanted.lamps else {
            let had = self.lamps.take().is_some();
            self.baking = None;
            self.settings.colors = Default::default();
            self.set_lamps();
            return had;
        };
        for (group, color) in self.settings.colors.iter_mut().enumerate() {
            let of_group = |(lamp, _): &&(PointLight, f32)| group_of(lamp) == group;
            *color = wanted_lamps.iter().find(of_group).map_or([0.0; 4], {
                |(lamp, part)| {
                    let [r, g, b, _] = lamp.color.scaled(*part).to_array();
                    [r, g, b, wanted.daylight]
                }
            });
        }
        let mut lamps: Vec<PointLight> = wanted_lamps.iter().map(|(lamp, _)| *lamp).collect();
        // As the shader has them.
        lamps.sort_by_key(group_of);
        let id = wanted.place.id();
        // What was there before stays until the new one is finished, unless it is that of
        // another map.
        let old = self.lamps.take();
        let had = old.is_some();
        self.lamps = old.filter(|old| old.id == id || old.lamps.iter().any(|l| lamps.contains(l)));
        let dropped = had && self.lamps.is_none();
        let fits = |light: &LampLight| light.id == id && light.lamps == lamps;
        if lamps.is_empty() || self.lamps.as_ref().is_some_and(fits) {
            self.baking = None;
        } else {
            let old = self.baking.take().filter(|baking| fits(&baking.result));
            let mut baking = old.unwrap_or_else(|| {
                let pipeline = self.pipeline.get_or_insert_with(|| pipeline(device));
                Baking::new(device, pipeline, tools.sampler, wanted.place, lamps)
            });
            let pace = if wanted.hurry { HURRY } else { CALM };
            if let (Some(things), Some(pipeline)) = (&self.things, &self.pipeline) {
                baking.go_on(device, encoder, tools, things, pipeline, pace);
            }
            if baking.is_finished() {
                self.lamps = Some(baking.result);
                self.set_lamps();
                return true;
            }
            self.baking = Some(baking);
        }
        self.set_lamps();
        dropped
    }

    fn set_lamps(&mut self) {
        let lamps = self.lamps.as_ref();
        (self.settings.low, self.settings.scale) =
            lamps.map_or(([0.0; 4], [0.0; 4]), |lamps| (lamps.low, lamps.scale));
        self.settings.tops_view = lamps.map_or(Mat4::ZERO, |lamps| lamps.tops_view);
    }
}

/// How much of the lamps is done in a frame.
struct Pace {
    /// Whose maps are drawn.
    lamps: usize,
    /// Of all cells: one part in so many.
    parts: u32,
}

/// While somebody plays.
const CALM: Pace = Pace {
    lamps: 1,
    parts: 64,
};
/// Behind a loading screen, which only has to move.
const HURRY: Pace = Pace { lamps: 8, parts: 8 };

/// Lamps whose light is being worked out.
struct Baking {
    result: LampLight,
    maps: wgpu::Texture,
    /// Whether that from above is drawn.
    has_tops: bool,
    cells: Cells,
    settings: wgpu::Buffer,
    group: wgpu::BindGroup,
    /// Whose maps are drawn.
    drawn: usize,
    /// Rows of cells that are finished.
    rows: u32,
}

impl Baking {
    fn new(
        device: &wgpu::Device,
        pipeline: &wgpu::ComputePipeline,
        sampler: &wgpu::Sampler,
        place: &Surroundings,
        all: Vec<PointLight>,
    ) -> Self {
        let limits = device.limits();
        let groups = all.last().map_or(1, |last| group_of(last) as u32 + 1);
        let most_side = limits.max_texture_dimension_3d;
        let (low, cell, count) = cells(place.corners(), &all, most_side / groups);
        let most_lamps = (limits.max_texture_array_layers / 6) as usize;
        let lamps = &all[..all.len().min(most_lamps)];
        let resolution = if lamps.len() > FINE_LAMPS { 128 } else { 256 };
        let maps = depth_maps(device, resolution, lamps.len() as u32 * 6);
        let texture = cells_texture(device, count * UVec3::new(1, 1, groups));
        let view = texture.create_view(&Default::default());
        let first_group = lamps.partition_point(|lamp| group_of(lamp) == 0);
        let cells = Cells {
            low: low.extend(cell).to_array(),
            count: count.extend(lamps.len() as u32).to_array(),
            piece: [0, 0, first_group as u32, groups],
        };
        let settings = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("lamp cells"),
            size: size_of::<Cells>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let numbers: Vec<Lamp> = lamps.iter().map(shader_lamp).collect();
        let numbers = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("still lamps"),
            contents: bytemuck::cast_slice(&numbers),
            usage: wgpu::BufferUsages::STORAGE,
        });
        let all_maps = all_layers(&maps);
        let resources = [
            settings.as_entire_binding(),
            numbers.as_entire_binding(),
            wgpu::BindingResource::TextureView(&all_maps),
            wgpu::BindingResource::Sampler(sampler),
            wgpu::BindingResource::TextureView(&view),
        ];
        let entries: Vec<_> = (0..)
            .zip(resources)
            .map(|(binding, resource)| wgpu::BindGroupEntry { binding, resource })
            .collect();
        let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("still lamps"),
            layout: &pipeline.get_bind_group_layout(0),
            entries: &entries,
        });
        let size = count.as_vec3() * cell;
        let tops = depth_maps(device, TOPS, 1);
        Self {
            result: LampLight {
                view,
                bytes: count.as_u64vec3().element_product() * u64::from(groups) * 8
                    + texture_bytes(&tops),
                tops: flat(&tops, 0),
                tops_view: sun_view(place.corners(), Vec3::NEG_Y, TOPS).0,
                id: place.id(),
                lamps: all,
                low: low.extend(groups as f32).to_array(),
                scale: [1.0 / size.x, 1.0 / size.y, 1.0 / size.z, cell],
            },
            maps,
            has_tops: false,
            cells,
            settings,
            group,
            drawn: 0,
            rows: 0,
        }
    }

    fn is_finished(&self) -> bool {
        self.rows >= self.cells.count[1]
    }

    /// First the maps of all lamps, then the cells.
    fn go_on(
        &mut self,
        device: &wgpu::Device,
        encoder: &mut wgpu::CommandEncoder,
        tools: &Tools<'_>,
        things: &Things,
        pipeline: &wgpu::ComputePipeline,
        pace: Pace,
    ) {
        if !std::mem::replace(&mut self.has_tops, true) {
            let (view, calls) = (self.result.tops_view, things.calls(|_, _| true));
            let target = &self.result.tops;
            let target = Target::empty(target);
            draw(encoder, target, tools, &things.instances, view, &calls);
        }
        let [x, all_rows, z, lamps] = self.cells.count;
        let left = self.drawn..(self.drawn + pace.lamps).min(lamps as usize);
        if !left.is_empty() {
            for i in left.clone() {
                draw_around(encoder, tools, things, &self.maps, i, &self.result.lamps[i]);
            }
            self.drawn = left.end;
            return;
        }
        let rows = all_rows.div_ceil(pace.parts).next_multiple_of(GROUP);
        self.cells.piece[0] = self.rows;
        let now = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("piece of lamp cells"),
            contents: bytemuck::bytes_of(&self.cells),
            usage: wgpu::BufferUsages::COPY_SRC,
        });
        encoder.copy_buffer_to_buffer(&now, 0, &self.settings, 0, now.size());
        let mut pass = encoder.begin_compute_pass(&Default::default());
        pass.set_pipeline(pipeline);
        pass.set_bind_group(0, &self.group, &[]);
        pass.dispatch_workgroups(x.div_ceil(GROUP), rows / GROUP, z.div_ceil(GROUP));
        self.rows += rows;
    }
}

/// One of so many parts with about as many triangles each.
fn part_of(calls: Vec<Call<'_>>, piece: usize, pieces: usize) -> Vec<Call<'_>> {
    let size = |call: &Call| call.mesh.triangles_at(0) * call.instances.len() as u64;
    let all = calls.iter().map(size).sum::<u64>().max(1);
    let mut before = 0;
    let mut found = calls;
    found.retain(|call| {
        let part = before * pieces as u64 / all;
        before += size(call);
        part == piece as u64
    });
    found
}

/// The six maps of a lamp.
fn draw_around(
    encoder: &mut wgpu::CommandEncoder,
    tools: &Tools<'_>,
    things: &Things,
    maps: &wgpu::Texture,
    number: usize,
    lamp: &PointLight,
) {
    let far = lamp.radius.max(lamp.shadow_start * 1.01);
    let projection = rh::proj::directx::perspective(FRAC_PI_2, 1.0, lamp.shadow_start, far);
    for (side, (direction, up)) in SIDES.into_iter().enumerate() {
        let view = projection * rh::view::look_to_mat4(lamp.position, direction, up);
        let seen = Frustum::new(view);
        let calls = things.calls(|middle, radius| {
            let most = far + radius;
            middle.distance_squared(lamp.position) < most * most && seen.touches(middle, radius)
        });
        let layer = flat(maps, (number * 6 + side) as u32);
        let target = Target::empty(&layer);
        draw(encoder, target, tools, &things.instances, view, &calls);
    }
}

fn group_of(lamp: &PointLight) -> usize {
    lamp.still.map_or(0, |still| still.group)
}

fn shader_lamp(lamp: &PointLight) -> Lamp {
    let far = lamp.radius.max(lamp.shadow_start * 1.01);
    Lamp {
        place: lamp.position.extend(1.0 / lamp.radius).to_array(),
        numbers: [
            lamp.size * lamp.size,
            lamp.intensity,
            lamp.shadow_start,
            far,
        ],
    }
}

/// The box around everything that the lamps reach in a place: its lowest corner, the side
/// of a cell, and how many there are along x, z and y.
fn cells((low, high): (Vec3, Vec3), lamps: &[PointLight], most_side: u32) -> (Vec3, f32, UVec3) {
    let reach = |lamp: &PointLight| Vec3::splat(lamp.radius);
    let first = lamps.iter().map(|l| l.position - reach(l));
    let last = lamps.iter().map(|l| l.position + reach(l));
    let first = first.reduce(Vec3::min).map_or(low, |at| at.max(low));
    let last = last.reduce(Vec3::max).map_or(high, |at| at.min(high));
    let size = (last - first).max(Vec3::ONE);
    let mut cell = CELL;
    loop {
        let count = (size / cell).ceil().as_uvec3().max(UVec3::ONE).xzy_order();
        let all = count.as_u64vec3().element_product();
        if all <= MOST_CELLS && count.max_element() <= most_side {
            return (first, cell, count);
        }
        cell *= 1.05;
    }
}

trait Order {
    /// As a picture has it.
    fn xzy_order(self) -> Self;
}

impl Order for UVec3 {
    fn xzy_order(self) -> Self {
        Self::new(self.x, self.z, self.y)
    }
}

/// How the sun sees a whole box; size of a texel and depth in metres.
fn sun_view((low, high): (Vec3, Vec3), direction: Vec3, resolution: u32) -> (Mat4, f32, f32) {
    let up = if direction.y.abs() > 0.99 {
        Vec3::Z
    } else {
        Vec3::Y
    };
    let view = rh::view::look_at_mat4(Vec3::ZERO, direction, up);
    let corners = (0..8).map(|i| {
        let pick = |bit: u32, low: f32, high: f32| if i >> bit & 1 == 0 { low } else { high };
        let corner = Vec3::new(
            pick(0, low.x, high.x),
            pick(1, low.y, high.y),
            pick(2, low.z, high.z),
        );
        view.transform_point3(corner)
    });
    let first = corners.clone().reduce(Vec3::min).unwrap_or_default();
    let last = corners.reduce(Vec3::max).unwrap_or_default();
    // The light looks along -Z.
    let before = ABOVE / direction.y.abs().max(0.1);
    let (near, far) = (-last.z - before, -first.z);
    let projection = rh::proj::directx::orthographic(first.x, last.x, first.y, last.y, near, far);
    let texel = (last - first).truncate().max_element() / resolution as f32;
    (projection * view, texel, far - near)
}

struct Target<'a> {
    view: &'a wgpu::TextureView,
    load: wgpu::LoadOp<f32>,
    times: Option<wgpu::RenderPassTimestampWrites<'a>>,
}

impl<'a> Target<'a> {
    fn empty(view: &'a wgpu::TextureView) -> Self {
        Self {
            view,
            load: wgpu::LoadOp::Clear(1.0),
            times: None,
        }
    }
}

fn draw(
    encoder: &mut wgpu::CommandEncoder,
    target: Target<'_>,
    tools: &Tools<'_>,
    instances: &wgpu::Buffer,
    view: Mat4,
    calls: &[Call<'_>],
) {
    let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
        label: Some("still shadows"),
        depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
            view: target.view,
            depth_ops: Some(wgpu::Operations {
                load: target.load,
                store: wgpu::StoreOp::Store,
            }),
            stencil_ops: None,
        }),
        timestamp_writes: target.times,
        ..Default::default()
    });
    if !calls.is_empty() {
        pass.set_bind_group(0, &(tools.view)(view), &[]);
        (tools.draw)(&mut pass, instances, calls);
    }
}

fn depth_maps(device: &wgpu::Device, resolution: u32, layers: u32) -> wgpu::Texture {
    device.create_texture(&wgpu::TextureDescriptor {
        label: Some("still shadow maps"),
        size: wgpu::Extent3d {
            width: resolution,
            height: resolution,
            depth_or_array_layers: layers,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: DEPTH_FORMAT,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
        view_formats: &[],
    })
}

fn flat(texture: &wgpu::Texture, layer: u32) -> wgpu::TextureView {
    texture.create_view(&wgpu::TextureViewDescriptor {
        dimension: Some(wgpu::TextureViewDimension::D2),
        base_array_layer: layer,
        array_layer_count: Some(1),
        ..Default::default()
    })
}

fn all_layers(texture: &wgpu::Texture) -> wgpu::TextureView {
    texture.create_view(&wgpu::TextureViewDescriptor {
        dimension: Some(wgpu::TextureViewDimension::D2Array),
        ..Default::default()
    })
}

fn cells_texture(device: &wgpu::Device, count: UVec3) -> wgpu::Texture {
    device.create_texture(&wgpu::TextureDescriptor {
        label: Some("light of still lamps"),
        size: wgpu::Extent3d {
            width: count.x,
            height: count.y,
            depth_or_array_layers: count.z,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D3,
        format: FORMAT,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::STORAGE_BINDING,
        view_formats: &[],
    })
}

fn pipeline(device: &wgpu::Device) -> wgpu::ComputePipeline {
    let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some("still lamps"),
        source: wgpu::ShaderSource::Wgsl(include_str!("baked.wgsl").into()),
    });
    device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
        label: Some("still lamps"),
        layout: None,
        module: &shader,
        entry_point: Some("cs_lamps"),
        compilation_options: Default::default(),
        cache: None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(degrees: f32) -> Vec3 {
        let (sin, cos) = (degrees + 40.0).to_radians().sin_cos();
        Vec3::new(cos, -sin, 0.0)
    }

    #[test]
    fn the_map_follows_the_sun_in_pieces() {
        let mut turns = Turns::default();
        assert_eq!(turns.step(at(0.0)), Work::Whole(1));
        assert_eq!(turns.step(at(0.05)), Work::Nothing);
        // As fast as with a day of 20 minutes.
        let (mut drawn, mut most) = (0, 0.0_f32);
        for frame in 0..600 {
            let light = at(frame as f32 * 0.005);
            drawn += u32::from(turns.step(light) != Work::Nothing);
            let shown = turns.drawn[turns.now].unwrap();
            most = most.max(shown.angle_between(light).to_degrees());
            if turns.old > 0.0 {
                assert!(turns.drawn[1 - turns.now].is_some(), "both are seen");
            }
        }
        assert!(drawn > 100 && drawn < 400, "{drawn}");
        assert!(most < 0.5, "{most}");
    }

    #[test]
    fn a_flash_does_not_cost_the_map_of_the_sun() {
        let mut turns = Turns::default();
        turns.step(at(0.0));
        assert_eq!(turns.step(at(70.0)), Work::Whole(0));
        assert_eq!(turns.step(at(70.0)), Work::Nothing);
        assert_eq!(turns.step(at(0.01)), Work::Nothing);
        assert_eq!((turns.now, turns.old), (1, 0.0));
        // In the middle of a piece.
        for _ in 0..3 {
            assert!(matches!(turns.step(at(0.5)), Work::Piece(0, ..)));
        }
        assert_eq!(turns.step(at(70.0)), Work::Whole(0));
        assert_eq!(turns.step(at(0.5)), Work::Nothing);
        assert!(matches!(turns.step(at(0.5)), Work::Piece(0, _, 0)));
    }

    const PLACE: (Vec3, Vec3) = (Vec3::new(-70.0, -2.0, -110.0), Vec3::new(70.0, 15.0, 80.0));

    #[test]
    fn the_sun_sees_the_whole_place() {
        for direction in [
            Vec3::NEG_Y,
            Vec3::new(-0.5, -1.0, -0.6),
            Vec3::new(1.0, -0.15, 0.2),
        ] {
            let (view, texel, _) = sun_view(PLACE, direction.normalize(), 4096);
            assert!(texel < 0.08, "{texel}");
            for at in [PLACE.0, PLACE.1, Vec3::ZERO, PLACE.1 + Vec3::Y * 5.0] {
                let seen = view.project_point3(at);
                assert!(seen.z > 0.0 && seen.z < 1.0001, "{direction} {at}: {seen}");
            }
            for at in [PLACE.0, PLACE.1] {
                let seen = view.project_point3(at).truncate().abs();
                assert!(seen.max_element() < 1.0001, "{direction} {at}: {seen}");
            }
        }
    }

    #[test]
    fn cells_are_only_where_lamps_reach() {
        let lamp = PointLight::lantern(Vec3::new(10.0, 3.0, -20.0));
        let (low, cell, count) = cells(PLACE, &[lamp], 2048);
        assert_eq!((low, cell), (Vec3::new(-2.0, -2.0, -32.0), CELL));
        assert_eq!(count, UVec3::new(60, 60, 43), "x, z, y");
        let far = [Vec3::ZERO, Vec3::splat(4000.0)].map(PointLight::lantern);
        let (_, cell, count) = cells((Vec3::ZERO, Vec3::splat(4000.0)), &far, 2048);
        assert!(cell > CELL && count.as_u64vec3().element_product() <= MOST_CELLS);
    }
}
