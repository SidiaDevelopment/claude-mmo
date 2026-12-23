//! What is heard of the weather: rain, wind and thunder. The loops go into the one
//! call for all loops together with those of the sea, see
//! [`Sounds::around`](crate::sound::Sounds::around).

use std::path::Path;

use engine::{Context, Loop, Playing, Sound, SoundError, Vec3};

use super::schedule::Strike;
use super::Shown;

/// With the volume of the sound effects at its highest: light rain, heavy rain,
/// wind. Together with the sea, the music and a near thunder they stay below what a
/// loudspeaker can do.
const VOLUMES: [f32; 3] = [0.34, 0.55, 0.36];
/// What is left of them under a roof.
const INDOORS: [f32; 3] = [0.55, 0.5, 0.45];
/// Changes are done to two thirds after this many seconds.
const SMOOTH: f32 = 0.6;
/// Thunder from less far away, in metres, cracks; from farther it only rumbles.
const CRACKS: f32 = 1500.0;
/// Its volume at both ends.
const THUNDER: (f32, f32) = (0.75, 0.32);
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
        let heavy = ((rain - 0.3) / 0.6).clamp(0.0, 1.0);
        let begun = (rain / 0.3).min(1.0);
        // The wind of a fair day is already in the sound of the place.
        let more = (shown.wind_strength(own) - own).max(0.0) / 0.55;
        let [a, b, c] = if roof { INDOORS } else { [1.0; 3] };
        Self {
            light: begun * (1.0 - 0.6 * heavy) * a,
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
    near: [Sound; 2],
    far: [Sound; 2],
    /// Follows what should be heard.
    now: [f32; 3],
    thunder: Vec<Playing>,
}

impl WeatherSounds {
    pub fn load(ctx: &Context, sounds: &Path) -> Result<Self, SoundError> {
        let load = |name: &str| ctx.load_sound(sounds.join(format!("{name}.wav")));
        Ok(Self {
            loops: [
                load("ambient_rain_light")?,
                load("ambient_rain_heavy")?,
                load("ambient_wind")?,
            ],
            near: [load("thunder_near_1")?, load("thunder_near_2")?],
            far: [load("thunder_far_1")?, load("thunder_far_2")?],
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
            let kind = if distance < CRACKS {
                &self.near
            } else {
                &self.far
            };
            let sound = &kind[(strike.seed >> 5) as usize % 2];
            let volume = volume * loudness(distance);
            tracing::debug!(distance, volume, "thunder");
            if self.thunder.len() >= AT_ONCE {
                self.thunder.remove(0).stop(0.3);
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

fn loudness(distance: f32) -> f32 {
    let far = ((distance - 400.0) / 3200.0).clamp(0.0, 1.0);
    THUNDER.0 + (THUNDER.1 - THUNDER.0) * far.sqrt()
}

#[cfg(test)]
mod tests {
    use super::super::State;
    use super::*;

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
        assert!(loudness(1000.0) > loudness(3500.0) && loudness(9e9) > 0.0);
    }
}
