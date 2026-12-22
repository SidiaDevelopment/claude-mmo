//! Bright things and particles at dusk: a lamp, a portal, glowing balls, and
//! chimney smoke, a torch, dust, a burst of sparks and a spell. With `--time` the
//! picture is always the same.

use engine::{
    egui, Atmosphere, Camera, Color, Context, Emitter, Light, LocalLight, Mat4, Mesh, MeshData,
    ModelError, ParticleStyle, PointLight, SpawnArea, Vec3,
};

use crate::options::Options;
use crate::Scene;

/// Seconds after its beginning at which the burst is shown.
const BURST_AGE: f64 = 0.16;
const BURST: Vec3 = Vec3::new(3.6, 1.1, 1.5);
const TORCH: Vec3 = Vec3::new(-1.7, 1.75, 1.6);

pub struct Glow {
    ground: Mesh,
    things: Vec<(Mesh, Mat4)>,
    options: Options,
    emitters: Vec<Emitter>,
    next_burst: f64,
    lights: Vec<LocalLight>,
}

fn at(x: f32, y: f32, z: f32) -> Mat4 {
    Mat4::from_translation(Vec3::new(x, y, z))
}

impl Glow {
    pub fn new(ctx: &mut Context, options: &Options) -> Result<Self, ModelError> {
        let model = |name: &str| ctx.load_model(options.assets.join(format!("models/{name}.gltf")));
        let shape = |data: MeshData| ctx.create_mesh(&data);
        let ball = |color| shape(MeshData::sphere(0.35, 32).colored(color).glowing());
        let things = vec![
            (model("lamp_post")?, at(-4.2, 0.0, 0.0)),
            (model("portal")?, at(0.0, 0.0, -3.0)),
            (model("house")?, at(3.5, 0.0, -12.0)),
            (model("rock")?, at(5.4, 0.0, 1.2)),
            (ball(Color::hex(0xff5030))?, at(-7.0, 0.35, 1.5)),
            (ball(Color::WHITE)?, at(-6.0, 0.35, 2.0)),
            (ball(Color::hex(0x40a0ff))?, at(-5.0, 0.35, 2.5)),
            // The torch.
            (
                shape(MeshData::cuboid(Vec3::new(0.1, 1.7, 0.1)).colored(Color::hex(0x6b4a2f)))?,
                at(TORCH.x, 0.0, TORCH.z),
            ),
        ];
        Ok(Self {
            ground: shape(MeshData::checker_plane(
                200.0,
                200,
                Color::hex(0x6f7a58),
                Color::hex(0x687352),
            ))?,
            things,
            options: options.clone(),
            emitters: Vec::new(),
            next_burst: 0.0,
            lights: Vec::new(),
        })
    }

    fn begin_particles(&mut self, ctx: &mut Context) {
        let options = &self.options;
        let now = options.time.map(f64::from);
        ctx.set_particle_time(now);
        if let Some(count) = options.particles {
            // As many as asked for, spread over the scene: to measure.
            let style = ParticleStyle {
                rate: count as f32 / 4.0,
                life: 4.0..4.0,
                area: SpawnArea::Disc(9.0),
                size: [0.6, 1.2],
                speed: 0.0..0.1,
                wind: Vec3::ZERO,
                softness: if options.hard { 0.0 } else { 0.5 },
                ..ParticleStyle::smoke()
            };
            self.emitters
                .push(ctx.create_emitter(&style, at(0.0, 0.3, 0.0)));
            return;
        }
        let portal = Color::hex(0x6fe3ff);
        // Its chimney.
        let chimney = self.things[2].0.bounds().1.y;
        for (style, place) in [
            (
                ParticleStyle::smoke(),
                at(options.chimney.0, chimney, options.chimney.1),
            ),
            (ParticleStyle::fire(), Mat4::from_translation(TORCH)),
            (ParticleStyle::dust(), at(2.2, 0.05, 3.2)),
            (
                ParticleStyle::magic(Color::hex(0xb070ff)),
                at(-2.9, 0.1, 3.2),
            ),
            (
                ParticleStyle {
                    area: SpawnArea::Gate(1.0),
                    swirl: 0.0,
                    rate: 60.0,
                    ..ParticleStyle::magic(portal)
                },
                at(0.0, 1.5, -2.8),
            ),
        ] {
            let softness = if options.hard { 0.0 } else { style.softness };
            let style = ParticleStyle { softness, ..style };
            self.emitters.push(ctx.create_emitter(&style, place));
        }
        if let Some(now) = now {
            ctx.set_particle_time(Some(now - BURST_AGE));
            self.burst(ctx);
            ctx.set_particle_time(Some(now));
        }
    }

    fn burst(&self, ctx: &mut Context) {
        let place = Mat4::from_translation(BURST);
        ctx.burst(&ParticleStyle::sparks(), place, 45);
        let puff = ParticleStyle {
            size: [0.15, 0.6],
            area: SpawnArea::Point,
            ..ParticleStyle::dust()
        };
        ctx.burst(&puff, place, 6);
    }
}

impl Scene for Glow {
    fn frame(&mut self, ctx: &mut Context) {
        let options = &self.options;
        let target = Vec3::new(options.target.0, options.look_at, options.target.1);
        let (sin, cos) = options.angle.to_radians().sin_cos();
        let (up, level) = options.pitch.to_radians().sin_cos();
        let offset = Vec3::new(sin * level, up, cos * level) * options.distance;
        ctx.set_camera(Camera::look_at(target + offset, target));
        let (up, level) = options.sun.0.to_radians().sin_cos();
        let (sin, cos) = options.sun.1.to_radians().sin_cos();
        let mut atmosphere = Atmosphere::default();
        let mut light = Light {
            direction: -Vec3::new(sin * level, up, cos * level),
            ..Light::default()
        };
        if !options.day {
            light.color = Color::linear(0.30, 0.22, 0.20);
            atmosphere.sky_light = Color::linear(0.10, 0.13, 0.22);
            atmosphere.ground_light = Color::linear(0.05, 0.05, 0.05);
            atmosphere.fog_color = Color::hex(0x4a4a66);
            ctx.set_sky_color(Color::hex(0x232a48));
        }
        if let Some((start, end)) = options.fog {
            (atmosphere.fog_start, atmosphere.fog_end) = (start, end);
        }
        ctx.set_light(light);
        ctx.set_atmosphere(atmosphere);

        ctx.draw(&self.ground, Mat4::IDENTITY, Color::WHITE);
        for (mesh, place) in &self.things {
            ctx.draw(mesh, *place, Color::WHITE);
        }
        if self.lights.is_empty() && self.options.lights.is_some_and(|n| n > 0) {
            ctx.set_light_time(self.options.time.map(f64::from));
            let blue = Color::linear(0.25, 0.70, 1.0);
            for light in [
                PointLight::lantern(Vec3::new(-4.2 + 0.58, 2.1, 0.0)),
                PointLight::torch(TORCH + Vec3::Y * 0.3),
                PointLight::portal(Vec3::new(0.0, 1.6, -1.8), blue),
            ] {
                self.lights.push(ctx.create_light(light));
            }
        }
        if !self.options.no_particles {
            if self.emitters.is_empty() {
                self.begin_particles(ctx);
            }
            if self.options.time.is_none()
                && self.options.particles.is_none()
                && ctx.elapsed() > self.next_burst
            {
                self.next_burst = ctx.elapsed() + 1.2;
                self.burst(ctx);
            }
        }

        // Over the brightest thing there is.
        let portal = Vec3::new(0.0, 1.7, -3.0);
        if let Some(place) = ctx.world_to_screen(portal).visible() {
            let painter = ctx.egui().layer_painter(egui::LayerId::background());
            let place = egui::pos2(place.x.round(), place.y.round());
            let font = egui::FontId::proportional(18.0);
            let middle = egui::Align2::CENTER_CENTER;
            painter.text(place, middle, "Text of the UI", font, egui::Color32::WHITE);
            let line = place + egui::vec2(-50.0, 16.0);
            let size = egui::vec2(100.0, 6.0);
            let bar = egui::Rect::from_min_size(line, size);
            painter.rect_filled(bar, 0.0, egui::Color32::from_rgb(255, 64, 32));
        }
    }
}
