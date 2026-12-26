//! Draws the particles over the finished scene, into its multisampled picture:
//! the edges of what stands in front of them stay smooth. The depth of the
//! scene is only read here, by the depth test and by the shader, which fades
//! particles close to something solid.
//!
//! The surfaces of [`effect_pass`](super::effect_pass) and the clouds of
//! [`plume_pass`](super::plume_pass) are drawn in the same pass: each of them
//! after the particles that are farther away than its middle, and before those
//! that are closer.

use std::ops::Range;

use bytemuck::{Pod, Zeroable};

use super::batch::Frustum;
use super::effect_pass::EffectPass;
use super::gpu_timer::{GpuTimer, Pass};
use super::plume_pass::PlumePass;
use super::sky::SkyPass;
use super::sprites;
use super::stats::texture_bytes;
use super::targets::{Targets, DEPTH_FORMAT, SAMPLES, SCENE_FORMAT};
use crate::particles::{ParticleInstance, ParticleSystem};
use crate::Camera;

#[derive(Clone, Copy, Pod, Zeroable)]
#[repr(C)]
struct Settings {
    near: f32,
    far: f32,
    pixel: f32,
    unused: f32,
}

pub(super) struct ParticlePass {
    /// Without and with local lights.
    pipelines: [wgpu::RenderPipeline; 2],
    settings: wgpu::Buffer,
    layout: wgpu::BindGroupLayout,
    sampler: wgpu::Sampler,
    sprites: wgpu::Texture,
    /// With the size of the depth picture that it reads.
    bind_group: Option<((u32, u32), wgpu::BindGroup)>,
    /// `None` before the first particle.
    instances: Option<wgpu::Buffer>,
    /// Kept between frames to reuse its memory.
    staging: Vec<ParticleInstance>,
    /// How far each of them is along the camera's axis; the farthest first.
    depths: Vec<f32>,
}

impl ParticlePass {
    pub fn new(
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        globals: &wgpu::BindGroupLayout,
        arriving: &wgpu::BindGroupLayout,
        sky: &SkyPass,
    ) -> Self {
        let entry = |binding, ty| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
            ty,
            count: None,
        };
        let texture = |sample_type, multisampled| wgpu::BindingType::Texture {
            sample_type,
            view_dimension: wgpu::TextureViewDimension::D2,
            multisampled,
        };
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("particles"),
            entries: &[
                entry(
                    0,
                    wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                ),
                entry(1, texture(wgpu::TextureSampleType::Depth, true)),
                entry(
                    2,
                    texture(wgpu::TextureSampleType::Float { filterable: true }, false),
                ),
                entry(
                    3,
                    wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                ),
            ],
        });
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("particles"),
            source: wgpu::ShaderSource::Wgsl(
                concat!(
                    include_str!("tone.wgsl"),
                    include_str!("common.wgsl"),
                    include_str!("sky.wgsl"),
                    include_str!("shadow.wgsl"),
                    include_str!("lights.wgsl"),
                    include_str!("particles.wgsl")
                )
                .into(),
            ),
        });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("particles"),
            bind_group_layouts: &[
                Some(globals),
                Some(&layout),
                Some(arriving),
                Some(sky.layout()),
            ],
            immediate_size: 0,
        });
        let pipeline = |constants: &[(&str, f64)]| {
            let options = wgpu::PipelineCompilationOptions {
                constants,
                ..Default::default()
            };
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some("particles"),
                layout: Some(&pipeline_layout),
                vertex: wgpu::VertexState {
                    module: &shader,
                    entry_point: Some("vs_particle"),
                    compilation_options: options.clone(),
                    buffers: &[Some(wgpu::VertexBufferLayout {
                        array_stride: size_of::<ParticleInstance>() as u64,
                        step_mode: wgpu::VertexStepMode::Instance,
                        attributes: &wgpu::vertex_attr_array![
                            0 => Float32x4, 1 => Float32x4, 2 => Float32x4, 3 => Float32x4
                        ],
                    })],
                },
                primitive: Default::default(),
                depth_stencil: Some(wgpu::DepthStencilState {
                    format: DEPTH_FORMAT,
                    depth_write_enabled: Some(false),
                    depth_compare: Some(wgpu::CompareFunction::Less),
                    stencil: Default::default(),
                    bias: Default::default(),
                }),
                multisample: wgpu::MultisampleState {
                    count: SAMPLES,
                    ..Default::default()
                },
                fragment: Some(wgpu::FragmentState {
                    module: &shader,
                    entry_point: Some("fs_particle"),
                    compilation_options: options.clone(),
                    targets: &[Some(wgpu::ColorTargetState {
                        // The shader decides for each particle whether it hides
                        // (alpha) or only adds (no alpha), so that both kinds can be
                        // drawn in one go and in the right order.
                        blend: Some(wgpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING),
                        ..SCENE_FORMAT.into()
                    })],
                }),
                multiview_mask: None,
                cache: None,
            })
        };
        Self {
            pipelines: [pipeline(&[]), pipeline(&[("LAMPS", 1.0)])],
            settings: device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("particles"),
                size: size_of::<Settings>() as u64,
                usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            }),
            sampler: device.create_sampler(&wgpu::SamplerDescriptor {
                label: Some("sprites"),
                mag_filter: wgpu::FilterMode::Linear,
                min_filter: wgpu::FilterMode::Linear,
                mipmap_filter: wgpu::MipmapFilterMode::Linear,
                ..Default::default()
            }),
            sprites: upload_sprites(device, queue),
            layout,
            bind_group: None,
            instances: None,
            staging: Vec::new(),
            depths: Vec::new(),
        }
    }

    pub fn buffer_bytes(&self) -> u64 {
        self.settings.size() + self.instances.as_ref().map_or(0, wgpu::Buffer::size)
    }

    pub fn texture_bytes(&self) -> u64 {
        texture_bytes(&self.sprites) * 4 / 3
    }

    /// Returns how many there are to draw.
    pub fn prepare(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        particles: &ParticleSystem,
        camera: &Camera,
        frustum: &Frustum,
        targets: &Targets,
    ) -> usize {
        let seen = |center, radius| frustum.touches(center, radius);
        particles.collect(camera, seen, &mut self.staging, &mut self.depths);
        if self.staging.is_empty() {
            return 0;
        }
        let bytes: &[u8] = bytemuck::cast_slice(&self.staging);
        let needed = bytes.len() as u64;
        if self.instances.as_ref().is_none_or(|b| b.size() < needed) {
            self.instances = Some(device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("particle instances"),
                size: needed.next_power_of_two(),
                usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            }));
        }
        if let Some(buffer) = &self.instances {
            queue.write_buffer(buffer, 0, bytes);
        }
        let size = targets.size();
        let settings = Settings {
            near: camera.near,
            far: camera.far,
            pixel: 2.0 * (camera.fov_y * 0.5).tan() / size.1 as f32,
            unused: 0.0,
        };
        queue.write_buffer(&self.settings, 0, bytemuck::bytes_of(&settings));
        // Every other size comes with other targets.
        if self.bind_group.as_ref().is_none_or(|(s, _)| *s != size) {
            let sprites = self.sprites.create_view(&Default::default());
            let bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("particles"),
                layout: &self.layout,
                entries: &[
                    wgpu::BindGroupEntry {
                        binding: 0,
                        resource: self.settings.as_entire_binding(),
                    },
                    wgpu::BindGroupEntry {
                        binding: 1,
                        resource: wgpu::BindingResource::TextureView(targets.depth()),
                    },
                    wgpu::BindGroupEntry {
                        binding: 2,
                        resource: wgpu::BindingResource::TextureView(&sprites),
                    },
                    wgpu::BindGroupEntry {
                        binding: 3,
                        resource: wgpu::BindingResource::Sampler(&self.sampler),
                    },
                ],
            });
            self.bind_group = Some((size, bind_group));
        }
        self.staging.len()
    }

    /// Draws what was prepared, and the surfaces of `effects` and the clouds of
    /// `plumes` in between; without any of them, there is no pass.
    #[allow(clippy::too_many_arguments)]
    pub fn record(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        targets: &Targets,
        [globals, arriving]: [&wgpu::BindGroup; 2],
        sky: &SkyPass,
        lamps: bool,
        (effects, plumes): (&EffectPass, &PlumePass),
        timer: &GpuTimer,
    ) {
        let particles = match (&self.instances, &self.bind_group) {
            (Some(instances), Some((_, group))) if !self.staging.is_empty() => {
                Some((instances, group))
            }
            _ => None,
        };
        let surfaces = effects.draws();
        let clouds = plumes.depths();
        if particles.is_none() && surfaces.is_empty() && clouds.is_empty() {
            return;
        }
        // Measured as one with the copy that some surfaces need.
        let mut times = (None, timer.writes(Pass::Particles));
        if effects.bends() {
            if let Some(both) = times.1.take() {
                let begin = wgpu::RenderPassTimestampWrites {
                    end_of_pass_write_index: None,
                    ..both.clone()
                };
                let end = wgpu::RenderPassTimestampWrites {
                    beginning_of_pass_write_index: None,
                    ..both
                };
                times = (Some(begin), Some(end));
            }
            effects.record_copy(encoder, times.0.take());
        }
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("particles"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: targets.color_msaa(),
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Load,
                    store: wgpu::StoreOp::Store,
                },
            })],
            depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                view: targets.depth(),
                // Read-only: the shader reads it too.
                depth_ops: None,
                stencil_ops: None,
            }),
            timestamp_writes: times.1,
            ..Default::default()
        });
        pass.set_bind_group(0, globals, &[]);
        pass.set_bind_group(2, arriving, &[]);
        pass.set_bind_group(3, sky.bind_group(), &[]);
        effects.draw_bends(&mut pass);
        let depths: Vec<f32> = surfaces.iter().map(|surface| surface.depth).collect();
        let things = together(&depths, clouds);
        let depths: Vec<f32> = things.iter().map(|thing| thing.0).collect();
        for step in in_order(&self.depths, &depths) {
            match (step, particles) {
                (Step::Particles(range), Some((instances, group))) => {
                    pass.set_pipeline(&self.pipelines[usize::from(lamps)]);
                    pass.set_bind_group(1, group, &[]);
                    pass.set_vertex_buffer(0, instances.slice(..));
                    pass.draw(0..6, range.start as u32..range.end as u32);
                }
                (Step::Surfaces(range), _) => {
                    // Surfaces that follow one another are drawn in one go.
                    let mut from = range.start;
                    while from < range.end {
                        match things[from].1 {
                            Thing::Cloud(cloud) => {
                                plumes.draw(&mut pass, cloud, lamps);
                                from += 1;
                            }
                            Thing::Surface(first) => {
                                let rest = &things[from..range.end];
                                let count = rest
                                    .iter()
                                    .take_while(|thing| matches!(thing.1, Thing::Surface(_)))
                                    .count();
                                effects.draw(&mut pass, first..first + count);
                                from += count;
                            }
                        }
                    }
                }
                (Step::Particles(_), None) => {}
            }
        }
    }
}

/// A surface or a cloud, by its number among its kind.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Thing {
    Surface(usize),
    Cloud(usize),
}

/// Surfaces (the farthest first) and clouds (in any order) as one list from far
/// to near, each with how far it is. The surfaces keep their order.
fn together(surfaces: &[f32], clouds: &[f32]) -> Vec<(f32, Thing)> {
    let mut order: Vec<usize> = (0..clouds.len()).collect();
    order.sort_by(|a, b| clouds[*b].total_cmp(&clouds[*a]));
    let mut things = Vec::with_capacity(surfaces.len() + clouds.len());
    let mut next = order.into_iter().peekable();
    for (number, depth) in surfaces.iter().enumerate() {
        while let Some(cloud) = next.next_if(|cloud| clouds[*cloud] > *depth) {
            things.push((clouds[cloud], Thing::Cloud(cloud)));
        }
        things.push((*depth, Thing::Surface(number)));
    }
    things.extend(next.map(|cloud| (clouds[cloud], Thing::Cloud(cloud))));
    things
}

/// What is drawn in one go.
#[derive(Debug, Clone, PartialEq)]
enum Step {
    Particles(Range<usize>),
    Surfaces(Range<usize>),
}

/// Particles and surfaces, each given by how far they are with the farthest
/// first, as one list from far to near: a surface comes after the particles that
/// are farther than it.
fn in_order(particles: &[f32], surfaces: &[f32]) -> Vec<Step> {
    let mut steps = Vec::new();
    let (mut drawn, mut first) = (0, 0);
    for (i, surface) in surfaces.iter().enumerate() {
        let before = drawn + particles[drawn..].partition_point(|depth| depth >= surface);
        if before > drawn {
            if i > first {
                steps.push(Step::Surfaces(first..i));
            }
            steps.push(Step::Particles(drawn..before));
            (drawn, first) = (before, i);
        }
    }
    if surfaces.len() > first {
        steps.push(Step::Surfaces(first..surfaces.len()));
    }
    if particles.len() > drawn {
        steps.push(Step::Particles(drawn..particles.len()));
    }
    steps
}

fn upload_sprites(device: &wgpu::Device, queue: &wgpu::Queue) -> wgpu::Texture {
    let size = |level: u32| wgpu::Extent3d {
        width: (sprites::SIDE * sprites::COLUMNS) >> level,
        height: (sprites::SIDE * sprites::ROWS) >> level,
        depth_or_array_layers: 1,
    };
    let texture = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("sprites"),
        size: size(0),
        mip_level_count: sprites::MIPS,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::R8Unorm,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
    });
    for (level, pixels) in (0..).zip(sprites::atlas()) {
        queue.write_texture(
            wgpu::TexelCopyTextureInfo {
                mip_level: level,
                ..texture.as_image_copy()
            },
            &pixels,
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(size(level).width),
                rows_per_image: None,
            },
            size(level),
        );
    }
    texture
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clouds_take_their_place_among_the_surfaces() {
        use Thing::{Cloud, Surface};
        assert_eq!(together(&[], &[]), []);
        assert_eq!(
            together(&[9.0, 5.0, 1.0], &[3.0, 12.0]),
            [
                (12.0, Cloud(1)),
                (9.0, Surface(0)),
                (5.0, Surface(1)),
                (3.0, Cloud(0)),
                (1.0, Surface(2)),
            ]
        );
        // Equally far: the surface first, so its light is not lost in the smoke.
        assert_eq!(
            together(&[4.0], &[4.0]),
            [(4.0, Surface(0)), (4.0, Cloud(0))]
        );
    }

    #[test]
    fn surfaces_are_drawn_between_the_particles_around_them() {
        use Step::{Particles, Surfaces};
        assert_eq!(in_order(&[], &[]), []);
        assert_eq!(in_order(&[9.0, 5.0, 1.0], &[]), [Particles(0..3)]);
        assert_eq!(in_order(&[], &[4.0, 2.0]), [Surfaces(0..2)]);
        // Far to near: 9, (8), (7), 5, 5, (5), 1, (0.5).
        assert_eq!(
            in_order(&[9.0, 5.0, 5.0, 1.0], &[8.0, 7.0, 5.0, 0.5]),
            [
                Particles(0..1),
                Surfaces(0..2),
                Particles(1..3),
                Surfaces(2..3),
                Particles(3..4),
                Surfaces(3..4),
            ]
        );
        assert_eq!(
            in_order(&[3.0, 2.0], &[9.0]),
            [Surfaces(0..1), Particles(0..2)]
        );
        assert_eq!(
            in_order(&[3.0, 2.0], &[1.0]),
            [Particles(0..2), Surfaces(0..1)]
        );
    }
}
