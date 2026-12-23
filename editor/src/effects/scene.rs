//! What stands in the preview besides the effect: a ground with squares of one
//! metre, the caster, the target and, for a sword trail, a blade.

use std::path::Path;

use engine::{
    AnimatedModel, Animator, Atmosphere, Bloom, Color, Context, Light, Mat4, Mesh, MeshData,
    ModelError, PlayMode, Vec3,
};

use vfx::Point;

use super::swing;

/// Metres: the side of the part of the ground that has squares of one metre,
/// darker and lighter in blocks of five by five. The far view shows about 60 m.
const GROUND: f32 = 140.0;
const CELLS: u32 = 140;
/// Metres: the side of the plain ground around it, to the horizon.
const BEYOND: f32 = 3000.0;

pub struct Scene {
    ground: Mesh,
    beyond: Mesh,
    /// The caster, if the game's model could be loaded...
    figure: Option<(AnimatedModel, Animator, f32)>,
    /// ...and what stands for it and for the target otherwise.
    post: Mesh,
    ring: Mesh,
    blade: Mesh,
    /// Why there is no figure.
    pub problem: Option<String>,
}

/// The ground: squares of one metre in two shades that are close to each
/// other, a little lighter where a block of five by five begins. Enough to
/// see sizes, light and what bends, without drowning the effect.
fn ground() -> MeshData {
    let edge = |i: u32| (i as f32 / CELLS as f32 - 0.5) * GROUND;
    let mut mesh = MeshData::default();
    for z in 0..CELLS {
        for x in 0..CELLS {
            let (x0, x1, z0, z1) = (edge(x), edge(x + 1), edge(z), edge(z + 1));
            mesh.push_quad([
                Vec3::new(x0, 0.0, z1),
                Vec3::new(x1, 0.0, z1),
                Vec3::new(x1, 0.0, z0),
                Vec3::new(x0, 0.0, z0),
            ]);
            let block = (x / 5 + z / 5) % 2 == 0;
            let square = (x + z) % 2 == 0;
            let shade = match (block, square) {
                (true, true) => 0x5b6156,
                (true, false) => 0x535a4f,
                (false, true) => 0x4d5449,
                (false, false) => 0x464d43,
            };
            let color = Color::hex(shade).to_array();
            for vertex in mesh.vertices.iter_mut().rev().take(4) {
                vertex.color = color;
            }
        }
    }
    mesh
}

impl Scene {
    pub fn new(ctx: &Context, assets: Option<&Path>) -> Result<Self, ModelError> {
        let mut problem = None;
        let figure = match assets {
            Some(assets) => match ctx.load_animated_model(assets.join("models/player.gltf")) {
                Ok(model) => {
                    let mut animator = Animator::new(model.rig());
                    animator.play("idle", PlayMode::Loop, 0.0);
                    let length = model.rig().clip_duration("idle").unwrap_or(0.0);
                    Some((model, animator, length))
                }
                Err(error) => {
                    problem = Some(format!("The figure could not be loaded: {error}"));
                    None
                }
            },
            None => {
                problem = Some("The assets were not found: a post stands for the caster.".into());
                None
            }
        };
        let post = MeshData::capsule(0.3, 1.8, 16).colored(Color::hex(0xb9ad98));
        let ring = MeshData::ring(0.72, 0.8, 48).colored(Color::hex(0xd8d2c4));
        // From its base along +Y, as the points of a blade are turned.
        let blade = MeshData::cuboid(Vec3::new(0.035, swing::BLADE_LENGTH, 0.012))
            .transformed(Mat4::from_translation(Vec3::Y * swing::BLADE_LENGTH * 0.5))
            .colored(Color::hex(0xc9d0d8));
        Ok(Self {
            ground: ctx.create_mesh(&ground())?,
            beyond: ctx.create_mesh(&MeshData::plane(BEYOND).colored(Color::hex(0x4f564b)))?,
            figure,
            post: ctx.create_mesh(&post)?,
            ring: ctx.create_mesh(&ring)?,
            blade: ctx.create_mesh(&blade)?,
            problem,
        })
    }

    /// The light of the preview. Call it in every frame, or once.
    pub fn light(ctx: &mut Context, day: bool) {
        let mut atmosphere = Atmosphere {
            // The far view is 60 m away from what it shows.
            fog_start: 140.0,
            fog_end: 420.0,
            ..Atmosphere::default()
        };
        let mut light = Light {
            direction: Vec3::new(-0.45, -1.0, -0.7),
            ..Light::default()
        };
        if day {
            ctx.set_sky_color(Color::hex(0x6fa4dc));
        } else {
            // Dusk: dark enough for light to glow, bright enough to see the
            // figure and the squares.
            light.color = Color::linear(0.34, 0.27, 0.30);
            atmosphere.sky_light = Color::linear(0.13, 0.16, 0.26);
            atmosphere.ground_light = Color::linear(0.06, 0.06, 0.07);
            atmosphere.fog_color = Color::hex(0x2c3048);
            ctx.set_sky_color(Color::hex(0x161a30));
        }
        ctx.set_sky(None);
        ctx.set_light(light);
        ctx.set_atmosphere(atmosphere);
        ctx.set_bloom(Some(Bloom::default()));
    }

    /// Draws everything for this frame. `time` is that of the effect; `blade`
    /// where the base of its blade is, if it has one.
    pub fn draw(&mut self, ctx: &mut Context, time: f64, blade: Option<Point>) {
        ctx.draw(&self.ground, Mat4::IDENTITY, Color::WHITE);
        let below = Mat4::from_translation(Vec3::Y * -0.05);
        ctx.draw(&self.beyond, below, Color::WHITE);
        match &mut self.figure {
            Some((model, animator, length)) => {
                // Its pose follows from the time alone, as everything does.
                if *length > 0.0 {
                    animator.seek(time.rem_euclid(f64::from(*length)) as f32);
                }
                ctx.draw_animated(model, animator, Mat4::IDENTITY, Color::WHITE);
            }
            None => ctx.draw(&self.post, Mat4::IDENTITY, Color::WHITE),
        }
        // The target: a post of the height of a person in a ring.
        let target = Mat4::from_translation(swing::target());
        ctx.draw(&self.post, target, Color::hex(0xa8b4c8));
        let lifted = Mat4::from_translation(swing::target() + Vec3::Y * 0.02);
        ctx.draw(&self.ring, lifted, Color::WHITE);
        if let Some(base) = blade {
            let place = Mat4::from_rotation_translation(base.rotation, base.position);
            ctx.draw(&self.blade, place, Color::WHITE);
        }
    }
}
