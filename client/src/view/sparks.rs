//! Particles of what is going on: portals, blows, skills and falling monsters.
//! They follow from the same [`Effects`](crate::game::effects::Effects) as the
//! rings and numbers, and stay small: a fight has to remain readable.

use protocol::MonsterId;
use std::collections::HashMap;

use engine::{Color, Context, Emitter, Mat4, ParticleStyle, Quat, SpawnArea, Vec2, Vec3};
use protocol::EntityId;
use scenery::land::{self, Land};
use scenery::scene::Scenery;

use crate::game::effects::{Flare, HitKind};
use crate::game::World;

/// Height of blows and bolts above the ground.
pub const CHEST: f32 = 1.1;
/// Blows are shown this far in front of the body, or they would be inside it.
const IN_FRONT: f32 = 0.35;
/// Until a monster that dies lies on the ground, in seconds.
const FALLING: f64 = 0.55;
/// Middle and radius of the opening of a portal.
const PORTAL: (f32, f32) = (1.72, 1.12);

/// A Fire Bolt on its way.
struct Bolt {
    from: Vec3,
    to: Vec3,
    start: f64,
    seconds: f64,
    trail: Emitter,
}

/// What a monster of this size kicks up when it falls, and when.
struct Fall {
    at: Vec3,
    radius: f32,
    time: f64,
}

/// Remembers what has been shown already.
#[derive(Default)]
pub struct Sparks {
    portals: HashMap<EntityId, Emitter>,
    bolts: Vec<Bolt>,
    falls: Vec<Fall>,
    /// Time of the last frame.
    last: Option<f64>,
}

impl Sparks {
    /// Call once for each frame. `length`: how far the body of a monster of this
    /// kind reaches.
    pub fn show(
        &mut self,
        ctx: &mut Context,
        world: &World,
        now: f64,
        scenery: &Scenery,
        length: impl Fn(MonsterId) -> f32,
    ) {
        let last = self.last.replace(now).unwrap_or(now);
        let land = scenery.land();
        if !scenery.particles() {
            *self = Self {
                last: self.last,
                ..Self::default()
            };
            return;
        }
        self.portals.retain(|id, _| world.entities.contains_key(id));
        let new = |start: f64| start > last && start <= now;
        for (flare, start) in &world.effects.flares {
            if new(*start) {
                self.flare(ctx, land, flare, *start);
            }
        }
        for number in &world.effects.numbers {
            let thrown = |b: &Bolt| b.start == number.start && b.to == number.at;
            // Fire has its own way of hitting, and it is not there yet.
            if new(number.start) && !self.bolts.iter().any(thrown) {
                hit(ctx, number.at, number.kind);
            }
        }
        for corpse in &world.effects.corpses {
            if new(corpse.start) {
                self.falls.push(Fall {
                    at: corpse.position,
                    radius: length(corpse.monster) * 0.7,
                    time: corpse.start + FALLING,
                });
            }
        }
        self.falls.retain(|fall| {
            if fall.time <= now {
                ctx.burst(&dust(fall.radius), along(land, fall.at, 0.1), 12);
            }
            fall.time > now
        });
        self.bolts.retain(|bolt| {
            let part = ((now - bolt.start) / bolt.seconds).clamp(0.0, 1.0) as f32;
            ctx.place_emitter(&bolt.trail, up(bolt.from.lerp(bolt.to, part), CHEST));
            if part >= 1.0 {
                ctx.burst(&flash(), up(bolt.to, CHEST), 22);
                ctx.burst(&ParticleStyle::sparks(), up(bolt.to, CHEST), 24);
            }
            part < 1.0
        });
    }

    /// Points of light that come off the edge of the arch. `arch`: its place;
    /// `visible`: whether it is drawn.
    pub fn portal(&mut self, ctx: &mut Context, id: EntityId, arch: Mat4, visible: bool) {
        let emitter = self.portals.entry(id).or_insert_with(|| {
            let (middle, radius) = PORTAL;
            let place = arch * Mat4::from_translation(Vec3::Y * middle);
            ctx.create_emitter(&portal(radius), place)
        });
        ctx.set_emitting(emitter, visible);
    }

    fn flare(&mut self, ctx: &mut Context, land: &Land, flare: &Flare, start: f64) {
        match *flare {
            Flare::Burst { center, radius } => {
                ctx.burst(&whirl(radius), along(land, center, 0.5), 44);
                ctx.burst(&swept(radius), along(land, center, 0.1), 16);
            }
            Flare::Glow { center } => ctx.burst(&healing(), along(land, center, 0.15), 26),
            Flare::Bolt { from, to } => self.bolts.push(Bolt {
                from,
                to,
                start,
                seconds: flare.seconds(),
                trail: ctx.create_emitter(&trail(), up(from, CHEST)),
            }),
        }
    }
}

fn up(at: Vec3, height: f32) -> Mat4 {
    Mat4::from_translation(at + Vec3::Y * height)
}

/// The same for what spreads along the ground.
fn along(land: &Land, at: Vec3, height: f32) -> Mat4 {
    let slope = land.gradient(Vec2::new(at.x, at.z));
    up(at, height) * Mat4::from_quat(Quat::from_rotation_arc(Vec3::Y, land::normal(slope)))
}

fn hit(ctx: &mut Context, at: Vec3, kind: HitKind) {
    let count = match kind {
        HitKind::DealtSkill => 26,
        HitKind::Dealt => 15,
        HitKind::Taken | HitKind::Other => 9,
        HitKind::Healed | HitKind::Reward => return,
    };
    let to_eye = (ctx.camera().position - at).with_y(0.0);
    let place = up(at + to_eye.normalize_or_zero() * IN_FRONT, CHEST);
    let sparks = ParticleStyle {
        life: 0.15..0.45,
        speed: 1.5..4.5,
        ..ParticleStyle::sparks()
    };
    ctx.burst(&sparks, place, count);
    ctx.burst(&scuff(), place, count / 4);
}

fn fainter(color: [Color; 3], by: f32) -> [Color; 3] {
    color.map(|c| Color { a: c.a * by, ..c })
}

/// The little that a blow beats out of clothes and fur.
fn scuff() -> ParticleStyle {
    let dust = ParticleStyle::dust();
    ParticleStyle {
        life: 0.3..0.6,
        area: SpawnArea::Ball(0.1),
        size: [0.12, 0.45],
        color: fainter(dust.color, 0.6),
        ..dust
    }
}

fn dust(radius: f32) -> ParticleStyle {
    let dust = ParticleStyle::dust();
    ParticleStyle {
        life: 0.7..1.3,
        area: SpawnArea::Disc(radius),
        size: [0.3, 0.95],
        color: fainter(dust.color, 0.7),
        ..dust
    }
}

/// Dust that goes around with the blade.
fn swept(radius: f32) -> ParticleStyle {
    ParticleStyle {
        area: SpawnArea::Ring(radius * 0.6),
        swirl: 3.0,
        ..dust(radius)
    }
}

/// The blade itself.
fn whirl(radius: f32) -> ParticleStyle {
    ParticleStyle {
        life: 0.25..0.5,
        area: SpawnArea::Ring(radius * 0.7),
        spread: 40.0,
        speed: 0.3..1.6,
        gravity: 1.0,
        swirl: 9.0,
        ..ParticleStyle::sparks()
    }
}

fn healing() -> ParticleStyle {
    ParticleStyle {
        life: 0.6..1.2,
        area: SpawnArea::Ring(0.55),
        speed: 0.8..1.7,
        size: [0.15, 0.05],
        ..ParticleStyle::magic(Color::hex(0x6dff86).scaled(0.6))
    }
}

fn trail() -> ParticleStyle {
    ParticleStyle {
        rate: 260.0,
        life: 0.14..0.34,
        area: SpawnArea::Ball(0.07),
        speed: 0.1..0.5,
        size: [0.34, 0.08],
        started: false,
        ..ParticleStyle::fire()
    }
}

/// Fire where a bolt hits.
fn flash() -> ParticleStyle {
    ParticleStyle {
        life: 0.2..0.45,
        area: SpawnArea::Ball(0.15),
        spread: 180.0,
        speed: 0.8..2.6,
        drag: 3.0,
        size: [0.5, 0.15],
        ..ParticleStyle::fire()
    }
}

fn portal(radius: f32) -> ParticleStyle {
    ParticleStyle {
        rate: 16.0,
        area: SpawnArea::Gate(radius),
        spread: 60.0,
        speed: 0.05..0.3,
        gravity: -0.15,
        swirl: 0.0,
        size: [0.13, 0.04],
        ..ParticleStyle::magic(Color::hex(0x6ab8ff).scaled(0.6))
    }
}
