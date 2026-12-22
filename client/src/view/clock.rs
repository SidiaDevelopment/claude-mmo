//! The time of day that is shown. It is only a picture: the server knows
//! nothing about it, and every player sees their own.

use std::cell::Cell;
use std::f32::consts::FRAC_PI_2;

use engine::{Light, Night, Quat};

/// What the player has chosen.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum TimeOfDay {
    /// The sun stands still where the baked light was made for.
    #[default]
    Noon,
    Dusk,
    Night,
    /// A whole day passes, again and again.
    Cycle,
    /// For scripts only: minutes after midnight, and the age of the moon in
    /// percent, 50 being full.
    At {
        minute: u16,
        moon: u8,
    },
}

/// The sun is nearly down.
const DUSK: f32 = 17.7;
/// The moon is up, and the stars are out.
const NIGHT: f32 = 22.0;
/// Nearly full, so that it still looks like a ball.
const MOON: f32 = 0.46;
/// Days from one full moon to the next. The real ones would hardly ever show
/// anybody all phases.
const LUNATION: f64 = 8.0;

/// Heights of the sun in degrees between which lanterns are lit.
const LAMPS: (f32, f32) = (6.0, 1.0);

/// How bright the light of the sky is that reaches the ground, compared with
/// noon, for heights of the sun in degrees. The engine's sky, whose light falls
/// much less than that of a real one; after sunset more than that, because the
/// ground would be darker then than later at night.
const SKYLIGHT: [(f32, f32); 9] = [
    (-10.0, 0.0),
    (-8.0, 0.24),
    (-5.0, 0.32),
    (-2.0, 0.42),
    (0.0, 0.50),
    (5.0, 0.69),
    (10.0, 0.80),
    (20.0, 0.90),
    (45.0, 1.0),
];
/// The same at night: without a moon, and what a full one high up adds. The
/// engine advises about half, which is too dark to play in.
const DARK: f32 = 0.26;
const MOONLIT: f32 = 0.10;

/// A time, and everything that follows from it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Moment {
    pub night: Night,
    /// Degrees above the horizon.
    sun: f32,
}

impl Moment {
    /// `moon`: its age from 0 to 1, 0.5 being full.
    pub fn new(hour: f32, moon: f32) -> Self {
        // The way of the sun is turned so that it stands at noon where the baked
        // light has it.
        let noon = -Light::default().direction.normalize();
        let latitude = 90.0 - noon.y.asin().to_degrees();
        let turned = Quat::from_rotation_y(FRAC_PI_2 - noon.z.atan2(noon.x));
        let night = Night::at(hour, latitude, moon);
        let night = Night {
            sun: turned * night.sun,
            moon: turned * night.moon,
            turn: turned * night.turn,
            ..night
        };
        let sun = (-night.sun.y).clamp(-1.0, 1.0).asin().to_degrees();
        Self { night, sun }
    }

    /// 0 by day, 1 at night: how far lanterns are turned up.
    pub fn lamps(&self) -> f32 {
        let (off, on) = LAMPS;
        let part = ((self.sun - off) / (on - off)).clamp(0.0, 1.0);
        part * part * (3.0 - 2.0 * part)
    }

    /// Factor for light that was baked at noon.
    pub fn baked(&self) -> f32 {
        let next = SKYLIGHT.partition_point(|(height, _)| *height < self.sun);
        let sky = match (next.checked_sub(1).map(|i| SKYLIGHT[i]), SKYLIGHT.get(next)) {
            (Some((low, from)), Some((high, to))) => {
                from + (to - from) * (self.sun - low) / (high - low)
            }
            (None, _) => 0.0,
            (Some(_), None) => 1.0,
        };
        let moon = self.night.moon_phase() * (-self.night.moon.y * 2.0).clamp(0.0, 1.0);
        // More than either of them, but at noon not more than 1.
        sky.max(DARK + MOONLIT * moon)
    }
}

/// Goes on while there is a day cycle, from the time that was shown before.
#[derive(Default)]
pub struct Clock {
    /// Days, beginning at midnight.
    time: Cell<f64>,
}

impl Clock {
    /// `None`: the light of the bake, without a night to come. `passed`: seconds
    /// since the last frame; `minutes`: length of a day.
    pub fn show(&self, chosen: TimeOfDay, minutes: u32, passed: f32) -> Option<Moment> {
        let day = self.time.get().floor();
        let at = |hour: f32| self.time.set(day + f64::from(hour) / 24.0);
        let (hour, moon) = match chosen {
            TimeOfDay::Noon => {
                at(12.0);
                return None;
            }
            TimeOfDay::Dusk => (DUSK, MOON),
            TimeOfDay::Night => (NIGHT, MOON),
            TimeOfDay::At { minute, moon } => (f32::from(minute) / 60.0, f32::from(moon) / 100.0),
            TimeOfDay::Cycle => {
                let day = 60.0 * f64::from(minutes.max(1));
                let time = self.time.get() + f64::from(passed) / day;
                self.time.set(time);
                let moon = f64::from(MOON) + time / LUNATION;
                // Not set again below: the day may be a new one.
                let hour = time.fract() as f32 * 24.0;
                return Some(Moment::new(hour, moon.fract() as f32));
            }
        };
        at(hour);
        Some(Moment::new(hour, moon))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn at_noon_everything_is_as_it_was_baked() {
        let noon = Moment::new(12.0, 0.5);
        let baked = Light::default().direction.normalize();
        assert!(noon.night.sun.distance(baked) < 1e-3, "{}", noon.night.sun);
        assert_eq!((noon.lamps(), noon.baked()), (0.0, 1.0));
    }

    #[test]
    fn baked_light_falls_and_rises_without_jumps() {
        for moon in [0.0, 0.25, 0.5] {
            let at = |i: i32| Moment::new(i as f32 / 60.0, moon).baked();
            for i in 0..24 * 60 {
                assert!((at(i) - at(i + 1)).abs() < 0.03, "{moon}, minute {i}");
                assert!((0.1..=1.0).contains(&at(i)));
            }
        }
        assert!(Moment::new(0.0, 0.5).baked() > Moment::new(0.0, 0.0).baked() + 0.05);
    }

    #[test]
    fn lanterns_shine_from_dusk_to_dawn() {
        for (hour, lit) in [(8.0, false), (17.0, false), (18.5, true), (3.0, true)] {
            let lamps = Moment::new(hour, 0.0).lamps();
            assert_eq!(lamps, f32::from(u8::from(lit)), "{hour}");
        }
        assert!((0.3..1.0).contains(&Moment::new(DUSK, 0.0).lamps()));
    }

    #[test]
    fn the_cycle_goes_on_from_the_time_that_was_shown() {
        let clock = Clock::default();
        assert_eq!(clock.show(TimeOfDay::Noon, 20, 0.0), None);
        // Half a day of twenty minutes later it is midnight, then the next day.
        for hour in [0.0, 12.0] {
            let shown = clock.show(TimeOfDay::Cycle, 20, 600.0).unwrap();
            let expected = Moment::new(hour, 0.0).sun;
            assert!((shown.sun - expected).abs() < 0.1, "{hour}: {}", shown.sun);
        }
        assert!((1.4..1.6).contains(&clock.time.get()));
        clock.show(TimeOfDay::Night, 20, 1.0);
        let day = clock.show(TimeOfDay::Cycle, 0, 0.0).unwrap();
        assert_eq!(day.sun, Moment::new(NIGHT, 0.0).sun, "not from the start");
    }
}
