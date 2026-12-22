//! Shows every engine feature. Run it interactively with
//! `cargo run -p engine --example demo`, or unattended with
//! `-- --screenshot shot.png --frames 120`.
//!
//! Controls: hold the right mouse button to look around, wheel to zoom, W/S to
//! walk, left click on the ground to place the marker, Escape to quit.

use std::path::{Path, PathBuf};
use std::process::ExitCode;

use engine::{
    egui, run, App, AppConfig, Camera, Color, Context, KeyCode, Mat4, Mesh, MeshData, MouseButton,
    ScreenshotError, Vec3,
};

const USAGE: &str = "options:
  --screenshot <path>  save a PNG after --frames frames, then exit
  --frames <n>         number of frames to render before that (default 120)
  --size <w>x<h>       window size in pixels (default 1280x720)
  --no-focus           do not take keyboard focus
  --no-vsync           render as fast as possible
  --distance <metres>  starting camera distance (default 11)
  --angle <degrees>    starting camera angle (default 25)";

struct Options {
    screenshot: Option<PathBuf>,
    frames: u64,
    size: (u32, u32),
    focus: bool,
    vsync: bool,
    distance: f32,
    angle: f32,
}

fn parse_options() -> Result<Options, String> {
    let mut options = Options {
        screenshot: None,
        frames: 120,
        size: (1280, 720),
        focus: true,
        vsync: true,
        distance: 11.0,
        angle: 25.0,
    };
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        let mut value = || args.next().ok_or(format!("{arg} needs a value"));
        let bad = |_| format!("bad value for {arg}");
        match arg.as_str() {
            "--screenshot" => options.screenshot = Some(value()?.into()),
            "--frames" => options.frames = value()?.parse().map_err(|_| bad(()))?,
            "--size" => {
                let value = value()?;
                let (w, h) = value.split_once('x').ok_or(bad(()))?;
                options.size = (
                    w.parse().map_err(|_| bad(()))?,
                    h.parse().map_err(|_| bad(()))?,
                );
            }
            "--no-focus" => options.focus = false,
            "--no-vsync" => options.vsync = false,
            "--distance" => options.distance = value()?.parse().map_err(|_| bad(()))?,
            "--angle" => options.angle = value()?.parse().map_err(|_| bad(()))?,
            _ => return Err(format!("unknown option {arg}")),
        }
    }
    Ok(options)
}

/// Something standing in the scene with a label above it.
struct Prop {
    label: &'static str,
    mesh: Mesh,
    position: Vec3,
    yaw: f32,
    tint: Color,
}

struct Demo {
    options: Options,
    props: Vec<Prop>,
    forest: Vec<(Mesh, Mat4, Color)>,
    ground: Mesh,
    marker: Mesh,
    marker_at: Vec3,
    walker: Mesh,
    walked: (f32, f32),
    camera_angle: f32,
    distance: f32,
    frames: u64,
    fixed_updates: u64,
    seconds: f64,
    clicks: u32,
    name: String,
    screenshot: Option<Result<(), ScreenshotError>>,
}

impl Demo {
    fn new(ctx: &Context, options: Options) -> Result<Self, engine::ModelError> {
        let models = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets/models");
        let model = |name: &str| ctx.load_model(models.join(name));
        let player = model("player.gltf")?;
        let tree = model("tree.gltf")?;
        let rock = model("rock.gltf")?;

        let prop = |label, mesh, x, z, yaw, tint| Prop {
            label,
            mesh,
            position: Vec3::new(x, 0.0, z),
            yaw,
            tint,
        };
        let white = Color::WHITE;
        let shape = |mesh: MeshData| ctx.create_mesh(&mesh);
        let props = vec![
            prop("Player", player.clone(), 0.0, 1.5, 0.0, white),
            prop("Wolf", model("wolf.gltf")?, 2.2, 1.5, 0.5, white),
            prop("Loot", model("loot.gltf")?, -1.8, 2.0, 0.3, white),
            prop("Tree", tree.clone(), -4.5, -2.5, 0.0, white),
            prop("Rock", rock.clone(), 4.8, -1.5, 0.4, white),
            prop(
                "Box",
                shape(MeshData::cuboid(Vec3::ONE))?,
                -3.0,
                -0.8,
                0.6,
                Color::hex(0xc0504d),
            ),
            prop(
                "Cylinder",
                shape(MeshData::cylinder(0.5, 1.2, 24))?,
                -1.2,
                -1.5,
                0.0,
                Color::hex(0x9bbb59),
            ),
            prop(
                "Capsule",
                shape(MeshData::capsule(0.4, 1.6, 24))?,
                0.6,
                -1.8,
                0.0,
                Color::hex(0x8064a2),
            ),
            prop(
                "Sphere",
                shape(MeshData::sphere(0.6, 32))?,
                2.4,
                -1.6,
                0.0,
                Color::hex(0x4bacc6),
            ),
        ];

        // A few hundred instances around the clearing.
        let mut forest = Vec::new();
        for i in 0..400u32 {
            let angle = i as f32 * 2.399_963; // golden angle: evenly spread
            let radius = 14.0 + i as f32 * 0.11;
            let size = 0.7 + (i * 37 % 60) as f32 / 100.0;
            let transform =
                Mat4::from_translation(Vec3::new(radius * angle.sin(), 0.0, radius * angle.cos()))
                    * Mat4::from_rotation_y(angle * 3.0)
                    * Mat4::from_scale(Vec3::splat(size));
            let mesh = if i % 4 == 0 { &rock } else { &tree };
            let shade = 0.8 + (i * 53 % 40) as f32 / 100.0;
            forest.push((mesh.clone(), transform, white.scaled(shade)));
        }

        Ok(Self {
            props,
            forest,
            ground: ctx.create_mesh(&MeshData::checker_plane(
                160.0,
                80,
                Color::hex(0x6f9a55),
                Color::hex(0x668f4e),
            ))?,
            marker: ctx.create_mesh(&MeshData::ring(0.45, 0.55, 40))?,
            marker_at: Vec3::new(2.2, 0.0, 1.5),
            walker: player,
            walked: (0.0, 0.0),
            camera_angle: options.angle.to_radians(),
            distance: options.distance,
            frames: 0,
            fixed_updates: 0,
            seconds: 0.0,
            clicks: 0,
            name: "type here".into(),
            screenshot: None,
            options,
        })
    }

    fn control_camera(&mut self, ctx: &mut Context) {
        let turning = ctx.input().mouse_held(MouseButton::Right) && !ctx.ui_wants_pointer();
        ctx.set_cursor_captured(turning);
        if turning {
            self.camera_angle -= ctx.input().mouse_delta().x * 0.005;
        } else {
            self.camera_angle += ctx.frame_dt() * 0.05;
        }
        if !ctx.ui_wants_pointer() {
            self.distance = (self.distance - ctx.input().scroll()).clamp(2.0, 40.0);
        }
        let target = Vec3::new(0.0, 1.0, 0.0);
        let (sin, cos) = self.camera_angle.sin_cos();
        let offset = Vec3::new(sin, 0.45, cos).normalize() * self.distance;
        ctx.set_camera(Camera::look_at(target + offset, target));
    }

    fn draw_scene(&self, ctx: &mut Context) {
        ctx.draw(&self.ground, Mat4::IDENTITY, Color::WHITE);
        for (mesh, transform, tint) in &self.forest {
            ctx.draw(mesh, *transform, *tint);
        }
        for prop in &self.props {
            let transform = Mat4::from_translation(prop.position) * Mat4::from_rotation_y(prop.yaw);
            ctx.draw(&prop.mesh, transform, prop.tint);
        }
        ctx.draw(
            &self.marker,
            Mat4::from_translation(self.marker_at + Vec3::Y * 0.03),
            Color::hex(0xffd040),
        );
        // Moves at 20 Hz, drawn smoothly between two updates.
        let along = self.walked.0 + (self.walked.1 - self.walked.0) * ctx.alpha();
        let angle = along / 6.0;
        let walker = Mat4::from_translation(Vec3::new(6.0 * angle.sin(), 0.0, 6.0 * angle.cos()))
            * Mat4::from_rotation_y(angle + std::f32::consts::FRAC_PI_2);
        ctx.draw(&self.walker, walker, Color::linear(1.0, 0.55, 0.5));
    }

    fn draw_ui(&mut self, ctx: &mut Context) {
        let ui_ctx = ctx.egui();
        let painter = ui_ctx.layer_painter(egui::LayerId::background());
        for prop in &self.props {
            let top = prop.position + Vec3::Y * (prop.mesh.bounds().1.y + 0.15);
            if let Some(at) = ctx.world_to_screen(top).visible() {
                let at = egui::pos2(at.x, at.y);
                let font = egui::FontId::proportional(15.0);
                let center = egui::Align2::CENTER_BOTTOM;
                let shadow = egui::Color32::from_black_alpha(200);
                painter.text(
                    at + egui::vec2(1.0, 1.0),
                    center,
                    prop.label,
                    font.clone(),
                    shadow,
                );
                painter.text(at, center, prop.label, font, egui::Color32::WHITE);
            }
        }
        egui::Window::new("Engine demo")
            .default_pos([12.0, 12.0])
            .default_width(220.0)
            .show(&ui_ctx, |ui| {
                ui.label(format!("{:.1} ms per frame", ctx.frame_dt() * 1000.0));
                ui.label(format!("{} fixed updates", self.fixed_updates));
                ui.horizontal(|ui| {
                    if ui.button("Click me").clicked() {
                        self.clicks += 1;
                    }
                    ui.label(format!("{} clicks", self.clicks));
                });
                ui.text_edit_singleline(&mut self.name);
                ui.add(egui::ProgressBar::new(0.65).text("65 / 100"));
                if ui.button("Quit").clicked() {
                    ctx.exit();
                }
            });
    }
}

impl App for Demo {
    fn fixed_update(&mut self, ctx: &mut Context) {
        self.fixed_updates += 1;
        let keys = !ctx.ui_wants_keyboard();
        let speed = match () {
            () if keys && ctx.input().key_held(KeyCode::KeyW) => 4.0,
            () if keys && ctx.input().key_held(KeyCode::KeyS) => -2.0,
            () => 1.0,
        };
        self.walked = (self.walked.1, self.walked.1 + speed * ctx.fixed_dt());
    }

    fn frame(&mut self, ctx: &mut Context) {
        self.frames += 1;
        self.seconds = ctx.elapsed();
        self.control_camera(ctx);
        if ctx.input().mouse_pressed(MouseButton::Left) && !ctx.ui_wants_pointer() {
            if let Some(ground) = ctx.mouse_ray().and_then(|ray| ray.intersect_ground(0.0)) {
                self.marker_at = ground;
            }
        }
        if ctx.input().key_pressed(KeyCode::Escape) && !ctx.ui_wants_keyboard() {
            ctx.exit();
        }
        self.draw_scene(ctx);
        self.draw_ui(ctx);

        if let Some(path) = &self.options.screenshot {
            if self.frames == self.options.frames {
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
                .unwrap_or_else(|_| "info,wgpu_hal=warn,wgpu_core=warn".into()),
        )
        .init();
    let options = match parse_options() {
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
        take_focus: options.focus,
        vsync: options.vsync,
        ..Default::default()
    };
    let demo = match run(config, |ctx| Ok(Demo::new(ctx, options)?)) {
        Ok(demo) => demo,
        Err(error) => {
            eprintln!("{error}");
            return ExitCode::FAILURE;
        }
    };
    println!(
        "{} frames and {} fixed updates in {:.2} s",
        demo.frames, demo.fixed_updates, demo.seconds
    );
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
