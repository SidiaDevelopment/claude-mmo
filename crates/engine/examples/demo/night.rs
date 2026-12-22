//! For local lights: a campfire with people and metal around it, a spell that
//! flies along a wall, one that strikes, a portal, and many lights at once. With
//! `--time` the picture is always the same. The light of the night comes from
//! `--sky --sun -20,80`.

use engine::{
    AnimatedModel, Animator, Camera, Color, Cone, Context, Detail, Emitter, LocalLight, Mat4,
    Material, Mesh, MeshData, ModelError, ParticleStyle, PlayMode, PointLight, Sway, TextureData,
    Vec3, Wind,
};

use crate::options::Options;
use crate::surface::ball;
use crate::Scene;

/// Metres that the spell flies in a second.
const SPEED: f32 = 6.0;
const FIRE: Vec3 = Vec3::new(0.0, 0.7, 0.0);

pub struct Night {
    things: Vec<(Mesh, Mat4)>,
    figures: Vec<(AnimatedModel, Animator, Mat4)>,
    glow: Mesh,
    lights: Vec<LocalLight>,
    emitters: Vec<Emitter>,
    /// So that the first frame can begin them.
    begun: bool,
    options: Options,
}

fn at(x: f32, y: f32, z: f32) -> Mat4 {
    Mat4::from_translation(Vec3::new(x, y, z))
}

fn part(n: u32) -> f32 {
    let n = n.wrapping_mul(747_796_405).wrapping_add(2_891_336_453);
    let n = ((n >> ((n >> 28) + 4)) ^ n).wrapping_mul(277_803_737);
    (n >> 12) as f32 / (1u32 << 20) as f32
}

impl Night {
    pub fn new(ctx: &Context, options: &Options) -> Result<Self, ModelError> {
        let model = |name: &str| ctx.load_model(options.assets.join(format!("models/{name}.gltf")));
        let shape = |data: MeshData| ctx.create_mesh(&data);
        let metal = |color: Color, roughness| {
            let material = Material {
                detail: Detail {
                    roughness,
                    metallic: 1.0,
                    ..Detail::default()
                },
                ..Material::new(TextureData::white())
            };
            shape(ball(0.3).colored(color).textured(material))
        };
        let mut things = vec![(
            shape(MeshData::checker_plane(
                200.0,
                200,
                Color::hex(0x6f7a58),
                Color::hex(0x687352),
            ))?,
            Mat4::IDENTITY,
        )];
        let mut figures = Vec::new();
        let mut figure = |name: &str, x: f32, z: f32, angle: f32| {
            let path = options.assets.join(format!("models/{name}.gltf"));
            let model = ctx.load_animated_model(path)?;
            let mut animator = model.animator();
            animator.play(&options.clip, PlayMode::Loop, 0.0);
            figures.push((
                model,
                animator,
                at(x, 0.0, z) * Mat4::from_rotation_y(angle),
            ));
            Ok::<_, ModelError>(())
        };
        match options.night.as_deref() {
            Some("fire") => {
                let log =
                    MeshData::cuboid(Vec3::new(0.12, 0.12, 0.9)).colored(Color::hex(0x4a3320));
                let log = shape(log)?;
                for i in 0..3 {
                    let turn = Mat4::from_rotation_y(i as f32 * 1.05);
                    things.push((log.clone(), at(0.0, 0.05 + 0.05 * i as f32, 0.0) * turn));
                }
                let steel = metal(Color::linear(0.75, 0.76, 0.78), 0.35)?;
                let rough = metal(Color::linear(0.75, 0.76, 0.78), 0.6)?;
                // At 1, 3 and 6 metres, each looking at the fire.
                for (name, distance, angle) in [
                    ("player", 1.0f32, 2.5f32),
                    ("merchant", 3.0, 1.0),
                    ("bandit", 6.0, -0.3),
                ] {
                    let (x, z) = (distance * angle.sin(), distance * angle.cos());
                    figure(name, x, z, angle + std::f32::consts::PI)?;
                    let beside = angle + 0.75 / distance;
                    let (x, z) = (distance * beside.sin(), distance * beside.cos());
                    things.push((steel.clone(), at(x, 0.3, z)));
                    let beside = angle + 1.4 / distance;
                    let (x, z) = (distance * beside.sin(), distance * beside.cos());
                    things.push((rough.clone(), at(x, 0.3, z)));
                }
                things.push((model("house")?, at(-2.0, 0.0, -11.0)));
                things.push((
                    model("tree_conifer")?.swaying(Sway::default()),
                    at(6.0, 0.0, -5.0),
                ));
                things.push((model("barrel")?, at(-2.4, 0.0, -1.6)));
            }
            Some("wall") => {
                let stone = model("house_stone")?;
                for i in 0..4 {
                    things.push((stone.clone(), at(-15.0 + 11.0 * i as f32, 0.0, -6.5)));
                }
                figure("player", -2.0, 0.6, 1.6)?;
            }
            Some("portal") => {
                things.push((model("portal")?, at(0.0, 0.0, -1.0)));
                things.push((model("rock_tall")?, at(-3.4, 0.0, -0.6)));
                things.push((model("barrel")?, at(2.6, 0.0, 0.8)));
                things.push((
                    metal(Color::linear(0.75, 0.76, 0.78), 0.35)?,
                    at(1.5, 0.3, 1.8),
                ));
                things.push((model("house_stone")?, at(0.0, 0.0, -9.0)));
                figure("player", -1.0, 2.4, 0.4)?;
            }
            Some("spot") => {
                things.push((model("house")?, at(0.0, 0.0, -6.0)));
                things.push((model("barrel")?, at(-3.4, 0.0, 0.4)));
                things.push((model("crate")?, at(3.0, 0.0, 2.2)));
                figure("player", 2.4, 1.0, 0.4)?;
            }
            Some("many") => {
                let things_there = [model("crate")?, model("barrel")?, model("rock")?];
                for i in 0..300 {
                    let place = at(
                        70.0 * part(i * 3) - 35.0,
                        0.0,
                        20.0 - 90.0 * part(i * 3 + 1),
                    ) * Mat4::from_rotation_y(part(i * 3 + 2) * 6.0);
                    things.push((things_there[i as usize % 3].clone(), place));
                }
                figure("player", 0.0, 0.0, 0.4)?;
            }
            other => {
                let what = other.unwrap_or_default();
                return Err(ModelError::InvalidMesh(format!("unknown night {what}")));
            }
        }
        Ok(Self {
            things,
            figures,
            glow: shape(
                MeshData::sphere(0.14, 24)
                    .colored(Color::hex(0x60b0ff))
                    .glowing(),
            )?,
            lights: Vec::new(),
            emitters: Vec::new(),
            begun: false,
            options: options.clone(),
        })
    }

    fn begin(&mut self, ctx: &mut Context) {
        let now = self.options.time.map(f64::from);
        ctx.set_particle_time(now);
        ctx.set_light_time(now);
        match self.options.night.as_deref() {
            Some("fire") => {
                let fire = ParticleStyle {
                    rate: 90.0,
                    size: [0.7, 0.25],
                    area: engine::SpawnArea::Disc(0.25),
                    ..ParticleStyle::fire()
                };
                self.emitters
                    .push(ctx.create_emitter(&fire, at(0.0, 0.2, 0.0)));
                let smoke = ParticleStyle::smoke();
                self.emitters
                    .push(ctx.create_emitter(&smoke, at(0.0, 1.0, 0.0)));
                self.light(ctx, PointLight::campfire(FIRE));
            }
            Some("portal") => {
                let blue = Color::linear(0.25, 0.70, 1.0);
                // On both sides of it.
                for z in [0.2, -2.2] {
                    self.light(ctx, PointLight::portal(Vec3::new(0.0, 1.6, z), blue));
                }
            }
            Some("spot") => {
                for x in [-2.9, 2.9] {
                    let window = PointLight::window(Vec3::new(x, 1.9, -1.7), Vec3::Z);
                    self.light(ctx, window);
                }
                let above = PointLight {
                    intensity: 14.0,
                    radius: 9.0,
                    shadows: true,
                    cone: Some(Cone {
                        direction: Vec3::new(0.25, -1.0, 0.1),
                        inner: 18.0,
                        outer: 26.0,
                    }),
                    ..PointLight::default()
                };
                let position = Vec3::new(1.4, 4.5, 0.9);
                self.light(ctx, PointLight { position, ..above });
            }
            Some("wall") if self.options.flash.is_none() => {
                let blue = Color::linear(0.25, 0.55, 1.0);
                let spell = PointLight {
                    shadows: true,
                    ..PointLight::spell(Vec3::ZERO, blue)
                };
                self.light(ctx, spell);
            }
            Some("many") => {
                for i in 0..self.options.lights.unwrap_or(200) {
                    let n = 5000 + i * 7;
                    let position = Vec3::new(
                        60.0 * part(n) - 30.0,
                        0.6 + 1.4 * part(n + 1),
                        12.0 - 70.0 * part(n + 2),
                    );
                    let color = |k| 0.1 + 0.9 * part(n + k);
                    let color = Color::linear(color(3), color(4), color(5));
                    let light = PointLight {
                        shadows: true,
                        cone: (i % 5 == 0).then_some(Cone {
                            direction: Vec3::new(0.3, -1.0, 0.0),
                            inner: 25.0,
                            outer: 40.0,
                        }),
                        ..PointLight::spell(position, color)
                    };
                    self.light(ctx, light);
                }
            }
            _ => {}
        }
        if let (Some("wall"), Some(age)) = (self.options.night.as_deref(), self.options.flash) {
            let place = self.spell(self.options.time.unwrap_or(0.0));
            let before = now.map(|now| now - f64::from(age));
            ctx.set_particle_time(before);
            ctx.set_light_time(before);
            ctx.burst(&ParticleStyle::sparks(), Mat4::from_translation(place), 40);
            let strike = PointLight {
                intensity: 30.0,
                radius: 12.0,
                ..PointLight::spell(place, Color::linear(1.0, 0.5, 0.2))
            };
            ctx.flash(strike, 0.5);
            ctx.set_particle_time(now);
            ctx.set_light_time(now);
        }
    }

    fn light(&mut self, ctx: &mut Context, light: PointLight) {
        self.lights.push(ctx.create_light(light));
    }

    fn spell(&self, time: f32) -> Vec3 {
        Vec3::new(-9.0 + (time * SPEED) % 24.0, 1.5, -1.0)
    }
}

impl Scene for Night {
    fn frame(&mut self, ctx: &mut Context) {
        let options = &self.options;
        let target = Vec3::new(options.target.0, options.look_at, options.target.1);
        let (sin, cos) = options.angle.to_radians().sin_cos();
        let (up, level) = options.pitch.to_radians().sin_cos();
        let offset = Vec3::new(sin * level, up, cos * level) * options.distance;
        ctx.set_camera(Camera::look_at(target + offset, target));
        ctx.set_wind(Wind {
            time: options.time.map(f64::from),
            ..Wind::default()
        });
        if !self.begun && options.lights != Some(0) {
            self.begun = true;
            self.begin(ctx);
        }
        for (mesh, place) in &self.things {
            ctx.draw(mesh, *place, Color::WHITE);
        }
        for (model, animator, at) in &mut self.figures {
            match self.options.time {
                Some(time) => animator.seek(time),
                None => animator.update(ctx.frame_dt()),
            }
            ctx.draw_animated(model, animator, *at, Color::WHITE);
        }
        if self.options.night.as_deref() == Some("wall") && self.options.flash.is_none() {
            let time = self.options.time.unwrap_or(ctx.elapsed() as f32);
            let place = self.spell(time);
            ctx.draw(&self.glow, Mat4::from_translation(place), Color::WHITE);
            if let Some(light) = self.lights.first() {
                ctx.place_light(light, place);
                // Another one the other way, without a shadow.
                let back = Vec3::new(6.0 - place.x, 0.8, 1.5);
                ctx.draw(
                    &self.glow,
                    Mat4::from_translation(back),
                    Color::linear(1.0, 0.1, 0.1),
                );
                ctx.draw_light(PointLight::spell(back, Color::linear(1.0, 0.2, 0.25)));
            }
        }
    }
}
