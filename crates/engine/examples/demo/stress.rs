//! Many instances with shadows; measures frame times.

use engine::{
    egui, AnimatedModel, Animator, Camera, Color, Context, Mat4, Mesh, MeshData, ModelError,
    PlayMode, Vec3,
};

use crate::options::Options;
use crate::{assets, Scene};

const STATIC: u32 = 5000;
const ANIMATED: u32 = 300;
/// Not measured: the first frames create buffers and pipelines.
const WARM_UP: u64 = 100;

pub struct Stress {
    ground: Mesh,
    tree: Mesh,
    trees: Vec<(Mat4, Color)>,
    characters: Vec<(AnimatedModel, Animator, Mat4)>,
    frames: u64,
    measure: u64,
    times: Vec<f32>,
}

impl Stress {
    pub fn new(ctx: &Context, options: &Options) -> Result<Self, ModelError> {
        let models = assets().join("models");
        let model = |name: &str| ctx.load_animated_model(models.join(name));
        let kinds = [
            model("player.gltf")?,
            model("wolf.gltf")?,
            model("bandit.gltf")?,
            model("boar.gltf")?,
        ];
        let clips = ["walk", "idle", "attack"];
        let (animated, fixed) = (ANIMATED * options.scale, STATIC * options.scale);
        // Always on the same area, however many there are.
        let columns = (animated as f32 * 2.0).sqrt().ceil() as u32;
        let characters = (0..animated)
            .map(|i| {
                let kind = &kinds[i as usize % kinds.len()];
                let mut animator = kind.animator();
                animator.play(clips[i as usize % clips.len()], PlayMode::Loop, 0.0);
                animator.seek(i as f32 * 0.037 % 0.5);
                let at = Vec3::new(
                    (i % columns) as f32 - columns as f32 * 0.5,
                    0.0,
                    (i / columns) as f32,
                ) * (45.0 / columns as f32)
                    - Vec3::Z * 8.0;
                let turned = Mat4::from_rotation_y(i as f32 * 0.7);
                (kind.clone(), animator, Mat4::from_translation(at) * turned)
            })
            .collect();
        // A forest behind and beside them, all within the camera's view.
        let trees = (0..fixed)
            .map(|i| {
                let row = 22.0 + 150.0 * (i as f32 / fixed as f32).sqrt();
                let across = (i as f32 * 0.618_034).fract() * 2.0 - 1.0;
                let at = Vec3::new(across * (row * 0.9 + 6.0), 0.0, row);
                let size = 0.7 + (i * 37 % 60) as f32 / 100.0;
                let transform = Mat4::from_translation(at)
                    * Mat4::from_rotation_y(i as f32)
                    * Mat4::from_scale(Vec3::splat(size));
                (
                    transform,
                    Color::WHITE.scaled(0.8 + (i * 53 % 40) as f32 / 100.0),
                )
            })
            .collect();
        Ok(Self {
            ground: ctx.create_mesh(&MeshData::checker_plane(
                400.0,
                100,
                Color::hex(0x6f9a55),
                Color::hex(0x668f4e),
            ))?,
            tree: ctx.load_model(models.join("tree.gltf"))?,
            trees,
            characters,
            frames: 0,
            measure: options.frames.unwrap_or(1000),
            times: Vec::new(),
        })
    }

    fn report(&self, ctx: &Context) {
        let mut sorted = self.times.clone();
        sorted.sort_by(f32::total_cmp);
        let average = sorted.iter().sum::<f32>() / sorted.len() as f32;
        let (width, height) = {
            let size = ctx.viewport() * ctx.pixels_per_point();
            (size.x.round(), size.y.round())
        };
        println!(
            "{width}x{height}, shadows {}: {} static and {} animated instances\n\
             frame time over {} frames: average {:.2} ms, median {:.2} ms, 99% under {:.2} ms, worst {:.2} ms\n\
             {:?}",
            if ctx.shadows() { "on" } else { "off" },
            self.trees.len(),
            self.characters.len(),
            sorted.len(),
            average * 1000.0,
            sorted[sorted.len() / 2] * 1000.0,
            sorted[sorted.len() * 99 / 100] * 1000.0,
            sorted[sorted.len() - 1] * 1000.0,
            ctx.render_stats(),
        );
    }
}

impl Scene for Stress {
    fn frame(&mut self, ctx: &mut Context) {
        self.frames += 1;
        if self.frames > WARM_UP {
            self.times.push(ctx.frame_dt());
        }
        let target = Vec3::new(0.0, 1.0, 3.0);
        ctx.set_camera(Camera::look_at(
            target + Vec3::new(0.0, 12.0, -22.0),
            target,
        ));
        ctx.draw(&self.ground, Mat4::IDENTITY, Color::WHITE);
        ctx.draw_instanced(&self.tree, self.trees.iter().copied());
        let dt = ctx.frame_dt();
        for (model, animator, transform) in &mut self.characters {
            animator.update(dt);
            ctx.draw_animated(model, animator, *transform, Color::WHITE);
        }
        let label = format!("{:.2} ms  {:?}", dt * 1000.0, ctx.render_stats());
        egui::Area::new(egui::Id::unique("stats"))
            .fixed_pos([10.0, 10.0])
            .show(&ctx.egui(), |ui| ui.strong(label));
        if self.times.len() as u64 == self.measure {
            self.report(ctx);
            ctx.exit();
        }
    }
}
