//! Plays what [`crate::game::cues`] asks for, and the sound of the place.

use std::collections::HashMap;

use engine::{Context, SoundError, Vec3};

use crate::ambience::heard::{Now, Sources};
use crate::ambience::PlaceSounds;
use crate::assets::{Assets, Changed, Reader};
use crate::game::cues::{Cue, Sound};
use crate::sea_sound::{AtSea, SeaSounds};
use crate::view::vfx::EffectSound;
use crate::weather::schedule::Strike;
use crate::weather::sound::{Heard, WeatherSounds};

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

/// What is heard out in the world only.
struct Outside {
    place: PlaceSounds,
    sea: SeaSounds,
    weather: WeatherSounds,
}

pub struct Sounds {
    files: HashMap<Sound, engine::Sound>,
    /// Loaded when the world is first entered.
    outside: Option<Outside>,
    /// Reads the files, and keeps them in use.
    reader: Reader,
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
    /// With what is heard everywhere; the rest comes with [`Self::enter_world`].
    pub fn load(assets: &Assets) -> Result<Self, SoundError> {
        let reader = assets.reader();
        let mut files = HashMap::new();
        for sound in ALL {
            let path = format!("sounds/{}.wav", file(sound).0);
            files.insert(sound, reader.sound(&path)?);
        }
        Ok(Self {
            files,
            outside: None,
            reader,
            of_effects: HashMap::new(),
            music: 1.0,
            effects: 1.0,
            muted: false,
        })
    }

    /// Loads what is heard of the place, the sea and the weather, unless it is
    /// there already.
    pub fn enter_world(&mut self) -> Result<(), SoundError> {
        if self.outside.is_none() {
            self.outside = Some(Outside {
                place: PlaceSounds::load(&self.reader)?,
                sea: SeaSounds::load(&self.reader)?,
                weather: WeatherSounds::load(&self.reader)?,
            });
        }
        Ok(())
    }

    /// Files have changed: the sounds that were made of them are read again.
    /// One that cannot be read stays as it was.
    pub fn reload(&mut self, changed: &Changed) {
        let mut stale = changed.of_reader(&self.reader);
        let again = |path: &str| {
            let sound = self.reader.sound(path);
            if let Err(error) = &sound {
                tracing::warn!(
                    "{path} has changed and cannot be loaded, the old one stays: {error}"
                );
            }
            sound.ok()
        };
        for sound in ALL {
            let path = format!("sounds/{}.wav", file(sound).0);
            if changed.stale(&path) {
                self.files.extend(again(&path).map(|new| (sound, new)));
            }
            stale.retain(|file| *file != path);
        }
        for (name, sound) in &mut self.of_effects {
            let path = format!("sounds/{name}.wav");
            if changed.stale(&path) {
                *sound = again(&path).or(sound.take());
            }
            stale.retain(|file| *file != path);
        }
        // What is left belongs to the place, the sea or the weather; which of
        // them, only they know.
        let Some(outside) = self.outside.as_mut().filter(|_| !stale.is_empty()) else {
            return;
        };
        let new = (|| {
            Ok::<_, SoundError>(Outside {
                place: PlaceSounds::load(&self.reader)?,
                sea: SeaSounds::load(&self.reader)?,
                weather: WeatherSounds::load(&self.reader)?,
            })
        })();
        match new {
            Ok(new) => *outside = new,
            Err(error) => tracing::warn!(
                "{} changed and cannot be loaded, the old sounds stay: {error}",
                stale.join(", ")
            ),
        }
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
        // Nobody has been in the world yet.
        let Some(outside) = &mut self.outside else {
            return;
        };
        let seconds = ctx.frame_dt();
        let (volume, ears) = (self.effects, heard.as_ref().map(|h| h.ears));
        let sea = heard.as_ref().and_then(|h| h.sea);
        let place = heard.as_ref().map(|h| h.sources.heard(h.ears, &h.now));
        let weather = heard.as_ref().zip(place.as_ref()).map(|(h, place)| Heard {
            // In open country there is always a little wind.
            wind: h.weather.wind.max(place.breeze),
            ..h.weather
        });
        let mut loops = outside
            .sea
            .loops(seconds, sea, ears.unwrap_or_default(), volume);
        loops.extend(outside.weather.loops(seconds, weather, volume));
        let effects = heard.as_ref().map_or(&[][..], |h| h.effects);
        for effect in effects {
            let known = self.of_effects.entry(effect.name.clone());
            known.or_insert_with(|| {
                let sound = self.reader.sound(&format!("sounds/{}.wav", effect.name));
                if let Err(error) = &sound {
                    tracing::error!("cannot load the sound {}: {error}", effect.name);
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
        loops.extend(outside.place.loops(seconds, place.as_ref(), volume));
        ctx.audio().set_loops(&loops, AROUND_FADE);
        let (Some(heard), Some(place)) = (heard, place) else {
            outside.weather.stop();
            outside.place.stop();
            return;
        };
        outside
            .weather
            .thunder(ctx, heard.thunder, heard.ears, volume);
        let at = (heard.ears, heard.sea.map(|sea| sea.to_shore));
        outside
            .place
            .single(ctx, (&place, &heard.now), at, heard.blows, volume);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_sound_has_a_file() {
        let folder = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../assets/sounds");
        for sound in ALL {
            let path = folder.join(format!("{}.wav", file(sound).0));
            assert!(path.exists(), "{}", path.display());
        }
    }
}
