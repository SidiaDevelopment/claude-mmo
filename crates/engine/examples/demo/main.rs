//! Shows every engine feature. Run it interactively with
//! `cargo run -p engine --example demo`, or unattended with
//! `-- --screenshot shot.png --frames 120`. `-- --help` lists all options.
//!
//! Controls: hold the right mouse button to look around, wheel to zoom, WASD to
//! walk, space to attack, left click on the ground for a sound at that place,
//! Escape to quit.

mod baked;
mod grass;
mod options;
mod sheet;
mod showcase;
mod street;
mod stress;
mod surface;
mod viewer;

use std::error::Error;
use std::path::Path;
use std::process::ExitCode;

use engine::{run, App, AppConfig, Context, GpuTimes, GpuTiming, KeyCode, ScreenshotError};

use options::{Options, USAGE};

/// What the window shows.
trait Scene {
    fn fixed_update(&mut self, _ctx: &mut Context) {}
    fn frame(&mut self, ctx: &mut Context);
}

struct Demo {
    options: Options,
    scene: Box<dyn Scene>,
    frames: u64,
    seconds: f64,
    screenshot: Option<Result<(), ScreenshotError>>,
    /// The grass of the last frame, and the work of the renderer on the
    /// main thread in each.
    grass: engine::PassStats,
    /// Draw calls, instances and triangles of all frames.
    shadows: (f64, f64, f64),
    render_times: Vec<std::time::Duration>,
    /// One for each frame that was measured.
    gpu_times: Vec<GpuTimes>,
}

impl Demo {
    fn new(ctx: &mut Context, options: Options) -> Result<Self, Box<dyn Error + Send + Sync>> {
        ctx.set_shadows(options.shadows);
        ctx.set_shadow_quality(options.shadow_quality);
        ctx.set_show_cascades(options.show_cascades);
        ctx.set_effects(options.effects);
        ctx.set_detailed_stats(options.gpu_times);
        let scene: Box<dyn Scene> = if options.stress {
            Box::new(stress::Stress::new(ctx, &options)?)
        } else if options.baked {
            Box::new(baked::Baked::new(ctx, &options)?)
        } else if options.grass {
            Box::new(grass::Field::new(ctx, &options)?)
        } else if options.street {
            Box::new(street::Street::new(ctx, &options)?)
        } else if options.surface {
            Box::new(surface::Surface::new(ctx, &options)?)
        } else if let Some(model) = &options.model {
            Box::new(viewer::Viewer::new(ctx, model, &options)?)
        } else if let Some(model) = &options.sheet {
            Box::new(sheet::Sheet::new(ctx, model, &options)?)
        } else {
            Box::new(showcase::Showcase::new(ctx, &options)?)
        };
        Ok(Self {
            options,
            scene,
            frames: 0,
            seconds: 0.0,
            screenshot: None,
            grass: Default::default(),
            shadows: Default::default(),
            render_times: Vec::new(),
            gpu_times: Vec::new(),
        })
    }
}

impl App for Demo {
    fn fixed_update(&mut self, ctx: &mut Context) {
        self.scene.fixed_update(ctx);
    }

    fn frame(&mut self, ctx: &mut Context) {
        self.frames += 1;
        self.seconds = ctx.elapsed();
        self.grass = ctx.render_stats().grass;
        let shadows = ctx.render_stats().shadows;
        self.shadows.0 += shadows.draw_calls as f64;
        self.shadows.1 += shadows.instances as f64;
        self.shadows.2 += shadows.triangles as f64;
        self.render_times.push(ctx.cpu_times().render);
        if let GpuTiming::Measured(times) = ctx.render_stats().gpu {
            self.gpu_times.push(times);
        }
        self.scene.frame(ctx);
        if ctx.input().key_pressed(KeyCode::Escape) && !ctx.ui_wants_keyboard() {
            ctx.exit();
        }
        if let Some(path) = &self.options.screenshot {
            if self.frames == self.options.frames.unwrap_or(120) {
                ctx.save_screenshot(path);
            }
        }
    }

    fn screenshot_saved(
        &mut self,
        ctx: &mut Context,
        _path: &Path,
        result: Result<(), ScreenshotError>,
    ) {
        self.screenshot = Some(result);
        ctx.exit();
    }
}

fn print_gpu_times(frames: &[GpuTimes]) {
    // The first ones include creating everything.
    let frames = &frames[(frames.len() / 4).min(60)..];
    if frames.is_empty() {
        return;
    }
    // Not the average: other programs that use the graphics card interrupt some
    // frames for a long time.
    let print = |name: &str, time: fn(&GpuTimes) -> std::time::Duration| {
        let mut times: Vec<_> = frames.iter().map(time).collect();
        times.sort();
        let at = |part: usize| times[times.len() * part / 10].as_secs_f64() * 1000.0;
        let (fast, median, slow) = (at(1), at(5), at(9));
        println!("{name:>18} {median:.3} ms  (10%: {fast:.3}, 90%: {slow:.3})");
    };
    println!("graphics card, median of {} frames:", frames.len());
    print("shadows", |t| t.shadows);
    print("depth", |t| t.depth);
    print("ambient occlusion", |t| t.ambient_occlusion);
    print("scene", |t| t.scene);
    print("ui", |t| t.ui);
    print("total", GpuTimes::total);
}

fn main() -> ExitCode {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| "info,wgpu_hal=warn,wgpu_core=warn,symphonia=warn".into()),
        )
        .init();
    let options = match Options::parse() {
        Ok(options) => options,
        Err(message) => {
            eprintln!("{message}\n{USAGE}");
            return ExitCode::from(2);
        }
    };
    let wants_screenshot = options.screenshot.is_some();
    let config = AppConfig {
        title: "Engine demo".into(),
        size: options.size,
        position: options.position,
        take_focus: options.focus,
        vsync: options.vsync && !options.stress,
        visible: !options.unattended(),
        sound: !options.unattended(),
        ..Default::default()
    };
    let demo = match run(config, |ctx| Demo::new(ctx, options)) {
        Ok(demo) => demo,
        Err(error) => {
            eprintln!("{error}");
            return ExitCode::FAILURE;
        }
    };
    println!("{} frames in {:.2} s", demo.frames, demo.seconds);
    println!(
        "shadows, average of a frame: {:.0} draw calls, {:.0} instances, {:.0} triangles",
        demo.shadows.0 / demo.frames as f64,
        demo.shadows.1 / demo.frames as f64,
        demo.shadows.2 / demo.frames as f64,
    );
    if demo.grass.instances > 0 {
        println!("grass: {:?}", demo.grass);
    }
    let mut times = demo.render_times;
    times.sort();
    if let Some(median) = times.get(times.len() / 2) {
        let ms = median.as_secs_f64() * 1000.0;
        println!("main thread, render: {ms:.3} ms");
    }
    print_gpu_times(&demo.gpu_times);
    match demo.screenshot {
        Some(Ok(())) => println!("screenshot written"),
        Some(Err(error)) => {
            eprintln!("screenshot failed: {error}");
            return ExitCode::FAILURE;
        }
        None if wants_screenshot => {
            eprintln!("closed before the screenshot was taken");
            return ExitCode::FAILURE;
        }
        None => {}
    }
    ExitCode::SUCCESS
}
