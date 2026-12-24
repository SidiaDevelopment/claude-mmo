//! The sound of a place: voices and carts in the town, birds and crickets, and what is
//! heard near a brook, a fountain, a forge or a mill. How loud each is follows from the
//! place, the hour and the weather, see [`heard`]; here it is played. All of it is
//! recordings, see `assets/sounds/CREDITS.md`.

pub mod far;
pub mod heard;

use std::path::Path;

use engine::{Context, Loop, Playing, Sound, SoundError, Vec2, Vec3};

use crate::sea_sound::{anywhere, drift};
use far::{Caller, Far, Random};
use heard::{Heard, Now, Voice, VOICES};

/// With the volume of the sound effects at its highest. The files are between -24 and
/// -27 LUFS, and those with one channel are heard 3 dB louder. With these each is at
/// -34 to -38 LUFS where it is loudest, and all of them together at the market at -32;
/// a blow of a sword is at -20 for a moment.
fn file(voice: Voice) -> (&'static str, f32) {
    match voice {
        Voice::Bustle => ("ambient_town_bustle", 0.16),
        Voice::Market => ("ambient_market_chatter", 0.28),
        Voice::Tavern => ("ambient_tavern_chatter", 0.30),
        Voice::Birds => ("ambient_birds", 0.45),
        Voice::Crickets => ("ambient_night_crickets", 0.20),
        Voice::Brook => ("ambient_brook", 0.30),
        Voice::Fountain => ("fountain", 0.20),
        Voice::Forge => ("forge_fire", 0.25),
        Voice::Mill => ("mill_creak", 0.23),
    }
}

/// Changes are done to two thirds after this many seconds: what is everywhere goes over
/// slowly, what is at a place keeps up with whoever runs past it.
const SLOW: f32 = 3.0;
const QUICK: f32 = 0.7;
/// Below this nothing is heard any more. The loop ends, and begins somewhere else the
/// next time.
const SILENT: f32 = 0.002;
/// Birds and the timber of the mill pause now and then, or one would come to know the
/// loudest moment of the loop: seconds that they are heard, and that they are not.
const BIRDS: [(f32, f32); 2] = [(25.0, 80.0), (4.0, 16.0)];
const MILL: [(f32, f32); 2] = [(9.0, 24.0), (4.0, 22.0)];
/// Hammers on the anvil. Next to it a blow is at least 4 dB below that of a sword.
const HAMMERS: usize = 6;
const HAMMER: f32 = 0.2;
/// Far sounds come from so many metres away, for the side they are heard on.
const AWAY: f32 = 20.0;
const FADE: f32 = 1.0;

/// Goes on for a while, then rests for a while.
struct Pauses {
    /// How long it is heard, and how long not.
    lengths: [(f32, f32); 2],
    heard: bool,
    left: f32,
}

impl Pauses {
    fn new(lengths: [(f32, f32); 2]) -> Self {
        Self {
            lengths,
            heard: false,
            left: 0.0,
        }
    }

    fn go_on(&mut self, seconds: f32, random: &mut Random) -> f32 {
        self.left -= seconds;
        if self.left <= 0.0 {
            self.heard = !self.heard;
            let (least, most) = self.lengths[usize::from(!self.heard)];
            self.left = random.range(least, most);
        }
        f32::from(u8::from(self.heard))
    }
}

/// What is heard now of one of [`VOICES`].
struct Playback {
    voice: Voice,
    sound: Sound,
    level: f32,
    from: Option<Vec3>,
    logged: f32,
    pauses: Option<Pauses>,
}

impl Playback {
    fn follow(&mut self, wanted: heard::Part, seconds: f32) {
        // It stays where it was while it fades away.
        self.from = wanted.from.or(self.from);
        let smooth = if wanted.from.is_some() { QUICK } else { SLOW };
        if self.level == 0.0 && wanted.level > SILENT {
            let begin = anywhere(20 + self.voice as u32);
            self.sound = self.sound.starting_at(begin * self.sound.duration());
        }
        self.level += (wanted.level - self.level) * (1.0 - (-seconds.max(0.0) / smooth).exp());
        if wanted.level <= SILENT && self.level < SILENT {
            self.level = 0.0;
        }
    }

    /// For scripts, which nobody hears.
    fn log(&mut self) {
        let silent = (self.level == 0.0) != (self.logged == 0.0);
        if silent || (self.level - self.logged).abs() > 0.1 {
            self.logged = self.level;
            tracing::debug!(voice = ?self.voice, level = self.level, "the place is heard");
        }
    }
}

pub struct PlaceSounds {
    voices: Vec<Playback>,
    hammers: Vec<Sound>,
    last_hammer: usize,
    gull: Sound,
    dog: Sound,
    bell: Sound,
    far: Far,
    /// What of it still goes on.
    calling: Vec<Playing>,
    random: Random,
    passed: f32,
}

impl PlaceSounds {
    pub fn load(ctx: &Context, sounds: &Path) -> Result<Self, SoundError> {
        let load = |name: &str| ctx.load_sound(sounds.join(format!("{name}.wav")));
        let voices = VOICES.map(|voice| {
            Ok(Playback {
                voice,
                sound: load(file(voice).0)?,
                level: 0.0,
                from: None,
                logged: 0.0,
                pauses: match voice {
                    Voice::Birds => Some(Pauses::new(BIRDS)),
                    Voice::Mill => Some(Pauses::new(MILL)),
                    _ => None,
                },
            })
        });
        let hammers = (1..=HAMMERS).map(|n| load(&format!("forge_hammer_{n}")));
        let seed = |which| (anywhere(which) * 4e9) as u32 | 1;
        Ok(Self {
            voices: voices.into_iter().collect::<Result<_, _>>()?,
            hammers: hammers.collect::<Result<_, _>>()?,
            last_hammer: 0,
            gull: load("gull_far")?,
            dog: load("dog_far")?,
            bell: load("church_bell_far")?,
            far: Far::new(seed(40)),
            calling: Vec::new(),
            random: Random(seed(41)),
            passed: 0.0,
        })
    }

    /// The loops of this frame. `heard`: `None` outside the world.
    pub fn loops(&mut self, seconds: f32, heard: Option<&Heard>, volume: f32) -> Vec<Loop<'_>> {
        self.passed += seconds;
        for (i, playback) in self.voices.iter_mut().enumerate() {
            let Some(heard) = heard else {
                playback.level = 0.0;
                playback.log();
                continue;
            };
            let mut part = heard.parts[i];
            if let Some(pauses) = &mut playback.pauses {
                part.level *= pauses.go_on(seconds, &mut self.random);
            }
            playback.follow(part, seconds);
            playback.log();
        }
        let passed = self.passed;
        let sounding = self.voices.iter().filter(|p| p.level > 0.0);
        let sounding = sounding.map(|p| Loop {
            sound: &p.sound,
            volume: p.level
                * file(p.voice).1
                * drift(passed, p.voice as u32 as f32 * 0.37)
                * volume,
            from: p.from,
        });
        sounding.collect()
    }

    /// What is heard once: blows on the anvil at `blows`, and sounds from far away.
    pub fn single(
        &mut self,
        ctx: &mut Context,
        (heard, now): (&Heard, &Now),
        (ears, to_shore): (Vec3, Option<Vec2>),
        blows: &[Vec3],
        volume: f32,
    ) {
        for at in blows {
            // Never the same one twice in a row.
            let next = 1 + self.random.range(0.0, (HAMMERS - 1) as f32) as usize;
            self.last_hammer = (self.last_hammer + next) % HAMMERS;
            let speed = self.random.range(0.97, 1.03);
            let volume = volume * HAMMER * self.random.range(0.7, 1.0);
            tracing::debug!(which = self.last_hammer, volume, "a blow on the anvil");
            let sound = self.hammers[self.last_hammer].at_speed(speed);
            ctx.audio().play_at(&sound, *at, volume);
        }
        self.calling.retain(Playing::goes_on);
        let seconds = ctx.frame_dt();
        for call in self.far.due(seconds, ears, heard, now, to_shore) {
            let sound = match call.who {
                Caller::Gull => &self.gull,
                Caller::Dog => &self.dog,
                Caller::Bell => &self.bell,
            };
            tracing::debug!(who = ?call.who, volume = call.volume, "from far away");
            let from = ears + call.direction * AWAY;
            let playing = ctx.audio();
            let playing =
                playing.play_from(&sound.at_speed(call.speed), call.volume * volume, from);
            self.calling.extend(playing);
        }
    }

    /// Outside the world.
    pub fn stop(&mut self) {
        self.far.stop();
        for calling in self.calling.drain(..) {
            calling.stop(FADE);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_sound_of_a_place_has_a_file() {
        let folder = Path::new(env!("CARGO_MANIFEST_DIR")).join("../assets/sounds");
        let voices = VOICES.map(|voice| file(voice).0.to_owned()).into_iter();
        let hammers = (1..=HAMMERS).map(|n| format!("forge_hammer_{n}"));
        let far = ["gull_far", "dog_far", "church_bell_far"].map(str::to_owned);
        for name in voices.chain(hammers).chain(far) {
            let path = folder.join(format!("{name}.wav"));
            assert!(path.exists(), "{}", path.display());
        }
    }

    #[test]
    fn birds_and_mill_pause_at_irregular_times() {
        let mut random = Random(3);
        for lengths in [BIRDS, MILL] {
            let mut pauses = Pauses::new(lengths);
            let mut changes = Vec::new();
            let mut last = 0.0;
            for frame in 0..200_000 {
                let now = pauses.go_on(0.05, &mut random);
                if now != last {
                    changes.push(frame as f32 * 0.05);
                    last = now;
                }
            }
            assert_eq!(changes[0], 0.0, "heard from the beginning");
            let begins: Vec<f32> = changes.iter().step_by(2).copied().collect();
            let rounds: Vec<f32> = begins.windows(2).map(|b| b[1] - b[0]).collect();
            let alike = rounds.windows(2).filter(|r| (r[0] - r[1]).abs() < 1.0);
            assert!(rounds.len() > 50 && alike.count() * 4 < rounds.len());
        }
    }
}
