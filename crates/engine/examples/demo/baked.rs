//! Baked light without a baker: a light map and ambient cubes that are made up
//! so that a mistake in placing them is easy to see. The ground has a material
//! with layers.

use std::sync::Arc;

use engine::{
    AmbientCube, AnimatedModel, Animator, Camera, Color, Context, Detail, Layer, Lightmap,
    LightmapData, LightmapRect, Mat4, Material, Mesh, MeshData, ModelError, PlayMode, TextureData,
    Vec2, Vec3, Vertex,
};

use crate::options::Options;
use crate::Scene;

/// Each of the two rooms has half of the light map.
const HALF: usize = 384;
const HEIGHT: usize = 128;

pub struct Baked {
    ground: Mesh,
    room: Mesh,
    ball: Mesh,
    wolf: AnimatedModel,
    animator: Animator,
    lightmap: Lightmap,
    options: Options,
}

impl Baked {
    pub fn new(ctx: &Context, options: &Options) -> Result<Self, ModelError> {
        let wolf = ctx.load_animated_model(options.assets.join("models/wolf.gltf"))?;
        let mut animator = wolf.animator();
        animator.play(&options.clip, PlayMode::Loop, 0.0);
        Ok(Self {
            ground: ctx.create_mesh(&ground()?)?,
            room: ctx.create_mesh(&room())?,
            ball: ctx.create_mesh(&MeshData::sphere(0.6, 48))?,
            animator,
            wolf,
            lightmap: ctx.create_lightmap(&lightmap()?)?,
            options: options.clone(),
        })
    }
}

impl Scene for Baked {
    fn frame(&mut self, ctx: &mut Context) {
        match self.options.time {
            Some(time) => self.animator.seek(time),
            None => self.animator.update(ctx.frame_dt()),
        }
        let target = Vec3::new(self.options.target.0, 1.0, self.options.target.1);
        let (sin, cos) = self.options.angle.to_radians().sin_cos();
        let (up, level) = self.options.pitch.to_radians().sin_cos();
        let offset = Vec3::new(sin * level, up, cos * level) * self.options.distance;
        ctx.set_camera(Camera::look_at(target + offset, target));
        ctx.set_lightmap(Some(&self.lightmap));

        ctx.draw(&self.ground, Mat4::IDENTITY, Color::WHITE);
        // One mesh, one draw call, two places in the light map.
        let half = |left: f32| LightmapRect {
            offset: Vec2::new(left, 0.0),
            scale: Vec2::new(0.5, 1.0),
        };
        let at = |x: f32, z: f32| Mat4::from_translation(Vec3::new(x, 0.0, z));
        ctx.draw_instanced(
            &self.room,
            [(-3.0, 0.0), (3.0, 0.5)]
                .map(|(x, left)| (at(x, -2.5), Color::WHITE.lit_by(half(left)))),
        );

        let (dark, dim) = (Color::BLACK, Color::WHITE.scaled(0.25));
        let (red, blue) = (
            Color::linear(1.2, 0.1, 0.05),
            Color::linear(0.05, 0.15, 1.2),
        );
        // Red from the left and blue from the right, and the other way round.
        let cubes = [
            AmbientCube::new([blue, red, dim, dark, dim, dim]),
            AmbientCube::new([red, blue, dim, dark, dim, dim]),
        ];
        for (x, cube) in [-3.6, 2.4].into_iter().zip(cubes) {
            let turned = at(x, 2.6) * Mat4::from_rotation_y(0.4);
            let look = Color::WHITE.lit_by(cube);
            ctx.draw_animated(&self.wolf, &self.animator, turned, look);
            ctx.draw(&self.ball, at(x + 1.6, 2.2), look);
        }
        // Without baked light, for comparison.
        ctx.draw(&self.ball, at(0.0, 0.8), Color::WHITE);
    }
}

/// A floor and two walls, each with a third of the light map coordinates.
fn room() -> MeshData {
    let (w, h, d) = (4.0, 2.4, 3.6);
    let p = |x: f32, y: f32, z: f32| Vec3::new((x - 0.5) * w, y * h + 0.02, (z - 0.5) * d);
    let mut mesh = MeshData::default();
    // Bottom left, bottom right, top right, top left as seen from inside.
    mesh.push_quad([p(0., 0., 1.), p(1., 0., 1.), p(1., 0., 0.), p(0., 0., 0.)]);
    mesh.push_quad([p(0., 0., 0.), p(1., 0., 0.), p(1., 1., 0.), p(0., 1., 0.)]);
    mesh.push_quad([p(0., 0., 1.), p(0., 0., 0.), p(0., 1., 0.), p(0., 1., 1.)]);
    for (i, corner) in mesh.vertices.iter_mut().enumerate() {
        let [u, v] = [[0.0, 1.0], [1.0, 1.0], [1.0, 0.0], [0.0, 0.0]][i % 4];
        corner.lightmap_uv = [((i / 4) as f32 + u) / 3.0, v];
    }
    mesh
}

/// On the left: red in the top left corner of each surface, getting brighter to
/// the right, with a dark spot. On the right: the same in green, much brighter.
fn lightmap() -> Result<LightmapData, ModelError> {
    let mut light = Vec::with_capacity(HALF * 2 * HEIGHT);
    for y in 0..HEIGHT {
        for x in 0..HALF * 2 {
            let surface = (HALF / 3) as f32;
            let u = (x as f32 % surface) / surface;
            let v = y as f32 / HEIGHT as f32;
            let spot = (Vec2::new(u, v) - Vec2::new(0.65, 0.6)).length();
            let shade = ((spot - 0.12) / 0.15).clamp(0.05, 1.0) * (0.2 + 0.8 * u);
            let corner = u < 0.2 && v < 0.2;
            light.push(match (x < HALF, corner) {
                (true, true) => [0.9, 0.0, 0.0],
                (true, false) => [0.9, 0.7, 0.4].map(|c| c * shade),
                (false, true) => [0.0, 2.0, 0.0],
                (false, false) => [0.8, 1.6, 2.4].map(|c| c * shade),
            });
        }
    }
    LightmapData::new((HALF * 2) as u32, HEIGHT as u32, &light)
}

/// Grass, with a path of earth from the front to the back and paved from the
/// left to the right.
fn ground() -> Result<MeshData, ModelError> {
    const CELLS: i32 = 40;
    let picture = |pixel: fn(f32, f32) -> [f32; 3]| -> Result<_, ModelError> {
        let pixels = (0..128 * 128).flat_map(|i| {
            let [r, g, b] = pixel((i % 128) as f32 / 128.0, (i / 128) as f32 / 128.0);
            [r, g, b, 1.0].map(|c| (c * 255.0) as u8)
        });
        Ok(Arc::new(TextureData::new(128, 128, pixels.collect())?))
    };
    fn noise(u: f32, v: f32) -> f32 {
        ((u * 127.1 + v * 311.7).sin() * 43758.547).fract().abs()
    }
    let grass = picture(|u, v| [0.28, 0.5, 0.2].map(|c| c * (0.8 + 0.4 * noise(u, v))))?;
    let earth = picture(|u, v| [0.55, 0.4, 0.26].map(|c| c * (0.6 + 0.4 * noise(u, v))))?;
    let stones = picture(|u, v| {
        let row = (v * 4.0).floor();
        let across = (u * 2.0 + row * 0.5).fract();
        let joint = across.min(1.0 - across).min((v * 4.0).fract() * 0.5);
        [0.75, 0.72, 0.68].map(|c| if joint < 0.06 { c * 0.3 } else { c })
    })?;
    let material = Material {
        layers: vec![
            Layer {
                texture: earth,
                scale: 1.0,
                relief: 0.3,
                detail: Detail::default(),
            },
            Layer {
                texture: stones,
                scale: 0.5,
                relief: 0.8,
                detail: Detail::default(),
            },
        ],
        ..Material::new(grass)
    };
    let mut mesh = MeshData::default();
    for z in -CELLS..=CELLS {
        for x in -CELLS..=CELLS {
            let at = Vec2::new(x as f32, z as f32) * 0.5;
            mesh.vertices.push(Vertex {
                position: [at.x, 0.0, at.y],
                normal: [0.0, 1.0, 0.0],
                color: Color::WHITE.to_array(),
                uv: at.to_array(),
                layers: [
                    1.4 - at.x.abs(),
                    1.6 - (at.y - 4.5 - (at.x * 0.6).sin() * 0.4).abs(),
                ],
                ..Default::default()
            });
        }
    }
    let side = 2 * CELLS as u32 + 1;
    for z in 0..side - 1 {
        for x in 0..side - 1 {
            let i = z * side + x;
            let below = i + side;
            mesh.indices
                .extend([below, below + 1, i + 1, below, i + 1, i]);
        }
    }
    Ok(mesh.textured(material))
}
