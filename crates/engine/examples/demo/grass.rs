//! A field of real grass on ground with a texture: a path cut through it, bodies
//! that push it aside, the shadow of a box, and a dark corner in the light map.

use std::sync::Arc;
use std::time::Instant;

use engine::{
    AnimatedModel, Animator, Camera, Color, Context, Detail, Grass, GrassLight, GrassPatch,
    GrassPlant, GrassStyle, GrassView, GroundLightmap, Layer, Light, Lightmap, LightmapData,
    LightmapRect, LocalLight, Mat4, Material, Mesh, MeshData, ModelError, PlayMode, PointLight,
    TextureData, Vec2, Vec3, Vertex, Wind,
};

use crate::options::Options;
use crate::Scene;

/// Metres along one side of a patch.
const PATCH: f32 = 8.0;
/// Pixels along one side of the pictures, which cover two metres.
const SIDE: u32 = 256;
/// Pixels along one side of the light map.
const LIGHT: usize = 256;
const DARK: Vec2 = Vec2::new(-9.0, -7.0);

pub struct Field {
    ground: Mesh,
    crate_: Mesh,
    lightmap: Lightmap,
    patches: Vec<GrassPatch>,
    /// With where they stand.
    figures: Vec<(AnimatedModel, Animator, Vec3)>,
    lamp: Mesh,
    light: Option<LocalLight>,
    options: Options,
}

impl Field {
    pub fn new(ctx: &Context, options: &Options) -> Result<Self, ModelError> {
        let half = options.field * 0.5;
        let meadow = picture([0.24, 0.40, 0.13], 0.5)?;
        let style = GrassStyle {
            blades: options.blades,
            radius: 0.03 * (options.blades as f32).sqrt(),
            ground: mean(&meadow),
            root: mean(&meadow).scaled(0.65),
            tip: mean(&meadow).scaled(1.7),
            ..GrassStyle::default()
        };
        let light = GrassLight {
            lightmap: Some(GroundLightmap {
                at_origin: Vec2::splat(0.5),
                per_x: Vec2::X / options.field,
                per_z: Vec2::Y / options.field,
                rect: LightmapRect::FULL,
            }),
            cube: None,
        };
        let begin = Instant::now();
        let patches = patches(ctx, options, &ctx.create_grass(&style)?, &light)?;
        let plants: u32 = patches.iter().map(GrassPatch::plants).sum();
        println!(
            "{} patches with {plants} plants in {:.0} ms",
            patches.len(),
            begin.elapsed().as_secs_f64() * 1000.0
        );
        let figures = [
            ("player", Vec3::new(0.0, 0.0, 0.0)),
            ("wolf", Vec3::new(1.8, 0.0, -1.0)),
            ("bandit", Vec3::new(-2.2, 0.0, -1.6)),
        ];
        let figures = figures.into_iter().map(|(name, at)| {
            let path = options.assets.join(format!("models/{name}.gltf"));
            let model = ctx.load_animated_model(path)?;
            let mut animator = model.animator();
            animator.play(&options.clip, PlayMode::Loop, 0.0);
            Ok((model, animator, at))
        });
        Ok(Self {
            ground: ctx.create_mesh(&ground(half, meadow)?)?,
            crate_: ctx.create_mesh(
                &MeshData::cuboid(Vec3::new(2.0, 2.5, 2.0)).colored(Color::hex(0x9a7b52)),
            )?,
            lightmap: ctx.create_lightmap(&lightmap(options.field)?)?,
            patches,
            lamp: ctx.load_model(options.assets.join("models/lamp_post.gltf"))?,
            light: None,
            figures: figures.collect::<Result<_, ModelError>>()?,
            options: options.clone(),
        })
    }
}

impl Scene for Field {
    fn frame(&mut self, ctx: &mut Context) {
        let options = &self.options;
        let target = Vec3::new(options.target.0, options.look_at, options.target.1);
        let (sin, cos) = options.angle.to_radians().sin_cos();
        let (up, level) = options.pitch.to_radians().sin_cos();
        let offset = Vec3::new(sin * level, up, cos * level) * options.distance;
        ctx.set_camera(Camera::look_at(target + offset, target));
        let (up, level) = options.sun.0.to_radians().sin_cos();
        let (sin, cos) = options.sun.1.to_radians().sin_cos();
        ctx.set_light(Light {
            direction: -Vec3::new(sin * level, up, cos * level),
            ..Light::default()
        });
        ctx.set_lightmap(Some(&self.lightmap));

        let look = Color::WHITE.lit_by(LightmapRect::FULL);
        ctx.draw(&self.ground, Mat4::IDENTITY, look);
        let place = Mat4::from_translation(Vec3::new(5.0, 0.0, -4.0));
        ctx.draw(&self.crate_, place, Color::WHITE);
        for (model, animator, at) in &mut self.figures {
            match options.time {
                Some(time) => animator.seek(time),
                None => animator.update(ctx.frame_dt()),
            }
            ctx.draw_animated(model, animator, Mat4::from_translation(*at), Color::WHITE);
        }

        if options.lights.is_some_and(|n| n > 0) {
            let post = Vec3::new(-1.6, 0.0, 1.0);
            ctx.draw(&self.lamp, Mat4::from_translation(post), Color::WHITE);
            if self.light.is_none() {
                ctx.set_light_time(options.time.map(f64::from));
                let light = PointLight::lantern(post + crate::street::FLAME);
                self.light = Some(ctx.create_light(light));
            }
        }

        ctx.set_wind(Wind {
            time: options.time.map(f64::from),
            strength: options.wind,
            ..Wind::default()
        });
        ctx.set_grass_view(GrassView {
            fade_start: options.reach.0,
            fade_end: options.reach.1,
            shadows: options.grass_shadows,
            occlusion: options.grass_occlusion,
            ..GrassView::default()
        });
        ctx.set_grass_pushers(self.figures.iter().map(|(_, _, at)| (*at, 0.75)));
        for patch in &self.patches {
            ctx.draw_grass(patch, options.density);
        }
    }
}

/// How far from the middle of the path, in metres.
fn from_path(x: f32, z: f32) -> f32 {
    (x + 4.0 - 1.5 * (z * 0.18).sin()).abs()
}

fn patches(
    ctx: &Context,
    options: &Options,
    grass: &Grass,
    light: &GrassLight,
) -> Result<Vec<GrassPatch>, ModelError> {
    let half = options.field * 0.5;
    let along = (options.field / PATCH).ceil() as i32;
    let mut state = 1u32;
    let mut random = || {
        state = state.wrapping_mul(747_796_405).wrapping_add(2_891_336_453);
        ((state >> 16) & 0x7fff) as f32 / 32767.0
    };
    let count = (options.plants * PATCH * PATCH) as usize;
    let mut patches = Vec::new();
    for tile in 0..along * along {
        let corner = Vec2::new((tile % along) as f32, (tile / along) as f32) * PATCH - half;
        let mut plants = Vec::with_capacity(count);
        for _ in 0..count {
            let (x, z) = (corner.x + random() * PATCH, corner.y + random() * PATCH);
            let edge = (from_path(x, z) - 0.9) / 0.6;
            let look = [random(), random(), random(), random()];
            if x.abs() > half || z.abs() > half || edge < look[0] {
                continue;
            }
            // Taller in some places than in others.
            let field = 0.5 + 0.5 * (x * 0.7 + (z * 0.5).sin() * 2.0).sin() * (z * 0.6).cos();
            let shade = 0.8 + 0.4 * look[1];
            plants.push(GrassPlant {
                position: Vec3::new(x, 0.0, z),
                rotation: look[2] * std::f32::consts::TAU,
                slope: Vec2::ZERO,
                height: options.blade.0 * (0.65 + 0.25 * field + 0.25 * look[3]) * edge.min(1.0),
                width: options.blade.1,
                tint: Color::linear(shade * (0.9 + 0.3 * field), shade, shade * 0.9),
                dry: 0.0,
            });
        }
        if !plants.is_empty() {
            patches.push(ctx.create_grass_patch(grass, &plants, light)?);
        }
    }
    Ok(patches)
}

/// The meadow continues beyond the field, without grass.
fn ground(half: f32, meadow: Arc<TextureData>) -> Result<MeshData, ModelError> {
    const CELL: f32 = 1.0;
    let side = ((half + 40.0) / CELL) as i32;
    let mut mesh = MeshData::default();
    for j in -side..=side {
        for i in -side..=side {
            let (x, z) = (i as f32 * CELL, j as f32 * CELL);
            let map = |at: f32| (at / (2.0 * half) + 0.5).clamp(0.0, 1.0);
            mesh.vertices.push(Vertex {
                position: [x, 0.0, z],
                normal: [0.0, 1.0, 0.0],
                color: Color::WHITE.to_array(),
                uv: [x * 0.5, z * 0.5],
                lightmap_uv: [map(x), map(z)],
                layers: [1.4 - from_path(x, z), 0.0],
                ..Default::default()
            });
        }
    }
    let row = 2 * side as u32 + 1;
    for j in 0..row - 1 {
        for i in 0..row - 1 {
            let a = j * row + i;
            mesh.indices
                .extend([a + row, a + row + 1, a + 1, a + row, a + 1, a]);
        }
    }
    let material = Material {
        layers: vec![Layer {
            texture: picture([0.42, 0.32, 0.21], 0.4)?,
            scale: 1.0,
            relief: 0.3,
            detail: Detail::default(),
        }],
        ..Material::new(meadow)
    };
    Ok(mesh.textured(material))
}

fn picture(color: [f32; 3], contrast: f32) -> Result<Arc<TextureData>, ModelError> {
    let pixels = (0..SIDE * SIDE).flat_map(|i| {
        let noise = (i.wrapping_mul(2_654_435_761) ^ (i >> 7).wrapping_mul(40_503)) >> 24;
        let shade = 1.0 + contrast * (noise as f32 / 255.0 - 0.5);
        let [r, g, b] = color.map(|c| (c * shade * 255.0) as u8);
        [r, g, b, 255]
    });
    TextureData::new(SIDE, SIDE, pixels.collect()).map(Arc::new)
}

/// What the texture looks like from far away.
fn mean(texture: &TextureData) -> Color {
    let mut sum = Vec3::ZERO;
    for [r, g, b, _] in texture.pixels().as_chunks::<4>().0 {
        let color = Color::srgb(*r as f32 / 255.0, *g as f32 / 255.0, *b as f32 / 255.0);
        sum += Vec3::new(color.r, color.g, color.b);
    }
    let mean = sum / (SIDE * SIDE) as f32;
    Color::linear(mean.x, mean.y, mean.z)
}

fn lightmap(field: f32) -> Result<LightmapData, ModelError> {
    let light: Vec<_> = (0..LIGHT * LIGHT)
        .map(|i| {
            let at = |i: usize| ((i as f32 + 0.5) / LIGHT as f32 - 0.5) * field;
            let place = Vec2::new(at(i % LIGHT), at(i / LIGHT));
            let open = ((place.distance(DARK) - 2.0) / 4.0).clamp(0.12, 1.0);
            [0.40, 0.48, 0.62].map(|c| c * open)
        })
        .collect();
    LightmapData::new(LIGHT as u32, LIGHT as u32, &light)
}
