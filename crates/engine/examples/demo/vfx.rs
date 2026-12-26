//! Surfaces of light and what particles have learnt for spells: every shape of
//! `EFFECTS.md`, a ribbon behind a blade, a surface that is eaten away, shells and
//! cores, one that bends what is behind it, and particles that gather, fly apart
//! and swell. With `--time` the picture is always the same.
//!
//! The pictures are made up here. A game loads its own with
//! `Context::load_effect_picture`.

use std::f32::consts::{PI, TAU};

use engine::{
    Atmosphere, Camera, Color, Context, EffectBlend, EffectLook, EffectPicture, EffectShape,
    Emitter, Light, Mat4, Mesh, MeshData, ModelError, ParticleBlend, ParticleSprite, ParticleStyle,
    Quat, RibbonPoint, SpawnArea, Vec2, Vec3,
};

use crate::options::Options;
use crate::Scene;

/// Where the things in the back row and in the front row stand.
const BACK: f32 = -4.0;
const FRONT: f32 = 2.0;
const PLACES: [f32; 6] = [-7.5, -4.5, -1.5, 1.5, 4.5, 7.5];

pub struct Vfx {
    ground: Mesh,
    post: Mesh,
    options: Options,
    runes: EffectPicture,
    clouds: EffectPicture,
    streaks: EffectPicture,
    wheel: EffectPicture,
    emitters: Vec<Emitter>,
}

/// Random at whole numbers, the same again after `period` of them.
fn lattice(x: i32, y: i32, period: (i32, i32)) -> f32 {
    let (x, y) = (x.rem_euclid(period.0), y.rem_euclid(period.1));
    let n = x
        .wrapping_mul(374_761_393)
        .wrapping_add(y.wrapping_mul(668_265_263));
    let n = (n ^ ((n as u32) >> 13) as i32).wrapping_mul(1_274_126_177);
    ((n as u32) >> 16) as f32 / 65535.0
}

/// Smooth noise that repeats after `period`.
fn noise(x: f32, y: f32, period: (i32, i32)) -> f32 {
    let (left, below) = (x.floor(), y.floor());
    let smooth = |t: f32| t * t * (3.0 - 2.0 * t);
    let (u, v) = (smooth(x - left), smooth(y - below));
    let at = |dx: i32, dy: i32| lattice(left as i32 + dx, below as i32 + dy, period);
    let mix = |a: f32, b: f32, t: f32| a + (b - a) * t;
    mix(mix(at(0, 0), at(1, 0), u), mix(at(0, 1), at(1, 1), u), v)
}

/// With details of several sizes, so many across and down; `u` and `v` from 0
/// to 1, and it fits itself at the edges.
fn clouds(u: f32, v: f32, (wide, high): (i32, i32)) -> f32 {
    let mut sum = 0.0;
    for (size, weight) in [(1, 0.5), (2, 0.3), (4, 0.2)] {
        let (wide, high) = (wide * size, high * size);
        sum += weight * noise(u * wide as f32, v * high as f32, (wide, high));
    }
    sum
}

fn line(distance: f32, width: f32) -> f32 {
    (1.0 - (distance.abs() / width)).clamp(0.0, 1.0)
}

/// A circle of runes: rings, marks between them and a star of two triangles.
fn runes(u: f32, v: f32) -> f32 {
    let (x, y) = (u * 2.0 - 1.0, v * 2.0 - 1.0);
    let (r, angle) = ((x * x + y * y).sqrt(), y.atan2(x));
    let mut value = line(r - 0.94, 0.02) + line(r - 0.8, 0.012) + line(r - 0.42, 0.015);
    // Marks of different lengths between the two outer rings.
    let mark = angle / TAU * 48.0;
    let long = 0.03 + 0.04 * lattice(mark.floor() as i32, 7, (48, 48));
    if (0.8..0.94).contains(&r) && (r - 0.87).abs() < long {
        value += line(mark.fract() - 0.5, 0.18);
    }
    for turn in [0.0, PI / 3.0] {
        let mut outside = f32::MIN;
        for corner in 0..3 {
            let (sin, cos) = (turn + corner as f32 * TAU / 3.0).sin_cos();
            outside = outside.max(x * cos + y * sin - 0.39);
        }
        value += line(outside, 0.015);
    }
    for dot in 0..6 {
        let (sin, cos) = (dot as f32 * TAU / 6.0 + PI / 6.0).sin_cos();
        let from = ((x - cos * 0.62).powi(2) + (y - sin * 0.62).powi(2)).sqrt();
        value += line(from - 0.07, 0.012);
    }
    value.min(1.0)
}

/// Every colour around a middle, clear towards the edge: a picture with colours
/// and alpha of its own.
fn wheel(u: f32, v: f32) -> [f32; 4] {
    let (x, y) = (u * 2.0 - 1.0, v * 2.0 - 1.0);
    let (r, angle) = ((x * x + y * y).sqrt(), y.atan2(x));
    let part = |shift: f32| 0.5 + 0.5 * (angle + shift).cos();
    let petals = 0.6 + 0.4 * (angle * 6.0).cos();
    let alpha = (1.0 - r / petals.max(0.1)).clamp(0.0, 1.0);
    [part(0.0), part(TAU / 3.0), part(-TAU / 3.0), alpha.sqrt()]
}

impl Vfx {
    pub fn new(ctx: &mut Context, options: &Options) -> Result<Self, ModelError> {
        // Grey ones are masks: the look gives them their colour.
        let grey = |ctx: &Context, side: u32, value: &dyn Fn(f32, f32) -> f32| {
            let mut pixels = Vec::with_capacity((side * side * 4) as usize);
            for y in 0..side {
                for x in 0..side {
                    let at = |n: u32| (n as f32 + 0.5) / side as f32;
                    let shade = (value(at(x), at(y)).clamp(0.0, 1.0) * 255.0) as u8;
                    pixels.extend([shade, shade, shade, 255]);
                }
            }
            ctx.create_effect_picture(side, side, &pixels)
        };
        let mut colours = Vec::new();
        for y in 0..128 {
            for x in 0..128 {
                let pixel = wheel((x as f32 + 0.5) / 128.0, (y as f32 + 0.5) / 128.0);
                colours.extend(pixel.map(|n| (n * 255.0) as u8));
            }
        }
        let shape = |data: MeshData| ctx.create_mesh(&data);
        Ok(Self {
            ground: shape(MeshData::checker_plane(
                200.0,
                200,
                Color::hex(0x6f7a58),
                Color::hex(0x5c6648),
            ))?,
            post: shape(
                MeshData::cuboid(Vec3::new(0.25, 3.0, 0.25)).colored(Color::hex(0xc9b48a)),
            )?,
            options: options.clone(),
            runes: grey(ctx, 512, &runes)?,
            clouds: grey(ctx, 128, &|u, v| {
                (clouds(u, v, (4, 4)) * 1.6 - 0.3).max(0.0).powf(1.5)
            })?,
            // Long along v.
            streaks: grey(ctx, 128, &|u, v| {
                (clouds(u, v, (8, 1)) * 1.7 - 0.35).powi(2)
            })?,
            wheel: ctx.create_effect_picture(128, 128, &colours)?,
            emitters: Vec::new(),
        })
    }

    fn begin_particles(&mut self, ctx: &mut Context) {
        ctx.set_particle_time(self.options.time.map(f64::from));
        let gold = |factor: f32, a: f32| Color {
            a,
            ..Color::linear(1.0, 0.75, 0.3).scaled(factor)
        };
        let bright = ParticleStyle {
            blend: ParticleBlend::Additive,
            direction: Vec3::Y,
            speed: 0.0..0.0,
            spread: 180.0,
            softness: 0.0,
            ..ParticleStyle::default()
        };
        // Light that is drawn in from a shell, into a core that swells and
        // shrinks.
        let gathering = ParticleStyle {
            sprite: ParticleSprite::Spark,
            rate: 140.0,
            life: 0.8..1.3,
            area: SpawnArea::Shell(1.7),
            gather: 1.0,
            swirl: 1.5,
            size: [0.1, 0.04],
            stretch: 0.06,
            color: [gold(2.0, 0.0), gold(8.0, 1.0), gold(14.0, 1.0)],
            fade_in: 0.0,
            ..bright.clone()
        };
        let core = ParticleStyle {
            sprite: ParticleSprite::Flare,
            rate: 5.0,
            life: 0.7..0.9,
            size: [0.3, 0.3],
            size_middle: Some(2.6),
            spin: 0.5,
            color: [gold(6.0, 0.0), gold(6.0, 0.9), gold(6.0, 0.0)],
            ..bright.clone()
        };
        // Splinters that fly apart from the middle, and rings that spread.
        let ice = |factor: f32, a: f32| Color {
            a,
            ..Color::linear(0.45, 0.8, 1.0).scaled(factor)
        };
        let shards = ParticleStyle {
            sprite: ParticleSprite::Shard,
            rate: 70.0,
            life: 0.7..1.2,
            area: SpawnArea::Shell(0.25),
            radial: 2.0..4.5,
            gravity: 5.0,
            drag: 0.6,
            size: [0.34, 0.12],
            spin: 5.0,
            color: [ice(7.0, 1.0), ice(4.0, 0.9), ice(2.0, 0.0)],
            fade_in: 0.0,
            ..bright.clone()
        };
        let rings = ParticleStyle {
            sprite: ParticleSprite::Ring,
            rate: 2.5,
            life: 1.0..1.0,
            size: [0.3, 4.5],
            color: [ice(8.0, 1.0), ice(4.0, 0.6), ice(2.0, 0.0)],
            fade_in: 0.05,
            ..bright
        };
        let at = |x: f32, y: f32| Mat4::from_translation(Vec3::new(x, y, FRONT));
        for (style, place) in [
            (gathering, at(PLACES[3], 1.9)),
            (core, at(PLACES[3], 1.9)),
            (shards, at(PLACES[4], 1.4)),
            (rings, at(PLACES[4], 1.4)),
        ] {
            self.emitters.push(ctx.create_emitter(&style, place));
        }
    }

    fn surfaces(&self, ctx: &mut Context, time: f32) {
        let (runes, clouds, streaks) = (&self.runes, &self.clouds, &self.streaks);
        let at = |x: f32, y: f32, z: f32| Mat4::from_translation(Vec3::new(x, y, z));
        let scale = |x: f32, y: f32, z: f32| Mat4::from_scale(Vec3::new(x, y, z));
        let turn = Mat4::from_rotation_y;
        let violet = Color::linear(3.0, 1.0, 6.0);
        let fire = Color::linear(9.0, 3.2, 0.7);
        let holy = Color::linear(7.0, 5.5, 2.5);
        let blue = Color::linear(1.0, 3.5, 9.0);

        // Circles of runes, one on the ground and three in the air that turn
        // against each other, and a bolt through them: Quad and Beam.
        let x = PLACES[0];
        let circle = EffectLook {
            picture: Some(runes.clone()),
            color: violet,
            ..EffectLook::default()
        };
        let ground = at(x, 0.03, BACK) * turn(time * 0.3) * scale(1.6, 1.0, 1.6);
        ctx.draw_effect(EffectShape::Quad, ground, &circle);
        for (i, (height, size)) in [(3.2, 1.5), (4.3, 1.1), (5.2, 0.7)].into_iter().enumerate() {
            let spin = time * 0.8 * if i % 2 == 0 { -1.0 } else { 1.0 };
            let place = at(x, height, BACK) * turn(spin) * scale(size, 1.0, size);
            ctx.draw_effect(EffectShape::Quad, place, &circle);
        }
        let bolt = EffectLook {
            picture: Some(streaks.clone()),
            uv_scale: Vec2::new(1.0, 2.0),
            uv_offset: Vec2::new(0.0, time * 3.0),
            color: Color::linear(5.0, 2.5, 8.0),
            rim: -4.0,
            fade_v: [0.02, 0.35],
            ..EffectLook::default()
        };
        ctx.draw_effect(
            EffectShape::Beam,
            at(x, 0.0, BACK) * scale(0.45, 7.5, 1.0),
            &bolt,
        );

        // A pillar of light that rises: Tube, with clouds drifting through it.
        let pillar = EffectLook {
            picture: Some(streaks.clone()),
            uv_scale: Vec2::new(2.0, 1.0),
            uv_offset: Vec2::new(time * 0.05, -time * 0.9),
            mask: Some(clouds.clone()),
            mask_scale: Vec2::new(2.0, 2.0),
            mask_offset: Vec2::new(0.0, -time * 0.3),
            color: holy,
            fade_v: [0.03, 0.75],
            softness: 0.3,
            ..EffectLook::default()
        };
        let place = at(PLACES[1], 0.0, BACK) * scale(0.9, 5.5, 0.9);
        ctx.draw_effect(EffectShape::Tube { top: 0.55 }, place, &pillar);
        let wall = EffectLook {
            color: holy.scaled(0.3),
            fade_v: [0.0, 1.0],
            softness: 0.2,
            ..EffectLook::default()
        };
        let place = at(PLACES[1], 0.0, BACK) * scale(1.5, 0.9, 1.5);
        ctx.draw_effect(EffectShape::Tube { top: 1.0 }, place, &wall);

        // A dome of fire that is eaten away and comes back: Dome, dissolve.
        let eaten = 0.5 - 0.5 * (time * 1.3).cos();
        let dome = EffectLook {
            picture: Some(clouds.clone()),
            uv_scale: Vec2::new(3.0, 1.0),
            uv_offset: Vec2::new(time * 0.1, time * 0.25),
            color: fire,
            dissolve: eaten * 0.85,
            dissolve_edge: 0.06,
            dissolve_glow: 5.0,
            softness: 0.4,
            ..EffectLook::default()
        };
        let place = at(PLACES[2], 0.0, BACK) * scale(1.7, 1.7, 1.7);
        ctx.draw_effect(EffectShape::Dome, place, &dome);

        // A shell and a core: Sphere, with rim above and below zero.
        let middle = at(PLACES[3], 1.6, BACK);
        let shell = EffectLook {
            color: blue,
            rim: 2.5,
            ..EffectLook::default()
        };
        ctx.draw_effect(EffectShape::Sphere, middle * scale(1.4, 1.4, 1.4), &shell);
        let core = EffectLook {
            picture: Some(clouds.clone()),
            uv_scale: Vec2::new(2.0, 1.0),
            uv_offset: Vec2::new(time * 0.2, 0.0),
            color: Color::linear(6.0, 7.0, 9.0),
            rim: -2.0,
            ..EffectLook::default()
        };
        ctx.draw_effect(EffectShape::Sphere, middle * scale(0.7, 0.7, 0.7), &core);

        // Smoke that hides what is behind it, with light before and behind it:
        // the other way of blending, and the order from far to near.
        let x = PLACES[4];
        let smoke = EffectLook {
            picture: Some(clouds.clone()),
            uv_scale: Vec2::new(3.0, 1.5),
            uv_offset: Vec2::new(time * 0.03, time * 0.1),
            color: Color {
                a: 0.9,
                ..Color::linear(0.12, 0.11, 0.1)
            },
            blend: EffectBlend::Alpha,
            rim: -0.6,
            softness: 0.5,
            ..EffectLook::default()
        };
        ctx.draw_effect(
            EffectShape::Dome,
            at(x, 0.0, BACK) * scale(1.4, 2.2, 1.4),
            &smoke,
        );
        let glow = EffectLook {
            color: fire,
            fade_v: [0.5, 0.5],
            ..EffectLook::default()
        };
        for (z, size) in [(BACK - 1.9, 2.3), (BACK + 1.9, 1.0)] {
            let upright = Mat4::from_rotation_x(PI * 0.5);
            let place = at(x, 1.2, z) * upright * scale(size, 1.0, size);
            ctx.draw_effect(EffectShape::Ring { inner: 0.75 }, place, &glow);
        }

        // Only bending what is behind it, in front of the posts: distort.
        let lens = EffectLook {
            alpha: 0.0,
            distort: 0.5 + 0.2 * (time * 2.0).sin(),
            rim: -1.0,
            ..EffectLook::default()
        };
        let place = at(PLACES[5], 1.5, BACK + 1.0) * scale(1.3, 1.3, 1.3);
        ctx.draw_effect(EffectShape::Sphere, place, &lens);

        // A shockwave along the ground that also bends it: Ring.
        let part = (time * 0.6).fract();
        let size = 0.4 + 2.6 * part;
        let wave = EffectLook {
            picture: Some(clouds.clone()),
            uv_scale: Vec2::new(6.0, 0.3),
            color: fire,
            alpha: (1.0 - part).powf(1.5),
            fade_v: [0.6, 0.15],
            softness: 0.2,
            distort: 0.5 * (1.0 - part),
            ..EffectLook::default()
        };
        let place = at(PLACES[0], 0.12, FRONT) * scale(size, 1.0, size);
        ctx.draw_effect(EffectShape::Ring { inner: 0.55 }, place, &wave);

        // A picture with colours of its own that turns on the screen, and a soft
        // ball: Billboard.
        let x = PLACES[1];
        let flower = EffectLook {
            picture: Some(self.wheel.clone()),
            color: Color::linear(3.0, 3.0, 3.0),
            ..EffectLook::default()
        };
        let place = at(x, 2.6, FRONT) * Mat4::from_rotation_z(time * 0.7) * scale(0.8, 0.8, 1.0);
        ctx.draw_effect(EffectShape::Billboard, place, &flower);
        let ball = EffectLook {
            color: blue,
            rim: -2.5,
            ..EffectLook::default()
        };
        ctx.draw_effect(
            EffectShape::Billboard,
            at(x, 1.0, FRONT) * scale(0.7, 0.7, 1.0),
            &ball,
        );

        // The trail of a blade that is swung in a circle: a ribbon from few
        // points, a twentieth of a second apart.
        let x = PLACES[2];
        let edge = |age: f32| {
            let angle = (time - age) * 7.0;
            let out = Quat::from_rotation_z(0.25) * Vec3::new(angle.cos(), 0.0, angle.sin());
            let hand = Vec3::new(x, 1.3, FRONT);
            RibbonPoint {
                a: hand + out * 0.35,
                b: hand + out * 1.6,
                along: age / 0.35,
            }
        };
        let points: Vec<RibbonPoint> = (0..8).map(|i| edge(i as f32 * 0.05)).collect();
        let trail = EffectLook {
            picture: Some(clouds.clone()),
            // Stretched along the swing.
            uv_scale: Vec2::new(0.4, 2.0),
            uv_offset: Vec2::new(-time * 0.8, 0.0),
            color: Color::linear(0.5, 1.6, 3.2),
            fade_u: [0.0, 0.9],
            fade_v: [0.6, 0.05],
            ..EffectLook::default()
        };
        ctx.draw_ribbon(&points, &trail);
        // A thin bright line where the tip went: a second ribbon of the last
        // tenth of the blade.
        let tips: Vec<RibbonPoint> = points
            .iter()
            .map(|point| RibbonPoint {
                a: point.a.lerp(point.b, 0.9),
                ..*point
            })
            .collect();
        let edge_light = EffectLook {
            color: Color::linear(2.5, 3.5, 4.5),
            fade_u: [0.0, 0.7],
            fade_v: [0.6, 0.3],
            ..EffectLook::default()
        };
        ctx.draw_ribbon(&tips, &edge_light);

        // Rays from one point: Beam again, lying.
        let from = Vec3::new(PLACES[5], 1.6, FRONT);
        let ray = EffectLook {
            color: holy,
            rim: -1.0,
            fade_v: [0.0, 0.8],
            ..EffectLook::default()
        };
        for i in 0..9 {
            let angle = i as f32 / 9.0 * TAU + time * 0.4;
            let way = Vec3::new(angle.cos(), angle.sin() * 0.9, (angle * 2.0).sin() * 0.4);
            let long = 1.6 + 0.5 * (time * 2.0 + i as f32).sin();
            let place = Mat4::from_translation(from)
                * Mat4::from_quat(Quat::from_rotation_arc(Vec3::Y, way.normalize()))
                * scale(0.09, long, 1.0);
            ctx.draw_effect(EffectShape::Beam, place, &ray);
        }
    }
}

impl Scene for Vfx {
    fn frame(&mut self, ctx: &mut Context) {
        let options = &self.options;
        let target = Vec3::new(options.target.0, options.look_at, options.target.1);
        let (sin, cos) = options.angle.to_radians().sin_cos();
        let (up, level) = options.pitch.to_radians().sin_cos();
        let offset = Vec3::new(sin * level, up, cos * level) * options.distance;
        ctx.set_camera(Camera::look_at(target + offset, target));
        let mut atmosphere = Atmosphere::default();
        let mut light = Light::default();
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
        // Something to see through what bends, and to stand in what is soft.
        for x in [-0.8, 0.0, 0.8] {
            let place = Mat4::from_translation(Vec3::new(PLACES[5] + x, 0.0, BACK - 0.6));
            ctx.draw(&self.post, place, Color::WHITE);
        }
        let place = Mat4::from_translation(Vec3::new(PLACES[0] + 1.3, 0.0, FRONT + 0.4))
            * Mat4::from_scale(Vec3::new(1.0, 0.3, 1.0));
        ctx.draw(&self.post, place, Color::WHITE);

        let time = options.time.unwrap_or(ctx.elapsed() as f32);
        if !options.no_particles && self.emitters.is_empty() {
            self.begin_particles(ctx);
        }
        self.surfaces(ctx, time);
    }
}
