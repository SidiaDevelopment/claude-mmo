//! A long street between trees and houses, with bushes, flowers and grass: for
//! the shadows of the sun near and far, and for plants in the wind.

use engine::{
    AnimatedModel, Animator, Camera, Color, Context, Emitter, GrassLight, GrassPatch, GrassPlant,
    GrassStyle, GrassView, Light, LocalLight, Mat4, Mesh, MeshData, ModelError, ParticleStyle,
    PlayMode, PointLight, Sway, SwayParts, Vec2, Vec3, Wind,
};

use crate::options::Options;
use crate::Scene;

/// Metres along one side of a patch of grass.
const PATCH: f32 = 8.0;
/// In the model of the lamp post.
pub const FLAME: Vec3 = Vec3::new(0.58, 2.1, 0.0);

pub struct Street {
    /// With where they stand.
    things: Vec<(Mesh, Vec<Mat4>)>,
    ground: Mesh,
    figures: Vec<(AnimatedModel, Animator, Mat4)>,
    patches: Vec<GrassPatch>,
    /// Tops of the chimneys that smoke.
    chimneys: Vec<Mat4>,
    smoke: Vec<Emitter>,
    lamps: Vec<Vec3>,
    lights: Vec<LocalLight>,
    options: Options,
}

/// Always the same numbers.
struct Random(u32);

impl Random {
    fn part(&mut self) -> f32 {
        self.0 = self.0.wrapping_mul(747_796_405).wrapping_add(2_891_336_453);
        ((self.0 >> 16) & 0x7fff) as f32 / 32767.0
    }
}

fn place(x: f32, z: f32, angle: f32, scale: f32) -> Mat4 {
    Mat4::from_translation(Vec3::new(x, 0.0, z))
        * Mat4::from_rotation_y(angle)
        * Mat4::from_scale(Vec3::splat(scale))
}

impl Street {
    pub fn new(ctx: &Context, options: &Options) -> Result<Self, ModelError> {
        let load = |name: &str| ctx.load_model(options.assets.join(format!("models/{name}.gltf")));
        let plant = |name: &str, strength: f32, flutter: f32| {
            let mesh = load(name)?;
            Ok::<_, ModelError>(if options.sway > 0.0 {
                mesh.swaying(Sway {
                    strength: strength * options.sway,
                    flutter: flutter * options.sway,
                    translucency: options.through,
                    parts: SwayParts::Leaves,
                    ..Sway::default()
                })
            } else {
                mesh
            })
        };
        let mut random = Random(5);
        // The street runs towards -Z.
        let (mut oaks, mut conifers) = (Vec::new(), Vec::new());
        let (mut houses, mut stone_houses) = (Vec::new(), Vec::new());
        for i in 0..11 {
            let z = 4.0 - 15.0 * i as f32;
            let turn = random.part() * 6.0;
            oaks.push(place(-7.0, z, turn, 0.9 + 0.3 * random.part()));
            conifers.push(place(8.0, z - 5.0, turn, 0.9 + 0.3 * random.part()));
            let list = if i % 2 == 0 {
                &mut houses
            } else {
                &mut stone_houses
            };
            let side = std::f32::consts::FRAC_PI_2;
            list.push(place(-17.0, z - 8.0, side, 1.0));
            list.push(place(18.0, z - 12.0, -side, 1.0));
        }
        let mut forest = |out: &mut Vec<Mat4>, count: usize| {
            for _ in 0..count {
                let x = 28.0 + 60.0 * random.part();
                let x = if random.part() < 0.5 { x } else { -x };
                let z = 20.0 - 180.0 * random.part();
                out.push(place(x, z, random.part() * 6.0, 0.8 + 0.5 * random.part()));
            }
        };
        forest(&mut oaks, 60);
        forest(&mut conifers, 90);
        let (mut bushes, mut red, mut blue) = (Vec::new(), Vec::new(), Vec::new());
        for i in 0..70 {
            let side = if i % 2 == 0 { -1.0 } else { 1.0 };
            let z = 6.0 - 2.4 * i as f32;
            bushes.push(place(
                side * (4.4 + 1.5 * random.part()),
                z,
                random.part() * 6.0,
                0.8 + 0.5 * random.part(),
            ));
            for list in [&mut red, &mut blue] {
                let x = side * (2.8 + 1.5 * random.part());
                let z = z + 1.2 * random.part();
                list.push(place(x, z, random.part() * 6.0, 0.9 + 0.4 * random.part()));
            }
        }
        let figures = [
            ("player", place(0.0, 0.0, 0.4, 1.0)),
            ("wolf", place(1.7, -1.2, -0.7, 1.0)),
            ("bandit", place(-1.3, -14.0, 0.0, 1.0)),
            ("merchant", place(1.2, -33.0, 0.0, 1.0)),
        ];
        let figures = figures.into_iter().map(|(name, at)| {
            let path = options.assets.join(format!("models/{name}.gltf"));
            let model = ctx.load_animated_model(path)?;
            let mut animator = model.animator();
            animator.play(&options.clip, PlayMode::Loop, 0.0);
            Ok::<_, ModelError>((model, animator, at))
        });
        // The crown of a tree with a trunk of its own only touches it.
        let (trunks, crowns) = (oaks.clone(), oaks);
        let house = load("house")?;
        let (mut lamps, mut chimneys) = (Vec::new(), Vec::new());
        if options.lamps {
            for i in 0..11 {
                let side = if i % 2 == 0 { -1.0 } else { 1.0 };
                lamps.push(place(side * 2.6, -1.0 - 12.0 * i as f32, 0.0, 1.0));
            }
            let top = Vec3::new(2.9, house.bounds().1.y, -1.2);
            chimneys.extend(houses.iter().map(|at| *at * Mat4::from_translation(top)));
        }
        // In the middle of the glass of the lantern.
        let flames = lamps.iter().map(|at| at.transform_point3(FLAME)).collect();
        Ok(Self {
            things: vec![
                (load("lamp_post")?, lamps),
                (load("tree_oak_trunk")?, trunks),
                (plant("tree_oak_crown", 0.12, 0.02)?, crowns),
                (plant("tree_conifer", 0.08, 0.015)?, conifers),
                (house, houses),
                (load("house_stone")?, stone_houses),
                (plant("bush", 0.25, 0.015)?, bushes),
                (plant("flowers_red", 0.5, 0.01)?, red),
                (plant("flowers_blue", 0.5, 0.01)?, blue),
            ],
            ground: ctx
                .create_mesh(&MeshData::plane(500.0).colored(Color::linear(0.10, 0.17, 0.05)))?,
            figures: figures.collect::<Result<_, _>>()?,
            patches: if options.plants > 0.0 {
                grass(ctx, options, &mut random)?
            } else {
                Vec::new()
            },
            lamps: flames,
            lights: Vec::new(),
            chimneys,
            smoke: Vec::new(),
            options: options.clone(),
        })
    }
}

fn grass(
    ctx: &Context,
    options: &Options,
    random: &mut Random,
) -> Result<Vec<GrassPatch>, ModelError> {
    let ground = Color::linear(0.10, 0.17, 0.05);
    let style = ctx.create_grass(&GrassStyle {
        blades: options.blades,
        radius: 0.05,
        ground,
        root: ground.scaled(0.65),
        tip: ground.scaled(1.7),
        ..GrassStyle::default()
    })?;
    let count = (options.plants * PATCH * PATCH) as usize;
    let mut patches = Vec::new();
    for tile in 0..12 * 10 {
        let corner = Vec2::new((tile % 12) as f32 - 6.0, 2.0 - (tile / 12) as f32) * PATCH;
        let mut plants = Vec::with_capacity(count);
        for _ in 0..count {
            let position = Vec3::new(
                corner.x + random.part() * PATCH,
                0.0,
                corner.y + random.part() * PATCH,
            );
            let shade = 0.8 + 0.4 * random.part();
            plants.push(GrassPlant {
                position,
                rotation: random.part() * std::f32::consts::TAU,
                slope: Vec2::ZERO,
                height: options.blade.0 * (0.6 + 0.4 * random.part()),
                width: options.blade.1,
                tint: Color::linear(shade, shade, shade),
                dry: 0.0,
            });
        }
        // The street stays free.
        plants.retain(|p| p.position.x.abs() > 2.2);
        if !plants.is_empty() {
            patches.push(ctx.create_grass_patch(&style, &plants, &GrassLight::default())?);
        }
    }
    Ok(patches)
}

impl Scene for Street {
    fn frame(&mut self, ctx: &mut Context) {
        let options = &self.options;
        let shift = Vec3::new(options.shift.0, 0.0, options.shift.1);
        let target = Vec3::new(options.target.0, options.look_at, options.target.1) + shift;
        let (sin, cos) = options.angle.to_radians().sin_cos();
        let (up, level) = options.pitch.to_radians().sin_cos();
        let offset = Vec3::new(sin * level, up, cos * level) * options.distance;
        ctx.set_camera(Camera::look_at(target + offset, target));
        ctx.set_light(Light {
            direction: options.sunbeam(),
            ..Light::default()
        });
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

        if self.smoke.is_empty() && !self.chimneys.is_empty() {
            ctx.set_particle_time(options.time.map(f64::from));
            let style = ParticleStyle::smoke();
            let smoke = self
                .chimneys
                .iter()
                .map(|at| ctx.create_emitter(&style, *at));
            self.smoke = smoke.collect();
        }

        if self.lights.is_empty() {
            ctx.set_light_time(options.time.map(f64::from));
            let more = (0..).map(|i| {
                // Between the trees, like windows and lanterns further away.
                let side = if i % 2 == 0 { -1.0 } else { 1.0 };
                let row = (i / 2 % 40) as f32;
                Vec3::new(side * (9.0 + 9.0 * (i / 80) as f32), 2.1, 2.0 - 4.0 * row)
            });
            for place in self.lamps.iter().copied().chain(more) {
                if self.lights.len() >= options.lights.unwrap_or(0) as usize {
                    break;
                }
                self.lights
                    .push(ctx.create_light(PointLight::lantern(place)));
            }
        }
        ctx.draw(&self.ground, Mat4::IDENTITY, Color::WHITE);
        for (mesh, places) in &self.things {
            ctx.draw_instanced(mesh, places.iter().map(|at| (*at, Color::WHITE)));
        }
        for (model, animator, at) in &mut self.figures {
            match options.time {
                Some(time) => animator.seek(time),
                None => animator.update(ctx.frame_dt()),
            }
            ctx.draw_animated(model, animator, *at, Color::WHITE);
        }
        for patch in &self.patches {
            ctx.draw_grass(patch, options.density);
        }
    }
}
