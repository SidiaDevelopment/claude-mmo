//! The light that air scatters: Rayleigh and Mie scattering and ozone in a
//! round atmosphere, one scattering calculated exactly and all others by the
//! approximation of Hillaire (2020). Calculated on the processor, and only when
//! the sun or the air changes; `sky.rs` makes the light of a scene from it.
//!
//! Distances are in kilometres. The sun outside of the atmosphere is 1.

use std::f32::consts::PI;

use glam::Vec3;

const PLANET: f32 = 6360.0;
/// Of the atmosphere.
const HEIGHT: f32 = 100.0;
/// Where the sky is seen from. Fixed: a few hundred metres change nothing.
const EYE: f32 = 0.2;

/// Per kilometre at the ground.
const RAYLEIGH: Vec3 = Vec3::new(5.802e-3, 13.558e-3, 33.1e-3);
const MIE: f32 = 3.996e-3;
const MIE_ABSORBED: f32 = 4.4e-3;
const OZONE: Vec3 = Vec3::new(0.650e-3, 1.881e-3, 0.085e-3);
/// How much Mie scattering keeps the direction.
const FORWARD: f32 = 0.78;
/// Light that the planet throws back.
const ALBEDO: f32 = 0.3;

const STEPS: usize = 24;

/// Values between which is interpolated, over 0 to 1 in both directions.
struct Grid {
    width: usize,
    values: Vec<Vec3>,
}

impl Grid {
    fn new(width: usize, height: usize, value: impl Fn(f32, f32) -> Vec3) -> Self {
        let part = |i: usize, count: usize| i as f32 / (count - 1) as f32;
        let values = (0..width * height)
            .map(|i| value(part(i % width, width), part(i / width, height)))
            .collect();
        Self { width, values }
    }

    fn at(&self, x: f32, y: f32) -> Vec3 {
        let height = self.values.len() / self.width;
        let split = |part: f32, count: usize| {
            let at = part.clamp(0.0, 1.0) * (count - 1) as f32;
            let first = (at as usize).min(count - 2);
            (first, at - first as f32)
        };
        let ((x, fx), (y, fy)) = (split(x, self.width), split(y, height));
        let row = |y: usize| {
            let i = y * self.width + x;
            self.values[i].lerp(self.values[i + 1], fx)
        };
        row(y).lerp(row(y + 1), fy)
    }
}

/// Air with a certain amount of haze.
pub(crate) struct Air {
    haze: f32,
    transmittance: Grid,
    /// What arrives after more than one scattering, from everywhere.
    scattered: Grid,
}

struct Medium {
    rayleigh: Vec3,
    mie: f32,
    extinction: Vec3,
}

/// Square of the distance from the centre, minus that of the ground: keeps the
/// digits that the large numbers would lose.
fn above(altitude: f32) -> f32 {
    altitude * (2.0 * PLANET + altitude)
}

fn altitude(above: f32) -> f32 {
    above / ((PLANET * PLANET + above).max(0.0).sqrt() + PLANET)
}

/// How far it is to the edge of the atmosphere. `up`: height of the direction,
/// as the cosine of the angle to straight up.
fn to_space(from: f32, up: f32) -> f32 {
    let along = (PLANET + from) * up;
    (along * along + above(HEIGHT) - above(from))
        .max(0.0)
        .sqrt()
        - along
}

/// How far it is to the ground, if it is hit.
fn to_ground(from: f32, up: f32) -> Option<f32> {
    let along = (PLANET + from) * up;
    let inside = along * along - above(from);
    (up < 0.0 && inside >= 0.0).then(|| -along - inside.sqrt())
}

/// A place on a line: its altitude, and the direction that is up there.
fn walk(from: f32, direction: Vec3, distance: f32) -> (f32, Vec3) {
    let radius = PLANET + from;
    let square = above(from) + distance * (2.0 * radius * direction.y + distance);
    let up = (Vec3::Y * radius + direction * distance).normalize_or(Vec3::Y);
    (altitude(square).clamp(0.0, HEIGHT), up)
}

fn exp(value: Vec3) -> Vec3 {
    Vec3::new(value.x.exp(), value.y.exp(), value.z.exp())
}

impl Air {
    pub fn new(haze: f32) -> Self {
        let mut air = Self {
            haze,
            transmittance: Grid::new(2, 2, |_, _| Vec3::ONE),
            scattered: Grid::new(2, 2, |_, _| Vec3::ZERO),
        };
        // The coordinates of Bruneton: many values near the horizon.
        air.transmittance = Grid::new(96, 32, |x, y| {
            let top = above(HEIGHT).sqrt();
            let rho = y * top;
            let from = altitude(rho * rho);
            let shortest = HEIGHT - from;
            let distance = shortest + x * (rho + top - shortest);
            let up = if distance <= 0.0 {
                1.0
            } else {
                (top * top - rho * rho - distance * distance) / (2.0 * (PLANET + from) * distance)
            };
            air.passing(from, up.clamp(-1.0, 1.0), distance)
        });
        air.scattered = Grid::new(32, 8, |x, y| {
            let up = sun_up_at(x);
            air.many(y * y * HEIGHT, up)
        });
        air
    }

    pub fn haze(&self) -> f32 {
        self.haze
    }

    fn medium(&self, altitude: f32) -> Medium {
        let rayleigh = RAYLEIGH * (-altitude / 8.0).exp();
        let mie = self.haze * (-altitude / 1.2).exp();
        let ozone = OZONE * (1.0 - (altitude - 25.0).abs() / 15.0).max(0.0);
        Medium {
            rayleigh,
            mie: MIE * mie,
            extinction: rayleigh + (MIE + MIE_ABSORBED) * mie + ozone,
        }
    }

    /// The part of light that gets this far through the air.
    fn passing(&self, from: f32, up: f32, distance: f32) -> Vec3 {
        const STEPS: usize = 40;
        let direction = Vec3::new((1.0 - up * up).max(0.0).sqrt(), up, 0.0);
        let step = distance / STEPS as f32;
        let sum: Vec3 = (0..STEPS)
            .map(|i| walk(from, direction, (i as f32 + 0.5) * step).0)
            .map(|altitude| self.medium(altitude).extinction * step)
            .sum();
        exp(-sum)
    }

    /// The part of the sun's light that arrives at an altitude. None where the
    /// planet is in the way.
    pub fn sunlight(&self, from: f32, up: f32) -> Vec3 {
        let (rho, top) = (above(from).sqrt(), above(HEIGHT).sqrt());
        let horizon = -rho / (PLANET + from);
        // As wide as the sun.
        let risen = ((up - horizon) / 0.009 + 0.5).clamp(0.0, 1.0);
        if risen == 0.0 {
            return Vec3::ZERO;
        }
        let shortest = HEIGHT - from;
        let distance = to_space(from, up.max(horizon));
        let x = (distance - shortest) / (rho + top - shortest);
        self.transmittance.at(x, rho / top) * risen
    }

    /// The same as [`sunlight`](Self::sunlight) without making the tables.
    pub fn sunlight_once(haze: f32, from: f32, up: f32) -> Vec3 {
        let air = Self {
            haze,
            transmittance: Grid::new(2, 2, |_, _| Vec3::ONE),
            scattered: Grid::new(2, 2, |_, _| Vec3::ZERO),
        };
        // 1 or, below the horizon, 0.
        let risen = air.sunlight(from, up);
        let up = up.max(-above(from).sqrt() / (PLANET + from));
        risen * air.passing(from, up, to_space(from, up))
    }

    fn scattered_at(&self, altitude: f32, sun_up: f32) -> Vec3 {
        self.scattered
            .at(part_of_sun(sun_up), (altitude / HEIGHT).sqrt())
    }

    /// Light that was scattered at least twice before it is scattered here.
    fn many(&self, from: f32, sun_up: f32) -> Vec3 {
        const AROUND: usize = 6;
        const DOWN: usize = 6;
        const STEPS: usize = 14;
        let sun = Vec3::new((1.0 - sun_up * sun_up).max(0.0).sqrt(), sun_up, 0.0);
        let (mut second, mut kept) = (Vec3::ZERO, Vec3::ZERO);
        for i in 0..AROUND * DOWN {
            // The two halves around the sun are the same.
            let angle = ((i % AROUND) as f32 + 0.5) / AROUND as f32 * PI;
            let up = 1.0 - ((i / AROUND) as f32 + 0.5) / DOWN as f32 * 2.0;
            let level = (1.0 - up * up).sqrt();
            let direction = Vec3::new(level * angle.cos(), up, level * angle.sin());
            let ground = to_ground(from, up);
            let distance = ground.unwrap_or_else(|| to_space(from, up));
            let mut through = Vec3::ONE;
            let mut before = 0.0;
            for step in 1..=STEPS {
                let part = step as f32 / STEPS as f32;
                let next = distance * part * part;
                let (altitude, up) = walk(from, direction, (before + next) * 0.5);
                let medium = self.medium(altitude);
                let length = next - before;
                before = next;
                let passed = exp(-medium.extinction * length);
                let scattering = medium.rayleigh + medium.mie;
                let share = through * (Vec3::ONE - passed) / medium.extinction * scattering;
                second += share * self.sunlight(altitude, sun.dot(up)) / (4.0 * PI);
                kept += share;
                through *= passed;
            }
            if ground.is_some() {
                let (_, up) = walk(from, direction, distance);
                let facing = sun.dot(up).max(0.0);
                second += through * self.sunlight(0.0, sun.dot(up)) * facing * ALBEDO / PI;
            }
        }
        let count = (AROUND * DOWN) as f32;
        second / count / (Vec3::ONE - kept / count).max(Vec3::splat(0.05))
    }

    /// What the clear sky looks like in a direction that is not below the
    /// horizon. Without the sun itself.
    pub fn sky(&self, direction: Vec3, sun: Vec3) -> Vec3 {
        let direction = Vec3::new(direction.x, direction.y.max(0.0), direction.z);
        let direction = direction.normalize_or(Vec3::Y);
        let distance = to_space(EYE, direction.y);
        let cos = direction.dot(sun);
        let rayleigh = 3.0 / (16.0 * PI) * (1.0 + cos * cos);
        let g = FORWARD;
        // Cornette and Shanks.
        let mie = 3.0 / (8.0 * PI) * (1.0 - g * g) * (1.0 + cos * cos)
            / ((2.0 + g * g) * (1.0 + g * g - 2.0 * g * cos).max(1e-4).powf(1.5));

        let (mut light, mut through) = (Vec3::ZERO, Vec3::ONE);
        let mut before = 0.0;
        for step in 1..=STEPS {
            let part = step as f32 / STEPS as f32;
            let next = distance * part * part;
            let (altitude, up) = walk(EYE, direction, (before + next) * 0.5);
            let medium = self.medium(altitude);
            let sun_up = sun.dot(up);
            let passed = exp(-medium.extinction * (next - before));
            before = next;
            let direct = self.sunlight(altitude, sun_up);
            let scattered = direct * (medium.rayleigh * rayleigh + medium.mie * mie)
                + self.scattered_at(altitude, sun_up) * (medium.rayleigh + medium.mie);
            light += through * scattered * (Vec3::ONE - passed) / medium.extinction;
            through *= passed;
        }
        light
    }
}

/// Finer steps where the sun is near the horizon.
fn sun_up_at(part: f32) -> f32 {
    let x = part * 2.0 - 1.0;
    x * x.abs()
}

fn part_of_sun(up: f32) -> f32 {
    (up.abs().sqrt().copysign(up) + 1.0) * 0.5
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sun(degrees: f32) -> Vec3 {
        let (up, level) = degrees.to_radians().sin_cos();
        Vec3::new(level, up, 0.0)
    }

    #[test]
    fn the_table_of_the_sunlight_is_what_it_was_made_from() {
        let air = Air::new(1.0);
        for from in [0.0, 0.2, 3.0, 20.0] {
            for degrees in [90.0f32, 40.0, 10.0, 3.0, 1.0] {
                let up = degrees.to_radians().sin();
                let exact = air.passing(from, up, to_space(from, up));
                let found = air.sunlight(from, up);
                assert!(
                    (found - exact).abs().max_element() < 0.02,
                    "{from} km, {degrees} degrees: {found} instead of {exact}"
                );
                assert_eq!(Air::sunlight_once(1.0, from, up), exact);
            }
        }
        assert_eq!(air.sunlight(0.0, -0.1), Vec3::ZERO, "behind the planet");
    }

    #[test]
    fn the_sky_is_blue_and_red_where_the_sun_sets() {
        let air = Air::new(1.0);
        let overhead = air.sky(Vec3::Y, sun(50.0));
        assert!(overhead.z > 1.8 * overhead.x, "{overhead}");
        let horizon = air.sky(Vec3::Z, sun(50.0));
        assert!(horizon.y > overhead.y, "{horizon} is not above {overhead}");
        let dusk = air.sky(Vec3::new(1.0, 0.02, 0.0), sun(0.0));
        assert!(dusk.x > 1.5 * dusk.z, "{dusk}");
        let opposite = air.sky(Vec3::new(-1.0, 0.02, 0.0), sun(0.0));
        assert!(dusk.x > 2.0 * opposite.x, "{dusk}, opposite {opposite}");
    }

    #[test]
    fn every_height_of_the_sun_gives_a_usable_sky() {
        for haze in [0.0, 1.0, 10.0] {
            let air = Air::new(haze);
            for degrees in (-90..=90).step_by(5) {
                for up in [-1.0f32, 0.0, 0.01, 0.5, 1.0] {
                    let direction = Vec3::new(0.3, up, 0.4);
                    let light = air.sky(direction, sun(degrees as f32));
                    assert!(light.is_finite() && light.min_element() >= 0.0);
                    assert!(light.max_element() < 5.0, "{degrees}: {light}");
                }
            }
        }
    }
}
