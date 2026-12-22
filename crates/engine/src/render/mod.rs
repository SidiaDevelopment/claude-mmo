//! The renderer. One frame is a fixed list of passes, all recorded in
//! [`Renderer::render`]:
//!
//! 1. scene ([`mesh_pass`]): lit meshes, multisampled, resolved into the frame
//! 2. UI (egui): drawn on top of the frame
//! 3. optional read-back of the frame for screenshots ([`capture`])
//! 4. present ([`surface`]): copies the frame to the window
//!
//! The frame is an ordinary texture, not the window's own image. That is why a
//! screenshot does not depend on the window being visible, focused or even
//! drawable. New passes (shadows, other vertex formats) get their own module
//! and are recorded next to the existing ones.

mod capture;
mod gpu;
mod mesh;
mod mesh_pass;
mod surface;
mod targets;

use std::sync::Arc;

use egui_wgpu::ScreenDescriptor;
use winit::window::Window;

pub(crate) use capture::ScreenshotDone;
pub use mesh::Mesh;
pub(crate) use mesh_pass::DrawItem;

use crate::{Camera, Color, EngineError, Light, MeshData, ModelError};
use capture::Capturer;
use gpu::Gpu;
use mesh_pass::MeshPass;
use surface::WindowSurface;
use targets::Targets;

/// Everything the scene pass needs to draw one frame.
pub(crate) struct Scene {
    pub camera: Camera,
    pub light: Light,
    pub sky: Color,
    pub draws: Vec<DrawItem>,
}

/// Tessellated egui output for one frame.
pub(crate) struct UiFrame {
    pub primitives: Vec<egui::ClippedPrimitive>,
    pub textures: egui::TexturesDelta,
    pub pixels_per_point: f32,
}

pub(crate) struct Renderer {
    // Field order is drop order: the surface goes before the device.
    surface: WindowSurface,
    targets: Targets,
    mesh_pass: MeshPass,
    egui: egui_wgpu::Renderer,
    capturer: Capturer,
    gpu: Gpu,
}

impl Renderer {
    pub fn new(window: Arc<Window>, vsync: bool) -> Result<Self, EngineError> {
        let (gpu, surface) = Gpu::new(window, vsync)?;
        let targets = Targets::new(&gpu.device, surface.size());
        let mesh_pass = MeshPass::new(&gpu.device);
        let egui = egui_wgpu::Renderer::new(
            &gpu.device,
            targets::FRAME_FORMAT,
            egui_wgpu::RendererOptions::default(),
        );
        Ok(Self {
            surface,
            targets,
            mesh_pass,
            egui,
            capturer: Capturer::default(),
            gpu,
        })
    }

    /// Size of the rendered frame in pixels. Keeps the last usable size while
    /// the window is minimized.
    pub fn frame_size(&self) -> (u32, u32) {
        self.surface.size()
    }

    /// Call with every new window size; zero (minimized) pauses presenting.
    pub fn resize(&mut self, width: u32, height: u32) {
        let max = self.gpu.device.limits().max_texture_dimension_2d;
        self.surface.resize(width.min(max), height.min(max));
    }

    pub fn max_texture_side(&self) -> usize {
        self.gpu.device.limits().max_texture_dimension_2d as usize
    }

    pub fn create_mesh(&self, data: &MeshData) -> Result<Mesh, ModelError> {
        Mesh::upload(&self.gpu.device, data)
    }

    /// Draws a frame and shows it if the window can be drawn to. Returns
    /// whether it was shown (and therefore paced by vsync).
    pub fn render(
        &mut self,
        scene: &Scene,
        mut ui: UiFrame,
        screenshots: Vec<std::path::PathBuf>,
    ) -> Result<bool, EngineError> {
        if let Some(reason) = self.gpu.lost_reason() {
            ui.textures.clear();
            return Err(EngineError::DeviceLost(reason));
        }
        let Gpu { device, queue, .. } = &self.gpu;
        let size = self.surface.size();
        self.targets.ensure_size(device, size);

        let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
            label: Some("frame"),
        });
        self.mesh_pass
            .record(device, queue, &mut encoder, &self.targets, scene);

        for (id, delta) in &ui.textures.set {
            for delta in delta {
                self.egui.update_texture(device, queue, *id, delta);
            }
        }
        let screen = ScreenDescriptor {
            size_in_pixels: [size.0, size.1],
            pixels_per_point: ui.pixels_per_point,
        };
        let mut commands =
            self.egui
                .update_buffers(device, queue, &mut encoder, &ui.primitives, &screen);
        {
            let mut pass = encoder
                .begin_render_pass(&wgpu::RenderPassDescriptor {
                    label: Some("ui"),
                    color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                        view: self.targets.frame_view(),
                        depth_slice: None,
                        resolve_target: None,
                        ops: wgpu::Operations {
                            load: wgpu::LoadOp::Load,
                            store: wgpu::StoreOp::Store,
                        },
                    })],
                    ..Default::default()
                })
                .forget_lifetime();
            self.egui.render(&mut pass, &ui.primitives, &screen);
        }
        let capture = (!screenshots.is_empty())
            .then(|| capture::copy_frame(device, &mut encoder, self.targets.frame(), screenshots));

        commands.push(encoder.finish());
        queue.submit(commands);
        if let Some(capture) = capture {
            self.capturer.begin(capture);
        }
        for id in &ui.textures.free {
            self.egui.free_texture(id);
        }
        // egui asserts in debug builds that the changes were not forgotten.
        ui.textures.clear();

        self.surface.present(&self.gpu, &self.targets)
    }

    /// Screenshots finished since the last call. Never blocks.
    pub fn finished_screenshots(&mut self) -> Vec<ScreenshotDone> {
        self.capturer.poll(&self.gpu.device)
    }

    pub fn screenshots_pending(&self) -> bool {
        self.capturer.pending()
    }
}
