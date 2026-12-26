//! What is heard of the weather: rain, wind and thunder. The loops go into the one
//! call for all loops together with those of the sea, see
//! [`Sounds::around`](crate::sound::Sounds::around). They are recordings, see
//! `assets/sounds/CREDITS.md`.

use std::f32::consts::FRAC_PI_2;
use std::path::Path;

use engine::{Context, Loop, Playing, Sound, SoundError, Vec3};
use scenery::weather::schedule::Strike;
use scenery::weather::Shown;

use crate::sea_sound::anywhere;

/// With the volume of the sound effects at its highest: light rain, heavy rain,
/// wind. Together with the sea, the music and a near thunder they stay below what a
/// loudspeaker can do.
const VOLUMES: [f32; 3] = [0.38, 0.65, 0.36];
/// What is left of them under a roof.
const INDOORS: [f32; 3] = [0.55, 0.5, 0.45];
/// Changes are done to two thirds after this many seconds.
const SMOOTH: f32 = 0.6;
/// Thunder from less far away, in metres, begins with a sharp crack; up to the
/// second distance it rolls, and from farther away it only rumbles.
const CRACKS: f32 = 1100.0;
const ROLLS: f32 = 2200.0;
/// Its volume at 400 m and at [`FAR`].
const THUNDER: (f32, f32) = (0.55, 0.32);
const FAR: f32 = 3600.0;
const NEAR: usize = 5;
const ROLL: usize = 4;
const DISTANT: usize = 4;
/// Files `thunder_near_1` and so on. Many, or one recognises them.
const FILES: [(&str, usize); 3] = [("near", NEAR), ("roll", ROLL), ("far", DISTANT)];
/// More at the same time would only be a roar.
const AT_ONCE: usize = 3;
const FADE: f32 = 1.0;

/// What there is to hear at a place.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Heard {
    pub light: f32,
    pub heavy: f32,
    pub wind: f32,
}

impl Heard {
    /// `own`: the wind of the map in its plants.
    pub fn of(shown: &Shown, own: f32, roof: bool) -> Self {
        let rain = shown.numbers.rain.clamp(0.0, 1.0);
        // From the first drops on: light rain grows, then heavy rain takes over
        // while both together stay as strong.
        let begun = (rain / 0.3).min(1.0);
        let (heavy, light) = (((rain - 0.3) / 0.6).clamp(0.0, 1.0) * FRAC_PI_2).sin_cos();
        // The wind of a fair day is too weak to be heard in a town; for open country
        // see `Sounds::around`.
        let more = (shown.wind_strength(own) - own).max(0.0) / 0.55;
        let [a, b, c] = if roof { INDOORS } else { [1.0; 3] };
        Self {
            light: begun * light.max(0.0) * a,
            heavy: heavy * b,
            wind: more.min(1.0) * c,
        }
    }

    fn all(self) -> [f32; 3] {
        [self.light, self.heavy, self.wind]
    }
}

pub struct WeatherSounds {
    loops: [Sound; 3],
    /// As in [`FILES`].
    claps: Vec<Vec<Sound>>,
    /// Which of them came last.
    last: (usize, usize),
    /// Follows what should be heard.
    now: [f32; 3],
    thunder: Vec<Playing>,
}

impl WeatherSounds {
    pub fn load(ctx: &Context, sounds: &Path) -> Result<Self, SoundError> {
        let load = |name: &str| ctx.load_sound(sounds.join(format!("{name}.wav")));
        let claps = FILES.iter().map(|(kind, count)| {
            let files = (1..=*count).map(|n| load(&format!("thunder_{kind}_{n}")));
            files.collect::<Result<Vec<_>, _>>()
        });
        let claps = claps.collect::<Result<_, _>>()?;
        Ok(Self {
            loops: [
                load("ambient_rain_light")?,
                load("ambient_rain_heavy")?,
                load("ambient_wind")?,
            ],
            claps,
            last: (0, 0),
            now: [0.0; 3],
            thunder: Vec::new(),
        })
    }

    /// The loops of this frame; none in good weather. `heard`: `None` outside the
    /// world.
    pub fn loops(&mut self, seconds: f32, heard: Option<Heard>, volume: f32) -> Vec<Loop<'_>> {
        let Some(heard) = heard else {
            self.now = [0.0; 3];
            return Vec::new();
        };
        if self.now == [0.0; 3] {
            // Not the same drops and gusts every time.
            for (which, sound) in (10..).zip(&mut self.loops) {
                *sound = sound.starting_at(anywhere(which) * sound.duration());
            }
        }
        let part = 1.0 - (-seconds.max(0.0) / SMOOTH).exp();
        for (now, wanted) in self.now.iter_mut().zip(heard.all()) {
            *now += (wanted - *now) * part;
            if wanted == 0.0 && *now < 0.002 {
                *now = 0.0;
            }
        }
        if self.now == [0.0; 3] {
            return Vec::new();
        }
        let parts = self.loops.iter().zip(self.now).zip(VOLUMES);
        parts
            .map(|((sound, now), most)| Loop {
                sound,
                volume: now * most * volume,
                from: None,
            })
            .collect()
    }

    /// Those that arrive in this frame.
    pub fn thunder(&mut self, ctx: &mut Context, arriving: &[Strike], ears: Vec3, volume: f32) {
        self.thunder.retain(Playing::goes_on);
        for strike in arriving {
            let distance = strike.distance();
            let (kind, which) = choose(distance, strike.seed, self.last);
            self.last = (kind, which);
            let sound = &self.claps[kind][which];
            let volume = volume * loudness(distance);
            let kind = FILES[kind].0;
            tracing::debug!(distance, volume, kind, which, "thunder");
            if self.thunder.len() >= AT_ONCE {
                // Its end, which rolls on for long.
                self.thunder.remove(0).stop(FADE);
            }
            let [x, z] = strike.place;
            let from = ears + Vec3::new(x, 0.0, z).normalize_or_zero() * 20.0;
            self.thunder
                .extend(ctx.audio().play_from(sound, volume, from));
        }
    }

    /// Outside the world and on another map.
    pub fn stop(&mut self) {
        for thunder in self.thunder.drain(..) {
            thunder.stop(FADE);
        }
    }
}

/// Of [`FILES`], and of these which one: never the one that was heard last.
fn choose(distance: f32, seed: u32, last: (usize, usize)) -> (usize, usize) {
    let kind = if distance < CRACKS {
        0
    } else {
        1 + usize::from(distance >= ROLLS)
    };
    let count = FILES[kind].1;
    let which = (seed >> 5) as usize % count;
    let again = last == (kind, which);
    (kind, (which + usize::from(again)) % count)
}

/// Beyond [`FAR`], where a storm comes from, it fades away.
fn loudness(distance: f32) -> f32 {
    let far = ((distance - 400.0) / (FAR - 400.0)).clamp(0.0, 1.0);
    let volume = THUNDER.0 + (THUNDER.1 - THUNDER.0) * far.sqrt();
    volume * (FAR / distance.max(FAR)).powf(1.5)
}

#[cfg(test)]
mod tests {
    use super::*;
    use scenery::weather::{Look, State};

    fn heard(state: State, roof: bool) -> Heard {
        let shown = Shown {
            numbers: state.numbers(),
            ..Shown::default()
        };
        Heard::of(&shown, 0.16, roof)
    }

    #[test]
    fn good_weather_is_silent_and_a_storm_is_loudest() {
        assert_eq!(heard(State::Clear, false), Heard::default());
        assert_eq!(heard(State::Fair, false), Heard::default());
        let (rain, storm) = (heard(State::Rain, false), heard(State::Thunderstorm, false));
        assert!(rain.light > rain.heavy);
        assert!(storm.heavy > storm.light && storm.wind > rain.wind);
        let inside = heard(State::Thunderstorm, true);
        assert!(inside.heavy < storm.heavy && inside.heavy > 0.0);
    }

    #[test]
    fn thunder_is_quieter_from_far_away() {
        assert!(loudness(400.0) > loudness(1000.0));
        assert!(loudness(1000.0) > loudness(3500.0));
        assert!(loudness(3500.0) > loudness(8000.0) && loudness(9e9) < 0.001);
    }

    #[test]
    fn thunder_follows_the_distance_and_does_not_repeat_itself() {
        for (distance, kind) in [(400.0, 0), (1500.0, 1), (3000.0, 2), (9000.0, 2)] {
            let mut last = (9, 9);
            for seed in 0..200 {
                let next = choose(distance, seed * 7, last);
                assert_eq!(next.0, kind);
                assert!(next.1 < FILES[kind].1 && next != last, "{distance}");
                last = next;
            }
        }
    }

    #[test]
    fn rain_grows_evenly_from_the_first_drops_to_a_downpour() {
        let at = |rain: f32| {
            let mut shown = Shown::default();
            shown.numbers.rain = rain;
            let heard = Heard::of(&shown, 0.16, false);
            (heard.light * VOLUMES[0], heard.heavy * VOLUMES[1])
        };
        let mut last = at(0.0);
        assert_eq!(last, (0.0, 0.0));
        for step in 1..=200 {
            let now = at(step as f32 / 200.0);
            let power = |(a, b): (f32, f32)| a.hypot(b);
            assert!(power(now) >= power(last) - 1e-4, "{step}");
            assert!((now.0 - last.0).abs() < 0.02 && (now.1 - last.1).abs() < 0.02);
            last = now;
        }
        assert!(at(0.2).1 == 0.0 && at(1.0).0 < 0.01);
    }

    #[test]
    fn every_sound_of_the_weather_has_a_file() {
        let folder = Path::new(env!("CARGO_MANIFEST_DIR")).join("../assets/sounds");
        for (kind, count) in FILES {
            for n in 1..=count {
                let path = folder.join(format!("thunder_{kind}_{n}.wav"));
                assert!(path.exists(), "{}", path.display());
            }
        }
    }
}
