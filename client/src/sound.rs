//! Plays what [`crate::game::cues`] asks for, and the sound of the place.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use engine::{Context, SoundError, Vec3};
use scenery::weather::schedule::Strike;

use crate::ambience::heard::{Now, Sources};
use crate::ambience::PlaceSounds;
use crate::game::cues::{Cue, Sound};
use crate::sea_sound::{AtSea, SeaSounds};
use crate::view::vfx::EffectSound;
use crate::weather_sound::{Heard, WeatherSounds};

/// Seconds in which the sounds of the place, the sea and the weather end when a place is left.
const AROUND_FADE: f32 = 1.0;

const ALL: [Sound; 9] = [
    Sound::Hit,
    Sound::Skill,
    Sound::Hurt,
    Sound::Death,
    Sound::Loot,
    Sound::LevelUp,
    Sound::Coin,
    Sound::Click,
    Sound::Portal,
];

/// File name in `assets/sounds` and volume.
fn file(sound: Sound) -> (&'static str, f32) {
    match sound {
        Sound::Hit => ("sword_hit", 0.8),
        Sound::Skill => ("skill_cast", 0.7),
        Sound::Hurt => ("hurt", 0.8),
        Sound::Death => ("death", 0.8),
        Sound::Loot => ("loot", 0.7),
        Sound::LevelUp => ("level_up", 0.9),
        Sound::Coin => ("coin", 0.7),
        Sound::Click => ("click", 0.4),
        Sound::Portal => ("portal", 0.8),
    }
}

/// What is heard at a place, besides what happens there.
pub struct Around<'a> {
    pub ears: Vec3,
    /// `None` on maps without one.
    pub sea: Option<AtSea>,
    pub weather: Heard,
    /// Of the strikes that are heard from this frame on.
    pub thunder: &'a [Strike],
    /// What the effects sound like in this frame.
    pub effects: &'a [EffectSound],
    /// Of voices, animals, water and work.
    pub sources: &'a Sources,
    pub now: Now,
    /// Where a hammer strikes an anvil in this frame.
    pub blows: &'a [Vec3],
}

pub struct Sounds {
    files: HashMap<Sound, engine::Sound>,
    place: PlaceSounds,
    sea: SeaSounds,
    weather: WeatherSounds,
    /// Where the files are.
    folder: PathBuf,
    /// The sounds of effects by their names, read when first heard; `None`
    /// for one that could not be read.
    of_effects: HashMap<String, Option<engine::Sound>>,
    /// Of music, 0..=1. At the moment none is played.
    pub music: f32,
    /// Of everything else, 0..=1.
    pub effects: f32,
    pub muted: bool,
}

impl Sounds {
    pub fn load(ctx: &Context, assets: &Path) -> Result<Self, SoundError> {
        let load = |name: &str| ctx.load_sound(assets.join(format!("sounds/{name}.wav")));
        let mut files = HashMap::new();
        for sound in ALL {
            files.insert(sound, load(file(sound).0)?);
        }
        Ok(Self {
            files,
            place: PlaceSounds::load(ctx, &assets.join("sounds"))?,
            sea: SeaSounds::load(ctx, &assets.join("sounds"))?,
            weather: WeatherSounds::load(ctx, &assets.join("sounds"))?,
            folder: assets.join("sounds"),
            of_effects: HashMap::new(),
            music: 1.0,
            effects: 1.0,
            muted: false,
        })
    }

    /// `ears`: where the player stands and which way the camera looks.
    pub fn play(&self, ctx: &mut Context, cues: &[Cue], ears: Option<(Vec3, Vec3)>) {
        ctx.audio().set_muted(self.muted);
        if let Some((position, forward)) = ears {
            ctx.audio().set_listener(position, forward);
        }
        for cue in cues {
            let Some(sound) = self.files.get(&cue.sound) else {
                continue;
            };
            let volume = file(cue.sound).1 * self.effects;
            match cue.at {
                Some(at) => ctx.audio().play_at(sound, at, volume),
                None => ctx.audio().play(sound, volume),
            }
        }
    }

    /// The place, the sea and the weather, as loud as the effects. `None` outside the world.
    /// Call every frame, after [`Self::play`]. All that goes on is in this one
    /// call, so nothing can play twice or be forgotten.
    pub fn around(&mut self, ctx: &mut Context, heard: Option<Around>) {
        let seconds = ctx.frame_dt();
        let (volume, ears) = (self.effects, heard.as_ref().map(|h| h.ears));
        let sea = heard.as_ref().and_then(|h| h.sea);
        let place = heard.as_ref().map(|h| h.sources.heard(h.ears, &h.now));
        let weather = heard.as_ref().zip(place.as_ref()).map(|(h, place)| Heard {
            // In open country there is always a little wind.
            wind: h.weather.wind.max(place.breeze),
            ..h.weather
        });
        let mut loops = self
            .sea
            .loops(seconds, sea, ears.unwrap_or_default(), volume);
        loops.extend(self.weather.loops(seconds, weather, volume));
        let effects = heard.as_ref().map_or(&[][..], |h| h.effects);
        for effect in effects {
            let known = self.of_effects.entry(effect.name.clone());
            known.or_insert_with(|| {
                let path = self.folder.join(format!("{}.wav", effect.name));
                let sound = ctx.load_sound(&path);
                if let Err(error) = &sound {
                    tracing::error!("cannot load the sound {}: {error}", path.display());
                }
                sound.ok()
            });
        }
        let loud = |effect: &EffectSound| effect.heard_at(ears.unwrap_or_default()) * volume;
        let mut hums: Vec<(&str, &engine::Sound, f32, Vec3)> = Vec::new();
        for effect in effects {
            let (Some(Some(sound)), gain) = (self.of_effects.get(&effect.name), loud(effect))
            else {
                continue;
            };
            if !effect.goes_on {
                if gain > 0.0 {
                    // It ends by itself.
                    let _ = ctx.audio().play_from(sound, gain, effect.place);
                }
                continue;
            }
            // A sound goes on only once: the loudest place of it counts.
            match hums.iter_mut().find(|(name, ..)| *name == effect.name) {
                Some(known) if known.2 >= gain => {}
                Some(known) => (known.2, known.3) = (gain, effect.place),
                None => hums.push((&effect.name, sound, gain, effect.place)),
            }
        }
        loops.extend(
            hums.into_iter()
                .map(|(_, sound, volume, from)| engine::Loop {
                    sound,
                    volume,
                    from: Some(from),
                }),
        );
        loops.extend(self.place.loops(seconds, place.as_ref(), volume));
        ctx.audio().set_loops(&loops, AROUND_FADE);
        let (Some(heard), Some(place)) = (heard, place) else {
            self.weather.stop();
            self.place.stop();
            return;
        };
        self.weather.thunder(ctx, heard.thunder, heard.ears, volume);
        let at = (heard.ears, heard.sea.map(|sea| sea.to_shore));
        self.place
            .single(ctx, (&place, &heard.now), at, heard.blows, volume);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_sound_has_a_file() {
        let folder = Path::new(env!("CARGO_MANIFEST_DIR")).join("../assets/sounds");
        for sound in ALL {
            let path = folder.join(format!("{}.wav", file(sound).0));
            assert!(path.exists(), "{}", path.display());
        }
    }
}
