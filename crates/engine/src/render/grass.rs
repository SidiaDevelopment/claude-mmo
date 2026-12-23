//! Draws grass: patches of plants that stay on the graphics device. Each frame
//! only decides which patches are in view, how many of their plants to draw and
//! with how many triangles. `grass.wgsl` does the rest.

use std::sync::Arc;

use bytemuck::{Pod, Zeroable};
use glam::{Vec2, Vec3};
use wgpu::util::DeviceExt;

use super::batch::Frustum;
use super::stats::{Memory, PassStats};
use super::targets::{DEPTH_FORMAT, SAMPLES, SCENE_FORMAT};
use crate::grass::{PackedPatch, PackedPlant, Random, GRASS_PUSHERS};
use crate::{Camera, GrassLight, GrassPlant, GrassStyle, GrassView, ModelError, Wind};

/// Quads and the tip of a blade, from close by to far away.
const LEVELS: [u32; 3] = [3, 2, 1];
/// Pixels that the tallest blade must have for the first levels.
const LEVEL_PIXELS: [f32; 2] = [70.0, 28.0];
/// Largest number of blades in a plant.
const MOST_BLADES: u32 = 64;
/// How far above and beside its root a blade can get, as a part of its height.
const REACH: f32 = 1.05;

#[derive(Debug, Clone, Copy, Pod, Zeroable)]
#[repr(C)]
struct BladeVertex {
    /// Side, part of the height, place in the plant.
    at: [f32; 4],
    /// Direction, part of the plant's height, how much it leans.
    blade: [f32; 4],
}

/// See `GrassScene` in the shader.
#[derive(Debug, Clone, Copy, Pod, Zeroable)]
#[repr(C)]
struct SceneSettings {
    wind: [f32; 4],
    gusts: [f32; 4],
    view: [f32; 4],
    pushers: [[f32; 4]; GRASS_PUSHERS],
}

/// See `Patch` in the shader.
#[derive(Debug, Clone, Copy, Pod, Zeroable)]
#[repr(C)]
struct PatchSettings {
    origin: [f32; 4],
    size: [f32; 4],
    form: [f32; 4],
    map: [f32; 4],
    map_z: [f32; 4],
    root: [f32; 4],
    tip: [f32; 4],
    dry: [f32; 4],
    ground: [f32; 4],
    cube_xy: [u32; 4],
    cube_z: [u32; 4],
}

/// A kind of grass on the graphics device; see
/// [`Context::create_grass`](crate::Context::create_grass). Cloning is cheap.
#[derive(Debug, Clone)]
pub struct Grass(Arc<GpuStyle>);

#[derive(Debug)]
struct GpuStyle {
    style: GrassStyle,
    vertices: wgpu::Buffer,
    indices: wgpu::Buffer,
    levels: [Level; 3],
    _memory: Counted,
}

#[derive(Debug, Clone, PartialEq)]
struct Level {
    indices: std::ops::Range<u32>,
    vertices: u64,
}

/// Plants on the graphics device; see
/// [`Context::create_grass_patch`](crate::Context::create_grass_patch). Cloning
/// is cheap and shares the memory, which is freed when the last clone is dropped.
#[derive(Debug, Clone)]
pub struct GrassPatch(Arc<GpuPatch>);

#[derive(Debug)]
struct GpuPatch {
    grass: Grass,
    plants: wgpu::Buffer,
    count: u32,
    low: Vec3,
    high: Vec3,
    /// Of the tallest blade.
    height: f32,
    /// All but what changes from frame to frame.
    settings: PatchSettings,
    _memory: Counted,
}

/// Counts as long as it exists.
#[derive(Debug)]
struct Counted(Arc<Memory>, u64);

impl Counted {
    fn new(memory: &Arc<Memory>, bytes: u64) -> Self {
        memory.add(bytes);
        Self(memory.clone(), bytes)
    }
}

impl Drop for Counted {
    fn drop(&mut self) {
        self.0.remove(self.1);
    }
}

impl GrassPatch {
    /// Plants, not blades.
    pub fn plants(&self) -> u32 {
        self.0.count
    }

    pub fn blades(&self) -> u64 {
        u64::from(self.0.count) * u64::from(self.0.grass.0.style.blades)
    }

    /// Lowest and highest corner of the box around the roots.
    pub fn bounds(&self) -> (Vec3, Vec3) {
        (self.0.low, self.0.high)
    }
}

/// The blades of one plant at all levels of detail.
fn blade_mesh(style: &GrassStyle) -> (Vec<BladeVertex>, Vec<u32>, [Level; 3]) {
    let (mut vertices, mut indices) = (Vec::new(), Vec::new());
    let levels = LEVELS.map(|quads| {
        let (first_index, first_vertex) = (indices.len() as u32, vertices.len());
        // The same blades at every level.
        let mut random = Random(0xD1B5_4A32_D192_ED03);
        for i in 0..style.blades {
            // Evenly over the circle: the golden angle.
            let angle = i as f32 * 2.399_963;
            let place = Vec2::from_angle(angle)
                * style.radius
                * ((i as f32 + 0.5) / style.blades as f32).sqrt();
            // They lean outwards.
            let lean = Vec2::from_angle(angle + (random.part() - 0.5) * 1.5);
            let height = if i == 0 {
                1.0
            } else {
                0.6 + 0.4 * random.part()
            };
            let blade = [lean.x, lean.y, height, style.bend.clamp(0.0, 1.0)];
            let base = vertices.len() as u32;
            for row in 0..quads {
                let t = row as f32 / quads as f32;
                // Narrower towards the tip, slowly at first.
                let side = 1.0 - t * t;
                for side in [-side, side] {
                    vertices.push(BladeVertex {
                        at: [side, t, place.x, place.y],
                        blade,
                    });
                }
            }
            vertices.push(BladeVertex {
                at: [0.0, 1.0, place.x, place.y],
                blade,
            });
            for row in 0..quads {
                let a = base + row * 2;
                indices.extend([a, a + 1, a + 2]);
                if row + 1 < quads {
                    indices.extend([a + 2, a + 1, a + 3]);
                }
            }
        }
        Level {
            indices: first_index..indices.len() as u32,
            vertices: (vertices.len() - first_vertex) as u64,
        }
    });
    (vertices, indices, levels)
}

/// One patch of a frame.
struct Draw {
    patch: GrassPatch,
    density: f32,
}

/// What the game said about the grass of a frame.
#[derive(Default)]
pub(crate) struct GrassList {
    draws: Vec<Draw>,
    pub view: GrassView,
    pub wind: Wind,
    pub pushers: Vec<(Vec3, f32)>,
    /// Seconds since start.
    pub clock: f64,
}

impl GrassList {
    pub fn clear(&mut self) {
        self.draws.clear();
    }

    pub fn add(&mut self, patch: &GrassPatch, density: f32) {
        // Not a number becomes nothing.
        let density = density.clamp(0.0, 1.0).max(0.0);
        if density > 0.0 {
            self.draws.push(Draw {
                patch: patch.clone(),
                density,
            });
        }
    }
}

/// Which part of the plants there is at a distance. The shader calculates the
/// same for each plant.
fn share_at(view: &GrassView, distance: f32) -> f32 {
    (view.full.max(0.0) / distance.max(1e-3)).min(1.0)
}

/// A patch that is in view.
struct Visible<'a> {
    handle: &'a GrassPatch,
    patch: &'a GpuPatch,
    distance: f32,
    density: f32,
    plants: u32,
    level: usize,
}

/// The patches to draw, the closest first: what is behind them is then not
/// shaded.
fn choose<'a>(list: &'a GrassList, camera: &Camera, pixel: f32) -> Vec<Visible<'a>> {
    let mut chosen: Vec<_> = list
        .draws
        .iter()
        .filter_map(|draw| {
            let patch = &*draw.patch.0;
            let closest = camera.position.clamp(patch.low, patch.high);
            let distance = closest.distance(camera.position);
            if distance >= list.view.fade_end {
                return None;
            }
            let share = draw.density * share_at(&list.view, distance);
            let plants = (f64::from(patch.count) * f64::from(share)).ceil() as u32;
            let pixels = patch.height / (distance * pixel).max(1e-6);
            Some(Visible {
                handle: &draw.patch,
                patch,
                distance,
                density: draw.density,
                plants: plants.min(patch.count),
                level: LEVEL_PIXELS.iter().filter(|p| pixels < **p).count(),
            })
        })
        .collect();
    chosen.sort_by(|a, b| a.distance.total_cmp(&b.distance));
    chosen
}

impl Visible<'_> {
    fn touches(&self, frustum: &Frustum) -> bool {
        let up = Vec3::Y * self.patch.height * REACH;
        let radius = self.patch.grass.0.style.radius.max(0.0) + self.patch.height * REACH;
        let (low, high) = (self.patch.low, self.patch.high + up);
        frustum.touches((low + high) * 0.5, (high - low).length() * 0.5 + radius)
    }

    fn settings(&self, pushers: &[(Vec3, f32)]) -> PatchSettings {
        let mut settings = self.patch.settings;
        settings.origin[3] = self.density;
        let reach = self.patch.grass.0.style.radius.max(0.0);
        settings.cube_z[2] = pushers
            .iter()
            .enumerate()
            .fold(0, |mask, (i, (at, radius))| {
                let closest = at.clamp(self.patch.low, self.patch.high) - *at;
                let near = Vec2::new(closest.x, closest.z).length() < radius + reach;
                mask | u32::from(near) << i
            });
        settings
    }
}

/// Which plants a pass draws, as positions in the list of the frame.
#[derive(Default)]
pub(super) struct GrassDraws {
    /// Patch, number of plants, level, offset of the settings.
    calls: Vec<(GrassPatch, u32, usize, u32)>,
}

impl GrassDraws {
    pub fn stats(&self) -> PassStats {
        let mut stats = PassStats::default();
        for (patch, plants, level, _) in &self.calls {
            let level = &patch.0.grass.0.levels[*level];
            stats = stats
                + PassStats {
                    draw_calls: 1,
                    instances: *plants as usize,
                    triangles: level.indices.len() as u64 / 3 * u64::from(*plants),
                    vertices: level.vertices * u64::from(*plants),
                };
        }
        stats
    }
}

/// What the passes of a frame draw.
#[derive(Default)]
pub(super) struct GrassFrame {
    pub seen: GrassDraws,
    pub shadows: GrassDraws,
}

pub(super) struct GrassPass {
    lit: wgpu::RenderPipeline,
    shadows: wgpu::RenderPipeline,
    depth: wgpu::RenderPipeline,
    scene: wgpu::Buffer,
    /// One after the other, each at a multiple of `stride`.
    patches: wgpu::Buffer,
    stride: u32,
    layout: wgpu::BindGroupLayout,
    bind_group: wgpu::BindGroup,
    pub memory: Arc<Memory>,
}

impl GrassPass {
    pub fn new(
        device: &wgpu::Device,
        globals: &wgpu::BindGroupLayout,
        arriving: &wgpu::BindGroupLayout,
        sky: &wgpu::BindGroupLayout,
    ) -> Self {
        let entry = |binding, dynamic, size| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::VERTEX,
            ty: wgpu::BindingType::Buffer {
                ty: wgpu::BufferBindingType::Uniform,
                has_dynamic_offset: dynamic,
                min_binding_size: wgpu::BufferSize::new(size),
            },
            count: None,
        };
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("grass"),
            entries: &[
                entry(0, false, size_of::<SceneSettings>() as u64),
                entry(1, true, size_of::<PatchSettings>() as u64),
            ],
        });
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("grass"),
            source: wgpu::ShaderSource::Wgsl(
                concat!(
                    include_str!("tone.wgsl"),
                    include_str!("common.wgsl"),
                    include_str!("sky.wgsl"),
                    include_str!("shadow.wgsl"),
                    include_str!("lights.wgsl"),
                    include_str!("wind.wgsl"),
                    include_str!("grass.wgsl")
                )
                .into(),
            ),
        });
        let only_shape = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("grass shape"),
            bind_group_layouts: &[Some(globals), Some(&layout)],
            immediate_size: 0,
        });
        let with_light = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("grass"),
            bind_group_layouts: &[Some(globals), Some(&layout), Some(arriving), Some(sky)],
            immediate_size: 0,
        });
        let color_targets = [Some(SCENE_FORMAT.into())];
        let pipeline = |entry, lit: bool| {
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some(entry),
                layout: Some(if lit { &with_light } else { &only_shape }),
                vertex: wgpu::VertexState {
                    module: &shader,
                    entry_point: Some(entry),
                    compilation_options: Default::default(),
                    buffers: &[
                        Some(wgpu::VertexBufferLayout {
                            array_stride: size_of::<BladeVertex>() as u64,
                            step_mode: wgpu::VertexStepMode::Vertex,
                            attributes: &wgpu::vertex_attr_array![0 => Float32x4, 1 => Float32x4],
                        }),
                        Some(wgpu::VertexBufferLayout {
                            array_stride: size_of::<PackedPlant>() as u64,
                            step_mode: wgpu::VertexStepMode::Instance,
                            attributes: &wgpu::vertex_attr_array![
                                2 => Unorm16x4, 3 => Unorm8x4, 4 => Unorm8x4
                            ],
                        }),
                    ],
                },
                // Blades have two sides.
                primitive: Default::default(),
                depth_stencil: Some(wgpu::DepthStencilState {
                    format: DEPTH_FORMAT,
                    depth_write_enabled: Some(true),
                    depth_compare: Some(wgpu::CompareFunction::Less),
                    stencil: Default::default(),
                    bias: Default::default(),
                }),
                multisample: wgpu::MultisampleState {
                    count: if lit { SAMPLES } else { 1 },
                    ..Default::default()
                },
                fragment: lit.then(|| wgpu::FragmentState {
                    module: &shader,
                    entry_point: Some("fs_grass"),
                    compilation_options: Default::default(),
                    targets: &color_targets,
                }),
                multiview_mask: None,
                cache: None,
            })
        };
        let scene = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("grass scene"),
            size: size_of::<SceneSettings>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let stride = (size_of::<PatchSettings>() as u32)
            .next_multiple_of(device.limits().min_uniform_buffer_offset_alignment);
        let patches = patch_buffer(device, u64::from(stride) * 64);
        Self {
            lit: pipeline("vs_grass", true),
            shadows: pipeline("vs_grass_shadow", false),
            depth: pipeline("vs_grass_depth", false),
            bind_group: bind_group(device, &layout, &scene, &patches),
            scene,
            patches,
            stride,
            layout,
            memory: Arc::default(),
        }
    }

    pub fn buffer_bytes(&self) -> u64 {
        self.scene.size() + self.patches.size() + self.memory.bytes()
    }

    /// Decides what to draw and uploads what the shader has to know about it.
    /// `light`: the space that casts shadows, if there are any.
    #[allow(clippy::too_many_arguments)]
    pub fn prepare(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        list: &GrassList,
        camera: &Camera,
        frustum: &Frustum,
        light: Option<&Frustum>,
        height: u32,
    ) -> GrassFrame {
        let mut frame = GrassFrame::default();
        if list.draws.is_empty() {
            return frame;
        }
        let pixel = 2.0 * (camera.fov_y * 0.5).tan() / height.max(1) as f32;
        let light = light.filter(|_| list.view.shadows);
        let mut pushers = list.pushers.clone();
        let distance = |p: &(Vec3, f32)| p.0.distance_squared(camera.position);
        pushers.sort_by(|a, b| distance(a).total_cmp(&distance(b)));
        pushers.truncate(GRASS_PUSHERS);

        let mut bytes = Vec::new();
        for visible in choose(list, camera, pixel) {
            let seen = visible.touches(frustum);
            let casts = light.is_some_and(|light| visible.touches(light));
            if !seen && !casts {
                continue;
            }
            let offset = bytes.len() as u32;
            bytes.extend_from_slice(bytemuck::bytes_of(&visible.settings(&pushers)));
            bytes.resize(offset as usize + self.stride as usize, 0);
            let call = (
                visible.handle.clone(),
                visible.plants,
                visible.level,
                offset,
            );
            if casts {
                frame.shadows.calls.push(call.clone());
            }
            if seen {
                frame.seen.calls.push(call);
            }
        }
        if bytes.is_empty() {
            return frame;
        }
        if bytes.len() as u64 > self.patches.size() {
            self.patches = patch_buffer(device, (bytes.len() as u64).next_power_of_two());
            self.bind_group = bind_group(device, &self.layout, &self.scene, &self.patches);
        }
        queue.write_buffer(&self.patches, 0, &bytes);
        let settings = scene_settings(list, &pushers, pixel);
        queue.write_buffer(&self.scene, 0, bytemuck::bytes_of(&settings));
        frame
    }

    pub fn draw(&self, pass: &mut wgpu::RenderPass<'_>, draws: &GrassDraws) {
        self.draw_with(&self.lit, pass, draws);
    }

    pub fn draw_shadows(&self, pass: &mut wgpu::RenderPass<'_>, draws: &GrassDraws) {
        self.draw_with(&self.shadows, pass, draws);
    }

    pub fn draw_depth(&self, pass: &mut wgpu::RenderPass<'_>, draws: &GrassDraws) {
        self.draw_with(&self.depth, pass, draws);
    }

    fn draw_with(
        &self,
        pipeline: &wgpu::RenderPipeline,
        pass: &mut wgpu::RenderPass<'_>,
        draws: &GrassDraws,
    ) {
        if draws.calls.is_empty() {
            return;
        }
        pass.set_pipeline(pipeline);
        for (patch, plants, level, offset) in &draws.calls {
            let style = &*patch.0.grass.0;
            pass.set_bind_group(1, &self.bind_group, &[*offset]);
            pass.set_vertex_buffer(0, style.vertices.slice(..));
            pass.set_vertex_buffer(1, patch.0.plants.slice(..));
            pass.set_index_buffer(style.indices.slice(..), wgpu::IndexFormat::Uint32);
            pass.draw_indexed(style.levels[*level].indices.clone(), 0, 0..*plants);
        }
    }

    pub fn create_style(
        &self,
        device: &wgpu::Device,
        style: &GrassStyle,
    ) -> Result<Grass, ModelError> {
        if !(1..=MOST_BLADES).contains(&style.blades)
            || !style.radius.is_finite()
            || !style.bend.is_finite()
        {
            return Err(ModelError::InvalidMesh(format!(
                "a plant has 1 to {MOST_BLADES} blades and finite sizes"
            )));
        }
        let (vertices, indices, levels) = blade_mesh(style);
        let buffer = |label, contents, usage| {
            device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some(label),
                contents,
                usage,
            })
        };
        let vertices: &[u8] = bytemuck::cast_slice(&vertices);
        let indices: &[u8] = bytemuck::cast_slice(&indices);
        Ok(Grass(Arc::new(GpuStyle {
            style: style.clone(),
            vertices: buffer("grass blade", vertices, wgpu::BufferUsages::VERTEX),
            indices: buffer("grass blade", indices, wgpu::BufferUsages::INDEX),
            levels,
            _memory: Counted::new(&self.memory, (vertices.len() + indices.len()) as u64),
        })))
    }

    pub fn create_patch(
        &self,
        device: &wgpu::Device,
        grass: &Grass,
        plants: &[GrassPlant],
        light: &GrassLight,
    ) -> Result<GrassPatch, ModelError> {
        let packed = PackedPatch::new(plants)?;
        let bytes: &[u8] = bytemuck::cast_slice(&packed.plants);
        let limit = device.limits().max_buffer_size;
        if bytes.len() as u64 > limit {
            return Err(ModelError::InvalidMesh(format!(
                "a grass patch larger than the graphics device allows ({limit} bytes)"
            )));
        }
        let PackedPatch { origin, size, .. } = packed;
        let (map, map_z) = light.lightmap.map_or(([0.0; 4], [0.0; 4]), |map| {
            // From the corner of the patch: numbers stay small and exact.
            let scale = map.rect.scale;
            let corner = map.at_origin + map.per_x * origin.x + map.per_z * origin.z;
            let corner = map.rect.offset + corner * scale;
            let (x, z) = (map.per_x * scale, map.per_z * scale);
            ([corner.x, corner.y, x.x, x.y], [z.x, z.y, 0.0, 0.0])
        });
        let [a, b, c, d, z, minus_z] = light.cube.map_or([0; 6], |cube| cube.packed());
        let style = &grass.0.style;
        let switch = |on: bool| f32::from(u8::from(on));
        let settings = PatchSettings {
            origin: origin.extend(1.0).to_array(),
            size: size.extend(packed.plants.len() as f32).to_array(),
            form: [
                packed.height,
                packed.width,
                switch(light.lightmap.is_some()),
                switch(light.cube.is_some()),
            ],
            map,
            map_z,
            root: style.root.to_array(),
            tip: style.tip.to_array(),
            dry: style.dry.to_array(),
            ground: style.ground.to_array(),
            cube_xy: [a, b, c, d],
            cube_z: [z, minus_z, 0, 0],
        };
        Ok(GrassPatch(Arc::new(GpuPatch {
            grass: grass.clone(),
            plants: device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some("grass plants"),
                contents: bytes,
                usage: wgpu::BufferUsages::VERTEX,
            }),
            count: packed.plants.len() as u32,
            low: origin,
            high: origin + size,
            height: packed.height,
            settings,
            _memory: Counted::new(&self.memory, bytes.len() as u64),
        })))
    }
}

/// `wind` and `gusts` of [`SceneSettings`], also for meshes with
/// [`Sway`](crate::Sway).
pub(super) fn wind_settings(list: &GrassList) -> [[f32; 4]; 2] {
    let wind = &list.wind;
    let time = wind.time.unwrap_or(list.clock) * f64::from(wind.speed);
    // Only angles go to the shader, so that the wind is as smooth after a week
    // as at the start.
    let angle = |per_second: f64| (time * per_second).rem_euclid(std::f64::consts::TAU) as f32;
    let direction = wind.direction.normalize_or(Vec2::X);
    [
        [
            direction.x,
            direction.y,
            wind.strength.clamp(0.0, 1.0),
            angle(1.3),
        ],
        [angle(1.1), angle(0.23), angle(2.3), 0.0],
    ]
}

fn scene_settings(list: &GrassList, pushers: &[(Vec3, f32)], pixel: f32) -> SceneSettings {
    let view = &list.view;
    let [wind, gusts] = wind_settings(list);
    let mut all = [[0.0; 4]; GRASS_PUSHERS];
    for (slot, (at, radius)) in all.iter_mut().zip(pushers) {
        *slot = at.extend(radius.max(1e-3)).to_array();
    }
    SceneSettings {
        wind,
        gusts,
        view: [
            view.full.max(0.0),
            view.fade_start,
            1.0 / (view.fade_end - view.fade_start).max(0.01),
            pixel,
        ],
        pushers: all,
    }
}

fn patch_buffer(device: &wgpu::Device, size: u64) -> wgpu::Buffer {
    device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("grass patches"),
        size,
        usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    })
}

fn bind_group(
    device: &wgpu::Device,
    layout: &wgpu::BindGroupLayout,
    scene: &wgpu::Buffer,
    patches: &wgpu::Buffer,
) -> wgpu::BindGroup {
    device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("grass"),
        layout,
        entries: &[
            wgpu::BindGroupEntry {
                binding: 0,
                resource: scene.as_entire_binding(),
            },
            wgpu::BindGroupEntry {
                binding: 1,
                resource: wgpu::BindingResource::Buffer(wgpu::BufferBinding {
                    buffer: patches,
                    offset: 0,
                    size: wgpu::BufferSize::new(size_of::<PatchSettings>() as u64),
                }),
            },
        ],
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Color;

    fn device() -> (wgpu::Device, wgpu::Queue) {
        wgpu::Device::noop(&wgpu::DeviceDescriptor::default())
    }

    fn pass(device: &wgpu::Device, queue: &wgpu::Queue) -> super::super::mesh_pass::MeshPass {
        let uploader = super::super::mesh::Uploader::new(device, queue);
        super::super::mesh_pass::MeshPass::new(device, queue, &uploader.textures)
    }

    /// 1000 plants on 8 by 8 metres.
    fn plants(corner: Vec3) -> Vec<GrassPlant> {
        let mut random = Random(7);
        let mut plant = || GrassPlant {
            position: corner + Vec3::new(random.part(), 0.0, random.part()) * 8.0,
            rotation: 0.0,
            slope: glam::Vec2::ZERO,
            height: 0.3,
            width: 0.01,
            tint: Color::WHITE,
            dry: 0.0,
        };
        (0..1000).map(|_| plant()).collect()
    }

    #[test]
    fn a_blade_has_fewer_triangles_far_away() {
        let style = GrassStyle {
            blades: 4,
            radius: 0.1,
            ..GrassStyle::default()
        };
        let (vertices, indices, levels) = blade_mesh(&style);
        let triangles = levels.clone().map(|l| l.indices.len() / 3);
        assert_eq!(triangles, [4 * 5, 4 * 3, 4]);
        assert_eq!(levels.clone().map(|l| l.vertices), [4 * 7, 4 * 5, 4 * 3]);
        assert_eq!(levels[2].indices.end as usize, indices.len());
        assert!(indices.iter().all(|i| (*i as usize) < vertices.len()));
        for v in &vertices {
            assert!(Vec2::new(v.at[2], v.at[3]).length() <= style.radius);
            assert!((0.0..=1.0).contains(&v.at[1]) && v.at[0].abs() <= 1.0);
        }
        // The same blades at every level.
        let first = |level: usize| {
            vertices[levels[..level]
                .iter()
                .map(|l| l.vertices as usize)
                .sum::<usize>()]
        };
        assert_eq!(first(0).blade, first(2).blade);
    }

    #[test]
    fn patches_get_thinner_and_end_with_the_distance() {
        let (device, queue) = device();
        let mut pass = pass(&device, &queue);
        let pass = &mut pass.grass;
        let grass = pass.create_style(&device, &GrassStyle::default()).unwrap();
        let at = |z: f32| {
            let plants = plants(Vec3::new(-4.0, 0.0, z));
            pass.create_patch(&device, &grass, &plants, &GrassLight::default())
                .unwrap()
        };
        let camera = Camera::look_at(Vec3::new(0.0, 1.0, 0.0), Vec3::new(0.0, 0.0, -30.0));
        let mut list = GrassList::default();
        let [near, far, behind, gone] = [-8.0, -38.0, 10.0, -90.0].map(at);
        for patch in [&far, &gone, &behind, &near] {
            list.add(patch, 1.0);
        }
        list.add(&near, 0.0);
        list.add(&near, f32::NAN);
        assert_eq!(list.draws.len(), 4, "nothing is drawn of the last two");

        let chosen = choose(&list, &camera, 0.001);
        let counts: Vec<_> = chosen.iter().map(|v| (v.plants, v.level)).collect();
        // Closest first, and the one beyond the end is missing.
        assert_eq!(counts.len(), 3);
        assert_eq!((counts[0], counts[1].0), ((1000, 0), 1000));
        assert!((380..420).contains(&counts[2].0), "{counts:?}");
        assert_eq!(counts[2].1, 2);

        let frustum = Frustum::new(camera.view_projection(1.5));
        let frame = pass.prepare(&device, &queue, &list, &camera, &frustum, None, 720);
        let stats = frame.seen.stats();
        assert_eq!(stats.draw_calls, 2, "not the one behind the camera");
        assert_eq!(stats.instances, 1000 + counts[2].0 as usize);
        assert!(stats.triangles > 1000 && stats.triangles < 5 * 1400);
        // Shadows are off until asked for.
        let frame = pass.prepare(
            &device,
            &queue,
            &list,
            &camera,
            &frustum,
            Some(&frustum),
            720,
        );
        assert_eq!(frame.shadows.stats(), PassStats::default());
        list.view.shadows = true;
        let frame = pass.prepare(
            &device,
            &queue,
            &list,
            &camera,
            &frustum,
            Some(&frustum),
            720,
        );
        assert_eq!(frame.shadows.stats(), stats);
        list.clear();
        let frame = pass.prepare(&device, &queue, &list, &camera, &frustum, None, 720);
        assert_eq!(frame.seen.stats(), PassStats::default());
    }

    #[test]
    fn only_pushers_that_are_near_count() {
        let (device, queue) = device();
        let pass = pass(&device, &queue).grass;
        let grass = pass.create_style(&device, &GrassStyle::default()).unwrap();
        let light = GrassLight::default();
        let patch = pass.create_patch(&device, &grass, &plants(Vec3::ZERO), &light);
        let mut list = GrassList::default();
        list.add(&patch.unwrap(), 1.0);
        let visible = choose(&list, &Camera::default(), 0.001);
        let pushers = [
            (Vec3::new(-0.5, 0.0, 4.0), 0.7),
            (Vec3::new(-2.0, 0.0, 4.0), 0.7),
            (Vec3::new(4.0, 0.0, 4.0), 0.7),
        ];
        assert_eq!(visible[0].settings(&pushers).cube_z[2], 0b101);
        assert_eq!(pass.memory.count(), 2);
        drop(visible);
        drop((list, grass));
        assert_eq!((pass.memory.count(), pass.memory.bytes()), (0, 0));
    }

    #[test]
    fn the_wind_depends_only_on_the_time() {
        let mut list = GrassList::default();
        let mut angles = |time: Option<f64>, clock| {
            (list.wind.time, list.clock) = (time, clock);
            let s = scene_settings(&list, &[], 0.001);
            [s.wind[3], s.gusts[0], s.gusts[1], s.gusts[2]]
        };
        assert_eq!(angles(Some(5.0), 1.0), angles(None, 5.0));
        // Still moving smoothly after a week.
        let week = 604_800.0;
        let (a, b) = (angles(None, week), angles(None, week + 0.001));
        for (a, b) in a.into_iter().zip(b) {
            assert!((0.0..std::f32::consts::TAU + 0.001).contains(&a));
            assert!(b > a && b - a < 0.01, "{a} {b}");
        }
    }

    #[test]
    fn impossible_styles_are_refused() {
        let (device, queue) = device();
        let pass = pass(&device, &queue).grass;
        for blades in [0, MOST_BLADES + 1] {
            let style = GrassStyle {
                blades,
                ..GrassStyle::default()
            };
            assert!(pass.create_style(&device, &style).is_err());
        }
    }
}
