//! The sky of a place and the light that comes from it. `scattering.rs` knows
//! how air scatters light; here it becomes what the scene needs: colours in the
//! unit of the engine's lights, bright enough to play at any time of day.

use std::f32::consts::{PI, TAU};

use glam::{Vec2, Vec3};

use crate::scattering::Air;
use crate::{Color, Light, Night};

/// A calculated sky, for the game to set for each scene with
/// [`Context::set_sky`](crate::Context::set_sky). The sun is where
/// [`Light::direction`](crate::Light::direction) comes from, at any height, also
/// below the horizon; with a [`Night`] it is where that says. `crates/engine/SKY.md` describes how to use it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Sky {
    /// A factor on the light of the sky, the clouds and the sun's disc. Not on
    /// [`Light::color`](crate::Light::color).
    pub brightness: f32,
    /// How hazy the air is: 0 is perfectly clear, 1 a fine day, 5 milky.
    pub haze: f32,
    /// Mean colour of the ground, which throws light back up and is seen in
    /// reflections.
    pub ground: Color,
    /// Light that the sky always has, or the night would be black.
    pub night: Color,
    /// From the middle to the edge of the sun's disc, in degrees. The real one
    /// has 0.27; 0 is a sky without a sun in it.
    pub sun_size: f32,
    pub clouds: Clouds,
    pub fog: SkyFog,
}

impl Default for Sky {
    fn default() -> Self {
        Self {
            brightness: 1.0,
            haze: 0.8,
            ground: Color::linear(0.16, 0.17, 0.10),
            night: Color::linear(0.012, 0.018, 0.035),
            sun_size: 0.9,
            clouds: Clouds::default(),
            fog: SkyFog::default(),
        }
    }
}

/// The clouds of a [`Sky`]: a flat layer without shadows, or with a
/// [`Cloudscape`](crate::Cloudscape) clouds that have a thickness.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Clouds {
    /// How much of the sky they cover, from 0 to 1.
    pub cover: f32,
    /// Where they move to and how fast, along X and Z in metres per second.
    pub velocity: Vec2,
    /// Seconds that they have been moving for; `None` is
    /// [`Context::elapsed`](crate::Context::elapsed). A fixed time gives the same
    /// picture every time.
    pub time: Option<f64>,
    /// While other weather comes over the sky. Only clouds of a
    /// [`Cloudscape`](crate::Cloudscape) show it.
    pub front: Option<CloudFront>,
}

/// A line across the sky with other clouds on each side of it, which the game moves.
/// [`Clouds::cover`] and [`Sky::brightness`] stay those above the camera.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CloudFront {
    /// Where it moves to, along X and Z.
    pub toward: Vec2,
    /// Where the line is: metres from the middle of the world in that direction.
    /// Negative while it has not come to the middle.
    pub edge: f32,
    /// Metres in which one side changes into the other.
    pub width: f32,
    /// Where it has not been yet.
    pub ahead: CloudSide,
    pub behind: CloudSide,
}

/// What clouds are like on one side of a [`CloudFront`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CloudSide {
    /// As [`Clouds::cover`].
    pub cover: f32,
    /// Compared with those above the camera; 1 is the same.
    pub brightness: f32,
}

impl Default for Clouds {
    fn default() -> Self {
        Self {
            cover: 0.4,
            velocity: Vec2::new(9.0, 4.0),
            time: None,
            front: None,
        }
    }
}

/// What is special about fog under a [`Sky`]. Its colour is that of the sky
/// behind it; where it begins and ends is still said by
/// [`Atmosphere`](crate::Atmosphere), for a view along the ground.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SkyFog {
    /// Height in the world, in metres, at which the fog has its normal density.
    pub base: f32,
    /// Metres above that at which it is thinner by a factor of 2.7. 0 is fog
    /// that is the same at every height.
    pub falloff: f32,
    /// How much brighter the haze is towards the sun; 0 to about 2.
    pub sun: f32,
}

impl Default for SkyFog {
    fn default() -> Self {
        Self {
            base: 0.0,
            falloff: 60.0,
            sun: 1.0,
        }
    }
}

impl Sky {
    /// A colour for [`Light::color`](crate::Light::color) that belongs to this
    /// sky while the light travels in this direction: white at noon, orange when
    /// the sun is low, black when it has set. Clouds make it weaker. Cheap
    /// enough for every frame.
    pub fn sunlight(&self, direction: Vec3) -> Color {
        let up = -direction.normalize_or(Vec3::NEG_Y).y;
        let through = Air::sunlight_once(finite(self.haze, 0.0, 20.0), 0.2, up);
        let light = through * SUN * used_to(up) * self.below_clouds();
        Color::linear(light.x, light.y, light.z)
    }

    /// The same for the light of the moon, which travels in the direction
    /// [`Night::moon`]: cool and dim, less the less of the moon is lit, and black
    /// before the sun is well below the horizon. [`Night::main_light`] says when
    /// to use which.
    pub fn moonlight(&self, night: &Night) -> Color {
        let light = night.moonlight(finite(self.haze, 0.0, 20.0), 0.2) * self.below_clouds();
        Color::linear(light.x, light.y, light.z)
    }

    /// The part of the direct light that gets through the clouds.
    fn below_clouds(&self) -> f32 {
        1.0 - 0.75 * finite(self.clouds.cover, 0.0, 1.0).powi(3)
    }
}

fn finite(value: f32, low: f32, high: f32) -> f32 {
    if value.is_finite() {
        value.clamp(low, high)
    } else {
        low
    }
}

/// The sun outside of the atmosphere in the unit of [`Light::color`](crate::Light).
const SUN: Vec3 = Vec3::new(1.0, 1.04, 1.08);
/// From the light of the model to the unit of the engine. Physically it would be
/// pi; but a sky with a sixth of the light of the sun is hard light with black
/// shadows.
const SEEN: f32 = 14.0;
/// The sky is this much brighter as a light than it looks.
const AS_LIGHT: f32 = 1.15;
/// How much more that is at dusk at most: the sky still looks bright then, and
/// the ground below it would be black.
const AT_DUSK: f32 = 2.5;
/// How much of its colour the light keeps: eyes take blue shade for grey.
const LIGHT_COLOR: f32 = 0.5;
/// Brightness of the disc, compared with a white surface in the sun. It looks white
/// from about 15 on; the rest is for bloom. The light that `fs_model_sky` adds
/// around the disc is a part of this.
const DISC: f32 = 80.0;
/// Kilometres. Clouds still have sun when the ground has none.
const CLOUDS: f32 = 3.0;

/// Light of the sky on the ground, compared with that at a sun height of 45
/// degrees, for sun heights in degrees; measured from the model with haze 1.
const DAYLIGHT: [(f32, f32); 14] = [
    (-12.0, 8.2e-7),
    (-9.0, 2.7e-5),
    (-6.0, 9.0e-4),
    (-4.0, 7.7e-3),
    (-2.0, 0.041),
    (0.0, 0.127),
    (2.0, 0.24),
    (5.0, 0.39),
    (10.0, 0.56),
    (20.0, 0.75),
    (30.0, 0.87),
    (45.0, 1.0),
    (60.0, 1.09),
    (90.0, 1.16),
];

/// Eyes and films get used to the dark. The real light of a sky changes by a
/// factor of a thousand while the sun sets; with this it is about fifteen.
fn used_to(sun_up: f32) -> f32 {
    let degrees = sun_up.clamp(-1.0, 1.0).asin().to_degrees();
    let next = DAYLIGHT.partition_point(|(at, _)| *at < degrees);
    let light = if next == 0 {
        DAYLIGHT[0].1
    } else {
        let ((a, from), (b, to)) = (DAYLIGHT[next - 1], DAYLIGHT[next.min(13)]);
        let part = (degrees - a) / (b - a).max(1e-3);
        (from.ln() + (to.ln() - from.ln()) * part.clamp(0.0, 1.0)).exp()
    };
    light.powf(-0.6)
}

/// All that decides what the light of a sky is.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Cause {
    brightness: f32,
    haze: f32,
    ground: Vec3,
    night: Vec3,
    cover: f32,
    to_sun: Vec3,
    /// Of the directional light, on flat ground.
    arriving: Vec3,
    /// Without a [`Night`], what is always there is the same everywhere.
    has_night: bool,
    to_moon: Vec3,
    /// More ambient light than what the night looks like.
    starlight: Vec3,
    /// Up where the clouds are.
    moonlight: Vec3,
}

impl Cause {
    pub fn new(sky: &Sky, night: Option<&Night>, light: &Light) -> Self {
        let to_light = -light.direction.normalize_or(Vec3::NEG_Y);
        let color = |c: Color| Vec3::new(c.r, c.g, c.b).map(|c| finite(c, 0.0, 1000.0));
        let haze = finite(sky.haze, 0.0, 20.0);
        Self {
            brightness: finite(sky.brightness, 0.0, 1000.0),
            haze,
            ground: color(sky.ground),
            night: color(sky.night) * night.map_or(1.0, Night::brightness),
            cover: finite(sky.clouds.cover, 0.0, 1.0),
            to_sun: night.map_or(to_light, |night| night.to_sun()),
            arriving: color(light.color) * to_light.y.max(0.0),
            has_night: night.is_some(),
            starlight: night.map_or(Vec3::ZERO, |night| {
                color(sky.night) * night.brightness() * night.dark() * STARLIGHT
            }),
            to_moon: night.map_or(Vec3::Y, |night| night.to_moon()),
            moonlight: night.map_or(Vec3::ZERO, |night| night.moonlight(haze, CLOUDS)),
        }
    }

    /// Of the colour that the ground has.
    pub fn ground_brightness(&self) -> f32 {
        grey(self.ground).x
    }

    pub fn haze(&self) -> f32 {
        self.haze
    }

    /// Whether going from one to the other in a few frames would not be seen.
    /// If not, it is another place, not a later time.
    pub fn is_close_to(&self, other: &Self) -> bool {
        // Two degrees.
        self.to_sun.dot(other.to_sun) > 0.9994
            && self.to_moon.dot(other.to_moon) > 0.9994
            && self.has_night == other.has_night
            && self.haze == other.haze
            // Weather that is changing.
            && (self.brightness - other.brightness).abs() <= 0.06 * self.brightness
            && (self.cover - other.cover).abs() <= 0.06
            && (self.ground, self.night) == (other.ground, other.night)
    }
}

/// Of the picture of the sky: angle around, from the sun to opposite of it, and
/// height, from the horizon up. See `sky_place` in the shader.
pub(crate) const AROUND: usize = 64;
pub(crate) const UP: usize = 48;

/// What the shaders get to know.
pub(crate) struct SkyLight {
    /// The clear sky, rows from the horizon up.
    pub picture: Vec<[f32; 3]>,
    /// Light of the sky without that of the ground on a white surface, as a
    /// function of its direction. Ready to be
    /// multiplied with 1, y, z, x, xy, yz, 3zz - 1, xz, xx - yy.
    pub ambient: [Vec3; 9],
    /// What flat ground gets from the sky.
    pub on_ground: Vec3,
    pub disc: Vec3,
    /// Clouds in the sun, and what the shade adds.
    pub cloud_lit: Vec3,
    pub cloud_shade: Vec3,
    /// How much of the sky is hidden by clouds on average, and their colour.
    pub cloud_share: f32,
    pub cloud_mean: Vec3,
    /// Clouds in the light of the moon.
    pub cloud_moonlit: Vec3,
    /// See [`moonlit_air`].
    pub moon_air: Vec3,
}

/// Calculates a [`SkyLight`], a few rows at a time.
pub(crate) struct Calculation {
    pub cause: Cause,
    used_to: f32,
    picture: Vec<Vec3>,
}

fn grey(color: Vec3) -> Vec3 {
    Vec3::splat(color.dot(Vec3::new(0.2126, 0.7152, 0.0722)))
}

/// How much more light a night gives than it looks like, or without a moon nobody
/// would see the ground.
const STARLIGHT: f32 = 6.0;
/// How bright clouds are, compared with the moonlight.
const MOONLIT: f32 = 0.6;
/// The colour that air has in the light of the moon.
const NIGHT_AIR: Vec3 = Vec3::new(0.085, 0.14, 0.27);

/// What the light of the moon adds to the clear sky; the same is in the shader.
/// Only roughly what `scattering.rs` would say: at night nobody can tell.
/// `cos_moon`: of the angle to it.
fn moonlit_air(up: f32, cos_moon: f32) -> f32 {
    let low = 1.0 - up;
    (0.6 + 0.4 * cos_moon * cos_moon) * (0.7 + 0.9 * low * low * low)
        + 1.5 * cos_moon.max(0.0).powi(12)
}

/// How bright the sky of a night is at a height, compared with [`Sky::night`]:
/// darkest overhead.
fn night_at(up: f32) -> f32 {
    0.55 + 0.95 * (1.0 - up).powi(3)
}

/// How much clouds hide at a height; the same is in the shader.
pub(crate) fn cloud_fade(up: f32) -> f32 {
    let part = ((up - 0.02) / 0.2).clamp(0.0, 1.0);
    part * part * (3.0 - 2.0 * part)
}

impl SkyLight {
    /// What the ground throws back: of the sky, and of the sun as well.
    pub fn ground(&self, cause: &Cause, sky: f32, flash: Vec3) -> (Vec3, Vec3) {
        let by_sky = cause.ground * (self.on_ground * sky + flash);
        (by_sky, by_sky + cause.ground * cause.arriving)
    }
}

impl Calculation {
    pub fn new(cause: Cause) -> Self {
        Self {
            used_to: used_to(cause.to_sun.y),
            cause,
            picture: Vec::with_capacity(AROUND * UP),
        }
    }

    /// Whether that was the rest of it. `air` must have the haze of the cause.
    pub fn go_on(&mut self, air: &Air, rows: usize) -> bool {
        let level = Vec2::new(self.cause.to_sun.x, self.cause.to_sun.z).length();
        let sun = Vec3::new(level, self.cause.to_sun.y, 0.0);
        let scale = SEEN * self.cause.brightness * self.used_to;
        // Under closed clouds the air is grey as well.
        let overcast = ((self.cause.cover - 0.5) * 2.0).clamp(0.0, 1.0).powi(2);
        // By day a little more colour than in reality, where most of the sky that
        // is seen from the ground is nearly white. At dusk eyes do not see much
        // colour any more; the model alone is very purple.
        let set = -0.35 + 0.6 * ((0.12 - sun.y) / 0.2).clamp(0.0, 1.0);
        let grey_part = set + (0.8 - set) * overcast;
        let first = self.picture.len() / AROUND;
        for row in first..(first + rows).min(UP) {
            let up = (row as f32 / (UP - 1) as f32).powi(2);
            let level = (1.0 - up * up).max(0.0).sqrt();
            let night = self.cause.night
                * if self.cause.has_night {
                    night_at(up)
                } else {
                    1.0
                };
            for column in 0..AROUND {
                let half = (column as f32 / (AROUND - 1) as f32).asin();
                let (sin, cos) = (half * 2.0).sin_cos();
                let light = air.sky(Vec3::new(level * cos, up, level * sin), sun) * scale;
                let light = light.lerp(grey(light), grey_part).max(Vec3::ZERO);
                self.picture.push(light + night);
            }
        }
        self.picture.len() == AROUND * UP
    }

    /// The clear sky in a direction above the horizon.
    fn seen(&self, up: f32, cos_around: f32) -> Vec3 {
        let split = |part: f32, count: usize| {
            let at = part.clamp(0.0, 1.0).sqrt() * (count - 1) as f32;
            let first = (at as usize).min(count - 2);
            (first, at - first as f32)
        };
        let ((x, fx), (y, fy)) = (split(0.5 - 0.5 * cos_around, AROUND), split(up, UP));
        let row = |y: usize| {
            let i = y * AROUND + x;
            self.picture[i].lerp(self.picture[i + 1], fx)
        };
        row(y).lerp(row(y + 1), fy)
    }

    /// Call when [`go_on`](Self::go_on) has said that it is done.
    pub fn finish(self, air: &Air) -> SkyLight {
        let Cause {
            brightness,
            cover,
            to_sun,
            night,
            to_moon,
            starlight,
            moonlight,
            ..
        } = self.cause;
        let scale = SUN * self.used_to * brightness;
        let cloud_lit = air.sunlight(CLOUDS, to_sun.y) * scale * (1.0 - 0.75 * cover.powi(3));
        let moon_air = moonlight * NIGHT_AIR;
        let overhead = self.seen(0.6, 0.0) + moon_air * 0.7;
        let cloud_shade = overhead.lerp(grey(overhead), 0.6) * 1.1 + night * 0.3;
        let cloud_moonlit = moonlight * (1.0 - 0.75 * cover.powi(3)) * MOONLIT;
        let cloud_mean = cloud_shade + cloud_lit * 0.65 + cloud_moonlit * 0.65;
        let cloud_share = cover * 0.85;

        // Evenly over the upper half, with the weight of each direction in
        // steradians.
        const ROWS: usize = 16;
        const COLUMNS: usize = 32;
        let weight = TAU / (ROWS * COLUMNS) as f32;
        let around = to_sun.z.atan2(to_sun.x);
        let as_light = AS_LIGHT * self.used_to.powf(0.25).clamp(1.0, AT_DUSK);
        let mut directions = Vec::with_capacity(ROWS * COLUMNS);
        for i in 0..ROWS * COLUMNS {
            let up = ((i / COLUMNS) as f32 + 0.5) / ROWS as f32;
            let angle = ((i % COLUMNS) as f32 + 0.5) / COLUMNS as f32 * TAU;
            let (sin, cos) = (angle + around).sin_cos();
            let level = (1.0 - up * up).sqrt();
            let direction = Vec3::new(level * cos, up, level * sin);
            let moonlit = moon_air * moonlit_air(up, direction.dot(to_moon));
            let clear = self.seen(up, angle.cos()) + moonlit;
            let light = clear.lerp(cloud_mean, cloud_share * cloud_fade(up));
            let light = grey(light).lerp(light, LIGHT_COLOR) * as_light + starlight;
            directions.push((direction, light));
        }
        let from_sky: Vec3 = directions.iter().map(|(d, light)| *light * d.y).sum();
        let on_ground = from_sky * weight / PI;

        let mut ambient = [Vec3::ZERO; 9];
        for (direction, light) in directions {
            for (sum, (basis, factor)) in ambient.iter_mut().zip(harmonics(direction)) {
                *sum += light * basis * factor * weight;
            }
        }
        SkyLight {
            picture: self.picture.iter().map(|c| c.to_array()).collect(),
            ambient,
            on_ground,
            disc: air.sunlight(0.2, to_sun.y) * scale * DISC,
            cloud_lit,
            cloud_shade,
            cloud_share,
            cloud_mean,
            cloud_moonlit,
            moon_air,
        }
    }
}

/// Spherical harmonics without their factors, and the squares of the factors
/// times what the cosine of a matt surface leaves of each, divided by pi.
fn harmonics(d: Vec3) -> [(f32, f32); 9] {
    let one = 0.238_732_4 * 2.0 / 3.0;
    let two = 1.193_662 * 0.25;
    [
        (1.0, 0.079_577_47),
        (d.y, one),
        (d.z, one),
        (d.x, one),
        (d.x * d.y, two),
        (d.y * d.z, two),
        (3.0 * d.z * d.z - 1.0, 0.099_471_84 * 0.25),
        (d.x * d.z, two),
        (d.x * d.x - d.y * d.y, 0.298_415_5 * 0.25),
    ]
}

/// Pixels along one side of the picture of the noise in the clouds.
pub(crate) const NOISE: usize = 256;

/// Two kinds of noise in [0, 1], which repeat at the edges: large lumps, spread so
/// that each value is as common as every other, and small ones.
pub(crate) fn cloud_noise() -> Vec<[u8; 2]> {
    let lumps = octaves(4, 5, 0.5, 11);
    let mut order: Vec<usize> = (0..lumps.len()).collect();
    order.sort_by(|a, b| lumps[*a].total_cmp(&lumps[*b]));
    let mut pixels = vec![[0; 2]; lumps.len()];
    for (rank, i) in order.into_iter().enumerate() {
        pixels[i][0] = (rank * 256 / lumps.len()) as u8;
    }
    for (pixel, small) in pixels.iter_mut().zip(octaves(8, 4, 0.6, 5)) {
        pixel[1] = (small * 255.0) as u8;
    }
    pixels
}

/// Noise of so many squares along a side, then twice as many...
fn octaves(squares: usize, count: u32, keep: f32, seed: u32) -> Vec<f32> {
    let mut sum = vec![0.0; NOISE * NOISE];
    let (mut strength, mut total) = (1.0, 0.0);
    for octave in 0..count {
        let side = squares << octave;
        let corner = |x: usize, y: usize| {
            let i = ((y % side) * side + x % side) as u32;
            let mut n = i ^ (seed + octave).wrapping_mul(0x9E37_79B9);
            for _ in 0..2 {
                n = (n ^ (n >> 16)).wrapping_mul(0x45D9_F3B5);
            }
            (n ^ (n >> 16)) as f32 / u32::MAX as f32
        };
        let ease = |f: f32| f * f * f * (f * (f * 6.0 - 15.0) + 10.0);
        for (i, value) in sum.iter_mut().enumerate() {
            let at = |i: usize| (i * side) as f32 / NOISE as f32;
            let (x, y) = (at(i % NOISE), at(i / NOISE));
            let (cx, cy) = (x as usize, y as usize);
            let (fx, fy) = (ease(x.fract()), ease(y.fract()));
            let row = |y| {
                let (a, b) = (corner(cx, y), corner(cx + 1, y));
                a + (b - a) * fx
            };
            let (a, b) = (row(cy), row(cy + 1));
            *value += (a + (b - a) * fy) * strength;
        }
        total += strength;
        strength *= keep;
    }
    sum.iter().map(|value| value / total).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn to_sun(degrees: f32) -> Vec3 {
        let (up, level) = degrees.to_radians().sin_cos();
        Vec3::new(level * 0.6, up, level * 0.8)
    }

    /// With the light of the ground.
    struct Lit {
        ambient: [Vec3; 9],
        picture: Vec<[f32; 3]>,
        cloud_mean: Vec3,
        ground: Vec3,
    }

    fn light(sky: &Sky, degrees: f32) -> Lit {
        let to_sun = to_sun(degrees);
        let sun = Light {
            direction: -to_sun,
            color: sky.sunlight(-to_sun),
            ..Light::default()
        };
        calculated(&Air::new(sky.haze), sky, None, &sun)
    }

    fn calculated(air: &Air, sky: &Sky, night: Option<&Night>, sun: &Light) -> Lit {
        let cause = Cause::new(sky, night, sun);
        let mut calculation = Calculation::new(cause);
        assert!(calculation.go_on(air, UP));
        let light = calculation.finish(air);
        Lit {
            ground: light.ground(&cause, 1.0, Vec3::ZERO).1,
            ambient: light.ambient,
            picture: light.picture,
            cloud_mean: light.cloud_mean,
        }
    }

    fn on(light: &Lit, normal: Vec3) -> Vec3 {
        let parts = light.ambient.iter().zip(harmonics(normal));
        let from_sky: Vec3 = parts.map(|(c, (basis, _))| *c * basis).sum();
        from_sky + light.ground * (0.5 - 0.5 * normal.y)
    }

    fn brightness(color: Vec3) -> f32 {
        grey(color).x
    }

    #[test]
    fn light_from_everywhere_is_the_same_on_every_side() {
        let mut ambient = [0.0; 9];
        for i in 0..64 * 64 {
            let up = ((i / 64) as f32 + 0.5) / 32.0 - 1.0;
            let (sin, cos) = ((i % 64) as f32 / 64.0 * TAU).sin_cos();
            let level = (1.0 - up * up).sqrt();
            let direction = Vec3::new(level * cos, up, level * sin);
            for (sum, (basis, factor)) in ambient.iter_mut().zip(harmonics(direction)) {
                *sum += basis * factor * 2.0 * TAU / 4096.0;
            }
        }
        for normal in [Vec3::X, Vec3::NEG_Y, Vec3::new(0.6, 0.0, 0.8)] {
            let parts = ambient.iter().zip(harmonics(normal));
            let sum: f32 = parts.map(|(c, (basis, _))| c * basis).sum();
            assert!((sum - 1.0).abs() < 0.01, "{normal}: {sum}");
        }
    }

    #[test]
    fn the_day_is_about_as_bright_as_the_default_atmosphere() {
        let sky = Sky::default();
        let day = light(&sky, 45.0);
        let above = brightness(on(&day, Vec3::Y));
        assert!((0.35..0.65).contains(&above), "{above}");
        let below = brightness(on(&day, Vec3::NEG_Y));
        assert!((0.1..0.3).contains(&below), "{below}");
        let sun = sky.sunlight(-to_sun(45.0));
        assert!((0.8..1.0).contains(&sun.r) && sun.b > 0.6, "{sun:?}");
    }

    #[test]
    fn evening_comes_slowly() {
        let sky = Sky::default();
        let mut before = f32::INFINITY;
        for degrees in [60.0, 30.0, 10.0, 3.0, 0.0, -3.0, -6.0, -12.0, -40.0] {
            let now = brightness(on(&light(&sky, degrees), Vec3::Y));
            assert!(now <= before * 1.05, "{degrees}: {now} after {before}");
            assert!(now > 0.01, "{degrees}: {now} is black");
            before = now;
        }
        let low = sky.sunlight(-to_sun(4.0));
        assert!(low.r > 2.0 * low.b, "{low:?}");
        assert_eq!(sky.sunlight(-to_sun(-5.0)), Color::BLACK);
    }

    /// The light of a scene at an hour under [`Night::main_light`].
    fn at_hour(air: &Air, sky: &Sky, night: &Night) -> Lit {
        let (direction, color) = night.main_light(sky);
        let light = Light {
            direction,
            color,
            ..Light::default()
        };
        calculated(air, sky, Some(night), &light)
    }

    #[test]
    fn nightfall_has_no_jumps() {
        let sky = Sky::default();
        let air = Air::new(sky.haze);
        for age in [0.1, 0.5] {
            let light = |i: usize| {
                let night = Night::at(17.0 + i as f32 / 80.0, 50.0, age);
                let (_, direct) = night.main_light(&sky);
                let light = at_hour(&air, &sky, &night);
                [
                    brightness(on(&light, Vec3::Y)),
                    brightness(on(&light, Vec3::NEG_Y)),
                    brightness(light.picture[AROUND * UP / 2].into()),
                    brightness(light.cloud_mean),
                    brightness(Vec3::new(direct.r, direct.g, direct.b)),
                ]
            };
            let mut before = light(0);
            // Steps of 45 seconds: the sun needs three of them to set. The morning
            // is the same backwards.
            for i in 1..=240 {
                let now = light(i);
                for (part, (a, b)) in before.iter().zip(now).enumerate() {
                    let step = (a - b).abs();
                    assert!(step < 0.03, "{i}, {part}: {a} to {b}");
                }
                before = now;
            }
        }
    }

    #[test]
    fn the_night_is_dark_but_not_black() {
        let sky = Sky::default();
        let air = Air::new(sky.haze);
        let up = |night: &Night| {
            let (direction, direct) = night.main_light(&sky);
            let direct = Vec3::new(direct.r, direct.g, direct.b) * -direction.y;
            brightness(on(&at_hour(&air, &sky, night), Vec3::Y) + direct)
        };
        let (moon, none) = (Night::at(0.0, 45.0, 0.5), Night::at(0.0, 45.0, 0.0));
        let noon = up(&Night::at(12.0, 45.0, 0.0));
        assert!((0.1..0.3).contains(&(up(&moon) / noon)), "{}", up(&moon));
        assert!((0.05..0.15).contains(&(up(&none) / noon)), "{}", up(&none));
        let twice = Night {
            brightness: 2.0,
            ..moon
        };
        assert!((up(&twice) / up(&moon) - 2.0).abs() < 0.05);
    }

    #[test]
    fn daylight_is_what_the_model_says() {
        let air = Air::new(1.0);
        let raw = |degrees: f32| {
            let sum: Vec3 = (0..16 * 32)
                .map(|i| {
                    let up = ((i / 32) as f32 + 0.5) / 16.0;
                    let (sin, cos) = (((i % 32) as f32 + 0.5) / 32.0 * TAU).sin_cos();
                    let level = (1.0 - up * up).sqrt();
                    air.sky(Vec3::new(level * cos, up, level * sin), to_sun(degrees)) * up
                })
                .sum();
            brightness(sum)
        };
        let noon = raw(45.0);
        for (degrees, expected) in DAYLIGHT.into_iter().skip(2) {
            let found = raw(degrees) / noon;
            assert!(
                (found / expected).ln().abs() < 0.1,
                "{degrees}: {found}, not {expected}"
            );
        }
    }

    #[test]
    fn nonsense_does_not_get_far() {
        let sky = Sky {
            brightness: f32::NAN,
            haze: -3.0,
            clouds: Clouds {
                cover: 7.0,
                ..Clouds::default()
            },
            ..Sky::default()
        };
        let found = light(&sky, 20.0);
        assert!(found.ambient.iter().all(|c| c.is_finite()));
        assert!(sky.sunlight(Vec3::ZERO).r.is_finite());
    }

    #[test]
    fn the_noise_covers_what_was_asked_for_and_repeats() {
        let noise = cloud_noise();
        let above = noise.iter().filter(|p| p[0] >= 192).count();
        assert_eq!(above * 4, noise.len(), "a quarter has the highest quarter");
        // Across the edge the values change as little as elsewhere.
        for y in 0..NOISE {
            let (a, b) = (noise[y * NOISE + NOISE - 1][1], noise[y * NOISE][1]);
            assert!(a.abs_diff(b) < 60, "row {y}: {a} and {b}");
        }
    }
}
