//! The last passes over the scene, before the UI: bloom, then exposure and tone
//! mapping. The shader (`post.wgsl`) says how.
//!
//! The final pass reads the multisampled picture itself, because the samples of
//! a pixel can only be averaged after the tone mapping. Bloom needs a chain of
//! pictures, each half the size of the one before: the bright light gets
//! smaller step by step and is then added up again on the way back.
//!
//! A scene that is smaller than the frame becomes a picture of its own size, which a
//! last pass (`upscale.wgsl`) makes larger. The UI comes after that.

use bytemuck::{Pod, Zeroable};

use super::gpu_timer::{GpuTimer, Pass};
use super::stats::texture_bytes;
use super::targets::{reading_scene, Targets, FRAME_FORMAT, FRAME_SRGB_FORMAT, SCENE_FORMAT};
use crate::{Atmosphere, Bloom, Effects};

/// Height of the smallest picture of the chain, at least.
const SMALLEST: u32 = 16;
const MOST_LEVELS: u32 = 8;

#[derive(Clone, Copy, PartialEq, Pod, Zeroable)]
#[repr(C)]
struct Settings {
    exposure: f32,
    tone: f32,
    intensity: f32,
    threshold: f32,
    /// For dark tones: how much colour they lose, how blue they get, and what
    /// counts as dark.
    dark: [f32; 4],
    /// Light that fills the picture (`Scene::flash`): its colour and how much.
    flash: [f32; 4],
}

struct Level {
    view: wgpu::TextureView,
    /// To read this one.
    input: wgpu::BindGroup,
}

pub(super) struct Post {
    settings: wgpu::Buffer,
    layout: wgpu::BindGroupLayout,
    sampler: wgpu::Sampler,
    bright: wgpu::RenderPipeline,
    smaller: wgpu::RenderPipeline,
    larger: wgpu::RenderPipeline,
    finish: wgpu::RenderPipeline,
    /// Read in place of a picture of the chain where there is none.
    nothing: wgpu::TextureView,
    /// To read only the scene of the targets with this number.
    scene_input: Option<(u64, wgpu::BindGroup)>,
    /// Empty while there is no bloom.
    chain: Vec<Level>,
    chain_bytes: u64,
    /// Once the scene was smaller than the frame.
    upscale: Option<Upscale>,
}

/// Makes the picture of a smaller scene as large as the frame.
struct Upscale {
    pipeline: wgpu::RenderPipeline,
    /// With the number of the targets that it reads.
    input: Option<(u64, wgpu::BindGroup)>,
}

impl Post {
    /// `samples`: of the scene.
    pub fn new(device: &wgpu::Device, samples: u32) -> Self {
        let entry = |binding, ty| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty,
            count: None,
        };
        let texture = |filterable, multisampled| wgpu::BindingType::Texture {
            sample_type: wgpu::TextureSampleType::Float { filterable },
            view_dimension: wgpu::TextureViewDimension::D2,
            multisampled,
        };
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("post"),
            entries: &[
                entry(
                    0,
                    wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                ),
                entry(1, texture(false, samples > 1)),
                entry(2, texture(true, false)),
                entry(
                    3,
                    wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                ),
            ],
        });
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("post"),
            source: wgpu::ShaderSource::Wgsl(reading_scene(
                concat!(include_str!("tone.wgsl"), include_str!("post.wgsl")),
                samples,
            )),
        });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("post"),
            bind_group_layouts: &[Some(&layout)],
            immediate_size: 0,
        });
        let pipeline = |entry_point, target: wgpu::ColorTargetState| {
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some(entry_point),
                layout: Some(&pipeline_layout),
                vertex: wgpu::VertexState {
                    module: &shader,
                    entry_point: Some("vs_main"),
                    compilation_options: Default::default(),
                    buffers: &[],
                },
                primitive: Default::default(),
                depth_stencil: None,
                multisample: Default::default(),
                fragment: Some(wgpu::FragmentState {
                    module: &shader,
                    entry_point: Some(entry_point),
                    compilation_options: Default::default(),
                    targets: &[Some(target)],
                }),
                multiview_mask: None,
                cache: None,
            })
        };
        // The radius decides how much of the smaller picture replaces the
        // larger one.
        let mixed = wgpu::BlendComponent {
            src_factor: wgpu::BlendFactor::Constant,
            dst_factor: wgpu::BlendFactor::OneMinusConstant,
            operation: wgpu::BlendOperation::Add,
        };
        Self {
            settings: device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("post"),
                size: size_of::<Settings>() as u64,
                usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            }),
            sampler: device.create_sampler(&wgpu::SamplerDescriptor {
                label: Some("post"),
                mag_filter: wgpu::FilterMode::Linear,
                min_filter: wgpu::FilterMode::Linear,
                ..Default::default()
            }),
            bright: pipeline("fs_bright", SCENE_FORMAT.into()),
            smaller: pipeline("fs_smaller", SCENE_FORMAT.into()),
            larger: pipeline(
                "fs_larger",
                wgpu::ColorTargetState {
                    blend: Some(wgpu::BlendState {
                        color: mixed,
                        alpha: mixed,
                    }),
                    ..SCENE_FORMAT.into()
                },
            ),
            finish: pipeline("fs_finish", FRAME_SRGB_FORMAT.into()),
            nothing: picture(device, "no bloom", (1, 1)).create_view(&Default::default()),
            scene_input: None,
            chain: Vec::new(),
            chain_bytes: 0,
            upscale: None,
            layout,
        }
    }

    /// (number of textures, their bytes)
    pub fn textures(&self) -> (usize, u64) {
        (self.chain.len(), self.chain_bytes)
    }

    pub fn buffer_bytes(&self) -> u64 {
        self.settings.size()
    }

    fn input(
        &self,
        device: &wgpu::Device,
        targets: &Targets,
        source: &wgpu::TextureView,
    ) -> wgpu::BindGroup {
        let view = wgpu::BindingResource::TextureView;
        device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("post"),
            layout: &self.layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: self.settings.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: view(targets.color_msaa()),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: view(source),
                },
                wgpu::BindGroupEntry {
                    binding: 3,
                    resource: wgpu::BindingResource::Sampler(&self.sampler),
                },
            ],
        })
    }

    /// Creates or frees what depends on the size and on whether there is bloom.
    fn prepare(&mut self, device: &wgpu::Device, targets: &Targets, bloom: bool) {
        let id = targets.id();
        if self
            .scene_input
            .as_ref()
            .is_none_or(|(known, _)| *known != id)
        {
            self.scene_input = Some((id, self.input(device, targets, &self.nothing)));
            self.chain.clear();
        }
        if !bloom {
            self.chain.clear();
        }
        if bloom && self.chain.is_empty() {
            let textures: Vec<_> = chain_sizes(targets.size())
                .into_iter()
                .map(|size| picture(device, "bloom", size))
                .collect();
            self.chain_bytes = textures.iter().map(texture_bytes).sum();
            self.chain = textures
                .iter()
                .map(|texture| {
                    let view = texture.create_view(&Default::default());
                    Level {
                        input: self.input(device, targets, &view),
                        view,
                    }
                })
                .collect();
        }
        if self.chain.is_empty() {
            self.chain_bytes = 0;
        }
        if let Some((_, small)) = targets.small() {
            let upscale = self.upscale.get_or_insert_with(|| Upscale::new(device));
            upscale.ensure_input(device, id, small, &self.sampler);
        }
    }

    /// Turns the scene into the frame.
    #[allow(clippy::too_many_arguments)]
    pub fn record(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        targets: &Targets,
        (effects, atmosphere): (&Effects, &Atmosphere),
        bloom: Option<Bloom>,
        dark: [f32; 3],
        flash: [f32; 4],
        timer: &GpuTimer,
    ) {
        self.prepare(device, targets, bloom.is_some());
        let settings = Settings {
            // Without tone mapping there is no exposure either.
            exposure: if effects.tone_mapping {
                atmosphere.exposure.max(1e-3)
            } else {
                1.0
            },
            tone: f32::from(u8::from(effects.tone_mapping)),
            intensity: bloom.map_or(0.0, |b| b.intensity),
            threshold: bloom.map_or(0.0, |b| b.threshold),
            dark: [dark[0], dark[1], dark[2], 0.0],
            flash,
        };
        queue.write_buffer(&self.settings, 0, bytemuck::bytes_of(&settings));
        let Some((_, scene_input)) = &self.scene_input else {
            return;
        };

        let mut draw = |label, pipeline, input, output, mix: Option<f32>, timestamps| {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some(label),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: output,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: if mix.is_some() {
                            wgpu::LoadOp::Load
                        } else {
                            wgpu::LoadOp::Clear(wgpu::Color::BLACK)
                        },
                        store: wgpu::StoreOp::Store,
                    },
                })],
                timestamp_writes: timestamps,
                ..Default::default()
            });
            if let Some(mix) = mix {
                let mix = f64::from(mix);
                pass.set_blend_constant(wgpu::Color {
                    r: mix,
                    g: mix,
                    b: mix,
                    a: mix,
                });
            }
            pass.set_pipeline(pipeline);
            pass.set_bind_group(0, input, &[]);
            pass.draw(0..3, 0..1);
        };

        if let (Some(bloom), [first, .., _]) = (bloom, &self.chain[..]) {
            let (begin, end) = timer.span(Pass::Bloom);
            let (view, input) = (&first.view, scene_input);
            draw("bright light", &self.bright, input, view, None, begin);
            for pair in self.chain.windows(2) {
                let (input, view) = (&pair[0].input, &pair[1].view);
                draw("smaller bloom", &self.smaller, input, view, None, None);
            }
            let mut end = end;
            for (i, pair) in self.chain.windows(2).enumerate().rev() {
                let (view, input) = (&pair[0].view, &pair[1].input);
                let last = if i == 0 { end.take() } else { None };
                let mix = Some(bloom.radius);
                draw("larger bloom", &self.larger, input, view, mix, last);
            }
        }
        let input = self.chain.first().map_or(scene_input, |level| &level.input);
        let upscale = self.upscale.as_ref().and_then(|upscale| {
            let (small, _) = targets.small()?;
            Some((small, &upscale.pipeline, &upscale.input.as_ref()?.1))
        });
        let Some((small, pipeline, small_input)) = upscale else {
            let output = targets.frame_srgb_view();
            let timestamps = timer.writes(Pass::Finish);
            draw("finish", &self.finish, input, output, None, timestamps);
            return;
        };
        let (begin, end) = timer.span(Pass::Finish);
        draw("finish", &self.finish, input, small, None, begin);
        let output = targets.frame_view();
        draw("upscale", pipeline, small_input, output, None, end);
    }
}

impl Upscale {
    fn new(device: &wgpu::Device) -> Self {
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("upscale"),
            source: wgpu::ShaderSource::Wgsl(
                concat!(
                    include_str!("cloud_sharp.wgsl"),
                    include_str!("upscale.wgsl")
                )
                .into(),
            ),
        });
        let entry = |binding, ty| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty,
            count: None,
        };
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("upscale"),
            entries: &[
                entry(
                    0,
                    wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                ),
                entry(
                    1,
                    wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                ),
            ],
        });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("upscale"),
            bind_group_layouts: &[Some(&layout)],
            immediate_size: 0,
        });
        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("upscale"),
            layout: Some(&pipeline_layout),
            vertex: wgpu::VertexState {
                module: &shader,
                entry_point: Some("vs_upscale"),
                compilation_options: Default::default(),
                buffers: &[],
            },
            primitive: Default::default(),
            depth_stencil: None,
            multisample: Default::default(),
            fragment: Some(wgpu::FragmentState {
                module: &shader,
                entry_point: Some("fs_upscale"),
                compilation_options: Default::default(),
                targets: &[Some(FRAME_FORMAT.into())],
            }),
            multiview_mask: None,
            cache: None,
        });
        Self {
            pipeline,
            input: None,
        }
    }

    fn ensure_input(
        &mut self,
        device: &wgpu::Device,
        id: u64,
        small: &wgpu::TextureView,
        sampler: &wgpu::Sampler,
    ) {
        if self.input.as_ref().is_some_and(|(known, _)| *known == id) {
            return;
        }
        let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("upscale"),
            layout: &self.pipeline.get_bind_group_layout(0),
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(small),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::Sampler(sampler),
                },
            ],
        });
        self.input = Some((id, group));
    }
}

/// From half the size of the scene downwards; at least two. The number depends
/// on the height, so that the glow is as large on every screen.
fn chain_sizes((width, height): (u32, u32)) -> Vec<(u32, u32)> {
    let levels = (height / SMALLEST).max(1).ilog2().clamp(2, MOST_LEVELS);
    (1..=levels)
        .map(|level| {
            let smaller = |side: u32| side.div_ceil(1 << level).max(1);
            (smaller(width), smaller(height))
        })
        .collect()
}

fn picture(device: &wgpu::Device, label: &str, (width, height): (u32, u32)) -> wgpu::Texture {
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
        format: SCENE_FORMAT,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
        view_formats: &[],
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_glow_is_as_large_on_every_screen() {
        let smallest = |size| *chain_sizes(size).last().unwrap();
        assert_eq!(chain_sizes((1280, 720)).len(), 5);
        assert_eq!(smallest((1280, 720)), (40, 23));
        assert_eq!(smallest((2560, 1440)), (40, 23));
        assert_eq!(chain_sizes((1, 1)), [(1, 1), (1, 1)]);
    }

    /// On a pretend device, which still checks the shaders.
    #[test]
    fn bloom_has_textures_only_while_it_is_on() {
        let (device, queue) = wgpu::Device::noop(&wgpu::DeviceDescriptor::default());
        let mut post = Post::new(&device, 4);
        let timer = GpuTimer::new(&device, &queue);
        let mut record = |targets: &Targets, bloom| {
            let mut encoder = device.create_command_encoder(&Default::default());
            let look = (&Effects::ALL, &Atmosphere::default());
            let dark = [0.5, 0.5, 0.1];
            post.record(
                &device,
                &queue,
                &mut encoder,
                targets,
                look,
                bloom,
                dark,
                [1.0, 0.9, 0.8, 0.5],
                &timer,
            );
            queue.submit([encoder.finish()]);
            post.textures()
        };
        let small = Targets::new(&device, (128, 64));
        assert_eq!(record(&small, None), (0, 0));
        let bloom = Some(Bloom::default());
        assert_eq!(
            record(&small, bloom),
            (2, (64 * 32 + 32 * 16) * 8),
            "half and a quarter"
        );
        let other = Targets::new(&device, (64, 64));
        assert_eq!(record(&other, bloom), (2, (32 * 32 + 16 * 16) * 8));
        assert_eq!(record(&other, None), (0, 0));
        // A smaller scene, which is made larger at the end, and with it the bloom.
        let mut smaller = Targets::new(&device, (128, 64));
        smaller.ensure(&device, (128, 64), 50, 4);
        assert_eq!(record(&smaller, bloom), (2, (32 * 16 + 16 * 8) * 8));
        smaller.ensure(&device, (128, 64), 100, 4);
        assert_eq!(record(&smaller, None), (0, 0));
    }

    /// Its shader has other types then.
    #[test]
    fn a_single_sample_is_enough() {
        let (device, queue) = wgpu::Device::noop(&wgpu::DeviceDescriptor::default());
        let mut post = Post::new(&device, 1);
        let mut targets = Targets::new(&device, (64, 64));
        targets.ensure(&device, (64, 64), 100, 1);
        let mut encoder = device.create_command_encoder(&Default::default());
        post.record(
            &device,
            &queue,
            &mut encoder,
            &targets,
            (&Effects::ALL, &Atmosphere::default()),
            Some(Bloom::default()),
            [0.0; 3],
            [0.0; 4],
            &GpuTimer::new(&device, &queue),
        );
        queue.submit([encoder.finish()]);
        assert_eq!(post.textures().0, 2);
    }
}
