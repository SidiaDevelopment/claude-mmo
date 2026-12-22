//! One model of any file, to see how the engine shows it.

use std::path::Path;

use engine::{Camera, Color, Context, Mat4, Mesh, MeshData, ModelError, Vec3};

use crate::options::Options;
use crate::Scene;

pub struct Viewer {
    model: Mesh,
    ground: Mesh,
    options: Options,
}

impl Viewer {
    pub fn new(ctx: &Context, path: &Path, options: &Options) -> Result<Self, ModelError> {
        Ok(Self {
            model: ctx.load_model(path)?,
            ground: ctx.create_mesh(&MeshData::checker_plane(
                200.0,
                200,
                Color::hex(0x8d9a86),
                Color::hex(0x86937f),
            ))?,
            options: options.clone(),
        })
    }
}

impl Scene for Viewer {
    fn frame(&mut self, ctx: &mut Context) {
        let (low, high) = self.model.bounds();
        let middle = (low + high) * 0.5;
        let target = middle + Vec3::new(self.options.target.0, 0.0, self.options.target.1);
        let (sin, cos) = self.options.angle.to_radians().sin_cos();
        let (up, level) = self.options.pitch.to_radians().sin_cos();
        let offset = Vec3::new(sin * level, up, cos * level) * self.options.distance;
        ctx.set_camera(Camera::look_at(target + offset, target));
        // A little lower, or a model with a floor would flicker with it.
        let ground = Mat4::from_translation(Vec3::Y * (low.y - 0.01));
        ctx.draw(&self.ground, ground, Color::WHITE);
        ctx.draw(&self.model, Mat4::IDENTITY, Color::WHITE);
    }
}
