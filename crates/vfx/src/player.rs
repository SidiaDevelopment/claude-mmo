//! Plays effects: which layer shows what at which time.
//!
//! Surfaces, lights and shake follow from the time alone. Particles and
//! ribbons have a past, so the player keeps it in a way that does not depend
//! on how long the frames are: particles begin on a fixed grid of time
//! ([`SLICES`] in a second), each with the time of its slice, and going back
//! means playing again from the beginning ([`Player::seek`]).

use std::collections::VecDeque;
use std::sync::Arc;

use engine::{
    Color, EffectLook, EffectShape, Flicker, Mat4, Plume, PlumeForm, PointLight, Quat, RibbonPoint,
    Vec2, Vec3,
};

use crate::effect::{
    DimLayer, Effect, FlashLayer, LayerKind, LightLayer, Look, ParticlesLayer, Placement,
    PlumeLayer, PlumeShape, RibbonLayer, ShakeLayer, Shape, SurfaceLayer,
};
use crate::library::{EffectRef, Library};
use crate::parse::MOST_IN_A_BURST;
use crate::point::{Point, Points};
use crate::shake::{wander, Shake};
use crate::stage::{PictureNames, Stage};

/// Particles begin at these many moments in a second, whatever the frame rate.
pub const SLICES: f64 = 120.0;
/// [`Player::seek`] plays again in steps of this part of a second.
pub const REPLAY_STEPS: f64 = 60.0;
/// A ribbon keeps about this many edges of its trail.
const RIBBON_EDGES: f64 = 48.0;
/// A sound that should have begun longer ago than this, in seconds, is left
/// out: after a long frame, or when the time was set.
const LATE_SOUND: f64 = 0.5;
/// After a pause longer than this, in slices, what was missed is left out.
const LONGEST_GAP: i64 = 120 * 3600;

/// One playing effect.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct EffectId(u64);

#[derive(Debug, Clone, PartialEq, thiserror::Error)]
pub enum PlayError {
    #[error("there is no effect {} (no such file, or it never was without errors)", .0.id)]
    Unknown(EffectRef),
}

/// One edge of a trail.
struct Sample {
    a: Vec3,
    b: Vec3,
    /// Seconds after the effect began.
    time: f64,
}

/// What a layer remembers.
#[derive(Default)]
struct LayerState {
    /// Which time around the effect this is about.
    round: i64,
    /// Particles that its rate has asked for in this round, with the part of
    /// one that is not due yet...
    poured: f64,
    /// ...and those that were begun.
    given: f64,
    /// The trail of a ribbon, the oldest first.
    samples: VecDeque<Sample>,
}

/// What an effect does to whoever looks on, besides what it shows.
struct Felt {
    shake: Shake,
    /// How much of the light of the world it takes away, 0 to 1.
    dim: f32,
    /// The light with which it fills the picture: its colour, and how much of
    /// it, 0 to 1.
    flash: ([f32; 3], f32),
}

struct Instance {
    id: EffectId,
    what: EffectRef,
    /// What it is called, for messages.
    name: String,
    effect: Arc<Effect>,
    /// On the caller's clock.
    began: f64,
    /// As the caller gave them...
    supplied: Points,
    /// ...and by their numbers in the effect, `origin` first.
    points: Vec<Point>,
    /// Where they were at the last update.
    previous: Vec<Point>,
    /// Seconds after `began` of the last update.
    last: Option<f64>,
    /// The last slice whose particles were begun.
    slices_done: i64,
    layers: Vec<LayerState>,
    /// When it was told to stop, in seconds after `began`.
    stopped: Option<f64>,
    /// Stays after its end, showing nothing, for an editor.
    held: bool,
    /// Whether missing points were reported.
    reported: bool,
}

fn fresh(effect: &Effect) -> Vec<LayerState> {
    effect
        .layers
        .iter()
        .map(|_| LayerState::default())
        .collect()
}

fn pick(points: &[Point], number: usize) -> Point {
    let found = points.get(number).or(points.first());
    found.copied().unwrap_or_default()
}

fn tilted(degrees: [f32; 3]) -> Quat {
    let [x, y, z] = degrees.map(f32::to_radians);
    Quat::from_rotation_y(y) * Quat::from_rotation_x(x) * Quat::from_rotation_z(z)
}

/// Where a layer is and how it is turned at this part of its life.
fn place_of(place: &Placement, points: &[Point], part: f32) -> (Vec3, Quat) {
    let point = pick(points, place.at);
    let offset = Vec3::from_array(place.offset.at(part));
    let rotation = if place.upright {
        Quat::IDENTITY
    } else {
        point.rotation
    };
    (point.offset(offset, place.upright), rotation)
}

/// The engine's look at this part of the layer's life, `seconds` into it.
fn look_of<'a>(
    look: &'a Look,
    part: f32,
    seconds: f32,
    fade: f32,
    library: &Library,
) -> (EffectLook, PictureNames<'a>) {
    let [r, g, b, a] = look.color.at(part);
    let bright = look.brightness.at(part).max(0.0);
    let moved = |offset: [f32; 2], scroll: [f32; 2]| {
        Vec2::from_array(offset) + Vec2::from_array(scroll) * seconds
    };
    let names = PictureNames {
        picture: look.picture.as_deref(),
        mask: look.mask.as_deref(),
    };
    let loaded = |name: Option<&str>| name.and_then(|name| library.picture(name)).cloned();
    let fades = |fade: [f32; 2]| fade.map(|n| n.clamp(0.0, 1.0));
    let engine = EffectLook {
        picture: loaded(names.picture),
        uv_scale: Vec2::from_array(look.uv_scale),
        uv_offset: moved(look.uv_offset, look.uv_scroll),
        mask: loaded(names.mask),
        mask_scale: Vec2::from_array(look.mask_scale),
        mask_offset: moved(look.mask_offset, look.mask_scroll),
        dissolve: look.dissolve.at(part).clamp(0.0, 1.0),
        dissolve_edge: look.dissolve_edge.at(part).clamp(0.0, 1.0),
        dissolve_glow: look.dissolve_glow.at(part).max(0.0),
        color: Color {
            r: (r * bright).max(0.0),
            g: (g * bright).max(0.0),
            b: (b * bright).max(0.0),
            a: a.clamp(0.0, 1.0),
        },
        alpha: look.alpha.at(part).clamp(0.0, 1.0) * fade,
        blend: look.blend,
        rim: look.rim.at(part),
        fade_u: fades(look.fade_u.at(part)),
        fade_v: fades(look.fade_v.at(part)),
        softness: look.softness,
        distort: look.distort.at(part) * fade,
    };
    (engine, names)
}

/// Nothing of it would be seen.
fn unseen(look: &EffectLook) -> bool {
    look.alpha * look.color.a <= 0.0 && look.distort == 0.0
}

impl Instance {
    /// The points by their numbers, from what the caller gave.
    fn resolve(&mut self) {
        let origin = self.supplied.origin();
        let named = self.effect.points.iter();
        let named = named.map(|name| self.supplied.get(name).unwrap_or(origin));
        self.points = std::iter::once(origin).chain(named).collect();
    }

    /// Says once what is wrong with the points that the caller gave.
    fn report_points(&mut self, warnings: &mut Vec<String>) {
        if std::mem::replace(&mut self.reported, true) {
            return;
        }
        let effect = &self.effect;
        let missing = effect.points.iter();
        let missing = missing.filter(|name| self.supplied.get(name).is_none());
        for name in missing {
            warnings.push(format!(
                "effect \"{}\" plays without its point \"{name}\": the origin is used instead",
                self.name
            ));
        }
        let known = |name: &str| effect.points.iter().any(|known| known == name);
        for name in self.supplied.names().filter(|name| !known(name)) {
            warnings.push(format!(
                "effect \"{}\" was given the point \"{name}\", which it does not have",
                self.name
            ));
        }
    }

    /// Takes over the effect if its file was read again. `false` if it is gone.
    fn follow(&mut self, library: &Library) -> bool {
        match library.get(&self.what) {
            None => false,
            Some(effect) if Arc::ptr_eq(effect, &self.effect) => true,
            Some(effect) => {
                self.effect = Arc::clone(effect);
                self.layers = fresh(effect);
                self.resolve();
                self.previous.clone_from(&self.points);
                true
            }
        }
    }

    /// Where on the effect's line of time this is, if anywhere.
    fn effect_time(&self, t: f64) -> Option<f64> {
        let length = self.effect.length;
        if t.is_nan() || t < 0.0 {
            None
        } else if self.effect.looping {
            Some(t % length)
        } else {
            (t < length).then_some(t)
        }
    }

    /// Begins the particles of the slices up to `t` and lets ribbons follow
    /// their points. Particles that would be dead at `horizon` are left out.
    fn advance(&mut self, stage: &mut dyn Stage, t: f64, horizon: f64) {
        let moved = self.last.map(|from| (from, t));
        let target = (t * SLICES).floor() as i64;
        let mut until = target;
        if let Some(stopped) = self.stopped {
            until = until.min((stopped * SLICES).floor() as i64);
        }
        if !self.effect.looping {
            until = until.min((self.effect.length * SLICES).ceil() as i64 + 1);
        }
        let mut slice = (self.slices_done + 1).max(until.saturating_sub(LONGEST_GAP));
        while slice <= until {
            self.slice(stage, slice, moved, horizon);
            slice += 1;
        }
        self.slices_done = self.slices_done.max(target);
        self.sounds(stage, t, horizon);
        self.sample(t);
        self.previous.clone_from(&self.points);
        self.last = Some(t);
    }

    /// The particles of one slice of time, which ends at `slice / SLICES`.
    fn slice(
        &mut self,
        stage: &mut dyn Stage,
        slice: i64,
        moved: Option<(f64, f64)>,
        horizon: f64,
    ) {
        let effect = Arc::clone(&self.effect);
        let (before, end) = ((slice - 1) as f64 / SLICES, slice as f64 / SLICES);
        let middle = (before + end) * 0.5;
        let length = effect.length;
        let round_of = |time: f64| {
            if effect.looping {
                (time / length).floor().max(0.0)
            } else {
                0.0
            }
        };
        for (layer, state) in effect.layers.iter().zip(&mut self.layers) {
            let LayerKind::Particles(particles) = &layer.kind else {
                continue;
            };
            if !layer.enabled {
                continue;
            }
            let mut count = 0.0;
            if let Some(burst) = particles.burst {
                // The slice may reach over the end of one round.
                let last = round_of(end);
                let mut round = (last - 1.0).max(0.0);
                while round <= last {
                    let base = round * length + layer.start;
                    count += f64::from(burst)
                        * bursts_between(before - base, end - base, particles.every, layer.length);
                    round += 1.0;
                }
            }
            if let (Some(rate), true) = (&particles.rate, middle >= 0.0) {
                let round = round_of(middle);
                let local = middle - round * length - layer.start;
                let within = effect.looping || middle < length;
                if within && (0.0..layer.length).contains(&local) {
                    if state.round != round as i64 {
                        (state.round, state.poured, state.given) = (round as i64, 0.0, 0.0);
                    }
                    let now = rate.at((local / layer.length) as f32).max(0.0);
                    state.poured += f64::from(now) / SLICES;
                    // A little more, so that sums that should be whole are.
                    let due = (state.poured + 1e-6).floor() - state.given;
                    state.given += due;
                    count += due;
                }
            }
            let dead = end + f64::from(engine::longest_life(&particles.style)) <= horizon;
            if count < 1.0 || dead {
                continue;
            }
            // Where the points were at that moment, between two updates.
            let part = match moved {
                Some((from, to)) if to > from => ((end - from) / (to - from)).clamp(0.0, 1.0),
                _ => 1.0,
            };
            let points = self.previous.iter().zip(&self.points);
            let points: Vec<Point> = points.map(|(a, b)| a.towards(*b, part as f32)).collect();
            let local = end - round_of(end) * length - layer.start;
            let life = (local / layer.length).clamp(0.0, 1.0) as f32;
            let place = emitter_place(particles, &points, life);
            let count = count.min(f64::from(MOST_IN_A_BURST)) as u32;
            stage.burst(&particles.style, place, count, self.began + end);
        }
    }

    /// Begins the sounds whose layers have started since the last update.
    fn sounds(&self, stage: &mut dyn Stage, t: f64, horizon: f64) {
        if self.stopped.is_some() {
            return;
        }
        let effect = &self.effect;
        // Before the first update nothing has begun, not even what starts at 0.
        let from = self.last.unwrap_or(-1.0);
        let length = effect.length;
        for layer in &effect.layers {
            let LayerKind::Sound(sound) = &layer.kind else {
                continue;
            };
            if sound.looping || !layer.enabled {
                continue;
            }
            // The last start that is not after `t`, this time around or the one before.
            let round = if effect.looping {
                ((t - layer.start) / length).floor()
            } else {
                0.0
            };
            let began = round * length + layer.start;
            let within = effect.looping || began < length;
            if within && began > from && began <= t && began > horizon - LATE_SOUND {
                let (place, _) = place_of(&sound.place, &self.points, 0.0);
                let volume = sound.volume.at(0.0).clamp(0.0, 1.0);
                if volume > 0.0 {
                    stage.sound(&sound.sound, place, volume, sound.reach);
                }
            }
        }
    }

    /// Lets the ribbons follow their points, and forget what is too old.
    fn sample(&mut self, t: f64) {
        let effect = Arc::clone(&self.effect);
        let time = self.effect_time(t);
        for (layer, state) in effect.layers.iter().zip(&mut self.layers) {
            let LayerKind::Ribbon(ribbon) = &layer.kind else {
                continue;
            };
            let samples = &mut state.samples;
            // With a little slack: an edge that is exactly as old as the trail stays.
            while samples
                .front()
                .is_some_and(|s| s.time < t - ribbon.trail - 1e-9)
            {
                samples.pop_front();
            }
            // Played backwards without a seek: it has no trail.
            while samples.back().is_some_and(|s| s.time > t) {
                samples.pop_back();
            }
            let local = time.map(|time| time - layer.start);
            let active = local.is_some_and(|local| (0.0..layer.length).contains(&local));
            if !active || !layer.enabled || self.stopped.is_some() {
                continue;
            }
            let end = |(point, offset): (usize, [f32; 3])| {
                pick(&self.points, point).offset(Vec3::from_array(offset), false)
            };
            let (from, to) = (end(ribbon.from), end(ribbon.to));
            let sample = Sample {
                a: from.lerp(to, ribbon.part[0]),
                b: from.lerp(to, ribbon.part[1]),
                time: t,
            };
            // The newest edge is where the points are now; behind it, edges are
            // kept only so far apart that fast frames do not make thousands.
            let kept = samples.iter().rev().nth(1).map(|kept| kept.time);
            let newest = samples.back().map(|newest| newest.time);
            let close = kept.is_some_and(|kept| t - kept < ribbon.trail / RIBBON_EDGES);
            if close || newest == Some(t) {
                samples.pop_back();
            }
            samples.push_back(sample);
        }
    }

    /// Shows what there is at `t`, and says how the camera shakes, how much
    /// darker the world is for it and how much of the picture is a flash.
    fn draw(&self, stage: &mut dyn Stage, library: &Library, t: f64, camera: Vec3) -> Felt {
        let mut shake = Shake::NONE;
        let mut dim = 0.0_f32;
        let mut flash = ([1.0_f32; 3], 0.0_f32);
        let effect = &self.effect;
        let fade = match self.stopped {
            Some(stopped) if effect.fade_out > 0.0 => {
                (1.0 - (t - stopped) / effect.fade_out).clamp(0.0, 1.0) as f32
            }
            Some(_) => 0.0,
            None => 1.0,
        };
        let time = self.effect_time(t);
        for (number, (layer, state)) in effect.layers.iter().zip(&self.layers).enumerate() {
            if !layer.enabled {
                continue;
            }
            let local = time.map(|time| time - layer.start);
            let local = local.filter(|local| (0.0..layer.length).contains(local));
            let part = local.map(|local| (local / layer.length) as f32);
            match (&layer.kind, local, part) {
                (LayerKind::Surface(surface), Some(local), Some(part)) if fade > 0.0 => {
                    self.surface(stage, library, surface, part, local as f32, fade);
                }
                (LayerKind::Light(light), Some(_), Some(part)) if fade > 0.0 => {
                    self.light(stage, light, number, part, t, fade);
                }
                (LayerKind::Plume(plume), Some(local), Some(part)) if fade > 0.0 => {
                    self.plume(stage, plume, part, local as f32, fade);
                }
                (LayerKind::Sound(sound), Some(_), Some(part)) if fade > 0.0 && sound.looping => {
                    let (place, _) = place_of(&sound.place, &self.points, part);
                    let volume = sound.volume.at(part).clamp(0.0, 1.0) * fade;
                    if volume > 0.0 {
                        stage.hum(&sound.sound, place, volume, sound.reach);
                    }
                }
                (LayerKind::Shake(shaking), Some(_), Some(part)) if fade > 0.0 => {
                    shake += self.shake(shaking, number, part, t, camera) * fade;
                }
                (LayerKind::Dim(dimming), Some(_), Some(part)) if fade > 0.0 => {
                    dim = dim.max(self.dim(dimming, part, camera) * fade);
                }
                (LayerKind::Flash(flashing), Some(_), Some(part)) if fade > 0.0 => {
                    let (color, amount) = self.flash(flashing, part, camera);
                    // The strongest, with its colour.
                    if amount * fade > flash.1 {
                        flash = (color, amount * fade);
                    }
                }
                (LayerKind::Ribbon(ribbon), ..) => {
                    let seconds = local.unwrap_or(layer.length) as f32;
                    let part = part.unwrap_or(1.0);
                    ribbon_of(stage, library, ribbon, state, t, part, seconds);
                }
                _ => {}
            }
        }
        Felt { shake, dim, flash }
    }

    fn surface(
        &self,
        stage: &mut dyn Stage,
        library: &Library,
        surface: &SurfaceLayer,
        part: f32,
        seconds: f32,
        fade: f32,
    ) {
        let (look, names) = look_of(&surface.look, part, seconds, fade, library);
        let size = surface.size.at(part).max(0.0);
        let axes = Vec3::from_array(surface.scale.at(part));
        let scale = axes * size;
        if unseen(&look) || size <= 0.0 {
            return;
        }
        let (position, rotation) = place_of(&surface.place, &self.points, part);
        let angle = (surface.turn.at(part) + surface.spin * seconds).to_radians();
        let shape = match &surface.shape {
            Shape::Quad => EffectShape::Quad,
            Shape::Billboard => EffectShape::Billboard,
            Shape::Beam => EffectShape::Beam,
            Shape::Ring { inner } => EffectShape::Ring {
                inner: inner.at(part).clamp(0.0, 0.99),
            },
            Shape::Sphere => EffectShape::Sphere,
            Shape::Decal => EffectShape::Decal,
            Shape::Dome => EffectShape::Dome,
            Shape::Tube { top } => EffectShape::Tube {
                top: top.at(part).max(0.0),
            },
        };
        let transform = match (&surface.shape, surface.to) {
            (Shape::Beam, Some((to, offset))) => {
                let upright = surface.place.upright;
                let end = pick(&self.points, to).offset(Vec3::from_array(offset), upright);
                let way = end - position;
                let turn = Quat::from_rotation_arc(Vec3::Y, way.try_normalize().unwrap_or(Vec3::Y));
                let scale = Vec3::new(scale.x, way.length() * axes.y, 1.0);
                Mat4::from_scale_rotation_translation(scale, turn, position)
            }
            (Shape::Billboard, _) => {
                Mat4::from_translation(position)
                    * Mat4::from_rotation_z(angle)
                    * Mat4::from_scale(Vec3::new(scale.x, scale.y, 1.0))
            }
            _ => {
                let turn = rotation * tilted(surface.tilt.at(part)) * Quat::from_rotation_y(angle);
                Mat4::from_scale_rotation_translation(scale, turn, position)
            }
        };
        stage.surface(shape, transform, &look, names);
    }

    fn light(
        &self,
        stage: &mut dyn Stage,
        light: &LightLayer,
        number: usize,
        part: f32,
        t: f64,
        fade: f32,
    ) {
        let (position, _) = place_of(&light.place, &self.points, part);
        let [r, g, b, _] = light.color.at(part);
        // Its own flicker, from the time of the effect: the engine's would
        // follow another clock.
        let flicker = Flicker {
            amount: light.flicker,
            speed: light.flicker_speed,
            seed: number as u32,
        };
        let intensity = light.intensity.at(part) * flicker.at(t) * fade;
        let radius = light.radius.at(part);
        if intensity > 0.0 && radius > 0.0 {
            stage.light(PointLight {
                position,
                color: Color::linear(r.max(0.0), g.max(0.0), b.max(0.0)),
                intensity,
                radius,
                size: light.size,
                ..PointLight::default()
            });
        }
    }

    fn plume(&self, stage: &mut dyn Stage, layer: &PlumeLayer, part: f32, seconds: f32, fade: f32) {
        let size = layer.size.at(part);
        let alpha = layer.alpha.at(part) * fade;
        if size <= 0.0 || alpha <= 0.0 {
            return;
        }
        let form = match &layer.shape {
            PlumeShape::Ball { radius } => PlumeForm::Ball {
                radius: radius.at(part),
            },
            PlumeShape::Mushroom {
                cap_height,
                cap_radius,
                cap_thickness,
                stem,
                foot,
                foot_thickness,
                collar_height,
                collar_radius,
            } => PlumeForm::Mushroom {
                cap_height: cap_height.at(part),
                cap_radius: cap_radius.at(part),
                cap_thickness: cap_thickness.at(part),
                stem: stem.at(part),
                foot: foot.at(part),
                foot_thickness: foot_thickness.at(part),
                collar_height: collar_height.at(part),
                collar_radius: collar_radius.at(part),
            },
        };
        let [r, g, b, _] = layer.color.at(part);
        let [fire_r, fire_g, fire_b, _] = layer.fire.at(part);
        let plume = Plume {
            form,
            color: Color::linear(r, g, b),
            density: layer.density.at(part),
            alpha,
            rough: layer.rough.at(part),
            lumps: layer.lumps.at(part),
            fire: Color::linear(fire_r, fire_g, fire_b),
            heat: layer.heat.at(part),
            roll: layer.roll.at(part) + layer.roll_speed * seconds,
            rise: layer.rise.at(part) + layer.rise_speed * seconds,
            fizzle: layer.fizzle.at(part),
        };
        let (position, rotation) = place_of(&layer.place, &self.points, part);
        let turned = rotation * tilted(layer.tilt);
        let transform = Mat4::from_scale_rotation_translation(Vec3::splat(size), turned, position);
        stage.plume(transform, &plume);
    }

    fn shake(&self, shake: &ShakeLayer, number: usize, part: f32, t: f64, camera: Vec3) -> Shake {
        let (position, _) = place_of(&shake.place, &self.points, part);
        let near = (1.0 - camera.distance(position) / shake.reach).clamp(0.0, 1.0);
        // Not a number, if the camera is nowhere.
        let felt = if near.is_finite() { near * near } else { 0.0 };
        let at = t * f64::from(shake.frequency);
        let seed = number as u32;
        Shake {
            offset: wander(at, seed) * shake.strength.at(part).max(0.0) * felt,
            turn: wander(at + 31.7, seed ^ 0x5bd1_e995)
                * shake.turn.at(part).max(0.0).to_radians()
                * felt,
        }
    }

    /// How much of the light of the world this layer takes away for a camera
    /// there: all of its amount at the point, less further away as a shake
    /// gets weaker, nothing beyond its reach.
    fn dim(&self, dim: &DimLayer, part: f32, camera: Vec3) -> f32 {
        let (position, _) = place_of(&dim.place, &self.points, part);
        let near = (1.0 - camera.distance(position) / dim.reach).clamp(0.0, 1.0);
        // Not a number, if the camera is nowhere.
        let felt = if near.is_finite() { near * near } else { 0.0 };
        dim.amount.at(part).clamp(0.0, 1.0) * felt
    }

    /// The colour of this flash and how much of the picture it fills for a
    /// camera there: all of its amount at the point, less further away as a
    /// shake gets weaker, nothing beyond its reach.
    fn flash(&self, flash: &FlashLayer, part: f32, camera: Vec3) -> ([f32; 3], f32) {
        let (position, _) = place_of(&flash.place, &self.points, part);
        let near = (1.0 - camera.distance(position) / flash.reach).clamp(0.0, 1.0);
        // Not a number, if the camera is nowhere.
        let seen = if near.is_finite() { near * near } else { 0.0 };
        let [r, g, b, _] = flash.color.at(part);
        let color = [r, g, b].map(|n| n.clamp(0.0, 1.0));
        (color, flash.amount.at(part).clamp(0.0, 1.0) * seen)
    }

    /// Nothing more will come of it.
    fn finished(&self, t: f64) -> bool {
        let trails = self.layers.iter().any(|state| !state.samples.is_empty());
        let stopped = self.stopped.is_some_and(|s| t >= s + self.effect.fade_out);
        let ended = !self.held && !self.effect.looping && t >= self.effect.length;
        !trails && (stopped || ended)
    }
}

/// How many bursts of a layer fall into a slice. `before` and `end` are the
/// two ends of the slice in seconds after the layer began (this time around);
/// a burst at `before` belongs to the slice before.
fn bursts_between(before: f64, end: f64, every: Option<f64>, length: f64) -> f64 {
    if end < 0.0 {
        return 0.0;
    }
    let Some(every) = every else {
        return f64::from(u8::from(before < 0.0));
    };
    let first = if before < 0.0 {
        0.0
    } else {
        (before / every).floor() + 1.0
    };
    // Those while the layer lasts.
    let last = (end / every)
        .floor()
        .min(((length / every).ceil() - 1.0).max(0.0));
    (last - first + 1.0).max(0.0)
}

/// Where particles begin and what is up for them.
fn emitter_place(particles: &ParticlesLayer, points: &[Point], part: f32) -> Mat4 {
    let (position, rotation) = place_of(&particles.place, points, part);
    // The engine takes the scale for the area only. Not quite nothing, so that
    // the axes can still be told.
    let scale = particles.area_scale.at(part).max(1e-4);
    Mat4::from_scale_rotation_translation(
        Vec3::splat(scale),
        rotation * tilted(particles.tilt),
        position,
    )
}

fn ribbon_of(
    stage: &mut dyn Stage,
    library: &Library,
    ribbon: &RibbonLayer,
    state: &LayerState,
    t: f64,
    part: f32,
    seconds: f32,
) {
    if state.samples.len() < 2 {
        return;
    }
    let (look, names) = look_of(&ribbon.look, part, seconds, 1.0, library);
    if unseen(&look) {
        return;
    }
    let newest_first = state.samples.iter().rev();
    let points: Vec<RibbonPoint> = newest_first
        .map(|sample| RibbonPoint {
            a: sample.a,
            b: sample.b,
            along: (((t - sample.time) / ribbon.trail) as f32).clamp(0.0, 1.0),
        })
        .collect();
    stage.ribbon(&points, &look, names);
}

/// Everything that is playing.
#[derive(Default)]
pub struct Player {
    instances: Vec<Instance>,
    next: u64,
    warnings: Vec<String>,
}

impl Player {
    pub fn new() -> Self {
        Self::default()
    }

    /// Starts an effect at `time`, the same clock that [`update`](Self::update)
    /// is given. It plays to its end and is then forgotten; one that loops
    /// plays until [`stop`](Self::stop) or [`cut`](Self::cut).
    pub fn play(
        &mut self,
        library: &Library,
        what: impl Into<EffectRef>,
        points: Points,
        time: f64,
    ) -> Result<EffectId, PlayError> {
        let what = what.into();
        let Some(effect) = library.get(&what) else {
            return Err(PlayError::Unknown(what));
        };
        self.next += 1;
        let mut instance = Instance {
            id: EffectId(self.next),
            name: library.name(&what).unwrap_or_default(),
            what,
            effect: Arc::clone(effect),
            began: if time.is_finite() { time } else { 0.0 },
            supplied: points,
            points: Vec::new(),
            previous: Vec::new(),
            last: None,
            slices_done: -1,
            layers: fresh(effect),
            stopped: None,
            held: false,
            reported: false,
        };
        instance.resolve();
        instance.previous.clone_from(&instance.points);
        self.instances.push(instance);
        Ok(EffectId(self.next))
    }

    fn find(&mut self, id: EffectId) -> Option<&mut Instance> {
        self.instances.iter_mut().find(|instance| instance.id == id)
    }

    /// Gives all points anew. `false` if the effect is no longer playing.
    pub fn set_points(&mut self, id: EffectId, points: Points) -> bool {
        self.find(id).is_some_and(|instance| {
            instance.supplied = points;
            instance.resolve();
            true
        })
    }

    /// Moves one point; `"origin"` is where the effect is.
    pub fn set_point(&mut self, id: EffectId, name: &str, point: Point) -> bool {
        self.find(id).is_some_and(|instance| {
            instance.supplied.set(name, point);
            instance.resolve();
            true
        })
    }

    /// An effect that is held stays after its end and shows nothing, so that
    /// an editor can [`seek`](Self::seek) in it for as long as it likes.
    pub fn set_held(&mut self, id: EffectId, held: bool) -> bool {
        self.find(id).is_some_and(|instance| {
            instance.held = held;
            true
        })
    }

    /// Ends an effect softly: no new particles, those that fly live on, trails
    /// run out, and surfaces, lights, shake, darkening and flash go out within the
    /// effect's `fade_out`. Then it is forgotten.
    pub fn stop(&mut self, id: EffectId) {
        if let Some(instance) = self.find(id) {
            instance.stopped = instance.stopped.or(Some(instance.last.unwrap_or(0.0)));
        }
    }

    /// Removes an effect at once. Particles that already fly are the engine's
    /// and live on to their end.
    pub fn cut(&mut self, id: EffectId) {
        self.instances.retain(|instance| instance.id != id);
    }

    pub fn stop_all(&mut self) {
        for instance in &mut self.instances {
            instance.stopped = instance.stopped.or(Some(instance.last.unwrap_or(0.0)));
        }
    }

    pub fn cut_all(&mut self) {
        self.instances.clear();
    }

    /// Whether the effect is still there (also while it goes out after a stop).
    pub fn is_playing(&self, id: EffectId) -> bool {
        self.instances.iter().any(|instance| instance.id == id)
    }

    /// The playing effects, and which each of them is.
    pub fn playing(&self) -> impl Iterator<Item = (EffectId, &EffectRef)> {
        let all = self.instances.iter();
        all.map(|instance| (instance.id, &instance.what))
    }

    /// Seconds since the effect began, as of the last update. For one that
    /// loops they go on counting.
    pub fn time_of(&self, id: EffectId) -> Option<f64> {
        let instance = self.instances.iter().find(|instance| instance.id == id)?;
        Some(instance.last.unwrap_or(0.0))
    }

    /// What went wrong while playing, each thing once: points that were not
    /// given, effects whose file went away. They are logged as well.
    pub fn take_warnings(&mut self) -> Vec<String> {
        std::mem::take(&mut self.warnings)
    }

    /// Call once in every frame: begins the particles that are due, draws the
    /// surfaces, ribbons and lights of this moment, darkens the world as far as
    /// a camera at `camera` sees it darkened (the strongest of all `dim` layers
    /// of all effects counts, and likewise the strongest `flash` with its colour),
    /// and returns how that camera shakes. `time` is in
    /// seconds on any clock that only runs forwards; the stage's particles are
    /// set to it.
    pub fn update<S: Stage>(
        &mut self,
        stage: &mut S,
        library: &Library,
        time: f64,
        camera: Vec3,
    ) -> Shake {
        let mut shake = Shake::NONE;
        let mut dim = 0.0_f32;
        let mut flash = ([1.0_f32; 3], 0.0_f32);
        let warnings = &mut self.warnings;
        let before = warnings.len();
        self.instances.retain_mut(|instance| {
            if !instance.follow(library) {
                warnings.push(format!(
                    "effect \"{}\" was playing when its file went away",
                    instance.name
                ));
                return false;
            }
            instance.report_points(warnings);
            let t = time - instance.began;
            if t >= instance.last.unwrap_or(0.0) {
                instance.advance(stage, t, t);
            }
            let felt = instance.draw(stage, library, t, camera);
            shake += felt.shake;
            dim = dim.max(felt.dim);
            if felt.flash.1 > flash.1 {
                flash = felt.flash;
            }
            !instance.finished(t)
        });
        for warning in &warnings[before..] {
            tracing::warn!("{warning}");
        }
        if dim > 0.0 {
            stage.dim(dim);
        }
        if flash.1 > 0.0 {
            stage.flash(flash.0, flash.1);
        }
        stage.particle_time(time);
        shake
    }

    /// Puts an effect at `effect_time` seconds after its beginning, as if it
    /// had played to there, and so that it is there at `time` on the clock of
    /// [`update`](Self::update). Forwards or backwards. It removes **all**
    /// particles of the stage and begins this effect's again, in steps of a
    /// sixtieth of a second with the points where they are now. It draws
    /// nothing: call `update` with the same `time` afterwards. `false` if the
    /// effect is not playing.
    pub fn seek<S: Stage>(
        &mut self,
        stage: &mut S,
        library: &Library,
        id: EffectId,
        effect_time: f64,
        time: f64,
    ) -> bool {
        self.seek_with(stage, library, id, effect_time, time, |_, _| {})
    }

    /// As [`seek`](Self::seek), for points that move: `points_at` is asked
    /// before each step where they are at that many seconds after the
    /// beginning, so that a trail has something to follow.
    pub fn seek_with<S: Stage>(
        &mut self,
        stage: &mut S,
        library: &Library,
        id: EffectId,
        effect_time: f64,
        time: f64,
        mut points_at: impl FnMut(f64, &mut Points),
    ) -> bool {
        let Some(instance) = self.instances.iter_mut().find(|i| i.id == id) else {
            return false;
        };
        if !instance.follow(library) {
            return false;
        }
        stage.clear_particles();
        let to = if effect_time.is_finite() {
            effect_time.max(0.0)
        } else {
            0.0
        };
        let effect = Arc::clone(&instance.effect);
        // What is older than this has left nothing behind.
        let memory = effect.memory() + 1.0;
        let from = if effect.looping {
            ((to - memory) / effect.length).floor().max(0.0) * effect.length
        } else {
            0.0
        };
        let busy_until = if effect.looping {
            to
        } else {
            to.min(effect.length + memory)
        };
        instance.began = if time.is_finite() { time - to } else { -to };
        instance.stopped = None;
        instance.layers = fresh(&effect);
        instance.last = None;
        instance.slices_done = ((from * SLICES).ceil() as i64 - 2).max(-1);
        let mut step = 0.0;
        loop {
            let t = (from + step / REPLAY_STEPS).min(busy_until);
            points_at(t, &mut instance.supplied);
            instance.resolve();
            if step == 0.0 {
                instance.previous.clone_from(&instance.points);
            }
            instance.advance(stage, t, to);
            if t >= busy_until {
                break;
            }
            step += 1.0;
        }
        if busy_until < to {
            instance.advance(stage, to, to);
        }
        stage.particle_time(time);
        true
    }
}
