//! The time of day that is shown: the hour of the world, which is the same for
//! everybody, or another one that the player wants to look at. That changes only
//! their own picture.

use std::f32::consts::FRAC_PI_2;
use std::sync::atomic::{AtomicU64, Ordering};

use engine::{Light, Night, NightLook, Quat};

/// What the player has chosen.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum TimeOfDay {
    /// As the server has it; see [`WorldTime`].
    #[default]
    World,
    /// The sun stands still where the engine's light comes from by itself.
    Noon,
    Dusk,
    Night,
    /// The darkest there is: no moon, and little light from the sky.
    Midnight,
    /// A whole day passes, again and again.
    Cycle,
    /// For scripts only: seconds after midnight, and the age of the moon in
    /// percent, 50 being full.
    At {
        second: u32,
        moon: u8,
    },
}

/// What the hour of the world follows from.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct WorldTime {
    /// Since 1970, on the clock of the server.
    pub seconds: f64,
    /// Real minutes that one day of the world lasts.
    pub day_minutes: u32,
}

/// The sun is nearly down.
const DUSK: f32 = 17.7;
/// The moon is up, and the stars are out.
const NIGHT: f32 = 22.0;
/// Nearly full, so that it still looks like a ball.
const MOON: f32 = 0.46;
/// Light of the night at [`TimeOfDay::Midnight`], compared with what the chosen
/// brightness of the night gives otherwise. There is no moon either.
const MIDNIGHT: f32 = 0.35;
/// Days from one full moon to the next. The real ones would hardly ever show
/// anybody all phases.
const LUNATION: f64 = 8.0;

/// Heights of the sun in degrees between which lanterns are lit.
const LAMPS: (f32, f32) = (6.0, 1.0);
/// The same between which the day grows as bright as it gets.
const DAYLIGHT: (f32, f32) = (1.0, 35.0);

/// Light of the darkest night on offer, compared with the brightest.
const DARKEST: f32 = 0.22;

/// A time, and everything that follows from it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Moment {
    pub night: Night,
    /// Degrees above the horizon.
    sun: f32,
    /// Light of the night, compared with the brightest on offer.
    light: f32,
    /// A factor on that, which the chosen brightness leaves as it is.
    dimmed: f32,
}

impl Moment {
    /// `moon`: its age from 0 to 1, 0.5 being full.
    pub fn new(hour: f32, moon: f32) -> Self {
        // The way of the sun is turned so that it stands at noon where the
        // engine's light has it.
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
        Self {
            night,
            sun,
            light: 1.0,
            dimmed: 1.0,
        }
    }

    /// A night with this much of its light, whatever brightness is chosen.
    fn dimmed(self, factor: f32) -> Self {
        Self {
            dimmed: factor,
            ..self
        }
        .with_night_brightness(100)
    }

    /// `percent`: from the darkest night on offer to the brightest. In equal
    /// steps for the eye.
    pub fn with_night_brightness(self, percent: u32) -> Self {
        let chosen = DARKEST.powf(1.0 - percent.min(100) as f32 / 100.0);
        let light = chosen * self.dimmed;
        let night = Night {
            brightness: light,
            // The darker the night, the more stars; a dimmed one has no more
            // of them, or they would be all there is to see.
            stars: chosen.powf(-0.5),
            ..self.night
        };
        Self {
            night,
            light,
            ..self
        }
    }

    /// The darker the night, the less is left of the green of the grass. What
    /// lamps light keeps its colours.
    pub fn colours(&self) -> NightLook {
        let usual = NightLook::default();
        let dark = 1.0 - self.light;
        NightLook {
            desaturation: usual.desaturation + (0.85 - usual.desaturation) * dark,
            blue: usual.blue + (1.0 - usual.blue) * dark,
            ..usual
        }
    }

    /// 0 by day, 1 at night: how far lanterns are turned up.
    pub fn lamps(&self) -> f32 {
        self.between(LAMPS)
    }

    /// 0 at night, 1 while the sun is high.
    pub fn daylight(&self) -> f32 {
        self.between(DAYLIGHT)
    }

    /// From 0 to 1 while the sun goes from one height to the other.
    fn between(&self, (from, to): (f32, f32)) -> f32 {
        let part = ((self.sun - from) / (to - from)).clamp(0.0, 1.0);
        part * part * (3.0 - 2.0 * part)
    }
}

/// Goes on while there is a day cycle, from the time that was shown before.
#[derive(Default)]
pub struct Clock {
    /// Days, beginning at midnight.
    time: Days,
}

/// A number that every thread may look at: a scenery is built on one and drawn on another.
#[derive(Default)]
struct Days(AtomicU64);

impl Days {
    fn get(&self) -> f64 {
        f64::from_bits(self.0.load(Ordering::Relaxed))
    }

    fn set(&self, days: f64) {
        self.0.store(days.to_bits(), Ordering::Relaxed);
    }
}

impl Clock {
    /// The one that is shown, 0 to 24.
    pub fn hour(&self) -> f32 {
        (self.time.get().rem_euclid(1.0) * 24.0) as f32
    }

    /// `None`: the eternal noon, without a night to come. `passed`: seconds
    /// since the last frame; `minutes`: length of a day of the day cycle. `world`:
    /// `None` where no server has a time, for which it is noon.
    pub fn show(
        &self,
        chosen: TimeOfDay,
        minutes: u32,
        passed: f32,
        world: Option<WorldTime>,
    ) -> Option<Moment> {
        let day = self.time.get().floor();
        let at = |hour: f32| self.time.set(day + f64::from(hour) / 24.0);
        let (hour, moon) = match (chosen, world) {
            (TimeOfDay::World, Some(world)) => {
                let days = worldclock::days(world.seconds, world.day_minutes);
                let hour = worldclock::hour(world.seconds, world.day_minutes);
                self.time.set(days);
                return Some(Moment::new(hour as f32, moon_after(days)));
            }
            (TimeOfDay::Noon | TimeOfDay::World, _) => {
                at(12.0);
                return None;
            }
            (TimeOfDay::Dusk, _) => (DUSK, MOON),
            (TimeOfDay::Night, _) => (NIGHT, MOON),
            (TimeOfDay::Midnight, _) => {
                at(0.0);
                return Some(Moment::new(0.0, 0.0).dimmed(MIDNIGHT));
            }
            (TimeOfDay::At { second, moon }, _) => {
                (second as f32 / 3600.0, f32::from(moon) / 100.0)
            }
            (TimeOfDay::Cycle, _) => {
                let day = 60.0 * f64::from(minutes.max(1));
                let time = self.time.get() + f64::from(passed) / day;
                self.time.set(time);
                // Not set again below: the day may be a new one.
                let hour = time.fract() as f32 * 24.0;
                return Some(Moment::new(hour, moon_after(time)));
            }
        };
        at(hour);
        Some(Moment::new(hour, moon))
    }
}

/// The age of the moon after so many days.
fn moon_after(days: f64) -> f32 {
    (f64::from(MOON) + days / LUNATION).rem_euclid(1.0) as f32
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn at_noon_the_sun_is_where_it_always_was() {
        let noon = Moment::new(12.0, 0.5);
        let usual = Light::default().direction.normalize();
        assert!(noon.night.sun.distance(usual) < 1e-3, "{}", noon.night.sun);
        assert_eq!(noon.lamps(), 0.0);
    }

    #[test]
    fn the_brightness_of_the_night_changes_only_the_night() {
        let at = |hour, percent| Moment::new(hour, 0.5).with_night_brightness(percent);
        assert_eq!(at(22.0, 100), Moment::new(22.0, 0.5));
        assert_eq!(at(12.0, 0).night.sun, at(12.0, 100).night.sun);
        let light = [0, 25, 50, 75, 100].map(|percent| at(22.0, percent).night.brightness);
        assert!(light.is_sorted_by(|a, b| a < b), "{light:?}");
    }

    #[test]
    fn midnight_is_much_darker_than_the_night() {
        let clock = Clock::default();
        let shown = |time, percent| {
            let moment = clock.show(time, 20, 0.0, None).unwrap();
            moment.with_night_brightness(percent)
        };
        for percent in [0, 60, 100] {
            let night = shown(TimeOfDay::Night, percent);
            let midnight = shown(TimeOfDay::Midnight, percent);
            assert!(midnight.night.brightness < night.night.brightness * 0.4);
            assert_eq!(midnight.night.stars, night.night.stars);
            assert!(midnight.night.moon_phase() < 0.01);
            assert_eq!(midnight.lamps(), 1.0);
        }
        let darker = shown(TimeOfDay::Midnight, 0).night.brightness;
        assert!(darker < shown(TimeOfDay::Midnight, 100).night.brightness);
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
        assert_eq!(clock.show(TimeOfDay::Noon, 20, 0.0, None), None);
        // Half a day of twenty minutes later it is midnight, then the next day.
        for hour in [0.0, 12.0] {
            let shown = clock.show(TimeOfDay::Cycle, 20, 600.0, None).unwrap();
            let expected = Moment::new(hour, 0.0).sun;
            assert!((shown.sun - expected).abs() < 0.1, "{hour}: {}", shown.sun);
        }
        assert!((1.4..1.6).contains(&clock.time.get()));
        clock.show(TimeOfDay::Night, 20, 1.0, None);
        let day = clock.show(TimeOfDay::Cycle, 0, 0.0, None).unwrap();
        assert_eq!(day.sun, Moment::new(NIGHT, 0.0).sun, "not from the start");
    }

    #[test]
    fn the_hour_of_the_world_is_shown_by_default() {
        let clock = Clock::default();
        let show = |chosen, seconds| {
            let day_minutes = 60;
            let world = WorldTime {
                seconds,
                day_minutes,
            };
            clock.show(chosen, 20, 5.0, Some(world))
        };
        // 1.8e9 is a midnight if a day lasts an hour; 150 seconds are an hour of it.
        for hour in [0.0_f32, 7.5, 22.0] {
            let seconds = 1.8e9 + f64::from(hour) * 150.0;
            let shown = show(TimeOfDay::default(), seconds).unwrap();
            let expected = Moment::new(hour, 0.0).sun;
            assert!((shown.sun - expected).abs() < 0.01, "{hour}: {}", shown.sun);
        }
        let night = show(TimeOfDay::Night, 1.8e9 + 1800.0);
        assert_eq!(night, Some(Moment::new(NIGHT, MOON)), "another choice wins");
        assert_eq!(clock.show(TimeOfDay::World, 20, 5.0, None), None, "noon");
    }

    #[test]
    fn the_moon_goes_on_with_the_days_of_the_world() {
        let clock = Clock::default();
        let phase = |day: f64| {
            let world = WorldTime {
                seconds: 1.8e9 + day * 3600.0,
                day_minutes: 60,
            };
            let shown = clock.show(TimeOfDay::World, 20, 0.0, Some(world));
            shown.unwrap().night.moon_phase()
        };
        assert!((phase(0.0) - phase(LUNATION)).abs() < 1e-3);
        assert!((phase(0.0) - phase(LUNATION / 2.0)).abs() > 0.9);
    }
}
