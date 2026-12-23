//! Plays what [`crate::game::cues`] asks for, and the sound of the place.

use std::collections::HashMap;
use std::path::Path;

use engine::{Context, SoundError, Vec3};

use crate::game::cues::{Cue, Sound};
use crate::sea_sound::{AtSea, SeaSounds};

const AMBIENT_VOLUME: f32 = 0.35;
const FADE: f32 = 2.0;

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

pub struct Sounds {
    files: HashMap<Sound, engine::Sound>,
    town: engine::Sound,
    field: engine::Sound,
    sea: SeaSounds,
    /// Of the sound of the place, 0..=1.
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
            town: load("ambient_town")?,
            field: load("ambient_field")?,
            sea: SeaSounds::load(ctx, &assets.join("sounds"))?,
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

    /// `None` outside the world. Call every frame: a new volume counts at once.
    pub fn ambient(&self, ctx: &mut Context, safe_place: Option<bool>) {
        let volume = AMBIENT_VOLUME * self.music;
        match safe_place {
            Some(true) => ctx.audio().play_music(&self.town, volume, FADE),
            Some(false) => ctx.audio().play_music(&self.field, volume, FADE),
            None => ctx.audio().stop_music(FADE),
        }
    }

    /// As loud as the effects. `None` on maps without a sea and outside the
    /// world. Call every frame, after [`Self::play`].
    pub fn sea(&mut self, ctx: &mut Context, heard: Option<(AtSea, Vec3)>) {
        let (coast, ears) = heard.unzip();
        self.sea
            .play(ctx, coast, ears.unwrap_or_default(), self.effects);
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
