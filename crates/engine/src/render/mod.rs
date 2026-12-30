//! The renderer. One frame is a fixed list of passes, all recorded in
//! [`Renderer::render`]:
//!
//! 1. shadows ([`mesh_pass`]): depth of the scene as seen from the light, into
//!    the shadow map ([`shadow`])
//!    Then those of local lights ([`local_shadow`]), as far as something has
//!    changed; which lights reach what is in [`lights`]
//!    If the scene has [`Surroundings`], what ambient light needs to know of them
//!    is calculated before that, once and when the sun has moved
//!    ([`surroundings`])
//! 2. ambient occlusion ([`occlusion`]): the scene's depth, and from that how
//!    much of the sky each pixel sees
//! 3. scene ([`mesh_pass`]): lit meshes and the sky, multisampled,
//!    as linear light that can be brighter than white. Fog happens in the same
//!    shader. Grass ([`grass`]) is drawn here too. A calculated sky ([`sky`])
//!    prepares its light before that.
//!    After it, water ([`water`]) in a pass of its own, which reads a copy of
//!    the finished scene. It is left out while all water is behind something
//!    ([`water_seen`])
//! 4. particles ([`particle_pass`]), surfaces of light ([`effect_pass`]) and
//!    clouds of smoke ([`plume_pass`]): blended over that, if there are any. The
//!    clouds are drawn before that at half the size
//! 5. bloom, exposure and tone mapping ([`post`]): the frame. The tone mapping
//!    comes before the samples of a pixel are averaged; that keeps edges
//!    against a bright background smooth. A scene that is smaller than the frame
//!    is made larger here
//! 6. UI (egui): drawn on top of the frame
//! 7. optional read-back of the frame for screenshots ([`capture`])
//! 8. present ([`surface`]): copies the frame to the window
//!
//! What to draw is collected in a [`DrawList`] ([`batch`]).
//!
//! The frame is an ordinary texture, not the window's own image. That is why a
//! screenshot does not depend on the window being visible, focused or even
//! drawable.

mod ahead;
mod baked;
mod batch;
mod capture;
mod clouds;
mod detail;
mod effect_pass;
mod effect_picture;
mod foam_pattern;
mod gpu;
mod gpu_timer;
mod grass;
mod lights;
mod local_shadow;
mod mesh;
mod mesh_pass;
mod occlusion;
mod particle_pass;
mod plume_pass;
mod post;
mod rain;
mod shadow;
mod sky;
mod sprites;
mod stats;
mod surface;
mod surroundings;
mod targets;
mod texture;
mod water;
mod water_light;
mod water_pattern;
mod water_seen;

use std::collections::HashMap;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::Arc;

use egui_wgpu::ScreenDescriptor;
use winit::window::Window;

pub(crate) use batch::{DrawList, Frustum};
pub use capture::FilmFrame;
pub(crate) use capture::ScreenshotDone;
pub use effect_picture::EffectPicture;
pub use gpu::GraphicsInterface;
pub(crate) use grass::GrassList;
pub use grass::{Grass, GrassPatch};
pub use mesh::{AnimatedModel, Mesh, Uploads};
pub use stats::{CpuTimes, GpuTimes, GpuTiming, PartTimes, PassStats, PostTimes, RenderStats};
pub(crate) use texture::decode_ahead;

use crate::animation::AnimatedModelData;
use crate::effects::EffectList;
use crate::lights::LightSystem;
use crate::particles::ParticleSystem;
use crate::plume::PlumeList;
use crate::post::PostSettings;
use crate::water::Contacts;
use crate::{
    Atmosphere, Camera, Cloudscape, Color, Effects, EngineError, GrassPlant, GrassStyle, Light,
    LightLevels, Lighting, LocalLightStats, MeshData, ModelError, Night, ShadowQuality, Sky,
    Surroundings, SurroundingsStats, Water, WaterQuality, Weather,
};
use capture::Capturer;
use gpu::Gpu;
use gpu_timer::{GpuTimer, Pass};
use mesh::Uploader;
use mesh_pass::MeshPass;
use post::Post;
use surface::WindowSurface;
use targets::Targets;

/// See [`Renderer::is_behind`].
const MOST_UNFINISHED: u32 = 3;

/// Everything the scene pass needs to draw one frame.
pub(crate) struct Scene {
    pub camera: Camera,
    pub light: Light,
    pub sky: Color,
    /// Instead of the plain colour.
    pub calculated_sky: Option<Sky>,
    pub night: Option<Night>,
    pub cloudscape: Option<Cloudscape>,
    pub atmosphere: Atmosphere,
    pub effects: Effects,
    pub surroundings: Option<Surroundings>,
    pub lighting: Lighting,
    pub levels: LightLevels,
    pub draws: DrawList,
    pub grass: GrassList,
    pub shadows: bool,
    pub shadow_radius: f32,
    pub shadow_quality: ShadowQuality,
    /// Colours the cascades.
    pub show_cascades: bool,
    /// See `Context::set_levels_of_detail`.
    pub levels_of_detail: bool,
    /// See `Context::force_level_of_detail`.
    pub forced_level: Option<u32>,
    pub post: PostSettings,
    pub particles: ParticleSystem,
    /// The surfaces and ribbons of this frame; see `effects`.
    pub surfaces: EffectList,
    /// The clouds of smoke of this frame; see `plume`.
    pub plumes: PlumeList,
    pub lights: LightSystem,
    /// How much of the light of sun, moon and sky an effect takes away in this
    /// frame, 0 to 1; see `Context::dim_scene`.
    pub dim: f32,
    /// Light that fills the whole picture in this frame: red, green and blue
    /// of it as linear light, and how much of it, 0 to 1; see
    /// `Context::flash_scene`.
    pub flash: [f32; 4],
    pub water: Option<Water>,
    pub weather: Weather,
    /// Corners of triangles that hide the water behind them.
    pub lids: Vec<[f32; 3]>,
    /// Where waves hit something.
    pub contacts: Contacts,
    /// Nobody sees this frame; see `Context::prepare_unseen`.
    pub unseen: bool,
    /// The clouds do not go on from those of the last frame.
    pub fresh_clouds: bool,
}

/// What the final pass does to dark tones. Only a calculated sky has a night.
fn dark_tones(scene: &Scene) -> [f32; 3] {
    let night = scene.night.filter(|_| scene.calculated_sky.is_some());
    let mut dark = night.map_or(0.0, |n| n.dark());
    if scene.calculated_sky.is_some() {
        // Also under the clouds of a storm.
        dark = dark.max(crate::weather::part(scene.weather.gloom));
    }
    scene.post.night.when(dark)
}

/// The window and the graphics device behind it.
#[derive(Debug, Clone, PartialEq)]
pub struct DisplayInfo {
    /// Of the drawn frame, in pixels.
    pub size: (u32, u32),
    /// Whether the previous frame got to the window. Not while it is hidden,
    /// minimized or covered.
    pub presented: bool,
    /// Whether frames wait for the monitor. Can differ from what was asked
    /// for with [`Context::set_vsync`](crate::Context::set_vsync) if the
    /// graphics device cannot do that.
    pub vsync: bool,
    /// The graphics interface's name for it, such as `Fifo` or `Immediate`.
    pub present_mode: String,
    /// Of the monitor the window is on, in Hz, if the system tells.
    pub refresh_rate: Option<f32>,
    pub adapter: String,
    /// The graphics interface in use: `Vulkan`, `Dx12`.
    pub backend: String,
    /// Value of the environment variable `WGPU_BACKEND`, if it is set. It wins
    /// over [`AppConfig::graphics_interface`](crate::AppConfig::graphics_interface).
    pub backend_override: Option<String>,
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
    post: Post,
    egui: egui_wgpu::Renderer,
    capturer: Capturer,
    stats: RenderStats,
    detailed: bool,
    /// Of each side of the frame, for the scene.
    scale_percent: u32,
    /// For each pixel of the scene, as the device can do it.
    samples: u32,
    timer: GpuTimer,
    uploader: Arc<Uploader>,
    /// Bytes of each texture of the UI.
    ui_textures: HashMap<egui::TextureId, u64>,
    presented: bool,
    /// Frames that the graphics device has not finished.
    unfinished: Arc<AtomicU32>,
    gpu: Gpu,
}

impl Renderer {
    pub fn new(
        window: Arc<Window>,
        vsync: bool,
        interface: GraphicsInterface,
    ) -> Result<Self, EngineError> {
        let (gpu, surface) = Gpu::new(window, vsync, interface)?;
        let targets = Targets::new(&gpu.device, surface.size());
        let uploader = Arc::new(Uploader::new(&gpu.device, &gpu.queue));
        let mesh_pass = MeshPass::new(&gpu.device, &gpu.queue, &uploader.textures);
        let post = Post::new(&gpu.device, targets.samples());
        let egui = egui_wgpu::Renderer::new(
            &gpu.device,
            targets::FRAME_FORMAT,
            egui_wgpu::RendererOptions::default(),
        );
        let timer = GpuTimer::new(&gpu.device, &gpu.queue);
        Ok(Self {
            surface,
            targets,
            mesh_pass,
            post,
            egui,
            capturer: Capturer::default(),
            stats: RenderStats::default(),
            detailed: false,
            scale_percent: 100,
            samples: targets::SAMPLES,
            timer,
            uploader,
            ui_textures: HashMap::new(),
            presented: false,
            unfinished: Arc::default(),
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

    /// `false`: frames are drawn, and can be captured, but not copied to the
    /// window. For a window that is never shown.
    pub fn set_presenting(&mut self, presenting: bool) {
        self.surface.set_enabled(presenting);
    }

    pub fn set_vsync(&mut self, vsync: bool) {
        self.surface.set_vsync(vsync);
    }

    pub fn max_texture_side(&self) -> usize {
        self.gpu.device.limits().max_texture_dimension_2d as usize
    }

    pub fn create_mesh(&self, data: &MeshData) -> Result<Mesh, ModelError> {
        Mesh::upload(&self.uploader, data, None)
    }

    pub fn create_animated_model(
        &self,
        data: &AnimatedModelData,
    ) -> Result<AnimatedModel, ModelError> {
        AnimatedModel::upload(&self.uploader, data)
    }

    pub fn uploads(&self) -> Uploads {
        Uploads::new(self.uploader.clone(), self.mesh_pass.grass.memory.clone())
    }

    /// The size of the scene, in percent of each side of the frame.
    pub fn set_scale(&mut self, percent: u32) {
        self.scale_percent = percent;
    }

    /// Takes the next number that the device can do. What depends on it is made anew
    /// when it is next needed.
    pub fn set_samples(&mut self, wanted: u32) {
        self.samples = self.gpu.samples(wanted);
    }

    pub fn samples(&self) -> u32 {
        self.samples
    }

    fn apply_samples(&mut self) {
        if self.mesh_pass.samples() != self.samples {
            let (Gpu { device, queue, .. }, samples) = (&self.gpu, self.samples);
            self.mesh_pass
                .set_samples(device, queue, &self.uploader.textures, samples);
            self.post = Post::new(device, samples);
        }
    }

    /// Makes on threads what skies, water, rain and clouds of smoke need when they are
    /// first drawn.
    pub fn make_ahead(&mut self, water: WaterQuality) {
        self.apply_samples();
        let Gpu { device, queue, .. } = &self.gpu;
        self.mesh_pass.make_ahead(device, queue, water);
    }

    pub fn create_grass(&self, style: &GrassStyle) -> Result<Grass, ModelError> {
        self.mesh_pass.grass.create_style(&self.gpu.device, style)
    }

    pub fn create_grass_patch(
        &self,
        grass: &Grass,
        plants: &[GrassPlant],
    ) -> Result<GrassPatch, ModelError> {
        let pass = &self.mesh_pass.grass;
        pass.create_patch(&self.gpu.device, grass, plants)
    }

    /// `rgba`: four bytes for each pixel, rows from the top.
    pub fn create_effect_picture(
        &self,
        size: (u32, u32),
        rgba: &[u8],
    ) -> Result<EffectPicture, ModelError> {
        // Made in the run, so there is nothing to keep of it.
        let how = crate::import::TextureImport {
            compress: false,
            ..Default::default()
        };
        self.upload_effect_picture(size, rgba, (how, None))
    }

    fn upload_effect_picture(
        &self,
        size: (u32, u32),
        rgba: &[u8],
        how: (crate::import::TextureImport, Option<&std::path::Path>),
    ) -> Result<EffectPicture, ModelError> {
        let memory = &self.uploader.textures.memory;
        EffectPicture::upload(&self.gpu.device, &self.gpu.queue, memory, size, rgba, how)
    }

    pub fn load_effect_picture(&self, path: &std::path::Path) -> Result<EffectPicture, ModelError> {
        let (size, rgba) = effect_picture::read_png(path)?;
        let how = crate::import::texture(path);
        let (size, rgba) = crate::import::shrink(size, &rgba, how.max_size);
        self.upload_effect_picture(size, &rgba, (how, Some(path)))
    }

    pub fn set_texture_skip(&mut self, levels: u32) {
        self.uploader.textures.set_skip(levels);
    }

    pub fn stats(&self) -> RenderStats {
        self.stats
    }

    pub fn surroundings_stats(&self) -> SurroundingsStats {
        self.mesh_pass.surroundings.stats()
    }

    pub fn light_stats(&self) -> LocalLightStats {
        self.mesh_pass.light_stats
    }

    pub fn cloud_time(&self) -> std::time::Duration {
        self.timer.parts().clouds
    }

    pub fn water_time(&self) -> std::time::Duration {
        self.timer.parts().water
    }

    pub fn part_times(&self) -> PartTimes {
        self.timer.parts()
    }

    pub fn post_times(&self) -> PostTimes {
        self.timer.post_times()
    }

    /// Also measures the time on the graphics device and what else takes more
    /// than adding up.
    pub fn set_detailed_stats(&mut self, detailed: bool) {
        self.detailed = detailed;
        self.timer.set_on(detailed);
    }

    pub fn display_info(&self, refresh_rate: Option<f32>) -> DisplayInfo {
        use wgpu::PresentMode::{Immediate, Mailbox};
        let mode = self.surface.present_mode();
        DisplayInfo {
            size: self.surface.size(),
            presented: self.presented,
            vsync: !matches!(mode, Immediate | Mailbox),
            present_mode: format!("{mode:?}"),
            refresh_rate,
            adapter: self.gpu.adapter.clone(),
            backend: format!("{:?}", self.gpu.backend),
            backend_override: gpu::interface_override(),
        }
    }

    /// Draws a frame; [`present`](Self::present) shows it.
    pub fn render(
        &mut self,
        scene: &Scene,
        mut ui: UiFrame,
        screenshots: Vec<std::path::PathBuf>,
        film: Option<std::sync::mpsc::SyncSender<FilmFrame>>,
    ) -> Result<(), EngineError> {
        if let Some(reason) = self.gpu.lost_reason() {
            ui.textures.clear();
            return Err(EngineError::DeviceLost(reason));
        }
        self.apply_samples();
        let Gpu { device, queue, .. } = &self.gpu;
        let size = self.surface.size();
        self.targets
            .ensure(device, size, self.scale_percent, self.samples);
        // A picture must not depend on what the frames before it have seen.
        self.mesh_pass.water.always = !screenshots.is_empty() || film.is_some();

        let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
            label: Some("frame"),
        });
        self.timer.begin_frame();
        let mut stats = self.mesh_pass.record(
            device,
            queue,
            &mut encoder,
            &self.targets,
            &self.uploader.textures,
            scene,
            &self.timer,
            self.detailed,
        );
        self.post.record(
            device,
            queue,
            &mut encoder,
            &self.targets,
            (&scene.effects, &scene.atmosphere),
            scene.post.bloom,
            dark_tones(scene),
            scene.flash,
            &self.timer,
        );
        stats.ui = PassStats::of_ui(&ui.primitives);
        if self.detailed {
            stats.textures_bound += stats::ui_textures(&ui.primitives);
        }

        for (id, delta) in &ui.textures.set {
            for delta in delta {
                if delta.pos.is_none() {
                    let texels = delta.image.width() * delta.image.height();
                    self.ui_textures.insert(*id, texels as u64 * 4);
                }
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
                    timestamp_writes: self.timer.writes(Pass::Ui),
                    ..Default::default()
                })
                .forget_lifetime();
            self.egui.render(&mut pass, &ui.primitives, &screen);
        }
        self.timer.end_frame(&mut encoder);
        let capture = (!screenshots.is_empty() || film.is_some()).then(|| {
            let frame = self.targets.frame();
            capture::copy_frame(device, &mut encoder, frame, screenshots, film)
        });

        commands.push(encoder.finish());
        queue.submit(commands);
        self.unfinished.fetch_add(1, Ordering::Relaxed);
        let unfinished = self.unfinished.clone();
        queue.on_submitted_work_done(move || {
            unfinished.fetch_sub(1, Ordering::Relaxed);
        });
        self.timer.submitted();
        self.mesh_pass.water.submitted();
        if let Some(capture) = capture {
            self.capturer.begin(capture);
        }
        for id in &ui.textures.free {
            self.egui.free_texture(id);
            self.ui_textures.remove(id);
        }
        // egui asserts in debug builds that the changes were not forgotten.
        ui.textures.clear();

        stats.meshes = self.uploader.meshes.count();
        stats.buffer_bytes =
            self.uploader.meshes.bytes() + self.mesh_pass.buffer_bytes() + self.post.buffer_bytes();
        let textures = &self.uploader.textures.memory;
        stats.textures = self.targets.textures().0
            + self.mesh_pass.texture_count()
            + self.post.textures().0
            + self.ui_textures.len()
            + textures.count();
        stats.texture_bytes = self.targets.textures().1
            + self.mesh_pass.texture_bytes()
            + self.post.textures().1
            + textures.bytes()
            + self.ui_textures.values().sum::<u64>();
        stats.gpu = self.timer.timing();
        self.stats = stats;
        Ok(())
    }

    /// Only the sky and its clouds of a scene that has just been [rendered](Self::render),
    /// as another frame would do it in which nothing has moved.
    pub fn go_on_with_sky(&mut self, scene: &Scene) {
        let Gpu { device, queue, .. } = &self.gpu;
        let mut encoder =
            device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("sky") });
        self.timer.begin_frame();
        let targets = &self.targets;
        self.mesh_pass
            .record_sky(device, queue, &mut encoder, targets, scene, &self.timer);
        self.timer.end_frame(&mut encoder);
        queue.submit([encoder.finish()]);
        self.timer.submitted();
    }

    pub fn is_still_light_finished(&self) -> bool {
        self.mesh_pass.is_still_light_finished()
    }

    /// Whether the light of the sky needs more frames to catch up with the sun.
    pub fn is_sky_unfinished(&self) -> bool {
        self.mesh_pass.is_sky_unfinished()
    }

    /// Shows the drawn frame if the window can be drawn to. Returns whether it
    /// was shown (and therefore paced by vsync).
    pub fn present(&mut self) -> Result<bool, EngineError> {
        self.presented = self.surface.present(&self.gpu, &self.targets)?;
        Ok(self.presented)
    }

    /// Whether the graphics device is so far behind that a frame should wait. The
    /// window's images see to that if frames are presented.
    pub fn is_behind(&self) -> bool {
        if self.presented || self.unfinished.load(Ordering::Relaxed) < MOST_UNFINISHED {
            return false;
        }
        // Without this, nobody hears of finished frames.
        let _ = self.gpu.device.poll(wgpu::PollType::Poll);
        self.unfinished.load(Ordering::Relaxed) >= MOST_UNFINISHED
    }

    /// Screenshots finished since the last call. Never blocks.
    pub fn finished_screenshots(&mut self) -> Vec<ScreenshotDone> {
        self.capturer.poll(&self.gpu.device)
    }

    pub fn screenshots_pending(&self) -> bool {
        self.capturer.pending()
    }
}
