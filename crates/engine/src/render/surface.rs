use std::sync::Arc;

use wgpu::CurrentSurfaceTexture;
use winit::window::Window;

use super::gpu::Gpu;
use super::targets::Targets;
use crate::EngineError;

/// The window's swap chain and the pass that copies the frame into it.
pub(super) struct WindowSurface {
    surface: wgpu::Surface<'static>,
    config: wgpu::SurfaceConfiguration,
    supported: Vec<wgpu::PresentMode>,
    needs_configure: bool,
    minimized: bool,
    enabled: bool,
    pipeline: wgpu::RenderPipeline,
    bind_group_layout: wgpu::BindGroupLayout,
    window: Arc<Window>,
}

impl WindowSurface {
    pub fn new(
        gpu: &Gpu,
        adapter: &wgpu::Adapter,
        surface: wgpu::Surface<'static>,
        window: Arc<Window>,
        vsync: bool,
    ) -> Result<Self, EngineError> {
        let size = window.inner_size();
        let max = gpu.device.limits().max_texture_dimension_2d;
        let mut config = surface
            .get_default_config(adapter, size.width.clamp(1, max), size.height.clamp(1, max))
            .ok_or(EngineError::UnsupportedSurface)?;
        // The frame already holds display-ready (gamma-encoded) values.
        let capabilities = surface.get_capabilities(adapter);
        if let Some(format) = capabilities.formats.iter().find(|f| {
            matches!(
                f,
                wgpu::TextureFormat::Bgra8Unorm | wgpu::TextureFormat::Rgba8Unorm
            )
        }) {
            config.format = *format;
        }
        config.present_mode = present_mode(vsync);

        let bind_group_layout =
            gpu.device
                .create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                    label: Some("present"),
                    entries: &[wgpu::BindGroupLayoutEntry {
                        binding: 0,
                        visibility: wgpu::ShaderStages::FRAGMENT,
                        ty: wgpu::BindingType::Texture {
                            sample_type: wgpu::TextureSampleType::Float { filterable: false },
                            view_dimension: wgpu::TextureViewDimension::D2,
                            multisampled: false,
                        },
                        count: None,
                    }],
                });
        let pipeline = present_pipeline(&gpu.device, &bind_group_layout, config.format);
        Ok(Self {
            surface,
            config,
            supported: capabilities.present_modes,
            needs_configure: true,
            minimized: size.width == 0 || size.height == 0,
            enabled: true,
            pipeline,
            bind_group_layout,
            window,
        })
    }

    pub fn size(&self) -> (u32, u32) {
        (self.config.width, self.config.height)
    }

    pub fn set_enabled(&mut self, enabled: bool) {
        self.enabled = enabled;
    }

    /// Takes effect with the next frame.
    pub fn set_vsync(&mut self, vsync: bool) {
        let mode = present_mode(vsync);
        if mode != self.config.present_mode {
            self.config.present_mode = mode;
            self.needs_configure = true;
        }
    }

    /// How frames really get to the window.
    pub fn present_mode(&self) -> wgpu::PresentMode {
        chosen_mode(self.config.present_mode, &self.supported)
    }

    pub fn resize(&mut self, width: u32, height: u32) {
        self.minimized = width == 0 || height == 0;
        if !self.minimized && (width, height) != self.size() {
            self.config.width = width;
            self.config.height = height;
            self.needs_configure = true;
        }
    }

    /// Shows the frame. `false` means the window cannot be drawn to right now
    /// (never shown, minimized, covered, just resized); that is normal and retried with the
    /// next frame.
    pub fn present(&mut self, gpu: &Gpu, targets: &Targets) -> Result<bool, EngineError> {
        if !self.enabled || self.minimized {
            return Ok(false);
        }
        if self.needs_configure {
            self.surface.configure(&gpu.device, &self.config);
            self.needs_configure = false;
        }
        let texture = match self.surface.get_current_texture() {
            CurrentSurfaceTexture::Success(texture) => texture,
            CurrentSurfaceTexture::Suboptimal(texture) => {
                self.needs_configure = true;
                texture
            }
            CurrentSurfaceTexture::Timeout | CurrentSurfaceTexture::Occluded => return Ok(false),
            CurrentSurfaceTexture::Outdated | CurrentSurfaceTexture::Validation => {
                self.needs_configure = true;
                return Ok(false);
            }
            CurrentSurfaceTexture::Lost => {
                tracing::warn!("window surface lost, recreating it");
                self.surface = gpu.instance.create_surface(self.window.clone())?;
                self.needs_configure = true;
                return Ok(false);
            }
        };

        let view = texture.texture.create_view(&Default::default());
        let bind_group = gpu.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("present"),
            layout: &self.bind_group_layout,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                // An sRGB window encodes on write, so it must read decoded values.
                resource: wgpu::BindingResource::TextureView(if self.config.format.is_srgb() {
                    targets.frame_srgb_view()
                } else {
                    targets.frame_view()
                }),
            }],
        });
        let mut encoder = gpu
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("present"),
            });
        {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("present"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                ..Default::default()
            });
            pass.set_pipeline(&self.pipeline);
            pass.set_bind_group(0, &bind_group, &[]);
            pass.draw(0..3, 0..1);
        }
        gpu.queue.submit([encoder.finish()]);
        self.window.pre_present_notify();
        gpu.queue.present(texture);
        Ok(true)
    }
}

fn present_mode(vsync: bool) -> wgpu::PresentMode {
    if vsync {
        wgpu::PresentMode::AutoVsync
    } else {
        wgpu::PresentMode::AutoNoVsync
    }
}

/// What wgpu makes of the automatic modes; it does not tell.
fn chosen_mode(wanted: wgpu::PresentMode, supported: &[wgpu::PresentMode]) -> wgpu::PresentMode {
    use wgpu::PresentMode::{AutoNoVsync, AutoVsync, Fifo, FifoRelaxed, Immediate, Mailbox};
    let candidates: &[_] = match wanted {
        AutoVsync => &[FifoRelaxed],
        AutoNoVsync => &[Immediate, Mailbox],
        other => return other,
    };
    let found = candidates.iter().find(|mode| supported.contains(mode));
    found.copied().unwrap_or(Fifo)
}

fn present_pipeline(
    device: &wgpu::Device,
    bind_group_layout: &wgpu::BindGroupLayout,
    format: wgpu::TextureFormat,
) -> wgpu::RenderPipeline {
    let shader = device.create_shader_module(wgpu::include_wgsl!("present.wgsl"));
    let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
        label: Some("present"),
        bind_group_layouts: &[Some(bind_group_layout)],
        immediate_size: 0,
    });
    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some("present"),
        layout: Some(&layout),
        vertex: wgpu::VertexState {
            module: &shader,
            entry_point: Some("vs_main"),
            compilation_options: Default::default(),
            buffers: &[],
        },
        primitive: wgpu::PrimitiveState::default(),
        depth_stencil: None,
        multisample: wgpu::MultisampleState::default(),
        fragment: Some(wgpu::FragmentState {
            module: &shader,
            entry_point: Some("fs_main"),
            compilation_options: Default::default(),
            targets: &[Some(format.into())],
        }),
        multiview_mask: None,
        cache: None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use wgpu::PresentMode::{Fifo, FifoRelaxed, Immediate, Mailbox};

    #[test]
    fn vsync_can_only_be_off_if_the_device_can_do_it() {
        let chosen = |vsync, supported: &[_]| chosen_mode(present_mode(vsync), supported);
        assert_eq!(chosen(true, &[Fifo, FifoRelaxed, Immediate]), FifoRelaxed);
        assert_eq!(chosen(true, &[Mailbox, Fifo]), Fifo);
        assert_eq!(chosen(false, &[Fifo, Mailbox, Immediate]), Immediate);
        assert_eq!(chosen(false, &[Fifo, Mailbox]), Mailbox);
        assert_eq!(chosen(false, &[Fifo]), Fifo);
    }
}
