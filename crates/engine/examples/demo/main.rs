//! Shows every engine feature. Run it interactively with
//! `cargo run -p engine --example demo`, or unattended with
//! `-- --screenshot shot.png --frames 120`. `-- --help` lists all options.
//!
//! Controls: hold the right mouse button to look around, wheel to zoom, WASD to
//! walk, space to attack, left click on the ground for a sound at that place,
//! Escape to quit.

mod beach;
mod glow;
mod grass;
mod lit;
mod options;
mod outdoors;
mod sheet;
mod showcase;
mod street;
mod stress;
mod surface;
mod vfx;
mod viewer;

use std::error::Error;
use std::path::Path;
use std::process::ExitCode;

use engine::{
    run, App, AppConfig, Context, GpuTimes, GpuTiming, KeyCode, Light, LocalLightStats, PostTimes,
    Quat, ScreenshotError,
};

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
    /// How many textures the last frame had, and their bytes.
    textures: (usize, u64),
    render_times: Vec<std::time::Duration>,
    /// The rest of a frame, without the UI: here mostly the particles.
    app_times: Vec<std::time::Duration>,
    /// One for each frame that was measured.
    gpu_times: Vec<GpuTimes>,
    post_times: Vec<PostTimes>,
    /// The most of any frame for the shadow maps, otherwise of the last one.
    lights: LocalLightStats,
    cloud_times: Vec<std::time::Duration>,
    water_times: Vec<std::time::Duration>,
    light_times: Vec<std::time::Duration>,
    /// Alive, and in view.
    particles: (usize, usize),
    /// Of the last frame.
    surfaces: engine::PassStats,
}

impl Demo {
    fn new(ctx: &mut Context, options: Options) -> Result<Self, Box<dyn Error + Send + Sync>> {
        ctx.set_shadows(options.shadows);
        ctx.set_shadow_quality(options.shadow_quality);
        ctx.set_show_cascades(options.show_cascades);
        ctx.set_effects(options.effects);
        ctx.set_detailed_stats(options.gpu_times);
        ctx.set_bloom(options.bloom);
        ctx.set_local_lighting(options.local);
        ctx.set_emissive_strength(options.emissive);
        ctx.set_night_look(options.night_look);
        ctx.set_lighting(options.lighting);
        ctx.set_light_levels(options.levels);
        let scene: Box<dyn Scene> = if options.glow {
            Box::new(glow::Glow::new(ctx, &options)?)
        } else if options.vfx {
            Box::new(vfx::Vfx::new(ctx, &options)?)
        } else if options.stress {
            Box::new(stress::Stress::new(ctx, &options)?)
        } else if options.beach {
            Box::new(beach::Beach::new(ctx, &options)?)
        } else if options.grass {
            Box::new(grass::Field::new(ctx, &options)?)
        } else if options.street {
            Box::new(street::Street::new(ctx, &options)?)
        } else if options.lit.is_some() {
            Box::new(lit::Lit::new(ctx, &options)?)
        } else if options.outdoors {
            Box::new(outdoors::Outdoors::new(ctx, &options)?)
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
            textures: (0, 0),
            grass: Default::default(),
            shadows: Default::default(),
            render_times: Vec::new(),
            app_times: Vec::new(),
            gpu_times: Vec::new(),
            post_times: Vec::new(),
            lights: Default::default(),
            cloud_times: Vec::new(),
            water_times: Vec::new(),
            light_times: Vec::new(),
            particles: (0, 0),
            surfaces: Default::default(),
        })
    }
}

impl App for Demo {
    fn fixed_update(&mut self, ctx: &mut Context) {
        self.scene.fixed_update(ctx);
    }

    fn frame(&mut self, ctx: &mut Context) {
        self.frames += 1;
        // For one frame only, like a surface of light.
        ctx.dim_scene(self.options.dim);
        self.seconds = ctx.elapsed();
        self.grass = ctx.render_stats().grass;
        self.textures = (
            ctx.render_stats().textures,
            ctx.render_stats().texture_bytes,
        );
        let shadows = ctx.render_stats().shadows;
        self.shadows.0 += shadows.draw_calls as f64;
        self.shadows.1 += shadows.instances as f64;
        self.shadows.2 += shadows.triangles as f64;
        self.render_times.push(ctx.cpu_times().render);
        self.app_times.push(ctx.cpu_times().app);
        if let GpuTiming::Measured(times) = ctx.render_stats().gpu {
            self.gpu_times.push(times);
            self.post_times.push(ctx.post_times());
            self.cloud_times.push(ctx.cloud_time());
            self.water_times.push(ctx.water_time());
            self.light_times.push(ctx.local_light_stats().shadow_time);
        }
        let maps = self.lights.shadow_maps;
        self.lights = ctx.local_light_stats();
        self.lights.shadow_maps = maps.max(self.lights.shadow_maps);
        self.particles = (ctx.particle_count(), ctx.render_stats().particles.instances);
        self.surfaces = ctx.render_stats().surfaces;
        self.scene.frame(ctx);
        if let Some(sky) = self.options.sky {
            let mut direction = self.options.sunbeam();
            if self.options.moving_sun {
                direction = Quat::from_rotation_x(self.frames as f32 * 2e-4) * direction;
            }
            let mut color = sky.sunlight(direction);
            let night = self.options.night(self.frames);
            if let Some(night) = night {
                (direction, color) = night.main_light(&sky);
            }
            ctx.set_sky(Some(sky));
            ctx.set_night(night);
            ctx.set_cloudscape(self.options.cloudscape);
            ctx.set_light(Light {
                direction,
                color,
                ..Light::default()
            });
        }
        if let Some((frame, degrees)) = self.options.spin {
            if self.frames >= frame {
                let mut camera = *ctx.camera();
                let ahead = camera.target - camera.position;
                let turned = Quat::from_rotation_y(-degrees.to_radians()) * ahead;
                camera.target = camera.position + turned;
                ctx.set_camera(camera);
            }
        }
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

/// Not the average: other programs that use the graphics card interrupt some
/// frames for a long time.
fn print_times<T>(name: &str, frames: &[T], time: fn(&T) -> std::time::Duration) {
    let mut times: Vec<_> = frames.iter().map(time).collect();
    times.sort();
    let at = |part: usize| times[times.len() * part / 10].as_secs_f64() * 1000.0;
    let (fast, median, slow) = (at(1), at(5), at(9));
    println!("{name:>18} {median:.3} ms  (10%: {fast:.3}, 90%: {slow:.3})");
}

fn print_gpu_times(frames: &[GpuTimes], post: &[PostTimes]) {
    // The first ones include creating everything.
    let first = (frames.len() / 4).min(60);
    let (frames, post) = (&frames[first..], &post[first..]);
    if frames.is_empty() {
        return;
    }
    let print = |name, time| print_times(name, frames, time);
    println!("graphics card, median of {} frames:", frames.len());
    print("shadows", |t| t.shadows);
    print("depth", |t| t.depth);
    print("ambient occlusion", |t| t.ambient_occlusion);
    print("scene, all of it", |t| t.scene);
    print_times("- particles", post, |t| t.particles);
    print_times("- bloom", post, |t| t.bloom);
    print_times("- finish", post, |t| t.finish);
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
    // Pictures are compressed and kept only where this says so, so that the
    // pictures the demo takes stay what they were.
    let kept = std::env::var_os("MMO_IMPORT_CACHE").is_some();
    if kept {
        engine::import::set_cache(Some(engine::import::cache_beside(&options.assets)));
    }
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
    if kept {
        // So that the next run finds all of them.
        engine::import::wait();
    }
    println!("{} frames in {:.2} s", demo.frames, demo.seconds);
    let (textures, bytes) = demo.textures;
    println!("textures: {textures} with {:.1} MB", bytes as f64 / 1e6);
    println!(
        "shadows, average of a frame: {:.0} draw calls, {:.0} instances, {:.0} triangles",
        demo.shadows.0 / demo.frames as f64,
        demo.shadows.1 / demo.frames as f64,
        demo.shadows.2 / demo.frames as f64,
    );
    if demo.grass.instances > 0 {
        println!("grass: {:?}", demo.grass);
    }
    for (what, mut times) in [("render", demo.render_times), ("app", demo.app_times)] {
        times.sort();
        if let Some(median) = times.get(times.len() / 2) {
            let ms = median.as_secs_f64() * 1000.0;
            println!("main thread, {what}: {ms:.3} ms");
        }
    }
    if demo.particles.0 > 0 {
        let (alive, seen) = demo.particles;
        println!("particles: {alive} alive, {seen} in view");
    }
    if demo.surfaces.instances > 0 {
        println!("surfaces: {:?}", demo.surfaces);
    }
    if demo.lights.lights > 0 {
        println!("{:?}", demo.lights);
    }
    print_gpu_times(&demo.gpu_times, &demo.post_times);
    if demo.options.cloudscape.is_some() && !demo.cloud_times.is_empty() {
        let first = (demo.cloud_times.len() / 4).min(60);
        print_times("of it clouds", &demo.cloud_times[first..], |t| *t);
    }
    if demo.options.beach && !demo.water_times.is_empty() {
        let first = (demo.water_times.len() / 4).min(60);
        print_times("of it water", &demo.water_times[first..], |t| *t);
    }
    if demo.lights.lights > 0 && !demo.light_times.is_empty() {
        let first = (demo.light_times.len() / 4).min(60);
        print_times("of it local shadows", &demo.light_times[first..], |t| *t);
    }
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
