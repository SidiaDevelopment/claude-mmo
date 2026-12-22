//! Shows every engine feature. Run it interactively with
//! `cargo run -p engine --example demo`, or unattended with
//! `-- --screenshot shot.png --frames 120`. `-- --help` lists all options.
//!
//! Controls: hold the right mouse button to look around, wheel to zoom, WASD to
//! walk, space to attack, left click on the ground for a sound at that place,
//! Escape to quit.

mod options;
mod sheet;
mod showcase;
mod stress;

use std::error::Error;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use engine::{run, App, AppConfig, Context, KeyCode, ScreenshotError};

use options::{Options, USAGE};

pub fn assets() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets")
}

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
}

impl Demo {
    fn new(ctx: &mut Context, options: Options) -> Result<Self, Box<dyn Error + Send + Sync>> {
        ctx.set_shadows(options.shadows);
        ctx.audio().set_muted(options.unattended());
        let scene: Box<dyn Scene> = if options.stress {
            Box::new(stress::Stress::new(ctx, &options)?)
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
