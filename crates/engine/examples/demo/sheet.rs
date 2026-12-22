//! Every clip of one model at eight points in time, to judge the animations.

use engine::{
    egui, AnimatedModel, Animator, Camera, Color, Context, Mat4, Mesh, MeshData, ModelError,
    PlayMode, Vec3,
};

use crate::options::Options;
use crate::{assets, Scene};

const COLUMNS: usize = 8;
const SPACING: Vec3 = Vec3::new(2.5, 0.0, 4.2);

pub struct Sheet {
    model: AnimatedModel,
    /// (clip, time, pose), row by row.
    poses: Vec<(String, f32, Animator)>,
    sword: Mesh,
    ground: Mesh,
    camera: Camera,
    /// Turning the figures shows them from all sides under one light.
    turn: f32,
}

impl Sheet {
    pub fn new(ctx: &Context, name: &str, options: &Options) -> Result<Self, ModelError> {
        let models = assets().join("models");
        let model = ctx.load_animated_model(models.join(format!("{name}.gltf")))?;
        let mut poses = Vec::new();
        for clip in model.rig().clip_names() {
            for column in 0..COLUMNS {
                let mut animator = model.animator();
                animator.play(clip, PlayMode::Once, 0.0);
                let share = column as f32 / (COLUMNS - 1) as f32;
                animator.seek(share * model.rig().clip_duration(clip).unwrap_or(0.0));
                poses.push((clip.to_owned(), animator.time(), animator));
            }
        }
        let rows = poses.len().div_ceil(COLUMNS);
        let middle = Vec3::new(0.0, 0.5, 0.0);
        let pitch = options.pitch.to_radians();
        let distance = 26.0 + 5.0 * rows as f32;
        let camera = Camera {
            fov_y: 13f32.to_radians(),
            ..Camera::look_at(
                middle + Vec3::new(0.0, pitch.sin(), pitch.cos()) * distance,
                middle,
            )
        };
        Ok(Self {
            model,
            poses,
            sword: ctx.load_model(models.join("sword.gltf"))?,
            ground: ctx.create_mesh(&MeshData::checker_plane(
                60.0,
                60,
                Color::hex(0x8d9a86),
                Color::hex(0x86937f),
            ))?,
            camera,
            turn: options.angle.to_radians(),
        })
    }
}

impl Scene for Sheet {
    fn frame(&mut self, ctx: &mut Context) {
        ctx.set_camera(self.camera);
        ctx.draw(&self.ground, Mat4::IDENTITY, Color::WHITE);
        let rows = self.poses.len().div_ceil(COLUMNS);
        let painter = ctx.egui().layer_painter(egui::LayerId::background());
        for (i, (clip, time, animator)) in self.poses.iter().enumerate() {
            let column = (i % COLUMNS) as f32 - (COLUMNS - 1) as f32 * 0.5;
            let row = (i / COLUMNS) as f32 - (rows - 1) as f32 * 0.5;
            let at = SPACING * Vec3::new(column, 0.0, row);
            let transform = Mat4::from_translation(at) * Mat4::from_rotation_y(self.turn);
            ctx.draw_animated(&self.model, animator, transform, Color::WHITE);
            if let Some(hand) = animator.joint("hand_r") {
                ctx.draw(&self.sword, transform * hand, Color::WHITE);
            }
            if let Some(p) = ctx.world_to_screen(at + Vec3::Z * 1.2).visible() {
                painter.text(
                    egui::pos2(p.x, p.y),
                    egui::Align2::CENTER_CENTER,
                    format!("{clip} {time:.2}"),
                    egui::FontId::proportional(12.0),
                    egui::Color32::BLACK,
                );
            }
        }
    }
}
