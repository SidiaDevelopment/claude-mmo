//! Draws the particles over the finished scene, into its multisampled picture:
//! the edges of what stands in front of them stay smooth. The depth of the
//! scene is only read here, by the depth test and by the shader, which fades
//! particles close to something solid.

use bytemuck::{Pod, Zeroable};

use super::batch::Frustum;
use super::gpu_timer::{GpuTimer, Pass};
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
        particles.collect(camera, seen, &mut self.staging);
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

    /// Draws what was prepared; without any, there is no pass.
    pub fn record(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        targets: &Targets,
        [globals, arriving]: [&wgpu::BindGroup; 2],
        sky: &SkyPass,
        lamps: bool,
        timer: &GpuTimer,
    ) {
        let (Some(instances), Some((_, bind_group)), false) =
            (&self.instances, &self.bind_group, self.staging.is_empty())
        else {
            return;
        };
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
            timestamp_writes: timer.writes(Pass::Particles),
            ..Default::default()
        });
        pass.set_pipeline(&self.pipelines[usize::from(lamps)]);
        pass.set_bind_group(0, globals, &[]);
        pass.set_bind_group(1, bind_group, &[]);
        pass.set_bind_group(2, arriving, &[]);
        pass.set_bind_group(3, sky.bind_group(), &[]);
        pass.set_vertex_buffer(0, instances.slice(..));
        pass.draw(0..6, 0..self.staging.len() as u32);
    }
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
