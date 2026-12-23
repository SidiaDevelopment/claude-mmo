//! Smoke, dust, fire, sparks and magic: what they are like and where each
//! particle is. Drawing is the business of `render::particle_pass`.
//!
//! A particle only remembers how it began. Where it is follows from its age by
//! a formula, not by adding up small steps: the picture depends on the time
//! alone, not on the frame rate, and a long frame does no harm.

use std::f32::consts::TAU;
use std::ops::Range;
use std::sync::{Arc, Weak};

use bytemuck::{Pod, Zeroable};
use glam::{Mat4, Quat, Vec3};

use crate::grass::Random;
use crate::{Camera, Color};

/// More particles than this are never alive at once: no new ones begin until
/// others have ended.
pub const MAX_PARTICLES: usize = 16_384;

/// The picture on each particle.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum ParticleSprite {
    /// Round and soft.
    #[default]
    Dot,
    /// A cloud; there are several, chosen at random.
    Smoke,
    /// A lick of flame; there are several.
    Flame,
    /// Small and sharp. Use it with [`ParticleStyle::stretch`].
    Spark,
    /// A point with four rays.
    Star,
}

/// How a particle covers what is behind it.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum ParticleBlend {
    /// Hides it, as much as the alpha of its colour says: smoke and dust.
    #[default]
    Alpha,
    /// Adds its light to it: fire, sparks and magic.
    Additive,
}

/// Where particles begin, around the place of the emitter. Its Y axis is up;
/// lengths in metres.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub enum SpawnArea {
    #[default]
    Point,
    /// Anywhere in a ball with this radius.
    Ball(f32),
    /// Lying flat.
    Disc(f32),
    /// The edge of a disc.
    Ring(f32),
    /// Standing, like a portal: the edge of a disc across the Z axis.
    Gate(f32),
}

/// What the particles of an emitter or a burst are like. The functions, such as
/// [`smoke`](Self::smoke), are good starting points:
///
/// ```
/// use engine::ParticleStyle;
/// let campfire = ParticleStyle { rate: 80.0, size: [0.5, 0.1], ..ParticleStyle::fire() };
/// ```
///
/// Ranges are chosen from at random for each particle. A list of two or three
/// values is for the beginning, (the middle) and the end of a particle's life.
#[derive(Debug, Clone, PartialEq)]
pub struct ParticleStyle {
    pub sprite: ParticleSprite,
    pub blend: ParticleBlend,
    /// Particles per second. A burst does not use it.
    pub rate: f32,
    /// Seconds.
    pub life: Range<f32>,
    pub area: SpawnArea,
    /// Where they fly at first, as seen by the emitter; any length but zero.
    pub direction: Vec3,
    /// Degrees by which they may miss that direction; 180 is everywhere.
    pub spread: f32,
    /// Metres per second, at first.
    pub speed: Range<f32>,
    /// Metres per second squared, downwards. Negative for what rises.
    pub gravity: f32,
    /// How fast the air slows them down, per second: 0 does not, 3 is a lot.
    pub drag: f32,
    /// Speed of the air, in metres per second. It carries only what has drag.
    pub wind: Vec3,
    /// Metres by which they stray from their path in the course of their life.
    pub turbulence: f32,
    /// Turns their path around the Y axis of the emitter, in radians per second.
    pub swirl: f32,
    /// Diameter in metres.
    pub size: [f32; 2],
    /// Linear, and brighter than 1 for what should glow; the alpha is how much
    /// is seen.
    pub color: [Color; 3],
    /// Part of its life in which a particle appears, 0 to 1.
    pub fade_in: f32,
    /// How much sun and sky light it: 0 for what is bright by itself, 1 for
    /// smoke and dust.
    pub lit: f32,
    /// Radians per second, to either side.
    pub spin: f32,
    /// Makes it as long as the way that it flies in this many seconds.
    pub stretch: f32,
    /// Metres in front of something solid in which it fades, so that it does not
    /// cut into the ground.
    pub softness: f32,
    /// A new emitter looks as if it had been on all the time.
    pub started: bool,
}

const fn color(r: f32, g: f32, b: f32, a: f32) -> Color {
    Color { r, g, b, a }
}

impl Default for ParticleStyle {
    /// Small white dots that rise slowly.
    fn default() -> Self {
        Self {
            sprite: ParticleSprite::Dot,
            blend: ParticleBlend::Alpha,
            rate: 10.0,
            life: 1.0..2.0,
            area: SpawnArea::Point,
            direction: Vec3::Y,
            spread: 15.0,
            speed: 0.5..1.0,
            gravity: 0.0,
            drag: 0.0,
            wind: Vec3::ZERO,
            turbulence: 0.0,
            swirl: 0.0,
            size: [0.1, 0.1],
            color: [
                Color::WHITE,
                color(1.0, 1.0, 1.0, 0.8),
                color(1.0, 1.0, 1.0, 0.0),
            ],
            fade_in: 0.1,
            lit: 0.0,
            spin: 0.0,
            stretch: 0.0,
            softness: 0.1,
            started: true,
        }
    }
}

impl ParticleStyle {
    /// From a chimney.
    pub fn smoke() -> Self {
        Self {
            sprite: ParticleSprite::Smoke,
            rate: 9.0,
            life: 5.0..8.0,
            area: SpawnArea::Disc(0.12),
            spread: 10.0,
            speed: 1.0..1.5,
            drag: 0.5,
            wind: Vec3::new(0.45, 0.55, 0.15),
            turbulence: 0.35,
            size: [0.4, 2.4],
            color: [
                color(0.30, 0.29, 0.28, 0.55),
                color(0.42, 0.41, 0.40, 0.32),
                color(0.55, 0.55, 0.55, 0.0),
            ],
            fade_in: 0.08,
            lit: 1.0,
            spin: 0.35,
            softness: 0.5,
            ..Self::default()
        }
    }

    /// A torch.
    pub fn fire() -> Self {
        Self {
            sprite: ParticleSprite::Flame,
            blend: ParticleBlend::Additive,
            rate: 55.0,
            life: 0.45..0.85,
            area: SpawnArea::Disc(0.05),
            spread: 12.0,
            speed: 0.5..0.9,
            gravity: -1.2,
            drag: 0.8,
            turbulence: 0.08,
            size: [0.34, 0.14],
            color: [
                color(5.0, 2.0, 0.45, 0.35),
                color(4.0, 1.0, 0.12, 0.4),
                color(1.5, 0.15, 0.01, 0.0),
            ],
            fade_in: 0.15,
            spin: 0.6,
            ..Self::default()
        }
    }

    /// Kicked up from dry ground.
    pub fn dust() -> Self {
        Self {
            sprite: ParticleSprite::Smoke,
            rate: 26.0,
            life: 0.9..1.8,
            area: SpawnArea::Disc(0.25),
            spread: 75.0,
            speed: 0.5..1.6,
            gravity: 0.15,
            drag: 2.2,
            turbulence: 0.1,
            size: [0.3, 1.2],
            color: [
                color(0.46, 0.39, 0.27, 0.6),
                color(0.50, 0.44, 0.32, 0.4),
                color(0.54, 0.49, 0.37, 0.0),
            ],
            fade_in: 0.08,
            lit: 1.0,
            spin: 0.6,
            softness: 0.35,
            ..Self::default()
        }
    }

    /// From metal on metal. For a burst of 20 to 60.
    pub fn sparks() -> Self {
        Self {
            sprite: ParticleSprite::Spark,
            blend: ParticleBlend::Additive,
            rate: 60.0,
            life: 0.25..0.8,
            spread: 65.0,
            speed: 2.5..6.5,
            gravity: 9.8,
            drag: 0.8,
            size: [0.05, 0.025],
            color: [
                color(16.0, 9.0, 3.5, 1.0),
                color(11.0, 4.0, 0.8, 1.0),
                color(3.0, 0.5, 0.05, 0.0),
            ],
            fade_in: 0.0,
            stretch: 0.035,
            softness: 0.0,
            ..Self::default()
        }
    }

    /// Points of light in this colour that circle upwards.
    pub fn magic(tint: Color) -> Self {
        let light = |factor: f32, a| Color {
            a,
            ..tint.scaled(factor)
        };
        Self {
            sprite: ParticleSprite::Star,
            blend: ParticleBlend::Additive,
            rate: 45.0,
            life: 0.9..1.8,
            area: SpawnArea::Ring(0.7),
            spread: 25.0,
            speed: 0.3..0.9,
            gravity: -0.5,
            turbulence: 0.15,
            swirl: 1.6,
            size: [0.2, 0.06],
            color: [light(9.0, 1.0), light(7.0, 0.9), light(4.0, 0.0)],
            fade_in: 0.2,
            spin: 1.0,
            softness: 0.05,
            ..Self::default()
        }
    }

    /// Without numbers that no picture can come of.
    fn checked(&self) -> Self {
        let number = |n: f32, low: f32, high: f32| {
            if n.is_finite() {
                n.clamp(low, high)
            } else {
                low.max(0.0)
            }
        };
        let range = |r: &Range<f32>, low, high| {
            let start = number(r.start, low, high);
            start..number(r.end, low, high).max(start)
        };
        let vector = |v: Vec3| if v.is_finite() { v } else { Vec3::ZERO };
        Self {
            rate: number(self.rate, 0.0, 10_000.0),
            life: range(&self.life, 0.01, 600.0),
            direction: vector(self.direction).normalize_or(Vec3::Y),
            spread: number(self.spread, 0.0, 180.0),
            speed: range(&self.speed, 0.0, 1000.0),
            gravity: number(self.gravity, -1000.0, 1000.0),
            drag: number(self.drag, 0.0, 100.0),
            wind: vector(self.wind),
            turbulence: number(self.turbulence, 0.0, 100.0),
            swirl: number(self.swirl, -100.0, 100.0),
            size: self.size.map(|s| number(s, 0.0, 1000.0)),
            fade_in: number(self.fade_in, 0.0, 1.0),
            lit: number(self.lit, 0.0, 1.0),
            spin: number(self.spin, 0.0, 1000.0),
            stretch: number(self.stretch, 0.0, 10.0),
            softness: number(self.softness, 0.0, 100.0),
            color: self.color.map(|c| {
                let [r, g, b, a] = c.to_array().map(|n| number(n, 0.0, 10_000.0));
                color(r, g, b, a.min(1.0))
            }),
            ..self.clone()
        }
    }

    /// Path and speed of a particle of this age, without swirl and turbulence.
    fn fly(&self, velocity: Vec3, age: f32) -> (Vec3, Vec3) {
        let gravity = Vec3::NEG_Y * self.gravity;
        if self.drag < 1e-3 {
            return (
                velocity * age + gravity * (0.5 * age * age),
                velocity + gravity * age,
            );
        }
        // It approaches the speed at which the air holds it.
        let last = self.wind + gravity / self.drag;
        let left = (-self.drag * age).exp();
        (
            last * age + (velocity - last) * ((1.0 - left) / self.drag),
            last + (velocity - last) * left,
        )
    }
}

/// Something that emits particles until it is dropped; see
/// [`Context::create_emitter`](crate::Context::create_emitter). What it has
/// emitted by then lives on to its end.
#[derive(Debug)]
pub struct Emitter {
    id: u64,
    _alive: Arc<()>,
}

/// How a particle began.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Particle {
    birth: f64,
    life: f32,
    origin: Vec3,
    velocity: Vec3,
    /// Of the emitter at that time.
    center: Vec3,
    up: Vec3,
    /// Factor on the size.
    scale: f32,
    angle: f32,
    spin: f32,
    /// 0 to 1, for everything else that should differ.
    chance: f32,
}

/// The particles of one emitter or burst.
struct Group {
    id: u64,
    style: Arc<ParticleStyle>,
    /// `None` for a burst.
    emits: Option<Emission>,
    /// With `born` it decides the random numbers.
    seed: u64,
    /// It lives in the time of the water, which can be another one.
    splash: bool,
    /// So far.
    born: u64,
    particles: Vec<Particle>,
}

struct Emission {
    /// Whether the game still has the [`Emitter`].
    handle: Weak<()>,
    on: bool,
    place: Mat4,
    /// Place and time of the previous update; `None` before the first.
    previous: Option<(Mat4, f64)>,
    next_birth: f64,
}

/// One particle for the graphics device.
#[derive(Debug, Clone, Copy, PartialEq, Pod, Zeroable)]
#[repr(C)]
pub(crate) struct ParticleInstance {
    pub position: Vec3,
    pub size: f32,
    /// The way that it seems to be long.
    pub trail: Vec3,
    pub angle: f32,
    pub color: [f32; 4],
    /// Number of the picture.
    pub sprite: f32,
    pub lit: f32,
    /// 1 if it only adds light.
    pub additive: f32,
    pub softness: f32,
}

#[derive(Default)]
pub(crate) struct ParticleSystem {
    groups: Vec<Group>,
    next_id: u64,
    clock: f64,
    /// Instead of the clock.
    fixed: Option<f64>,
    /// The time of the water.
    water: f64,
}

impl ParticleSystem {
    pub fn begin_frame(&mut self, clock: f64) {
        self.clock = clock;
    }

    pub fn set_time(&mut self, time: Option<f64>) {
        self.fixed = time.filter(|t| t.is_finite());
    }

    fn now(&self) -> f64 {
        self.fixed.unwrap_or(self.clock)
    }

    pub fn len(&self) -> usize {
        self.groups.iter().map(|g| g.particles.len()).sum()
    }

    fn add_group(&mut self, style: &ParticleStyle, emits: Option<Emission>) -> &mut Group {
        self.next_id += 1;
        self.groups.push(Group {
            id: self.next_id,
            style: Arc::new(style.checked()),
            emits,
            seed: self.next_id,
            splash: false,
            born: 0,
            particles: Vec::new(),
        });
        self.groups.last_mut().expect("just added")
    }

    pub fn create_emitter(&mut self, style: &ParticleStyle, place: Mat4) -> Emitter {
        let alive = Arc::new(());
        let group = self.add_group(
            style,
            Some(Emission {
                handle: Arc::downgrade(&alive),
                on: true,
                place,
                previous: None,
                next_birth: 0.0,
            }),
        );
        Emitter {
            id: group.id,
            _alive: alive,
        }
    }

    fn emission(&mut self, emitter: &Emitter) -> Option<&mut Emission> {
        let mut groups = self.groups.iter_mut();
        groups.find(|g| g.id == emitter.id)?.emits.as_mut()
    }

    pub fn place(&mut self, emitter: &Emitter, place: Mat4) {
        if let Some(emission) = self.emission(emitter) {
            emission.place = place;
        }
    }

    pub fn set_emitting(&mut self, emitter: &Emitter, on: bool) {
        let now = self.now();
        if let Some(emission) = self.emission(emitter) {
            if on && !emission.on {
                // Not what it would have emitted in between.
                emission.next_birth = emission.next_birth.max(now);
                emission.previous = emission.previous.map(|_| (emission.place, now));
            }
            emission.on = on;
        }
    }

    pub fn burst(&mut self, style: &ParticleStyle, place: Mat4, count: u32) {
        let now = self.now();
        let count = (count as usize).min(MAX_PARTICLES - self.len().min(MAX_PARTICLES));
        if count == 0 || !place.is_finite() {
            return;
        }
        let group = self.add_group(style, None);
        for _ in 0..count {
            group.spawn(now, (place, place), 0.0);
        }
    }

    /// A burst of water that began at a time of the water's clock, which may still be
    /// to come. The same `seed` always flies the same way.
    pub fn splash(
        &mut self,
        style: &ParticleStyle,
        place: Mat4,
        count: u32,
        begin: f64,
        seed: u64,
    ) {
        let count = (count as usize).min(MAX_PARTICLES - self.len().min(MAX_PARTICLES));
        if count == 0 || !place.is_finite() {
            return;
        }
        let group = self.add_group(style, None);
        (group.seed, group.splash) = (seed, true);
        for _ in 0..count {
            group.spawn(begin, (place, place), 0.0);
        }
    }

    pub fn set_water_time(&mut self, time: f64) {
        self.water = time;
    }

    pub fn clear_splashes(&mut self) {
        self.groups.retain(|g| !g.splash);
    }

    pub fn clear(&mut self) {
        self.groups.retain(|g| g.emits.is_some());
        for group in &mut self.groups {
            group.restart();
        }
    }

    /// Ends and begins particles. Call once for each frame, after the game has
    /// placed its emitters.
    pub fn update(&mut self) {
        let now = self.now();
        for group in &mut self.groups {
            group.end_old(if group.splash { self.water } else { now });
        }
        let mut free = MAX_PARTICLES.saturating_sub(self.len());
        for group in &mut self.groups {
            group.emit(now, &mut free);
        }
        self.groups.retain(|group| {
            let emits = |e: &Emission| e.handle.strong_count() > 0;
            !group.particles.is_empty() || group.emits.as_ref().is_some_and(emits)
        });
    }

    /// What the camera sees, the farthest first. `seen` decides about a ball.
    pub fn collect(
        &self,
        camera: &Camera,
        seen: impl Fn(Vec3, f32) -> bool,
        instances: &mut Vec<ParticleInstance>,
    ) {
        instances.clear();
        let now = self.now();
        let forward = (camera.target - camera.position).normalize_or(Vec3::NEG_Z);
        let mut found = Vec::new();
        for group in &self.groups {
            let now = if group.splash { self.water } else { now };
            for particle in &group.particles {
                let Some(instance) = particle.at(&group.style, now) else {
                    continue;
                };
                let radius = instance.size * 0.75 + instance.trail.length();
                let depth = (instance.position - camera.position).dot(forward);
                if depth > camera.near && seen(instance.position, radius) {
                    found.push((depth, instance));
                }
            }
        }
        // Stable, so that what is equally far does not change places.
        let mut order: Vec<_> = (0u32..).zip(&found).map(|(i, f)| (f.0, i)).collect();
        order.sort_by(|a, b| b.0.total_cmp(&a.0));
        instances.extend(order.iter().map(|(_, i)| found[*i as usize].1));
    }
}

impl Group {
    fn restart(&mut self) {
        self.particles.clear();
        self.born = 0;
        if let Some(emission) = &mut self.emits {
            emission.previous = None;
        }
    }

    fn end_old(&mut self, now: f64) {
        let turned_back = |e: &Emission| e.previous.is_some_and(|(_, then)| now < then);
        if self.emits.as_ref().is_some_and(turned_back) {
            self.restart();
        }
        // A splash can be announced a moment before it begins.
        let first = if self.splash { -1.0 } else { 0.0 };
        self.particles
            .retain(|p| (first..f64::from(p.life)).contains(&(now - p.birth)));
    }

    fn emit(&mut self, now: f64, free: &mut usize) {
        let style = self.style.clone();
        let Some(emission) = &mut self.emits else {
            return;
        };
        if !emission.place.is_finite() {
            return;
        }
        let place = emission.place;
        let longest = f64::from(style.life.end);
        let (before, then) = *emission.previous.get_or_insert_with(|| {
            emission.next_birth = if style.started { now - longest } else { now };
            (place, now)
        });
        emission.previous = Some((place, now));
        if !emission.on || emission.handle.strong_count() == 0 || style.rate <= 0.0 {
            return;
        }
        let step = 1.0 / f64::from(style.rate);
        // After a long pause: those that would have ended by now are left out.
        let missed = ((now - longest - emission.next_birth) / step).floor();
        if missed > 0.0 {
            emission.next_birth += missed * step;
            self.born += missed as u64;
        }
        let mut births = Vec::new();
        while emission.next_birth <= now {
            births.push(emission.next_birth);
            emission.next_birth += step;
        }
        for birth in births {
            // On the way from the previous place to this one.
            let part = ((birth - then) / (now - then).max(1e-9)).clamp(0.0, 1.0);
            if *free == 0 {
                self.born += 1;
                continue;
            }
            self.spawn(birth, (before, place), part as f32);
            let ended = self
                .particles
                .pop_if(|p| now - p.birth >= f64::from(p.life));
            if ended.is_none() {
                *free -= 1;
            }
        }
    }

    /// `part`: how far from the first place to the second.
    fn spawn(&mut self, birth: f64, (from, to): (Mat4, Mat4), part: f32) {
        let style = &self.style;
        self.born += 1;
        let mut random = Random(
            self.seed.wrapping_mul(0x9E37_79B9_7F4A_7C15)
                ^ self.born.wrapping_mul(0xD1B5_4A32_D192_ED03)
                | 1,
        );
        // The first numbers of similar seeds are similar.
        for _ in 0..3 {
            random.next();
        }
        let mut next = || random.part();
        let mut within = |range: &Range<f32>| range.start + (range.end - range.start) * next();
        let turn = within(&(0.0..TAU));
        let (sin, cos) = turn.sin_cos();
        let from_middle = within(&(0.0..1.0));
        let local = match style.area {
            SpawnArea::Point => Vec3::ZERO,
            SpawnArea::Ball(radius) => {
                on_ball(within(&(-1.0..1.0)), turn) * radius * from_middle.cbrt()
            }
            SpawnArea::Disc(radius) => Vec3::new(cos, 0.0, sin) * radius * from_middle.sqrt(),
            SpawnArea::Ring(radius) => Vec3::new(cos, 0.0, sin) * radius,
            SpawnArea::Gate(radius) => Vec3::new(cos, sin, 0.0) * radius,
        };
        let at = |local: Vec3| {
            let (a, b) = (from.transform_point3(local), to.transform_point3(local));
            a + (b - a) * part
        };
        // Evenly over the cone.
        let lowest = style.spread.to_radians().cos();
        let cone = on_ball(within(&(lowest..1.0)), within(&(0.0..TAU)));
        let direction = Quat::from_rotation_arc(Vec3::Y, style.direction) * cone;
        // Only turned by the place: its scale is for the area.
        let axis = |local: Vec3| to.transform_vector3(local).normalize_or(local);
        let direction =
            axis(Vec3::X) * direction.x + axis(Vec3::Y) * direction.y + axis(Vec3::Z) * direction.z;
        self.particles.push(Particle {
            birth,
            life: within(&style.life),
            origin: at(local),
            velocity: direction * within(&style.speed),
            center: at(Vec3::ZERO),
            up: axis(Vec3::Y),
            scale: within(&(0.8..1.2)),
            angle: if style.stretch > 0.0 {
                0.0
            } else {
                // Flames stand more or less upright.
                let most = if style.sprite == ParticleSprite::Flame {
                    0.35
                } else {
                    TAU * 0.5
                };
                within(&(-most..most))
            },
            spin: within(&(-style.spin..style.spin)),
            chance: within(&(0.0..1.0)),
        });
    }
}

/// `height` from -1 to 1.
fn on_ball(height: f32, turn: f32) -> Vec3 {
    let (sin, cos) = turn.sin_cos();
    let level = (1.0 - height * height).max(0.0).sqrt();
    Vec3::new(cos * level, height, sin * level)
}

impl Particle {
    fn at(&self, style: &ParticleStyle, now: f64) -> Option<ParticleInstance> {
        let age = (now - self.birth) as f32;
        if !(0.0..self.life).contains(&age) {
            return None;
        }
        let part = age / self.life;
        let (way, velocity) = style.fly(self.velocity, age);
        let mut position = self.origin + way;
        if style.swirl != 0.0 {
            let turned = Quat::from_axis_angle(self.up, style.swirl * age);
            position = self.center + turned * (position - self.center);
        }
        if style.turbulence > 0.0 {
            // A few slow waves that do not repeat together.
            let wave = |speed: f32, shift: f32| {
                let begin = (self.chance * TAU * 7.0 + shift).sin();
                (age * speed + self.chance * TAU * 7.0 + shift).sin() - begin
            };
            let stray = Vec3::new(wave(1.9, 0.0), wave(1.3, 2.0) * 0.5, wave(1.6, 4.0));
            position += stray * style.turbulence * part;
        }
        let [first, middle, last] = style.color.map(|c| glam::Vec4::from_array(c.to_array()));
        let mut color = if part < 0.5 {
            first.lerp(middle, part * 2.0)
        } else {
            middle.lerp(last, part * 2.0 - 1.0)
        };
        if part < style.fade_in {
            color.w *= part / style.fade_in;
        }
        let pictures = style.sprite.pictures();
        let picture = (self.chance * pictures.len() as f32) as u32;
        Some(ParticleInstance {
            position,
            size: (style.size[0] + (style.size[1] - style.size[0]) * part) * self.scale,
            trail: velocity * style.stretch,
            angle: self.angle + self.spin * age,
            color: color.to_array(),
            sprite: (pictures.start + picture.min(pictures.len() as u32 - 1)) as f32,
            lit: style.lit,
            additive: f32::from(u8::from(style.blend == ParticleBlend::Additive)),
            softness: style.softness,
        })
    }
}

impl ParticleSprite {
    /// Their numbers; see `render::sprites`.
    pub(crate) fn pictures(self) -> Range<u32> {
        match self {
            Self::Dot => 0..1,
            Self::Spark => 1..2,
            Self::Star => 2..3,
            Self::Smoke => 3..6,
            Self::Flame => 6..8,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn place(x: f32) -> Mat4 {
        Mat4::from_translation(Vec3::X * x)
    }

    fn camera() -> Camera {
        Camera::look_at(Vec3::new(0.0, 1.0, 20.0), Vec3::ZERO)
    }

    fn picture(system: &ParticleSystem) -> Vec<ParticleInstance> {
        let mut instances = Vec::new();
        system.collect(&camera(), |_, _| true, &mut instances);
        instances
    }

    /// An emitter that runs until `end` in so many steps.
    fn run(style: &ParticleStyle, end: f64, steps: u32) -> Vec<ParticleInstance> {
        let mut system = ParticleSystem::default();
        let _emitter = system.create_emitter(style, place(1.0));
        for i in 0..=steps {
            system.begin_frame(10.0 + end * f64::from(i) / f64::from(steps));
            system.update();
        }
        picture(&system)
    }

    #[test]
    fn the_picture_does_not_depend_on_the_frame_rate() {
        for style in [
            ParticleStyle::smoke(),
            ParticleStyle::fire(),
            ParticleStyle::dust(),
            ParticleStyle::sparks(),
            ParticleStyle::magic(Color::WHITE),
        ] {
            let slow = run(&style, 3.0, 7);
            assert!(slow.len() > 10, "{style:?}");
            assert_eq!(slow, run(&style, 3.0, 400));
        }
    }

    #[test]
    fn a_fixed_time_always_shows_the_same() {
        let shot = |frames: u32| {
            let mut system = ParticleSystem::default();
            system.set_time(Some(5.0));
            let _smoke = system.create_emitter(&ParticleStyle::smoke(), place(0.0));
            system.burst(&ParticleStyle::sparks(), place(2.0), 30);
            system.set_time(Some(5.2));
            for frame in 0..frames {
                system.begin_frame(f64::from(frame) * 0.017);
                system.update();
            }
            picture(&system)
        };
        assert!(shot(1).len() > 60);
        assert_eq!(shot(1), shot(50));
    }

    #[test]
    fn the_formula_is_what_small_steps_would_give() {
        let style = ParticleStyle {
            gravity: 5.0,
            drag: 1.5,
            wind: Vec3::new(2.0, 0.0, -1.0),
            ..ParticleStyle::default()
        };
        let begin = Vec3::new(1.0, 6.0, 0.0);
        let (mut at, mut velocity) = (Vec3::ZERO, begin);
        let dt = 1e-4;
        for _ in 0..10_000 {
            velocity += (Vec3::NEG_Y * style.gravity + (style.wind - velocity) * style.drag) * dt;
            at += velocity * dt;
        }
        let (way, speed) = style.fly(begin, 1.0);
        assert!(way.distance(at) < 2e-3, "{way} {at}");
        assert!(speed.distance(velocity) < 2e-3);
        // Hardly any drag is the same as none.
        let with = |drag| {
            ParticleStyle {
                drag,
                ..style.clone()
            }
            .fly(begin, 1.0)
            .0
        };
        let windless = ParticleStyle {
            wind: Vec3::ZERO,
            drag: 2e-3,
            ..style.clone()
        };
        assert!(with(0.0).distance(windless.fly(begin, 1.0).0) < 1e-2);
    }

    #[test]
    fn an_emitter_ends_with_its_handle_but_its_particles_live_on() {
        let style = ParticleStyle {
            rate: 100.0,
            life: 1.0..1.0,
            started: false,
            ..ParticleStyle::default()
        };
        let mut system = ParticleSystem::default();
        let emitter = system.create_emitter(&style, place(0.0));
        let at = |system: &mut ParticleSystem, time| {
            system.begin_frame(time);
            system.update();
            system.len()
        };
        assert!(at(&mut system, 0.0) <= 1);
        assert!((49..=51).contains(&at(&mut system, 0.5)));
        assert!((99..=101).contains(&at(&mut system, 7.0)), "after a pause");
        system.set_emitting(&emitter, false);
        assert!((49..=51).contains(&at(&mut system, 7.5)));
        assert_eq!(at(&mut system, 9.0), 0);
        system.set_emitting(&emitter, true);
        assert!((49..=52).contains(&at(&mut system, 9.5)), "not the pause");
        drop(emitter);
        assert!((49..=52).contains(&at(&mut system, 9.5)));
        assert_eq!(system.groups.len(), 1);
        assert_eq!(at(&mut system, 11.0), 0);
        assert!(system.groups.is_empty());
    }

    #[test]
    fn a_moving_emitter_leaves_a_trail() {
        let style = ParticleStyle {
            rate: 10.0,
            life: 5.0..5.0,
            speed: 0.0..0.0,
            started: false,
            ..ParticleStyle::default()
        };
        let mut system = ParticleSystem::default();
        let emitter = system.create_emitter(&style, place(0.0));
        system.update();
        system.place(&emitter, place(10.0));
        system.begin_frame(1.0);
        system.update();
        let mut along: Vec<_> = picture(&system).iter().map(|p| p.position.x).collect();
        along.sort_by(f32::total_cmp);
        assert!((10..=11).contains(&along.len()));
        for (i, x) in along.iter().enumerate() {
            assert!((x - i as f32).abs() < 0.01, "{along:?}");
        }
    }

    #[test]
    fn there_is_a_limit() {
        let style = ParticleStyle {
            rate: 10_000.0,
            life: 9.0..9.0,
            ..ParticleStyle::default()
        };
        let mut system = ParticleSystem::default();
        let _emitter = system.create_emitter(&style, place(0.0));
        system.update();
        assert_eq!(system.len(), MAX_PARTICLES);
        system.burst(&style, place(0.0), 100);
        assert_eq!(system.len(), MAX_PARTICLES);
        let mut system = ParticleSystem::default();
        system.burst(&style, place(0.0), u32::MAX);
        assert_eq!(system.len(), MAX_PARTICLES);
    }

    #[test]
    fn the_farthest_comes_first_and_the_unseen_not_at_all() {
        let mut system = ParticleSystem::default();
        for z in [3.0, -40.0, 10.0, 30.0] {
            let place = Mat4::from_translation(Vec3::Z * z);
            system.burst(&ParticleStyle::default(), place, 1);
        }
        let order: Vec<_> = picture(&system).iter().map(|p| p.position.z).collect();
        assert_eq!(order, [-40.0, 3.0, 10.0], "30 is behind the camera");
    }

    #[test]
    fn broken_numbers_do_no_harm() {
        let style = ParticleStyle {
            life: f32::NAN..-3.0,
            direction: Vec3::ZERO,
            speed: 5.0..1.0,
            size: [f32::INFINITY, -1.0],
            color: [Color::linear(f32::NAN, -1.0, 1.0); 3],
            rate: f32::INFINITY,
            ..ParticleStyle::default()
        };
        let mut system = ParticleSystem::default();
        let _emitter = system.create_emitter(&style, place(0.0));
        system.burst(&style, Mat4::from_scale(Vec3::ZERO), 5);
        system.burst(&style, Mat4::NAN, 5);
        assert_eq!(system.len(), 5);
        system.update();
        for p in picture(&system) {
            assert!(p.position.is_finite() && p.size.is_finite());
            assert!(p.color.iter().all(|c| c.is_finite() && *c >= 0.0));
        }
    }
}
