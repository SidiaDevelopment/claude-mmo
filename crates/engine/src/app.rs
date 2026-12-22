use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};

use glam::Vec2;
use winit::application::ApplicationHandler;
use winit::dpi::{PhysicalPosition, PhysicalSize};
use winit::event::{DeviceEvent, DeviceId, WindowEvent};
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop};
use winit::window::{Window, WindowId};

use crate::render::{Renderer, UiFrame};
use crate::time::FixedTimestep;
use crate::{Context, EngineError, ScreenshotError};

/// Frame interval while the window cannot be drawn to (hidden, minimized, covered) and
/// vsync therefore does not limit the loop.
const HIDDEN_FRAME: Duration = Duration::from_millis(16);
/// Upper limit of 500 frames per second, for when vsync is off or ignored.
const MIN_FRAME: Duration = Duration::from_millis(2);
/// How long to wait for unfinished screenshots at exit.
const EXIT_SCREENSHOT_TIMEOUT: Duration = Duration::from_secs(10);

/// The game. Every callback runs on the main thread and must return quickly:
/// blocking here freezes the window.
///
/// Order within one frame:
///
/// 1. [`resized`](Self::resized) if the size changed,
///    [`screenshot_saved`](Self::screenshot_saved) for finished screenshots
/// 2. [`fixed_update`](Self::fixed_update), zero or more times
/// 3. [`frame`](Self::frame), exactly once; then the engine renders
///
/// The loop runs whether or not the window has focus, is covered or minimized.
pub trait App {
    /// Game logic at the constant rate [`AppConfig::fixed_hz`]. Not for
    /// drawing or UI.
    fn fixed_update(&mut self, ctx: &mut Context) {
        let _ = ctx;
    }

    /// Draw the scene and the UI, and handle per-frame input (camera, clicks).
    fn frame(&mut self, ctx: &mut Context);

    /// The window has a new size, in UI points. Not called while minimized.
    fn resized(&mut self, ctx: &mut Context, size: Vec2) {
        let _ = (ctx, size);
    }

    /// A screenshot requested with [`Context::save_screenshot`] is completely
    /// written, or failed.
    fn screenshot_saved(
        &mut self,
        ctx: &mut Context,
        path: &Path,
        result: Result<(), ScreenshotError>,
    ) {
        let _ = ctx;
        if let Err(error) = result {
            tracing::error!(path = %path.display(), %error, "screenshot failed");
        }
    }

    /// The user wants to close the window. Return `false` to stay open.
    fn close_requested(&mut self, ctx: &mut Context) -> bool {
        let _ = ctx;
        true
    }
}

/// Start options.
#[derive(Debug, Clone)]
pub struct AppConfig {
    pub title: String,
    /// Content size in physical pixels, which is also the size of screenshots.
    pub size: (u32, u32),
    /// Top left corner of the window on the desktop in physical pixels; on
    /// several monitors it may be negative. `None` lets the system choose.
    pub position: Option<(i32, i32)>,
    /// `false` gives a window the user cannot resize.
    pub resizable: bool,
    /// `false` opens the window without taking keyboard focus from the
    /// program in use; for automated runs.
    pub take_focus: bool,
    /// `false` never shows the window: nothing on the desktop, nothing in the
    /// taskbar, no focus. Everything else, screenshots included, works as
    /// usual, at about 60 frames per second. For automated runs.
    pub visible: bool,
    /// Rate of [`App::fixed_update`] per second.
    pub fixed_hz: f64,
    /// At most this many fixed updates per frame; the rest of a long stall is
    /// skipped.
    pub max_fixed_steps: u32,
    pub vsync: bool,
}

impl Default for AppConfig {
    fn default() -> Self {
        Self {
            title: "Game".to_owned(),
            size: (1280, 720),
            position: None,
            resizable: true,
            take_focus: true,
            visible: true,
            fixed_hz: 20.0,
            max_fixed_steps: 5,
            vsync: true,
        }
    }
}

/// Opens the window, builds the game with `init` and runs it until it exits.
/// Returns the game, so the caller can inspect its final state (for example to
/// choose the process exit code).
///
/// Call it once per process, from the main thread.
pub fn run<A, F>(config: AppConfig, init: F) -> Result<A, EngineError>
where
    A: App,
    F: FnOnce(&mut Context) -> Result<A, Box<dyn std::error::Error + Send + Sync>>,
{
    let event_loop = EventLoop::new()?;
    let mut runner = Runner {
        config,
        init: Some(init),
        running: None,
        error: None,
    };
    event_loop.run_app(&mut runner)?;
    if let Some(error) = runner.error {
        return Err(error);
    }
    let mut running = runner
        .running
        .expect("the event loop only ends after start-up or with an error");
    running.finish_screenshots();
    Ok(running.app)
}

struct Runner<A, F> {
    config: AppConfig,
    init: Option<F>,
    running: Option<Running<A>>,
    error: Option<EngineError>,
}

struct Running<A> {
    app: A,
    ctx: Context,
    egui_winit: egui_winit::State,
    started: Instant,
    last_frame: Instant,
    /// Earliest time for the next frame.
    next_frame: Instant,
    shown: bool,
    resized: bool,
}

impl<A, F> Runner<A, F>
where
    A: App,
    F: FnOnce(&mut Context) -> Result<A, Box<dyn std::error::Error + Send + Sync>>,
{
    fn start(&mut self, event_loop: &ActiveEventLoop, init: F) -> Result<Running<A>, EngineError> {
        let config = &self.config;
        let mut attributes = Window::default_attributes()
            .with_title(&config.title)
            .with_inner_size(PhysicalSize::new(
                config.size.0.max(1),
                config.size.1.max(1),
            ))
            .with_resizable(config.resizable)
            .with_active(config.take_focus)
            // Shown after the first frame is drawn, to avoid a white flash.
            .with_visible(false);
        if let Some((x, y)) = config.position {
            attributes = attributes.with_position(PhysicalPosition::new(x, y));
        }
        let window = Arc::new(event_loop.create_window(attributes)?);
        let mut renderer = Renderer::new(window.clone(), config.vsync)?;
        renderer.set_presenting(config.visible);
        let max_texture_side = renderer.max_texture_side();
        let timestep = FixedTimestep::new(config.fixed_hz, config.max_fixed_steps);
        let mut ctx = Context::new(window.clone(), renderer, timestep);
        let egui_winit = egui_winit::State::new(
            ctx.egui.clone(),
            egui::ViewportId::ROOT,
            &window,
            Some(window.scale_factor() as f32),
            window.theme(),
            Some(max_texture_side),
        );
        let app = init(&mut ctx).map_err(EngineError::Init)?;
        let now = Instant::now();
        Ok(Running {
            app,
            ctx,
            egui_winit,
            started: now,
            last_frame: now,
            next_frame: now,
            // A window that stays hidden counts as dealt with.
            shown: !config.visible,
            resized: false,
        })
    }

    fn run_frame(&mut self, event_loop: &ActiveEventLoop) {
        let Some(running) = &mut self.running else {
            return;
        };
        if event_loop.exiting() {
            return;
        }
        match running.frame() {
            Ok(()) if running.ctx.exit => event_loop.exit(),
            Ok(()) => event_loop.set_control_flow(ControlFlow::WaitUntil(running.next_frame)),
            Err(error) => {
                self.error = Some(error);
                event_loop.exit();
            }
        }
    }
}

impl<A, F> ApplicationHandler for Runner<A, F>
where
    A: App,
    F: FnOnce(&mut Context) -> Result<A, Box<dyn std::error::Error + Send + Sync>>,
{
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        let Some(init) = self.init.take() else {
            return;
        };
        match self.start(event_loop, init) {
            Ok(running) => self.running = Some(running),
            Err(error) => {
                self.error = Some(error);
                event_loop.exit();
            }
        }
    }

    fn window_event(&mut self, event_loop: &ActiveEventLoop, _: WindowId, event: WindowEvent) {
        let Some(running) = &mut self.running else {
            return;
        };
        let _ = running
            .egui_winit
            .on_window_event(running.ctx.window(), &event);
        running.ctx.frame_input.on_window_event(&event);
        running.ctx.fixed_input.on_window_event(&event);
        match event {
            WindowEvent::RedrawRequested => self.run_frame(event_loop),
            WindowEvent::Resized(size) => {
                running.ctx.renderer.resize(size.width, size.height);
                running.resized |= size.width > 0 && size.height > 0;
            }
            WindowEvent::ScaleFactorChanged { .. } => running.resized = true,
            WindowEvent::Focused(false) => running.ctx.set_cursor_captured(false),
            WindowEvent::CloseRequested if running.app.close_requested(&mut running.ctx) => {
                event_loop.exit();
            }
            _ => {}
        }
    }

    fn device_event(&mut self, _: &ActiveEventLoop, _: DeviceId, event: DeviceEvent) {
        if let (Some(running), DeviceEvent::MouseMotion { delta }) = (&mut self.running, event) {
            running.ctx.frame_input.on_raw_motion(delta);
            running.ctx.fixed_input.on_raw_motion(delta);
        }
    }

    /// Frames are driven from here and not only by redraw requests, because
    /// Windows sends no redraws to a minimized window.
    fn about_to_wait(&mut self, event_loop: &ActiveEventLoop) {
        match &self.running {
            Some(running) if Instant::now() >= running.next_frame => self.run_frame(event_loop),
            _ => {}
        }
    }
}

impl<A: App> Running<A> {
    fn frame(&mut self) -> Result<(), EngineError> {
        let now = Instant::now();
        let elapsed = now - self.last_frame;
        self.last_frame = now;
        let ctx = &mut self.ctx;
        ctx.frame_dt = elapsed.as_secs_f32();
        ctx.elapsed = (now - self.started).as_secs_f64();
        let window = ctx.window().clone();

        let pixels_per_point = ctx.pixels_per_point();
        ctx.frame_input.set_pixels_per_point(pixels_per_point);
        ctx.fixed_input.set_pixels_per_point(pixels_per_point);

        if std::mem::take(&mut self.resized) {
            let size = ctx.viewport();
            self.app.resized(ctx, size);
        }
        self.report_screenshots();
        let ctx = &mut self.ctx;

        // begin/end instead of egui's `run_ui`, which may call its closure
        // twice per frame: `frame` must run exactly once.
        let egui = ctx.egui();
        egui.begin_pass(self.egui_winit.take_egui_input(&window));
        ctx.update_ui_focus();

        ctx.in_fixed_update = true;
        for _ in 0..ctx.timestep.advance(elapsed) {
            self.app.fixed_update(ctx);
            ctx.fixed_input.clear_transient();
        }
        ctx.in_fixed_update = false;

        ctx.scene.draws.clear();
        self.app.frame(ctx);
        ctx.frame_input.clear_transient();

        let mut output = egui.end_pass();
        if ctx.cursor_captured() {
            output.platform_output.cursor_icon = egui::CursorIcon::None;
        }
        self.egui_winit
            .handle_platform_output(&window, output.platform_output);
        let ui = UiFrame {
            primitives: egui.tessellate(output.shapes, output.pixels_per_point),
            textures: output.textures_delta,
            pixels_per_point: output.pixels_per_point,
        };
        let screenshots = std::mem::take(&mut ctx.screenshots);
        let presented = ctx.renderer.render(&ctx.scene, ui, screenshots)?;

        if !std::mem::replace(&mut self.shown, true) {
            window.set_visible(true);
        }
        let interval = if presented { MIN_FRAME } else { HIDDEN_FRAME };
        self.next_frame = now + interval;
        // While the user drags or resizes the window, Windows runs its own
        // event loop that delivers redraws but never reaches `about_to_wait`.
        // Requesting a redraw keeps the game running there. Not when frames
        // are faster than the limit: that would bypass it.
        if presented && now.elapsed() >= MIN_FRAME {
            window.request_redraw();
        }
        Ok(())
    }

    fn report_screenshots(&mut self) {
        for done in self.ctx.finished_screenshots() {
            self.app
                .screenshot_saved(&mut self.ctx, &done.path, done.result);
        }
    }

    /// The one place that waits: the game is over and nobody sees it.
    fn finish_screenshots(&mut self) {
        let deadline = Instant::now() + EXIT_SCREENSHOT_TIMEOUT;
        while self.ctx.renderer.screenshots_pending() {
            if Instant::now() > deadline {
                tracing::error!("gave up waiting for a screenshot at exit");
                return;
            }
            std::thread::sleep(Duration::from_millis(2));
            self.report_screenshots();
        }
    }
}
