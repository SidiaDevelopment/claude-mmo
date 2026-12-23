//! The waves: a sum of Gerstner waves in open water, and near a [`Shore`] waves
//! that come in one after the other. `render/water_model.wgsl` calculates the
//! same; a test in `render/water.rs` compares the two.
//!
//! The lengths of the waves never change, only their heights. That is why the
//! weather can change while they are seen.

use std::f64::consts::TAU;
use std::sync::Arc;

use glam::{Vec2, Vec3};

use super::shore::{Coast, Shore};
use super::Water;

pub(crate) const WAVES: usize = 8;
const GRAVITY: f32 = 9.81;
/// How pointed the crests are: 0 is a sine, 1 as far as it goes.
const CHOP: f32 = 0.9;
/// Seconds between two waves that arrive at the shore. The same for any weather:
/// everything would jump if it changed.
pub(crate) const SURF_PERIOD: f32 = 6.0;
/// The crests that arrive are counted up to this; then the same ones come again.
const CRESTS: u32 = 1024;
/// Metres of water at which waves begin to feel the ground and are entirely those
/// of the shore.
const SURF_DEPTH: (f32, f32) = (2.0, 6.0);

/// One wave of the sum: length in metres, degrees beside the wind, where it
/// begins, and its height above the middle (half of the whole) when it is calm,
/// at 0.5 and in a storm.
const SPECTRUM: [(f32, f32, f32, [f32; 3]); WAVES] = [
    (56.0, 0.0, 0.0, [0.050, 0.22, 0.75]),
    (37.0, 14.0, 1.9, [0.045, 0.20, 0.60]),
    (24.0, -19.0, 4.1, [0.035, 0.15, 0.45]),
    (16.0, 27.0, 0.7, [0.025, 0.11, 0.30]),
    (10.5, -34.0, 5.2, [0.018, 0.075, 0.18]),
    (7.0, 9.0, 2.6, [0.012, 0.050, 0.11]),
    (4.6, -48.0, 3.4, [0.008, 0.030, 0.06]),
    (3.0, 52.0, 1.1, [0.005, 0.018, 0.035]),
];
pub(crate) const GROUPS: usize = 4;
/// High and low waves come in groups that are much larger than a wave: length in
/// metres, degrees beside the wind, metres in a second, where it begins. Those that
/// go across cut the crests into pieces.
const GROUPING: [(f32, f32, f32, f32); GROUPS] = [
    (173.0, 8.0, 4.3, 0.4),
    (97.0, 71.0, 1.1, 2.2),
    (239.0, -38.0, 3.1, 5.0),
    (61.0, -77.0, 0.9, 3.6),
];
/// By how much two of the groups change a wave, and a factor so that the sea is on
/// average as rough as without them.
const GROUPED: [f32; 2] = [0.50, 0.35];
const GROUPED_MEAN: f32 = 0.93;
/// Metres of water where this begins and where it is entirely so: the shore has
/// waves of its own, and boats at a pier should lie as calm as before.
const GROUPED_DEPTH: (f32, f32) = (2.5, 5.5);

/// Whole height of the waves in front of the shore, and how high above the calm
/// surface their water runs up the beach.
/// A wave is this much of it in one place and in another, see [`Stretch`].
const SURF_HEIGHT: [f32; 3] = [0.20, 0.55, 1.4];
const RUN_UP: [f32; 3] = [0.17, 0.36, 0.8];

/// Which two groups a wave belongs to: never the same two for two waves.
fn groups_of(wave: usize) -> [usize; 2] {
    [wave % GROUPS, (wave + 1 + wave / GROUPS) % GROUPS]
}

#[derive(Debug, Clone, Copy)]
struct Wave {
    /// Direction times 2 pi / length.
    number: Vec2,
    /// Of the height; 1 for a group.
    amplitude: f32,
    /// Radians in a second, and at the time 0.
    speed: f64,
    begin: f64,
}

/// The waves of a [`Water`] at any time, without a graphics device. Get it from
/// [`Context::water_waves`](crate::Context::water_waves) or [`Water::waves`].
#[derive(Debug, Clone)]
pub struct Waves {
    level: f32,
    direction: Vec2,
    waves: [Wave; WAVES],
    groups: [Wave; GROUPS],
    surf_height: f32,
    run_up: f32,
    shore: Option<Arc<Shore>>,
}

/// Values for calm, moderate and stormy weather, and what is between them.
fn at_state([calm, moderate, storm]: [f32; 3], state: f32) -> f32 {
    if state < 0.5 {
        calm * (moderate / calm).powf(state * 2.0)
    } else {
        moderate * (storm / moderate).powf(state * 2.0 - 1.0)
    }
}

impl Waves {
    pub(super) fn new(water: &Water, direction: Vec2) -> Self {
        let number = |value: f32| if value.is_finite() { value } else { 0.0 };
        let state = number(water.sea_state).clamp(0.0, 1.0);
        let factor = number(water.waves).clamp(0.0, 1.2);
        let along = direction.normalize_or(Vec2::X);
        Self {
            level: number(water.level),
            direction: along,
            waves: SPECTRUM.map(|(length, turn, begin, heights)| {
                let k = std::f32::consts::TAU / length;
                let turned = Vec2::from_angle(turn.to_radians()).rotate(along);
                Wave {
                    number: turned * k,
                    amplitude: at_state(heights, state) * factor,
                    speed: f64::from(GRAVITY * k).sqrt(),
                    begin: f64::from(begin),
                }
            }),
            groups: GROUPING.map(|(length, turn, speed, begin)| {
                let k = std::f32::consts::TAU / length;
                Wave {
                    number: Vec2::from_angle(turn.to_radians()).rotate(along) * k,
                    amplitude: 1.0,
                    speed: f64::from(speed * k),
                    begin: f64::from(begin),
                }
            }),
            surf_height: at_state(SURF_HEIGHT, state) * factor,
            run_up: at_state(RUN_UP, state) * factor,
            shore: water.shore.clone(),
        }
    }

    /// The sea at one moment, for many questions.
    pub fn at(&self, time: f64) -> Sea<'_> {
        let time = if time.is_finite() { time } else { 0.0 };
        let period = f64::from(SURF_PERIOD);
        // Only angles: 32 bits would not be enough for a time of some days.
        let angle = |w: Wave| (w.begin - w.speed * time).rem_euclid(TAU) as f32;
        Sea {
            waves: self,
            angles: self.waves.map(angle),
            groups: self.groups.map(angle),
            clock: (time / period).rem_euclid(1.0) as f32,
            crest: (time / period).floor().rem_euclid(f64::from(CRESTS)) as u32,
        }
    }

    /// Height of the surface in the world at a place on the map and a time.
    pub fn height_at(&self, x: f32, z: f32, time: f64) -> f32 {
        self.at(time).height(x, z)
    }

    /// Height of the calm surface.
    pub fn level(&self) -> f32 {
        self.level
    }

    /// Nothing of the sea ever gets higher than this above the calm surface, or
    /// lower than this below it.
    pub fn reach(&self) -> f32 {
        let sum: f32 = self.waves.iter().map(|w| w.amplitude).sum();
        let most = GROUPED_MEAN * (1.0 + GROUPED[0] + GROUPED[1]);
        sum * most + self.surf_height * 2.8 + self.run_up
    }

    pub(crate) fn shore(&self) -> Option<&Arc<Shore>> {
        self.shore.as_ref()
    }

    /// Where the waves of open water go to, length 1.
    pub(crate) fn direction(&self) -> Vec2 {
        self.direction
    }

    pub(crate) fn coast(&self, at: Vec2) -> Coast {
        self.shore.as_ref().map_or(Coast::OPEN, |s| s.coast(at))
    }

    pub(crate) fn run_up(&self) -> f32 {
        self.run_up
    }

    /// What `water_model.wgsl` wants to know: number and amplitude.
    pub(crate) fn numbers(&self) -> [[f32; 3]; WAVES] {
        self.waves.map(|w| [w.number.x, w.number.y, w.amplitude])
    }

    /// The same of the groups.
    pub(crate) fn group_numbers(&self) -> [Vec2; GROUPS] {
        self.groups.map(|g| g.number)
    }

    pub(crate) fn surf_height(&self) -> f32 {
        self.surf_height
    }

    /// How much the surface is squeezed together at a crest, on average: where it
    /// is a lot more, the crest breaks.
    pub(crate) fn squeeze(&self) -> f32 {
        let part = |w: &Wave| (CHOP * w.amplitude * w.number.length()).powi(2);
        (self.waves.iter().map(part).sum::<f32>() * 0.5).sqrt()
    }
}

/// [`Waves`] at one moment.
#[derive(Debug, Clone, Copy)]
pub struct Sea<'a> {
    waves: &'a Waves,
    angles: [f32; WAVES],
    groups: [f32; GROUPS],
    clock: f32,
    crest: u32,
}

/// A wave on its way to the beach, at one place: what a breaker with a shape of
/// its own, its sound and its spray would need. See `WATER.md`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Surf {
    /// Which wave it is: a number that is the same along the whole crest and at
    /// all times, from 0 to 1023; the next wave has the next one.
    pub crest: u32,
    /// Seconds since its foot was here; the crest comes a little later, and the
    /// next wave after [`period`](Self::period).
    pub age: f32,
    pub period: f32,
    /// Seconds from here to the beach.
    pub arrival: f32,
    /// Where it moves to on the map, length 1, and metres in a second.
    pub direction: Vec2,
    pub speed: f32,
    /// From its foot to its crest, in metres; differs a lot along the crest.
    pub height: f32,
    /// 0: it is still smooth; 1: it has broken.
    pub breaking: f32,
}

/// The surface where the water that rests at one place has gone.
#[derive(Debug, Clone, Copy, Default)]
struct Point {
    offset: Vec2,
    height: f32,
    slope: Vec2,
    /// How much it is squeezed together, along X, Z and both.
    squeeze: Vec3,
    /// How much lower it is drawn on land that it does not reach.
    sinks: f32,
}

pub(super) fn smoothstep(from: f32, to: f32, value: f32) -> f32 {
    let x = ((value - from) / (to - from)).clamp(0.0, 1.0);
    x * x * (3.0 - 2.0 * x)
}

impl Sea<'_> {
    pub(crate) fn angles(&self) -> [f32; WAVES] {
        self.angles
    }

    pub(crate) fn groups(&self) -> [f32; GROUPS] {
        self.groups
    }

    pub(crate) fn clock(&self) -> (f32, u32) {
        (self.clock, self.crest)
    }

    /// Height of the surface in the world at a place on the map.
    pub fn height(&self, x: f32, z: f32) -> f32 {
        self.waves.level + self.point(self.rest(Vec2::new(x, z))).height
    }

    /// What is up for the surface there, length 1.
    pub fn normal(&self, x: f32, z: f32) -> Vec3 {
        let point = self.point(self.rest(Vec2::new(x, z)));
        let (s, q) = (point.slope, point.squeeze);
        Vec3::new(
            -s.y * q.z - (1.0 - q.y) * s.x,
            (1.0 - q.x) * (1.0 - q.y) - q.z * q.z,
            -s.x * q.z - (1.0 - q.x) * s.y,
        )
        .normalize_or(Vec3::Y)
    }

    /// Height above the calm surface where the water of this place is now: close to
    /// [`height`](Self::height), for less work.
    pub(crate) fn swell_height(&self, at: Vec2) -> f32 {
        self.point(at).height
    }

    /// How far the water that rests at a place has moved: along X and Z, and up. On
    /// land that no wave reaches it is far below the ground.
    pub fn displacement(&self, x: f32, z: f32) -> Vec3 {
        let point = self.point(Vec2::new(x, z));
        let height = point.height + point.sinks;
        Vec3::new(point.offset.x, height, point.offset.y)
    }

    /// The wave that runs to the shore here; `None` in deep water, on land and
    /// without a [`Shore`].
    pub fn surf(&self, x: f32, z: f32) -> Option<Surf> {
        let at = Vec2::new(x, z);
        let coast = self.waves.shore.as_ref()?.coast(at);
        let slowness = coast.slowness.length();
        if coast.depth <= 0.0 || coast.depth >= SURF_DEPTH.1 || slowness <= 1e-4 {
            return None;
        }
        let wave = self.incoming(&coast, at);
        Some(Surf {
            crest: wave.crest,
            age: wave.part * SURF_PERIOD,
            period: SURF_PERIOD,
            arrival: coast.arrival,
            direction: -coast.slowness / slowness,
            speed: 1.0 / slowness,
            height: wave.amplitude,
            breaking: wave.breaking(),
        })
    }

    /// How much is breaking around a place right now, for its sound: 0 where all is
    /// smooth, 1 where everything within `radius` metres has just broken. It swells and
    /// fades as waves come in, differently in each place. Asks for 48 places.
    pub fn breaking_near(&self, x: f32, z: f32, radius: f32) -> f32 {
        const PLACES: u32 = 48;
        let broken = |i: u32| {
            // Evenly spread over the circle.
            let away = radius * ((i as f32 + 0.5) / PLACES as f32).sqrt();
            let at = Vec2::new(x, z) + Vec2::from_angle(i as f32 * 2.399_963) * away;
            let Some(coast) = self.waves.shore.as_ref().map(|s| s.coast(at)) else {
                return 0.0;
            };
            if coast.depth <= 0.0 || coast.depth >= SURF_DEPTH.1 {
                return 0.0;
            }
            let wave = self.incoming(&coast, at);
            let since = wave.part * SURF_PERIOD - 0.6;
            let loud = if since < 0.0 {
                (1.0 + since / 0.6).max(0.0)
            } else {
                (-since).exp()
            };
            loud * wave.breaking() * wave.stretch.strength()
        };
        // The surf is a narrow line: a fifth of the circle is already all of it.
        let sum: f32 = (0..PLACES).map(broken).sum();
        (sum / PLACES as f32 * 5.0).min(1.0)
    }

    /// Where the water that is here now would be without waves. Each step gets
    /// closer, because crests never fold over.
    fn rest(&self, at: Vec2) -> Vec2 {
        let mut rest = at;
        for _ in 0..16 {
            let next = at - self.point(rest).offset;
            let moved = next.distance_squared(rest);
            rest = next;
            if moved < 1e-7 {
                break;
            }
        }
        rest
    }

    /// `water_point` in the shader.
    fn point(&self, rest: Vec2) -> Point {
        let coast = match &self.waves.shore {
            Some(shore) => shore.coast(rest),
            None => Coast::OPEN,
        };
        let mut point = Point::default();
        let deep = smoothstep(GROUPED_DEPTH.0, GROUPED_DEPTH.1, coast.depth);
        let numbers = self.waves.group_numbers();
        let groups: [(f32, f32); GROUPS] =
            std::array::from_fn(|i| (numbers[i].dot(rest) + self.groups[i]).sin_cos());
        for (i, (wave, angle)) in self.waves.waves.iter().zip(self.angles).enumerate() {
            let k = wave.number.length();
            let amplitude = wave.amplitude * smoothstep(0.05, 1.0, k * coast.depth);
            if amplitude <= 0.0 {
                continue;
            }
            let (sin, cos) = (wave.number.dot(rest) + angle).sin_cos();
            let along = wave.number / k;
            let [a, b] = groups_of(i);
            let [much, less] = GROUPED.map(|part| part * GROUPED_MEAN);
            let group =
                1.0 - deep + deep * (GROUPED_MEAN + much * groups[a].0 + less * groups[b].0);
            let steeper =
                (numbers[a] * (much * groups[a].1) + numbers[b] * (less * groups[b].1)) * deep;
            point.height += amplitude * group * sin;
            point.slope += wave.number * (amplitude * group * cos) + steeper * (amplitude * sin);
            // High waves are not more pointed: in a storm they would fold over.
            let amplitude = amplitude * group.min(1.0);
            point.offset += along * (CHOP * amplitude * cos);
            let squeeze = CHOP * amplitude * k * sin;
            point.squeeze +=
                Vec3::new(along.x * along.x, along.y * along.y, along.x * along.y) * squeeze;
        }
        if self.waves.shore.is_some() && coast.depth < SURF_DEPTH.1 {
            let wave = self.incoming(&coast, rest);
            point.height += wave.height;
            point.sinks = wave.sinks;
            point.slope +=
                coast.slowness_of_waves() * ((1.0 - coast.still()) * wave.change / SURF_PERIOD);
        }
        point
    }

    /// `incoming_wave` in the shader.
    fn incoming(&self, coast: &Coast, at: Vec2) -> Incoming {
        let phase = self.clock + coast.arrival / SURF_PERIOD;
        let whole = phase.floor();
        let crest = (self.crest as i32 + whole as i32) as u32 & (CRESTS - 1);
        let stretch = Stretch::new(at, crest);
        // The higher stretches run ahead of the others.
        let time = phase - whole;
        let part = time.powf(stretch.late);
        let hurry = stretch.late * time.powf(stretch.late - 1.0);
        // Behind a ridge on the beach the water lies still.
        let still = coast.still();

        // It gets higher where the water gets shallow, until it is about half as
        // high as the water is deep: then it breaks. High stretches do so far out, low
        // ones only at the beach, or not at all where a channel is.
        let depth = coast.depth.max(0.0);
        let tall = self.waves.surf_height * stretch.size * (3.0 / depth.max(0.3)).powf(0.25);
        let limit = 0.55 * depth;
        let left = limit / tall.max(1e-4);
        let squared = left * left;
        let amplitude = limit / (1.0 + squared * squared).sqrt().sqrt();
        let weight = 1.0 - smoothstep(SURF_DEPTH.0, SURF_DEPTH.1, coast.depth);

        // The shorter the rise, the steeper the front.
        let rise = 0.10 + 0.28 * smoothstep(0.3, 3.0, coast.depth);
        let (shape, change) = if part < rise {
            let x = part / rise;
            (x * x * (3.0 - 2.0 * x), 6.0 * x * (1.0 - x) / rise)
        } else {
            let length = 1.0 - rise;
            let x = 1.0 - (part - rise) / length;
            // Steep behind the crest too, then a long flat trough.
            let y = x * x;
            (y * y * (3.0 - 2.0 * y), -12.0 * x * y * (1.0 - y) / length)
        };
        // The water that runs up the beach, quickly, and back.
        const UP: f32 = 0.3;
        const HALF: f32 = std::f32::consts::FRAC_PI_2;
        let (up, up_change) = if part < UP {
            let (sin, cos) = (HALF * part / UP).sin_cos();
            (sin, cos * HALF / UP)
        } else {
            let (sin, cos) = (HALF * (part - UP) / (1.0 - UP)).sin_cos();
            (cos * cos, -2.0 * sin * cos * HALF / (1.0 - UP))
        };
        let run_up = self.waves.run_up;
        let near =
            (1.0 - smoothstep(0.0, 3.0 * run_up + 1e-3, coast.depth)) * run_up * (1.0 - still);
        let high = weight * amplitude * (1.0 - still);
        let runs = if near > 0.0 {
            1.25 * stretch.runs(at, crest)
        } else {
            0.0
        };
        let height = high * shape + near * (runs * up - 0.25);
        // Where it does not reach the ground it sinks: the ground behind a dune can
        // be lower than the dune.
        let sinks = if coast.depth < 0.0 {
            (height + coast.depth + 0.15).min(0.0) * 20.0 * (1.0 - still)
        } else {
            0.0
        };
        Incoming {
            crest,
            part,
            stretch,
            amplitude: weight * amplitude,
            left,
            height,
            sinks,
            change: (high * change + near * runs * up_change) * hurry,
        }
    }
}

struct Incoming {
    crest: u32,
    /// Of its time that has passed at this place, 0 to 1.
    part: f32,
    stretch: Stretch,
    amplitude: f32,
    /// How high it could be, relative to how high it wants to be.
    left: f32,
    height: f32,
    sinks: f32,
    /// Of the height while `part` goes from 0 to 1.
    change: f32,
}

impl Incoming {
    fn breaking(&self) -> f32 {
        1.0 - smoothstep(0.7, 1.3, self.left)
    }
}

/// What a wave is like around one place. No wave is like the one before, and none is the
/// same all along: high stretches break first, and the break runs sideways from there
/// to where the wave is lower. Real seas come from several directions at once, so crests
/// are only some ten metres long. `stretch_at` in the shader.
#[derive(Debug, Clone, Copy)]
struct Stretch {
    /// Of the height of the waves: 0.2 to 1.4, on average about 0.72.
    size: f32,
    /// How much it lags behind: 1 not at all.
    late: f32,
}

impl Stretch {
    fn new(at: Vec2, crest: u32) -> Self {
        let high = smoothstep(0.12, 0.88, noise(at / 17.0, crest));
        // After some high waves there are some low ones. It fits into `CRESTS`.
        let set = 1.0 + 0.18 * (crest as f32 * (std::f32::consts::TAU * 150.0 / 1024.0)).sin();
        Self {
            size: (0.25 + 0.95 * high) * set,
            late: 1.45 - 0.45 * high,
        }
    }

    /// How far it runs up the beach, 0 to 1: in tongues of a few metres.
    fn runs(&self, at: Vec2, crest: u32) -> f32 {
        let far = self.size * (0.6 + 0.95 * noise(at / 4.3, crest + CRESTS));
        // The higher it gets the harder it is.
        let squared = far * far;
        0.9 * far / (1.0 + squared * squared).sqrt().sqrt()
    }

    /// How white it gets where it breaks.
    fn strength(&self) -> f32 {
        smoothstep(0.12, 0.75, self.size)
    }
}

/// From 0 to 1, a different one for each `n`. The same in the shader, bit by bit.
fn random(x: i32, y: i32, n: u32) -> f32 {
    let mut h = (x as u32).wrapping_mul(0x9E37_79B1)
        ^ (y as u32).wrapping_mul(0x85EB_CA77)
        ^ n.wrapping_mul(0xC2B2_AE3D);
    h = (h ^ (h >> 15)).wrapping_mul(0x2C1B_3C6D);
    h = (h ^ (h >> 12)).wrapping_mul(0x297A_2D39);
    h ^= h >> 15;
    (h >> 8) as f32 / 16_777_216.0
}

/// Smooth random numbers, one for each whole place.
pub(super) fn noise(at: Vec2, n: u32) -> f32 {
    let whole = at.floor();
    let part = at - whole;
    let s = part * part * (Vec2::splat(3.0) - 2.0 * part);
    let (x, y) = (whole.x as i32, whole.y as i32);
    let mix = |a: f32, b: f32, t: f32| a + (b - a) * t;
    mix(
        mix(random(x, y, n), random(x + 1, y, n), s.x),
        mix(random(x, y + 1, n), random(x + 1, y + 1, n), s.x),
        s.y,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn storm() -> Waves {
        let water = Water {
            level: 3.0,
            sea_state: 1.0,
            ..Water::default()
        };
        water.waves(Vec2::new(1.0, 0.35))
    }

    #[test]
    fn the_height_is_the_one_at_the_asked_place() {
        let waves = storm();
        let sea = waves.at(1234.5);
        let mut furthest: f32 = 0.0;
        for i in 0..200 {
            let rest = Vec2::new(i as f32 * 1.7 - 100.0, i as f32 * -0.9);
            let moved = sea.displacement(rest.x, rest.y);
            let at = rest + Vec2::new(moved.x, moved.z);
            furthest = furthest.max(at.distance(rest));
            let height = sea.height(at.x, at.y);
            assert!((height - 3.0 - moved.y).abs() < 2e-3, "{i}: {height}");
        }
        assert!(furthest > 1.0, "the storm moves water to the side");
    }

    #[test]
    fn normals_fit_the_heights() {
        let waves = storm();
        let sea = waves.at(77.0);
        for i in 0..100 {
            let (x, z) = (i as f32 * 3.1, i as f32 * 1.3 - 40.0);
            let e = 0.05;
            let slope = Vec3::new(
                sea.height(x - e, z) - sea.height(x + e, z),
                2.0 * e,
                sea.height(x, z - e) - sea.height(x, z + e),
            );
            let normal = sea.normal(x, z);
            assert!(normal.distance(slope.normalize()) < 0.03, "{i}");
        }
    }

    #[test]
    fn a_rougher_sea_is_higher_and_the_factor_can_switch_it_off() {
        let highest = |state, factor| {
            let water = Water {
                sea_state: state,
                waves: factor,
                ..Water::default()
            };
            let waves = water.waves(Vec2::X);
            (0..2000)
                .map(|i| waves.height_at(i as f32, i as f32 * 0.3, 9.0).abs())
                .fold(0.0, f32::max)
        };
        let [calm, moderate, rough] = [0.0, 0.5, 1.0].map(|s| highest(s, 1.0));
        assert!((0.08..0.25).contains(&calm), "{calm}");
        assert!((0.4..1.0).contains(&moderate), "{moderate}");
        assert!((1.4..3.0).contains(&rough), "{rough}");
        assert_eq!(highest(1.0, 0.0), 0.0);
        assert!(highest(f32::NAN, 1.0) < 0.25);
    }

    #[test]
    fn the_same_time_is_the_same_sea_also_after_years() {
        let waves = storm();
        // A clock that counts from 1970.
        let now = 1.8e9;
        let a = waves.height_at(5.0, 6.0, now);
        assert_eq!(a, waves.height_at(5.0, 6.0, now));
        let next = waves.height_at(5.0, 6.0, now + 0.01);
        assert!((a - next).abs() < 0.05, "it does not jump");
        assert!((a - next).abs() > 1e-6, "and it moves");
    }

    /// A beach that gets a metre deeper in 12 metres towards -Z.
    fn beach() -> Arc<Shore> {
        let bed = |_x: f32, z: f32| (z / 12.0).clamp(-8.0, 4.0);
        let corner = Vec2::new(-40.0, -110.0);
        Arc::new(Shore::from_heights(corner, 1.0, (80, 150), 0.0, bed).unwrap())
    }

    #[test]
    fn waves_get_shorter_towards_the_beach_and_arrive_there() {
        let water = Water {
            shore: Some(beach()),
            ..Water::default()
        };
        let waves = water.waves(Vec2::X);
        // Where the crest of one wave is, second by second.
        let crest = |time: f64| {
            let sea = waves.at(time);
            let mut places = (1..500).map(|i| -0.1 * i as f32).filter_map(|z| {
                let surf = sea.surf(0.0, z)?;
                (surf.crest == 5).then_some((z, surf))
            });
            places.next()
        };
        let mut last: Option<f32> = None;
        let mut seen = 0;
        let mut speeds = Vec::new();
        for i in 0..40 {
            let Some((z, surf)) = crest(18.0 + f64::from(i) * 0.4) else {
                continue;
            };
            assert!(surf.direction.y > 0.9, "towards the land: {surf:?}");
            if let Some(before) = last {
                if z < -0.2 {
                    assert!(z > before, "it moves towards the land");
                    speeds.push(surf.speed);
                    seen += 1;
                }
            }
            last = Some(z);
        }
        assert!(seen > 10, "{seen}");
        assert!(speeds[seen - 1] < 0.5 * speeds[0], "slower: {speeds:?}");
        let sea = waves.at(20.0);
        let surf = |z| sea.surf(0.0, z).unwrap();
        assert!(surf(-2.0).breaking > 0.9 && surf(-50.0).breaking < 0.1);
        assert!(sea.surf(0.0, 5.0).is_none(), "on land");
        assert!(sea.surf(0.0, -90.0).is_none(), "deep");
    }

    #[test]
    fn a_wave_breaks_here_and_not_there_and_every_one_elsewhere() {
        let water = Water {
            shore: Some(beach()),
            sea_state: 0.35,
            ..Water::default()
        };
        let waves = water.waves(Vec2::X);
        // How much of each wave has broken where the water is 0.8 m deep.
        let mut parts = Vec::new();
        for wave in 0..12 {
            let sea = waves.at(f64::from(wave) * f64::from(SURF_PERIOD));
            let broken = (-39..39).filter(|x| {
                let surf = sea.surf(*x as f32, -9.6).unwrap();
                surf.breaking > 0.5
            });
            parts.push(broken.count() as f32 / 78.0);
        }
        let gaps = parts.iter().filter(|p| (0.1..0.9).contains(*p)).count();
        assert!(gaps >= 6, "waves with holes: {parts:?}");

        // Its sound swells and fades, and there is none on land.
        let loud: Vec<f32> = (0..240)
            .map(|i| waves.at(f64::from(i) * 0.25).breaking_near(0.0, -4.0, 12.0))
            .collect();
        let (low, high) = loud
            .iter()
            .fold((1.0f32, 0.0f32), |(l, h), v| (l.min(*v), h.max(*v)));
        assert!(low < 0.15 && high > 0.4, "{low} to {high}");
        let jump = loud.windows(2).map(|w| (w[1] - w[0]).abs());
        assert!(jump.fold(0.0, f32::max) < 0.4, "it does not crackle");
        assert_eq!(waves.at(3.0).breaking_near(0.0, 30.0, 10.0), 0.0);
    }

    #[test]
    fn water_runs_up_the_beach_and_back_but_not_through_it() {
        let water = Water {
            shore: Some(beach()),
            sea_state: 0.3,
            waves: 1.0,
            ..Water::default()
        };
        let waves = water.waves(Vec2::X);
        // The furthest place up the beach that is wet, over a minute.
        let mut reached = Vec::new();
        for i in 0..240 {
            let sea = waves.at(f64::from(i) * 0.25);
            let wet = (-60..80).map(|i| i as f32 * 0.1).filter(|z| {
                let bed = z / 12.0;
                sea.height(3.0, *z) > bed
            });
            reached.push(wet.fold(-6.0, f32::max));
        }
        let (low, high) = reached
            .iter()
            .fold((9.0f32, -9.0f32), |(l, h), z| (l.min(*z), h.max(*z)));
        assert!((1.0..6.0).contains(&high), "{high}");
        assert!((-3.0..0.0).contains(&low), "{low}");
        let turns = reached
            .windows(2)
            .filter(|w| w[0] < 0.5 && w[1] >= 0.5)
            .count();
        assert!(
            (6..=11).contains(&turns),
            "a wave every six seconds: {turns}"
        );
        let far = waves.at(3.0).height(0.0, 38.0);
        assert!(far.abs() < 0.4, "nothing on top of the dune: {far}");
    }

    #[test]
    fn what_comes_in_has_no_steps() {
        let water = Water {
            shore: Some(beach()),
            sea_state: 0.5,
            ..Water::default()
        };
        let waves = water.waves(Vec2::new(0.3, 1.0));
        for i in 0..3000 {
            let time = f64::from(i) * 0.01;
            let [a, b] = [time, time + 0.01].map(|t| waves.height_at(1.0, -9.0, t));
            assert!((a - b).abs() < 0.04, "at {time}: {a} {b}");
        }
    }
}
