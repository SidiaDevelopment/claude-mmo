//! Draws the clouds of `plume` over the finished scene. That happens in the pass
//! of the particles ([`particle_pass`](super::particle_pass) owns it and decides
//! what comes when): a cloud counts as one place, where its transform puts it, and
//! is drawn after everything that is farther away than that.
//!
//! Walking through a cloud costs far more than anything else for each pixel, so it
//! is done before that pass, for each cloud into a picture of its own that has half
//! the width and height of the frame and one sample for each pixel. In the pass this
//! picture is only laid over the scene (`plume_join.wgsl`). One picture for all
//! clouds would do if nothing else could lie between them.
//!
//! Only the part of the screen is drawn where the box of the cloud is. The lumps
//! come from the two pictures that the clouds of the sky are made of, made a second
//! time: by [`PlumePass::make_ahead`], or else when the first cloud is drawn.

use bytemuck::{Pod, Zeroable};
use glam::{Mat4, Vec3};

use super::ahead::Ahead;
use super::clouds::make_noise;
use super::gpu_timer::{GpuTimer, Pass};
use super::sky::SkyPass;
use super::stats::texture_bytes;
use super::targets::{reading_scene, Targets, DEPTH_FORMAT, SCENE_FORMAT};
use crate::plume::{PlumeData, PlumeList, PlumeSight, MOST_PLUMES};
use crate::Camera;

/// Metres along the camera's axis.
const DISTANCE_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::R32Float;

#[derive(Clone, Copy, Pod, Zeroable)]
#[repr(C)]
struct Settings {
    near: f32,
    far: f32,
    count: f32,
    unused: f32,
    /// Of the frame, in pixels.
    size: [f32; 2],
    unused_too: [f32; 2],
    plumes: [PlumeData; MOST_PLUMES],
    sights: [PlumeSight; MOST_PLUMES],
}

pub(super) struct PlumePass {
    /// How far the scene is, for each pixel of a picture of half the size.
    distances: wgpu::RenderPipeline,
    distances_layout: wgpu::BindGroupLayout,
    /// The clouds, without and with local lights.
    pipelines: [wgpu::RenderPipeline; 2],
    /// Whether local lights are wanted on what was prepared.
    lamps: bool,
    layout: wgpu::BindGroupLayout,
    /// Lays a cloud over the scene.
    join: wgpu::RenderPipeline,
    join_layout: wgpu::BindGroupLayout,
    sampler: wgpu::Sampler,
    settings: wgpu::Buffer,
    /// `None` before the first cloud.
    noise: Option<[wgpu::Texture; 2]>,
    noise_ahead: Ahead<[wgpu::Texture; 2]>,
    /// `None` before the first cloud.
    halves: Option<Halves>,
    /// Kept between frames to reuse its memory.
    staging: Vec<PlumeData>,
    sights: Vec<PlumeSight>,
    /// How far each is along the camera's axis.
    depths: Vec<f32>,
}

/// The pictures of half the size, for one depth of the scene.
struct Halves {
    /// The depth that they were made for.
    scene: wgpu::TextureView,
    distances: wgpu::Texture,
    distances_view: wgpu::TextureView,
    /// To fill the distances, and to draw the clouds.
    distances_group: wgpu::BindGroup,
    group: wgpu::BindGroup,
    /// One for each cloud, as many as were ever needed at once.
    clouds: Vec<CloudPicture>,
}

struct CloudPicture {
    texture: wgpu::Texture,
    view: wgpu::TextureView,
    /// To lay it over the scene.
    group: wgpu::BindGroup,
}

impl PlumePass {
    /// `samples`: of the scene that the clouds are laid over.
    pub fn new(
        device: &wgpu::Device,
        globals: &wgpu::BindGroupLayout,
        arriving: &wgpu::BindGroupLayout,
        sky: &SkyPass,
        samples: u32,
    ) -> Self {
        let entry = |binding, ty| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty,
            count: None,
        };
        let settings = wgpu::BindGroupLayoutEntry {
            visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
            ..entry(
                0,
                wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Uniform,
                    has_dynamic_offset: false,
                    min_binding_size: None,
                },
            )
        };
        let texture = |sample_type, view_dimension, multisampled| wgpu::BindingType::Texture {
            sample_type,
            view_dimension,
            multisampled,
        };
        use wgpu::TextureViewDimension::{D2, D3};
        let float = |filterable| wgpu::TextureSampleType::Float { filterable };
        let scene_depth = entry(1, texture(wgpu::TextureSampleType::Depth, D2, samples > 1));
        let half = |binding| entry(binding, texture(float(false), D2, false));
        let lumps = |binding| entry(binding, texture(float(true), D3, false));
        let group_layout = |label, entries: &[wgpu::BindGroupLayoutEntry]| {
            device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                label: Some(label),
                entries,
            })
        };
        let distances_layout = group_layout("distances for plumes", &[settings, scene_depth]);
        let layout = group_layout(
            "plumes",
            &[
                settings,
                half(1),
                lumps(2),
                lumps(3),
                entry(
                    4,
                    wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                ),
            ],
        );
        let join_layout =
            group_layout("joining plumes", &[settings, scene_depth, half(2), half(3)]);

        let module = |label, source: std::borrow::Cow<'static, str>| {
            device.create_shader_module(wgpu::ShaderModuleDescriptor {
                label: Some(label),
                source: wgpu::ShaderSource::Wgsl(source),
            })
        };
        let walk = module(
            "plumes",
            concat!(
                include_str!("tone.wgsl"),
                include_str!("common.wgsl"),
                include_str!("sky.wgsl"),
                include_str!("shadow.wgsl"),
                include_str!("lights.wgsl"),
                include_str!("plume_share.wgsl"),
                include_str!("plumes.wgsl")
            )
            .into(),
        );
        let flat = module(
            "joining plumes",
            reading_scene(
                concat!(
                    include_str!("plume_share.wgsl"),
                    include_str!("plume_join.wgsl")
                ),
                samples,
            ),
        );
        // All of them have the four groups of the pass of the particles, whether
        // they use them or not: see `SkyPass::nothing`.
        let pipeline = |label,
                        (module, fragment): (&wgpu::ShaderModule, &str),
                        layout: &wgpu::BindGroupLayout,
                        constants: &[(&str, f64)],
                        target: wgpu::ColorTargetState,
                        in_the_scene: bool| {
            let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some(label),
                bind_group_layouts: &[
                    Some(globals),
                    Some(layout),
                    Some(arriving),
                    Some(sky.layout()),
                ],
                immediate_size: 0,
            });
            let options = wgpu::PipelineCompilationOptions {
                constants,
                ..Default::default()
            };
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some(label),
                layout: Some(&layout),
                vertex: wgpu::VertexState {
                    module,
                    entry_point: Some("vs_plume"),
                    compilation_options: options.clone(),
                    buffers: &[],
                },
                primitive: Default::default(),
                // The shader reads how far the scene is and stops there.
                depth_stencil: in_the_scene.then(|| wgpu::DepthStencilState {
                    format: DEPTH_FORMAT,
                    depth_write_enabled: Some(false),
                    depth_compare: Some(wgpu::CompareFunction::Always),
                    stencil: Default::default(),
                    bias: Default::default(),
                }),
                multisample: wgpu::MultisampleState {
                    count: if in_the_scene { samples } else { 1 },
                    ..Default::default()
                },
                fragment: Some(wgpu::FragmentState {
                    module,
                    entry_point: Some(fragment),
                    compilation_options: options,
                    targets: &[Some(target)],
                }),
                multiview_mask: None,
                cache: None,
            })
        };
        let cloud = |constants: &[(&str, f64)]| {
            // Nothing is there yet that it could be mixed with.
            let target = SCENE_FORMAT.into();
            let shader = (&walk, "fs_plume");
            pipeline("plumes", shader, &layout, constants, target, false)
        };
        Self {
            distances: pipeline(
                "distances for plumes",
                (&flat, "fs_depth"),
                &distances_layout,
                &[],
                DISTANCE_FORMAT.into(),
                false,
            ),
            pipelines: [cloud(&[]), cloud(&[("LAMPS", 1.0)])],
            join: pipeline(
                "joining plumes",
                (&flat, "fs_join"),
                &join_layout,
                &[],
                wgpu::ColorTargetState {
                    blend: Some(wgpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING),
                    ..SCENE_FORMAT.into()
                },
                true,
            ),
            distances_layout,
            layout,
            join_layout,
            lamps: false,
            sampler: device.create_sampler(&wgpu::SamplerDescriptor {
                label: Some("plumes"),
                address_mode_u: wgpu::AddressMode::Repeat,
                address_mode_v: wgpu::AddressMode::Repeat,
                address_mode_w: wgpu::AddressMode::Repeat,
                mag_filter: wgpu::FilterMode::Linear,
                min_filter: wgpu::FilterMode::Linear,
                ..Default::default()
            }),
            settings: device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("plumes"),
                size: size_of::<Settings>() as u64,
                usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            }),
            noise: None,
            noise_ahead: Ahead::default(),
            halves: None,
            staging: Vec::new(),
            sights: Vec::new(),
            depths: Vec::new(),
        }
    }

    /// Makes on a thread what the first cloud needs, so that the frame of the first
    /// blast does not wait for it.
    pub fn make_ahead(&mut self, device: &wgpu::Device, queue: &wgpu::Queue) {
        if self.noise.is_some() {
            return;
        }
        let (device, queue) = (device.clone(), queue.clone());
        self.noise_ahead.begin(move || {
            let label = Some("plumes ahead");
            let mut encoder =
                device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label });
            let noise = make_noise(&device, &mut encoder);
            queue.submit([encoder.finish()]);
            noise
        });
    }

    pub fn buffer_bytes(&self) -> u64 {
        self.settings.size()
    }

    /// How many there are, and their bytes.
    pub fn textures(&self) -> (usize, u64) {
        let noise = self.noise.iter().flatten();
        let halves = self.halves.iter().flat_map(|halves| {
            let clouds = halves.clouds.iter().map(|cloud| &cloud.texture);
            clouds.chain([&halves.distances])
        });
        noise.chain(halves).fold((0, 0), |(count, bytes), texture| {
            (count + 1, bytes + texture_bytes(texture))
        })
    }

    /// Returns how many there are to draw: those that the camera sees.
    pub fn prepare(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        list: &PlumeList,
        camera: &Camera,
        targets: &Targets,
    ) -> usize {
        let size = targets.size();
        list.build(camera, size, &mut self.staging, &mut self.sights);
        self.lamps = list.lamps;
        self.depths.clear();
        if self.staging.is_empty() {
            return 0;
        }
        let forward = (camera.target - camera.position).normalize_or(Vec3::NEG_Z);
        for plume in &self.staging {
            // Where it stands. Two that stand at one place, a cloud and the
            // wall of dust around it, are then drawn in the order asked for.
            let world = Mat4::from_cols_array_2d(&plume.to_world).transform_point3(Vec3::ZERO);
            self.depths.push((world - camera.position).dot(forward));
        }
        let mut settings = Settings {
            near: camera.near,
            far: camera.far,
            count: self.staging.len() as f32,
            unused: 0.0,
            size: [size.0 as f32, size.1 as f32],
            unused_too: [0.0; 2],
            plumes: [PlumeData::zeroed(); MOST_PLUMES],
            sights: [PlumeSight::zeroed(); MOST_PLUMES],
        };
        for (to, from) in settings.plumes.iter_mut().zip(&self.staging) {
            *to = *from;
        }
        for (to, from) in settings.sights.iter_mut().zip(&self.sights) {
            *to = *from;
        }
        queue.write_buffer(&self.settings, 0, bytemuck::bytes_of(&settings));

        let fits = |halves: &Halves| halves.scene == *targets.depth();
        if !self.halves.as_ref().is_some_and(fits) {
            let noise = self.noise.get_or_insert_with(|| {
                let make = || make_noise(device, encoder);
                self.noise_ahead.take_or(make)
            });
            let views = noise.each_ref().map(|t| t.create_view(&Default::default()));
            let distances = half_picture(device, "distances for plumes", size, DISTANCE_FORMAT);
            let distances_view = distances.create_view(&Default::default());
            self.halves = Some(Halves {
                scene: targets.depth().clone(),
                distances_group: bind_group(
                    device,
                    &self.distances_layout,
                    [
                        self.settings.as_entire_binding(),
                        wgpu::BindingResource::TextureView(targets.depth()),
                    ],
                ),
                group: bind_group(
                    device,
                    &self.layout,
                    [
                        self.settings.as_entire_binding(),
                        wgpu::BindingResource::TextureView(&distances_view),
                        wgpu::BindingResource::TextureView(&views[0]),
                        wgpu::BindingResource::TextureView(&views[1]),
                        wgpu::BindingResource::Sampler(&self.sampler),
                    ],
                ),
                distances,
                distances_view,
                clouds: Vec::new(),
            });
        }
        if let Some(halves) = &mut self.halves {
            while halves.clouds.len() < self.staging.len() {
                let texture = half_picture(device, "plume", size, SCENE_FORMAT);
                let view = texture.create_view(&Default::default());
                let group = bind_group(
                    device,
                    &self.join_layout,
                    [
                        self.settings.as_entire_binding(),
                        wgpu::BindingResource::TextureView(targets.depth()),
                        wgpu::BindingResource::TextureView(&halves.distances_view),
                        wgpu::BindingResource::TextureView(&view),
                    ],
                );
                halves.clouds.push(CloudPicture {
                    texture,
                    view,
                    group,
                });
            }
        }
        self.staging.len()
    }

    /// How far each of what was prepared is, in the order it was asked for;
    /// nothing if there is nothing to draw with.
    pub fn depths(&self) -> &[f32] {
        if self.halves.is_some() {
            &self.depths
        } else {
            &[]
        }
    }

    /// Draws the picture of each cloud, once the depth of the scene is complete and
    /// before the pass that [`draw`](Self::draw) is for. `lamps`: there are local
    /// lights.
    pub fn record(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        [globals, arriving]: [&wgpu::BindGroup; 2],
        sky: &SkyPass,
        lamps: bool,
        timer: &GpuTimer,
    ) {
        let Some(halves) = self.halves.as_ref().filter(|_| !self.staging.is_empty()) else {
            return;
        };
        let count = self.staging.len() as u32;
        // The first pass is that of the distances, the last that of the last cloud.
        let (mut begin, mut end) = timer.span(Pass::Plumes);
        let clouds = &self.pipelines[usize::from(lamps && self.lamps)];
        let distances = (
            &halves.distances_view,
            &self.distances,
            &halves.distances_group,
            0..count,
        );
        let clouds = (0..count)
            .zip(&halves.clouds)
            .map(|(i, cloud)| (&cloud.view, clouds, &halves.group, i..i + 1));
        for (view, pipeline, group, plumes) in std::iter::once(distances).chain(clouds) {
            let last = begin.is_none() && plumes.end == count;
            let times = if last { end.take() } else { begin.take() };
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("plumes"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                timestamp_writes: times,
                ..Default::default()
            });
            pass.set_pipeline(pipeline);
            pass.set_bind_group(0, globals, &[]);
            pass.set_bind_group(1, group, &[]);
            pass.set_bind_group(2, arriving, &[]);
            pass.set_bind_group(3, sky.bind_group(), &[]);
            pass.draw(0..6, plumes);
        }
    }

    /// Lays one of what was [recorded](Self::record) over the scene.
    pub fn draw(&self, pass: &mut wgpu::RenderPass<'_>, plume: usize) {
        if plume >= self.staging.len() {
            return;
        }
        let clouds = self.halves.as_ref().map(|halves| &halves.clouds);
        if let Some(cloud) = clouds.and_then(|clouds| clouds.get(plume)) {
            pass.set_pipeline(&self.join);
            pass.set_bind_group(1, &cloud.group, &[]);
            pass.draw(0..6, plume as u32..plume as u32 + 1);
        }
    }
}

/// Half as wide and high as the frame. At an odd size the last pixel reaches beyond
/// it, so that each still stands for two by two.
fn half_size((width, height): (u32, u32)) -> (u32, u32) {
    (width.div_ceil(2).max(1), height.div_ceil(2).max(1))
}

/// `size`: of the frame.
fn half_picture(
    device: &wgpu::Device,
    label: &str,
    size: (u32, u32),
    format: wgpu::TextureFormat,
) -> wgpu::Texture {
    let (width, height) = half_size(size);
    device.create_texture(&wgpu::TextureDescriptor {
        label: Some(label),
        size: wgpu::Extent3d {
            width,
            height,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
        view_formats: &[],
    })
}

/// The resources have the numbers 0, 1, 2 and so on.
fn bind_group<const N: usize>(
    device: &wgpu::Device,
    layout: &wgpu::BindGroupLayout,
    resources: [wgpu::BindingResource<'_>; N],
) -> wgpu::BindGroup {
    let entries: Vec<_> = (0..)
        .zip(resources)
        .map(|(binding, resource)| wgpu::BindGroupEntry { binding, resource })
        .collect();
    device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("plumes"),
        layout,
        entries: &entries,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_settings_are_as_the_shader_reads_them() {
        // Eight numbers, then the clouds: each two matrices and seven times four
        // numbers. Then where each is on the screen: two times four.
        assert_eq!(size_of::<PlumeData>(), 240);
        assert_eq!(size_of::<PlumeSight>(), 32);
        assert_eq!(size_of::<Settings>(), 32 + MOST_PLUMES * (240 + 32));
        assert_eq!(std::mem::offset_of!(Settings, plumes), 32);
        assert_eq!(
            std::mem::offset_of!(Settings, sights),
            32 + MOST_PLUMES * 240
        );
    }

    #[test]
    fn half_a_picture_has_a_pixel_for_every_one_of_the_frame() {
        assert_eq!(half_size((2560, 1440)), (1280, 720));
        assert_eq!(half_size((1281, 721)), (641, 361));
        assert_eq!(half_size((1, 1)), (1, 1));
    }
}
