//! Stars, the moon and its light, for a [`Sky`]; and where sun, moon and stars
//! are at an hour. `render/sky_night.wgsl` draws them.

use std::f32::consts::{PI, TAU};

use glam::{Quat, Vec3};

use crate::scattering::Air;
use crate::{Color, Sky};

/// What a calculated [`Sky`] has at night: for the game to set with
/// [`Context::set_night`](crate::Context::set_night), at any time of the day.
/// Then the sun of the sky is where this says, and the
/// [`Light`](crate::Light) can be that of the moon; see [`main_light`](Self::main_light).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Night {
    /// Direction the light of the sun travels in, also after sunset; like
    /// [`Light::direction`](crate::Light::direction).
    pub sun: Vec3,
    /// Direction the light of the moon travels in. The moon is lit from where
    /// the sun is: opposite to it, it is full.
    pub moon: Vec3,
    /// How the stars have turned: from their own space, where Y is the pole
    /// around which they turn, to the world.
    pub turn: Quat,
    /// A factor on the light of the night: moonlight, moonlit air and clouds,
    /// and [`Sky::night`]. Not on the stars and the moon's disc.
    pub brightness: f32,
    /// A factor on the brightness of the stars and the Milky Way; 0: none.
    pub stars: f32,
    /// From the middle to the edge of the moon, in degrees. The real one has
    /// 0.26; 0 is a sky without it, but still with its light.
    pub moon_size: f32,
    /// Seconds that decide how the stars twinkle just now; `None` is
    /// [`Context::elapsed`](crate::Context::elapsed).
    pub time: Option<f64>,
}

impl Default for Night {
    /// Eleven at night under a nearly full moon.
    fn default() -> Self {
        Self::at(23.0, 45.0, 0.42)
    }
}

/// Height of the pole of the stars in the space of the engine: north is -Z, east
/// is +X.
fn pole(latitude: f32) -> Quat {
    Quat::from_rotation_x((latitude.clamp(-90.0, 90.0) - 90.0).to_radians())
}

/// How far the moon is from the way of the sun. Without this, every new moon
/// would be in front of the sun.
const MOON_ASIDE: f32 = 6.0;

/// Heights of the sun, as sines, between which the light of the night appears.
/// Above that the sun gives light: the two never do at the same time, so that
/// the one directional light can change from one to the other unseen.
const DUSK: (f32, f32) = (-0.014, -0.11);
/// The same for the stars.
const STARS: (f32, f32) = (-0.05, -0.17);

/// The light of a full moon high up, in the unit of [`Light::color`](crate::Light).
/// The real one is nearly white and 400,000 times weaker than the sun; eyes at
/// night see it blue.
const MOON: Vec3 = Vec3::new(0.085, 0.118, 0.178);

fn finite(value: f32, low: f32, high: f32) -> f32 {
    if value.is_finite() {
        value.clamp(low, high)
    } else {
        low
    }
}

fn smooth(from: f32, to: f32, value: f32) -> f32 {
    let part = ((value - from) / (to - from)).clamp(0.0, 1.0);
    part * part * (3.0 - 2.0 * part)
}

/// Air makes light orange when it is low. Dark-adapted eyes hardly see that.
fn pale(color: Vec3) -> Vec3 {
    let grey = Vec3::splat(color.dot(Vec3::new(0.2126, 0.7152, 0.0722)));
    color.lerp(grey, 0.6)
}

impl Night {
    /// Sun, moon and stars at an hour from 0 to 24, on a day in spring: the sun
    /// rises at 6 in the east (+X), is highest at 12 in the south (+Z), and sets
    /// at 18. `latitude` in degrees: at 0 the sun goes straight up, at 60 it
    /// stays low. `moon_age` from 0 to 1: new, half at 0.25, full at 0.5, half
    /// at 0.75. A full moon is highest at midnight, a new one at noon.
    pub fn at(hour: f32, latitude: f32, moon_age: f32) -> Self {
        let turned = finite(hour, -1e4, 1e4).rem_euclid(24.0) / 24.0 * TAU - PI;
        let latitude = finite(latitude, -90.0, 90.0);
        let turn = pole(latitude) * Quat::from_rotation_y(-turned);
        let age = finite(moon_age, -1e4, 1e4).rem_euclid(1.0) * TAU;
        let (aside, along) = MOON_ASIDE.to_radians().sin_cos();
        let to_moon = Quat::from_rotation_y(age) * Vec3::new(0.0, aside, along);
        Self {
            sun: -(turn * Vec3::Z),
            moon: -(turn * to_moon),
            turn,
            brightness: 1.0,
            stars: 1.0,
            moon_size: 1.1,
            time: None,
        }
    }

    /// The part of the moon's face that is lit, from 0 to 1.
    pub fn moon_phase(&self) -> f32 {
        (1.0 - self.to_sun().dot(self.to_moon())) * 0.5
    }

    /// Direction and colour for the [`Light`](crate::Light) of the scene: the
    /// sun, or the moon when the sun has set. In between is a moment without
    /// any, when the light of the sky is all there is; there it changes from one
    /// to the other.
    pub fn main_light(&self, sky: &Sky) -> (Vec3, Color) {
        if self.to_sun().y > DUSK.0 {
            (-self.to_sun(), sky.sunlight(self.sun))
        } else {
            (-self.to_moon(), sky.moonlight(self))
        }
    }

    pub(crate) fn to_sun(self) -> Vec3 {
        -self.sun.normalize_or(Vec3::NEG_Y)
    }

    pub(crate) fn to_moon(self) -> Vec3 {
        -self.moon.normalize_or(Vec3::NEG_Y)
    }

    /// How much night it is: 0 by day, 1 when it is entirely dark.
    pub(crate) fn dark(&self) -> f32 {
        smooth(DUSK.0, DUSK.1, self.to_sun().y)
    }

    /// The factor on the stars, 0 by day.
    pub(crate) fn starlight(&self) -> f32 {
        finite(self.stars, 0.0, 100.0) * smooth(STARS.0, STARS.1, self.to_sun().y)
    }

    pub(crate) fn brightness(&self) -> f32 {
        finite(self.brightness, 0.0, 100.0)
    }

    /// The light of the moon above the atmosphere.
    fn moon(&self) -> Vec3 {
        // A real half moon has a tenth of the light of a full one.
        MOON * self.moon_phase().max(0.0).powf(1.4) * self.dark() * self.brightness()
    }

    /// The light of the moon at an altitude in kilometres.
    pub(crate) fn moonlight(&self, haze: f32, altitude: f32) -> Vec3 {
        let moon = self.moon();
        if moon == Vec3::ZERO {
            return moon;
        }
        moon * pale(Air::sunlight_once(haze, altitude, self.to_moon().y))
    }

    /// Of the lit part of the disc. Pale by day, when it is seen against the
    /// bright sky.
    pub(crate) fn disc(&self, haze: f32) -> Vec3 {
        let color = Vec3::new(1.0, 0.97, 0.9);
        let shown = 0.35 + (MOON_DISC - 0.35) * self.dark();
        color * shown * Air::sunlight_once(haze, 0.2, self.to_moon().y)
    }
}

/// Light of the full disc at night. Enough for a little bloom; twice as much would
/// be white, without its dark plains.
const MOON_DISC: f32 = 5.5;

#[cfg(test)]
mod tests {
    use super::*;

    fn close(a: Vec3, b: Vec3) -> bool {
        a.distance(b) < 1e-3
    }

    #[test]
    fn the_sun_rises_in_the_east() {
        let to_sun = |hour| Night::at(hour, 50.0, 0.0).to_sun();
        assert!(close(to_sun(6.0), Vec3::X), "{}", to_sun(6.0));
        assert!(close(to_sun(18.0), Vec3::NEG_X));
        let noon = to_sun(12.0);
        let height = noon.y.asin().to_degrees();
        assert!((height - 40.0).abs() < 0.01 && noon.z > 0.0, "{noon}");
        assert!(close(to_sun(0.0), -noon));
        assert!(close(to_sun(24.0), to_sun(0.0)));
    }

    #[test]
    fn the_moon_has_phases_and_its_hours() {
        for (age, phase, highest) in [
            (0.0, 0.0, 12),
            (0.25, 0.5, 18),
            (0.5, 1.0, 0),
            (0.75, 0.5, 6),
        ] {
            let at = |hour: f32| Night::at(hour, 45.0, age);
            assert!((at(3.0).moon_phase() - phase).abs() < 0.01, "{age}");
            let height = |hour: &i32| at(*hour as f32).to_moon().y;
            let found = (0..24).max_by(|a, b| height(a).total_cmp(&height(b)));
            assert_eq!(found, Some(highest), "{age}");
        }
    }

    #[test]
    fn the_pole_stays_where_it_is() {
        for hour in [0.0, 7.0, 19.0] {
            let pole = Night::at(hour, 50.0, 0.0).turn * Vec3::Y;
            assert!((pole.y.asin().to_degrees() - 50.0).abs() < 0.01);
            assert!(pole.z < 0.0, "in the north: {pole}");
        }
    }

    #[test]
    fn the_light_changes_from_the_sun_to_the_moon_in_the_dark() {
        let sky = Sky::default();
        let brightest = |c: Color| c.r.max(c.g).max(c.b);
        for age in [0.3, 0.42, 0.5, 0.7] {
            let light = |i: i32| Night::at(i as f32 / 200.0, 50.0, age).main_light(&sky);
            let (mut direction, mut color) = light(0);
            let mut seen = 0.0_f32;
            for i in 1..=4800 {
                let (next, next_color) = light(i);
                if next.distance(direction) > 0.01 {
                    let left = brightest(color).max(brightest(next_color));
                    assert!(left < 1e-3, "{age}, step {i}: {left} jumps");
                }
                let step = (brightest(next_color) - brightest(color)).abs();
                assert!(step < 0.04, "{age}, step {i}: {step}");
                if !(1160..=3640).contains(&i) {
                    seen = seen.max(brightest(next_color));
                }
                (direction, color) = (next, next_color);
            }
            assert!((0.03..0.3).contains(&seen), "{age}: {seen}");
        }
    }

    #[test]
    fn nonsense_does_not_get_far() {
        let night = Night {
            brightness: f32::NAN,
            sun: Vec3::ZERO,
            ..Night::at(f32::NAN, f32::INFINITY, f32::NAN)
        };
        assert!(night.turn.is_finite() && night.moon.is_finite());
        assert!(night.moonlight(1.0, 0.2).is_finite());
        assert!((0.0..=1.0).contains(&night.moon_phase()));
    }
}
