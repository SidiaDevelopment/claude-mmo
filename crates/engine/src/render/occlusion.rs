//! Ambient occlusion in screen space: how much of the sky each pixel sees,
//! judged by the depth of the pixels around it.
//!
//! It is calculated before the scene is drawn, from a depth picture of its
//! own, so that the scene's shader can darken the ambient light only and leave
//! sunlight alone. The depth picture has one sample for each pixel; the scene
//! is multisampled as before.

use bytemuck::{Pod, Zeroable};

use super::gpu_timer::{GpuTimer, Pass};
use super::stats::texture_bytes;
use super::targets::DEPTH_FORMAT;
use crate::{AmbientOcclusion, Camera};

/// How far away things still darken each other, in metres.
const RADIUS: f32 = 1.1;
/// More than 1 exaggerates.
const STRENGTH: f32 = 1.5;
/// Pixels of the frame for one that is calculated, along each side. It is all
/// smoothed afterwards at the full size, along the edges of things. Calculating
/// every pixel takes twice as long and only changes the shade between leaves and
/// in narrow corners a little.
const STEP: u32 = 2;
/// Limits the radius on the screen, as a share of its height: close to the
/// camera the samples would lie too far apart.
const LARGEST_REACH: f32 = 0.16;

const FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::R8Unorm;

#[derive(Clone, Copy, PartialEq, Pod, Zeroable)]
#[repr(C)]
struct Params {
    /// Half the size of the view at a distance of one metre.
    tan: [f32; 2],
    size: [f32; 2],
    near: f32,
    far: f32,
    radius: f32,
    strength: f32,
    largest_reach: f32,
    /// Pixels of the frame for one that is calculated, along each side.
    step: u32,
    /// Directions that are searched, and samples to each side of them.
    slices: u32,
    samples: u32,
}

/// What it is drawn into.
struct Targets {
    size: (u32, u32),
    quality: AmbientOcclusion,
    depth: wgpu::TextureView,
    noisy: wgpu::TextureView,
    result: wgpu::TextureView,
    noisy_input: wgpu::BindGroup,
    smooth_input: wgpu::BindGroup,
    bytes: u64,
}

pub(super) struct Occlusion {
    params: wgpu::Buffer,
    layout: wgpu::BindGroupLayout,
    calculate: wgpu::RenderPipeline,
    smooth: wgpu::RenderPipeline,
    /// `None` while it is off.
    targets: Option<Targets>,
    /// Bound in place of the result while it is off, and of a picture that a
    /// pass writes and therefore must not read.
    nothing: wgpu::TextureView,
}

impl Occlusion {
    pub fn new(device: &wgpu::Device) -> Self {
        let texture = |binding, sample_type| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty: wgpu::BindingType::Texture {
                sample_type,
                view_dimension: wgpu::TextureViewDimension::D2,
                multisampled: false,
            },
            count: None,
        };
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("ambient occlusion"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
                texture(1, wgpu::TextureSampleType::Depth),
                texture(2, wgpu::TextureSampleType::Float { filterable: false }),
            ],
        });
        let shader = device.create_shader_module(wgpu::include_wgsl!("occlusion.wgsl"));
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("ambient occlusion"),
            bind_group_layouts: &[Some(&layout)],
            immediate_size: 0,
        });
        let pipeline = |entry_point| {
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
                    targets: &[Some(FORMAT.into())],
                }),
                multiview_mask: None,
                cache: None,
            })
        };
        Self {
            params: device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("ambient occlusion"),
                size: size_of::<Params>() as u64,
                usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            }),
            calculate: pipeline("fs_occlusion"),
            smooth: pipeline("fs_smooth"),
            layout,
            targets: None,
            nothing: attachment(device, "no ambient occlusion", FORMAT, (1, 1))
                .create_view(&Default::default()),
        }
    }

    /// Creates or frees the textures. Returns whether [`result`](Self::result)
    /// is another one now.
    pub fn prepare(
        &mut self,
        device: &wgpu::Device,
        size: (u32, u32),
        quality: AmbientOcclusion,
    ) -> bool {
        if quality == AmbientOcclusion::Off {
            return self.targets.take().is_some();
        }
        let current = |t: &Targets| (t.size, t.quality) == (size, quality);
        if self.targets.as_ref().is_some_and(current) {
            return false;
        }
        let reduced = (size.0.div_ceil(STEP), size.1.div_ceil(STEP));
        let depth = attachment(device, "depth before the scene", DEPTH_FORMAT, size);
        let noisy = attachment(device, "noisy ambient occlusion", FORMAT, reduced);
        let result = attachment(device, "ambient occlusion", FORMAT, size);
        let bytes = [&depth, &noisy, &result].map(texture_bytes).iter().sum();
        let [depth, noisy, result] =
            [depth, noisy, result].map(|t| t.create_view(&Default::default()));
        let input = |noisy: &wgpu::TextureView| {
            device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("ambient occlusion"),
                layout: &self.layout,
                entries: &[
                    wgpu::BindGroupEntry {
                        binding: 0,
                        resource: self.params.as_entire_binding(),
                    },
                    wgpu::BindGroupEntry {
                        binding: 1,
                        resource: wgpu::BindingResource::TextureView(&depth),
                    },
                    wgpu::BindGroupEntry {
                        binding: 2,
                        resource: wgpu::BindingResource::TextureView(noisy),
                    },
                ],
            })
        };
        self.targets = Some(Targets {
            size,
            quality,
            noisy_input: input(&self.nothing),
            smooth_input: input(&noisy),
            depth,
            noisy,
            result,
            bytes,
        });
        true
    }

    /// How much ambient light arrives at each pixel. Of no use while it is off.
    pub fn result(&self) -> &wgpu::TextureView {
        self.targets.as_ref().map_or(&self.nothing, |t| &t.result)
    }

    /// Where the scene's depth has to be drawn before [`record`](Self::record).
    /// `None` while it is off.
    pub fn depth(&self) -> Option<&wgpu::TextureView> {
        self.targets.as_ref().map(|t| &t.depth)
    }

    /// (number of textures, their bytes)
    pub fn textures(&self) -> (usize, u64) {
        self.targets.as_ref().map_or((0, 0), |t| (3, t.bytes))
    }

    pub fn buffer_bytes(&self) -> u64 {
        self.params.size()
    }

    pub fn record(
        &self,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        camera: &Camera,
        timer: &GpuTimer,
    ) {
        let Some(targets) = &self.targets else {
            return;
        };
        let (width, height) = (targets.size.0 as f32, targets.size.1 as f32);
        let tan = (camera.fov_y * 0.5).tan();
        let (slices, samples) = match targets.quality {
            AmbientOcclusion::High => (2, 4),
            _ => (1, 4),
        };
        let params = Params {
            tan: [tan * width / height, tan],
            size: [width, height],
            near: camera.near,
            far: camera.far,
            radius: RADIUS,
            strength: STRENGTH,
            largest_reach: LARGEST_REACH,
            step: STEP,
            slices,
            samples,
        };
        queue.write_buffer(&self.params, 0, bytemuck::bytes_of(&params));
        for (label, pipeline, input, output) in [
            (
                "ambient occlusion",
                &self.calculate,
                &targets.noisy_input,
                &targets.noisy,
            ),
            (
                "smooth ambient occlusion",
                &self.smooth,
                &targets.smooth_input,
                &targets.result,
            ),
        ] {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some(label),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: output,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::WHITE),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                timestamp_writes: timer.writes(Pass::AmbientOcclusion),
                ..Default::default()
            });
            pass.set_pipeline(pipeline);
            pass.set_bind_group(0, input, &[]);
            pass.draw(0..3, 0..1);
        }
    }
}

fn attachment(
    device: &wgpu::Device,
    label: &str,
    format: wgpu::TextureFormat,
    size: (u32, u32),
) -> wgpu::Texture {
    device.create_texture(&wgpu::TextureDescriptor {
        label: Some(label),
        size: wgpu::Extent3d {
            width: size.0,
            height: size.1,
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn textures_exist_only_while_it_is_on() {
        let (device, _) = wgpu::Device::noop(&wgpu::DeviceDescriptor::default());
        let mut occlusion = Occlusion::new(&device);
        use AmbientOcclusion::{High, Low, Off};
        assert!(!occlusion.prepare(&device, (101, 50), Off));
        assert_eq!(occlusion.textures(), (0, 0));
        assert!(occlusion.prepare(&device, (101, 50), High));
        assert!(!occlusion.prepare(&device, (101, 50), High), "kept");
        assert_eq!(occlusion.textures(), (3, 101 * 50 * 5 + 51 * 25));
        assert!(occlusion.prepare(&device, (101, 50), Low));
        assert_eq!(occlusion.textures(), (3, 101 * 50 * 5 + 51 * 25));
        assert!(occlusion.prepare(&device, (64, 64), Low), "another size");
        assert!(occlusion.prepare(&device, (64, 64), Off));
        assert!(occlusion.depth().is_none());
    }
}
