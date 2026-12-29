use std::ffi::OsStr;
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use glam::Vec3;
use kira::backend::Backend;
use kira::sound::static_sound::{StaticSoundData, StaticSoundHandle};
use kira::sound::PlaybackState;
use kira::{AudioManager, AudioManagerSettings, Decibels, Frame, Panning, Tween};

use crate::SoundError;

/// The computer's audio device. The engine's own tests do not even know it, so
/// that no test can ever be heard.
#[cfg(test)]
use kira::backend::mock::MockBackend as Device;
#[cfg(not(test))]
use kira::DefaultBackend as Device;

/// If this environment variable is set, to anything but `0`, nothing the
/// engine runs opens the audio device. For automated runs on a computer that
/// somebody is using.
const SILENT_VARIABLE: &str = "MMO_SILENT";

/// Positional sounds have their full volume up to this distance.
const FULL_VOLUME_DISTANCE: f32 = 4.0;
/// Positional sounds are silent from this distance on.
const SILENT_DISTANCE: f32 = 45.0;
/// A sound exactly to one side still reaches the other ear a little.
const MAX_PANNING: f32 = 0.75;
/// Fast enough to seem immediate, slow enough not to click.
const SMOOTH: Duration = Duration::from_millis(40);

/// A sound file in memory. Load it once with
/// [`Context::load_sound`](crate::Context::load_sound) and play it any number
/// of times. Cloning is cheap.
#[derive(Debug, Clone)]
pub struct Sound(StaticSoundData);

impl Sound {
    /// Reads a `.wav` file with PCM samples.
    pub fn load(path: impl AsRef<Path>) -> Result<Self, SoundError> {
        let path = path.as_ref();
        let bytes = std::fs::read(path).map_err(|e| SoundError {
            path: path.to_owned(),
            reason: e.to_string(),
        })?;
        Self::from_bytes(bytes, path)
    }

    /// The same for a file that is not opened here: `bytes` are its
    /// contents, and `path` is where it would be, for messages and for how
    /// it is imported.
    pub fn from_bytes(bytes: Vec<u8>, path: impl AsRef<Path>) -> Result<Self, SoundError> {
        let path = path.as_ref();
        let error = |reason: String| SoundError {
            path: path.to_owned(),
            reason,
        };
        let sound = StaticSoundData::from_cursor(std::io::Cursor::new(bytes))
            .map_err(|e| error(e.to_string()))?;
        if sound.frames.is_empty() {
            return Err(error("the file contains no sound".into()));
        }
        // As the file wants to be imported.
        let how = crate::import::sound(path);
        if !how.trim && !how.normalize {
            // Before anything is copied: that is nearly all of them.
            return Ok(Self(sound));
        }
        let mut frames: Vec<[f32; 2]> = sound.frames.iter().map(|f| [f.left, f.right]).collect();
        if how.trim {
            let (from, to) = sounding(&frames);
            frames = frames[from..to].to_vec();
        }
        if how.normalize {
            let factor = factor_to(LOUDNESS, &frames);
            frames.iter_mut().flatten().for_each(|v| *v *= factor);
        }
        let frames: Vec<Frame> = frames.iter().map(|f| Frame::new(f[0], f[1])).collect();
        Ok(Self(StaticSoundData {
            frames: frames.into(),
            ..sound
        }))
    }

    /// How loud it is over its whole length, in decibels below the loudest a
    /// file can be; see [`loudness`].
    pub fn loudness(&self) -> f32 {
        loudness(&self.samples())
    }

    /// The largest sample, in decibels below the largest a file can hold.
    pub fn peak(&self) -> f32 {
        let peak = self
            .samples()
            .iter()
            .flatten()
            .fold(0.0f32, |m, v| m.max(v.abs()));
        level_db(peak)
    }

    /// The seconds that are silent before it begins and after it ends.
    pub fn silence(&self) -> (f32, f32) {
        let samples = self.samples();
        let (from, to) = sounding(&samples);
        let rate = self.0.sample_rate.max(1) as f32;
        (from as f32 / rate, (samples.len() - to) as f32 / rate)
    }

    fn samples(&self) -> Vec<[f32; 2]> {
        self.0.frames.iter().map(|f| [f.left, f.right]).collect()
    }

    /// Length in seconds.
    pub fn duration(&self) -> f32 {
        self.0.duration().as_secs_f32()
    }

    /// The same sound, but played from this many seconds on. In a loop only the
    /// first round is shorter. For [`Audio::set_loops`] it is still the same.
    #[must_use]
    pub fn starting_at(&self, seconds: f32) -> Self {
        let inside = seconds.clamp(0.0, self.duration());
        let begin = if inside.is_nan() { 0.0 } else { inside };
        Self(self.0.start_position(f64::from(begin)))
    }

    /// The same sound faster or slower, and with that higher or lower. For
    /// [`Audio::set_loops`] it is still the same.
    #[must_use]
    pub fn at_speed(&self, factor: f32) -> Self {
        let usable = factor.is_finite() && factor > 0.0;
        Self(
            self.0
                .playback_rate(if usable { f64::from(factor) } else { 1.0 }),
        )
    }

    fn same_as(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0.frames, &other.0.frames)
    }
}

/// Decibels: what a sound with [`SoundImport::normalize`](crate::import::SoundImport::normalize)
/// is made as loud as.
pub const LOUDNESS: f32 = -20.0;
/// Decibels: what is quieter than this at the ends of a sound is silence.
const SILENT: f32 = -60.0;

fn level_db(level: f32) -> f32 {
    20.0 * level.max(1e-6).log10()
}

/// How loud samples are, in decibels below the loudest a file can be: the
/// mean of their squares, over the parts of 50 ms that are not near silent,
/// so that pauses do not make a sound seem quieter than it is. This is not
/// what broadcasting measures, but it puts sounds in the same order.
pub fn loudness(samples: &[[f32; 2]]) -> f32 {
    const PART: usize = 2048;
    let power = |part: &[[f32; 2]]| {
        let sum: f32 = part.iter().flatten().map(|v| v * v).sum();
        sum / (part.len() * 2).max(1) as f32
    };
    let parts: Vec<f32> = samples.chunks(PART).map(power).collect();
    let heard: Vec<f32> = parts.iter().copied().filter(|p| *p > 1e-5).collect();
    let of = if heard.is_empty() { &parts } else { &heard };
    let mean = of.iter().sum::<f32>() / of.len().max(1) as f32;
    level_db(mean.sqrt())
}

/// The factor that makes samples as loud as `wanted`, and no sample larger
/// than a file can hold.
fn factor_to(wanted: f32, samples: &[[f32; 2]]) -> f32 {
    let peak = samples.iter().flatten().fold(0.0f32, |m, v| m.max(v.abs()));
    if peak < 1e-6 {
        return 1.0;
    }
    let factor = 10f32.powf((wanted - loudness(samples)) / 20.0);
    factor.min(0.98 / peak)
}

/// From where to where samples are not silent. A few milliseconds stay at
/// both ends, so that nothing begins or ends with a click.
fn sounding(samples: &[[f32; 2]]) -> (usize, usize) {
    const KEPT: usize = 128;
    let least = 10f32.powf(SILENT / 20.0);
    let heard = |frame: &[f32; 2]| frame[0].abs().max(frame[1].abs()) > least;
    let Some(first) = samples.iter().position(heard) else {
        return (0, samples.len());
    };
    let last = samples.iter().rposition(heard).unwrap_or(first);
    (
        first.saturating_sub(KEPT),
        (last + 1 + KEPT).min(samples.len()),
    )
}

/// Plays sounds; get it from [`Context::audio`](crate::Context::audio).
///
/// Volumes are factors: 0 is silent, 1 as recorded, values above 1 amplify.
///
/// Without an audio device everything here does nothing: if the computer has
/// none, if [`AppConfig::sound`](crate::AppConfig::sound) is off, or if the
/// environment variable `MMO_SILENT` is set. The game does not have to check
/// for that.
pub struct Audio<B: Backend = Device> {
    /// `None` without an audio device.
    manager: Option<AudioManager<B>>,
    listener: Listener,
    positional: Vec<Positional>,
    music: Option<Track>,
    loops: Vec<Track>,
    master_volume: f32,
    muted: bool,
}

#[derive(Debug, Clone, Copy, PartialEq)]
struct Listener {
    position: Vec3,
    /// Unit vector towards the right ear.
    right: Vec3,
}

struct Positional {
    handle: StaticSoundHandle,
    position: Vec3,
    volume: f32,
}

/// Something that repeats.
struct Track {
    sound: Sound,
    handle: StaticSoundHandle,
}

/// A sound that goes on, for [`Audio::set_loops`].
#[derive(Debug, Clone, Copy)]
pub struct Loop<'a> {
    /// Its end has to fit its beginning.
    pub sound: &'a Sound,
    /// Not made quieter by any distance: the game decides how far it is heard.
    pub volume: f32,
    /// The side it comes from. `None`: from everywhere.
    pub from: Option<Vec3>,
}

/// A sound that can be ended before it is over; see [`Audio::play_from`].
pub struct Playing(StaticSoundHandle);

impl Playing {
    pub fn goes_on(&self) -> bool {
        self.0.state() != PlaybackState::Stopped
    }

    /// Fades out within `fade` seconds.
    pub fn stop(mut self, fade: f32) {
        self.0.stop(tween(seconds(fade)));
    }
}

fn silenced(variable: Option<&OsStr>) -> bool {
    variable.is_some_and(|value| !value.is_empty() && value != "0")
}

impl Audio {
    /// The only way to the real device.
    pub(crate) fn open(sound: bool) -> Self {
        let variable = std::env::var_os(SILENT_VARIABLE);
        if !sound || silenced(variable.as_deref()) {
            tracing::debug!("sound is off; the audio device stays closed");
            return Self::with(None);
        }
        #[cfg(test)]
        return Self::with(None);
        #[cfg(not(test))]
        Self::on_device()
    }
}

impl<B: Backend> Audio<B>
where
    B::Settings: Default,
    B::Error: std::fmt::Display,
{
    fn on_device() -> Self {
        let manager = match AudioManager::new(AudioManagerSettings::default()) {
            Ok(manager) => Some(manager),
            Err(error) => {
                tracing::warn!(%error, "no audio device; continuing without sound");
                None
            }
        };
        Self::with(manager)
    }
}

impl<B: Backend> Audio<B> {
    fn with(manager: Option<AudioManager<B>>) -> Self {
        Self {
            manager,
            listener: Listener {
                position: Vec3::ZERO,
                right: Vec3::X,
            },
            positional: Vec::new(),
            music: None,
            loops: Vec::new(),
            master_volume: 1.0,
            muted: false,
        }
    }

    /// There is an audio device. Only of interest for a settings screen.
    pub fn is_available(&self) -> bool {
        self.manager.is_some()
    }

    /// Plays a sound once, equally on both sides: UI, the player's own actions.
    pub fn play(&mut self, sound: &Sound, volume: f32) {
        self.start(sound.0.volume(decibels(volume)));
    }

    /// Plays a sound once at a place in the world. It is quieter the further
    /// away the listener is and comes from the matching side, also while the
    /// listener moves. Inaudible beyond 45 m, so distant events can be passed
    /// in without checking.
    pub fn play_at(&mut self, sound: &Sound, position: Vec3, volume: f32) {
        let gain = volume * attenuation(self.listener.position.distance(position));
        if gain <= 0.0 {
            return;
        }
        let data = sound
            .0
            .volume(decibels(gain))
            .panning(self.listener.panning(position));
        if let Some(handle) = self.start(data) {
            self.positional.push(Positional {
                handle,
                position,
                volume,
            });
        }
    }

    /// Plays a sound once that comes from the direction of a place, as loud as it
    /// is told: thunder. `None` if there is no audio device.
    pub fn play_from(&mut self, sound: &Sound, volume: f32, place: Vec3) -> Option<Playing> {
        let data = sound.0.volume(decibels(volume));
        let data = data.panning(self.listener.panning(place));
        self.start(data).map(Playing)
    }

    /// Where positional sounds are heard from; call it every frame. In a
    /// third-person game use the character's position, so that what happens to
    /// the character is loud, and the camera's viewing direction, so that left
    /// and right match the screen.
    pub fn set_listener(&mut self, position: Vec3, forward: Vec3) {
        let right = forward.cross(Vec3::Y).try_normalize();
        let listener = Listener {
            position,
            // Looking straight up or down: keep the previous direction.
            right: right.unwrap_or(self.listener.right),
        };
        self.positional
            .retain(|p| p.handle.state() != PlaybackState::Stopped);
        if listener == self.listener {
            return;
        }
        self.listener = listener;
        for p in &mut self.positional {
            let gain = p.volume * attenuation(listener.position.distance(p.position));
            p.handle.set_volume(decibels(gain), tween(SMOOTH));
            p.handle
                .set_panning(listener.panning(p.position), tween(SMOOTH));
        }
    }

    /// Loops a background track, fading over from the previous one within
    /// `fade` seconds. Does nothing but adjust the volume if the track is
    /// already playing, so it can be called whenever the map changes.
    pub fn play_music(&mut self, track: &Sound, volume: f32, fade: f32) {
        if let Some(music) = &mut self.music {
            if music.sound.same_as(track) {
                music.handle.set_volume(decibels(volume), tween(SMOOTH));
                return;
            }
        }
        self.stop_music(fade);
        let data = track
            .0
            .volume(decibels(volume))
            .loop_region(0.0..)
            .fade_in_tween(tween(seconds(fade)));
        self.music = self.start(data).map(|handle| Track {
            sound: track.clone(),
            handle,
        });
    }

    /// Ends the background track within `fade` seconds.
    pub fn stop_music(&mut self, fade: f32) {
        if let Some(mut music) = self.music.take() {
            music.handle.stop(tween(seconds(fade)));
        }
    }

    /// All that is to be heard without an end besides the music: surf, a
    /// waterfall, rain. Call it every frame with every one of them, also those
    /// that are silent at the moment, or they begin anew. What is new fades in
    /// within `fade` seconds, what is missing fades out and ends. A sound can
    /// only be in it once, so it never plays over itself.
    pub fn set_loops(&mut self, loops: &[Loop], fade: f32) {
        self.loops.retain_mut(|track| {
            let wanted = loops.iter().any(|l| l.sound.same_as(&track.sound));
            if !wanted {
                track.handle.stop(tween(seconds(fade)));
            }
            wanted
        });
        for wanted in loops {
            let volume = decibels(wanted.volume);
            let panning = wanted.from.map(|from| self.listener.panning(from));
            let panning = panning.unwrap_or(Panning::CENTER);
            let playing = self.loops.iter_mut();
            let mut playing = playing.filter(|t| t.sound.same_as(wanted.sound));
            if let Some(track) = playing.next() {
                track.handle.set_volume(volume, tween(SMOOTH));
                track.handle.set_panning(panning, tween(SMOOTH));
                continue;
            }
            let data = wanted.sound.0.volume(volume).panning(panning);
            let data = data.loop_region(0.0..);
            if let Some(handle) = self.start(data.fade_in_tween(tween(seconds(fade)))) {
                self.loops.push(Track {
                    sound: wanted.sound.clone(),
                    handle,
                });
            }
        }
    }

    /// Volume of everything, 0 to 1. Kept while muted.
    pub fn set_master_volume(&mut self, volume: f32) {
        self.master_volume = volume;
        self.apply_master_volume();
    }

    pub fn master_volume(&self) -> f32 {
        self.master_volume
    }

    pub fn set_muted(&mut self, muted: bool) {
        self.muted = muted;
        self.apply_master_volume();
    }

    pub fn is_muted(&self) -> bool {
        self.muted
    }

    fn apply_master_volume(&mut self) {
        let volume = if self.muted { 0.0 } else { self.master_volume };
        if let Some(manager) = &mut self.manager {
            manager
                .main_track()
                .set_volume(decibels(volume), tween(SMOOTH));
        }
    }

    fn start(&mut self, data: StaticSoundData) -> Option<StaticSoundHandle> {
        match self.manager.as_mut()?.play(data) {
            Ok(handle) => Some(handle),
            Err(error) => {
                // Too many sounds at once: nobody misses one more.
                tracing::debug!(%error, "sound not played");
                None
            }
        }
    }
}

impl Listener {
    /// -1 left to 1 right.
    fn panning(&self, position: Vec3) -> Panning {
        let offset = position - self.position;
        // Close by, small movements would throw the sound from side to side.
        let distance = offset.length().max(FULL_VOLUME_DISTANCE);
        Panning(offset.dot(self.right) / distance * MAX_PANNING)
    }
}

/// Volume factor of a positional sound: 1 nearby, 0 from `SILENT_DISTANCE` on.
/// Falls with the distance like real sound does, minus what would be left at
/// the end of the range, so that sounds do not cut out there.
fn attenuation(distance: f32) -> f32 {
    let left = FULL_VOLUME_DISTANCE / distance.max(FULL_VOLUME_DISTANCE);
    const AT_END: f32 = FULL_VOLUME_DISTANCE / SILENT_DISTANCE;
    ((left - AT_END) / (1.0 - AT_END)).max(0.0)
}

fn decibels(volume: f32) -> Decibels {
    if volume > 0.0 {
        Decibels((20.0 * volume.log10()).max(Decibels::SILENCE.0))
    } else {
        Decibels::SILENCE // Also for NaN.
    }
}

fn seconds(seconds: f32) -> Duration {
    Duration::try_from_secs_f32(seconds).unwrap_or_default()
}

fn tween(duration: Duration) -> Tween {
    Tween {
        duration,
        ..Default::default()
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_sound_is_measured_trimmed_and_made_as_loud_as_wanted() {
        let tone = |level: f32, frames: usize| -> Vec<[f32; 2]> {
            (0..frames)
                .map(|i| {
                    let v = level * (i as f32 * 0.3).sin();
                    [v, v]
                })
                .collect()
        };
        let quiet = tone(0.05, 8192);
        let loud = tone(0.5, 8192);
        // Ten times the level is 20 decibels.
        assert!((super::loudness(&loud) - super::loudness(&quiet) - 20.0).abs() < 0.2);
        // Pauses do not make it quieter.
        let mut paused = loud.clone();
        paused.extend(vec![[0.0; 2]; 40_000]);
        assert!((super::loudness(&paused) - super::loudness(&loud)).abs() < 1.5);

        let factor = super::factor_to(super::LOUDNESS, &quiet);
        let made: Vec<[f32; 2]> = quiet
            .iter()
            .map(|f| [f[0] * factor, f[1] * factor])
            .collect();
        assert!((super::loudness(&made) - super::LOUDNESS).abs() < 0.2);
        // Never louder than a file can hold.
        let mut spike = quiet.clone();
        spike[10] = [0.9, 0.9];
        assert!(super::factor_to(0.0, &spike) <= 0.98 / 0.9 + 1e-6);
        assert_eq!(super::factor_to(0.0, &[[0.0; 2]; 8]), 1.0);

        let mut padded = vec![[0.0; 2]; 1000];
        padded.extend(tone(0.5, 500));
        padded.extend(vec![[0.0001; 2]; 2000]);
        let (from, to) = super::sounding(&padded);
        assert!(
            (860..=880).contains(&from) && (1620..=1640).contains(&to),
            "{from} {to}"
        );
        assert_eq!(super::sounding(&[[0.0; 2]; 9]), (0, 9));
    }

    use super::*;
    use kira::backend::mock::MockBackend;
    use kira::backend::Renderer;
    use kira::Frame;

    /// A computer without an audio device.
    struct NoDevice;

    impl Backend for NoDevice {
        type Settings = ();
        type Error = kira::backend::cpal::Error;

        fn setup((): (), _: usize) -> Result<(Self, u32), Self::Error> {
            Err(kira::backend::cpal::Error::NoDefaultOutputDevice)
        }

        fn start(&mut self, _: Renderer) -> Result<(), Self::Error> {
            unreachable!("setup failed")
        }
    }

    fn beep() -> Sound {
        Sound(StaticSoundData {
            sample_rate: 100,
            frames: vec![Frame::from_mono(0.5); 50].into(),
            settings: Default::default(),
            slice: None,
        })
    }

    fn use_everything<B: Backend>(audio: &mut Audio<B>) {
        let (sound, other) = (beep(), beep());
        audio.play(&sound, 0.5);
        audio.play_at(&sound, Vec3::X * 10.0, 1.0);
        audio.set_listener(Vec3::ZERO, Vec3::Z);
        audio.set_listener(Vec3::Y, Vec3::Y);
        audio.play_music(&sound, 0.3, 1.0);
        audio.play_music(&other, 0.3, 1.0);
        let surf = |volume, from| Loop {
            sound: &sound,
            volume,
            from,
        };
        audio.set_loops(&[surf(0.5, None)], 1.0);
        audio.set_loops(&[surf(f32::NAN, Some(Vec3::X))], f32::NAN);
        audio.set_loops(&[], 1.0);
        if let Some(thunder) = audio.play_from(&sound, 0.5, Vec3::X * 900.0) {
            assert!(thunder.goes_on());
            thunder.stop(f32::NAN);
        }
        audio.set_master_volume(0.7);
        audio.set_muted(true);
        audio.stop_music(f32::NAN);
    }

    #[test]
    fn without_a_device_everything_is_a_silent_no_op() {
        let mut audio = Audio::<NoDevice>::on_device();
        assert!(!audio.is_available());
        use_everything(&mut audio);
        assert_eq!(audio.master_volume(), 0.7, "settings are still remembered");
        assert!(audio.is_muted());
        assert!(audio.positional.is_empty());
    }

    #[test]
    fn tests_and_silent_runs_have_no_device() {
        for sound in [true, false] {
            let mut audio = Audio::open(sound);
            assert!(!audio.is_available());
            use_everything(&mut audio);
        }
        for (value, expected) in [("", false), ("0", false), ("1", true), ("no", true)] {
            assert_eq!(silenced(Some(OsStr::new(value))), expected, "{value:?}");
        }
        assert!(!silenced(None));
    }

    fn mock() -> Audio<MockBackend> {
        Audio::with(AudioManager::new(AudioManagerSettings::default()).ok())
    }

    #[test]
    fn plays_and_forgets_finished_sounds() {
        let mut audio = mock();
        use_everything(&mut audio);
        assert_eq!(audio.positional.len(), 1);
        audio.play_at(&beep(), Vec3::X * 100.0, 1.0);
        assert_eq!(audio.positional.len(), 1, "out of earshot is not played");
    }

    #[test]
    fn the_same_track_is_not_restarted() {
        let mut audio = mock();
        let (field, town) = (beep(), beep());
        audio.play_music(&field, 0.3, 0.0);
        audio.play_music(&field.clone(), 0.6, 0.0);
        assert!(audio.music.as_ref().unwrap().sound.same_as(&field));
        audio.play_music(&town, 0.3, 0.0);
        assert!(audio.music.as_ref().unwrap().sound.same_as(&town));
        audio.stop_music(0.0);
        assert!(audio.music.is_none());
    }

    #[test]
    fn a_loop_can_begin_in_the_middle() {
        let mut audio = mock();
        let surf = beep();
        for (seconds, expected) in [(0.3, 0.3), (-1.0, 0.0), (f32::NAN, 0.0)] {
            let later = surf.starting_at(seconds);
            assert!(later.same_as(&surf));
            let all = [Loop {
                sound: &later,
                volume: 1.0,
                from: None,
            }];
            audio.set_loops(&all, 0.0);
            audio.set_loops(&all, 0.0);
            assert_eq!(audio.loops.len(), 1);
            let position = audio.loops[0].handle.position();
            assert!((position - expected).abs() < 0.02, "{position}");
            audio.set_loops(&[], 0.0);
        }
    }

    #[test]
    fn a_faster_sound_is_shorter() {
        let mut audio = mock();
        let played = |audio: &mut Audio<MockBackend>, factor| {
            let sound = beep().at_speed(factor);
            let handle = audio.start(sound.0).unwrap();
            let device = audio.manager.as_mut().unwrap().backend_mut();
            device.set_sample_rate(44_100);
            for _ in 0..8 {
                device.on_start_processing();
                device.process();
            }
            device.on_start_processing();
            handle.position()
        };
        let usual = played(&mut audio, 1.0);
        assert!(played(&mut audio, 2.0) > usual * 1.5, "{usual}");
        assert_eq!(played(&mut audio, f32::NAN), usual);
        let sound = beep();
        assert!(sound.at_speed(1.1).same_as(&sound));
    }

    #[test]
    fn loops_never_play_twice_and_end_when_they_are_left_out() {
        let mut audio = mock();
        let (surf, sea) = (beep(), beep());
        let both = [&surf, &sea].map(|sound| Loop {
            sound,
            volume: 0.0,
            from: None,
        });
        for _ in 0..5 {
            audio.set_loops(&both, 0.0);
        }
        assert_eq!(audio.loops.len(), 2);
        audio.set_loops(&both[1..], 0.0);
        assert_eq!(audio.loops.len(), 1);
        assert!(audio.loops[0].sound.same_as(&sea));
        // Also the same one again, a moment later.
        for _ in 0..3 {
            audio.set_loops(&[], 0.0);
            audio.set_loops(&both, 0.0);
        }
        assert_eq!(audio.loops.len(), 2);
        audio.set_loops(&[], 0.0);
        assert!(audio.loops.is_empty());
        // They are gone from the device too.
        let device = audio.manager.as_mut().unwrap();
        for _ in 0..4 {
            device.backend_mut().on_start_processing();
            device.backend_mut().process();
        }
        device.backend_mut().on_start_processing();
        assert_eq!(device.main_track().num_sounds(), 0);
    }

    #[test]
    fn more_sounds_than_channels_are_dropped_quietly() {
        let mut audio = mock();
        for _ in 0..1000 {
            audio.play_at(&beep(), Vec3::ZERO, 1.0);
        }
        assert!(audio.positional.len() < 1000);
    }

    #[test]
    fn attenuation_falls_with_distance() {
        assert_eq!(attenuation(0.0), 1.0);
        assert_eq!(attenuation(FULL_VOLUME_DISTANCE), 1.0);
        assert_eq!(attenuation(SILENT_DISTANCE), 0.0);
        assert_eq!(attenuation(1e9), 0.0);
        // (4/12 - 4/45) / (1 - 4/45)
        assert!((attenuation(12.0) - 0.26829).abs() < 1e-4);
        let mut last = 1.0;
        for d in 5..45 {
            let now = attenuation(d as f32);
            assert!(now < last, "at {d} m");
            last = now;
        }
    }

    #[test]
    fn sounds_come_from_the_matching_side() {
        let mut audio = mock();
        // Looking along +Z, right is -X.
        audio.set_listener(Vec3::ZERO, Vec3::Z);
        assert!(audio.listener.panning(Vec3::X * -20.0).0 > 0.7);
        assert!(audio.listener.panning(Vec3::X * 20.0).0 < -0.7);
        assert!(audio.listener.panning(Vec3::Z * 20.0).0.abs() < 1e-6);
        assert!(audio.listener.panning(Vec3::X * -0.4).0 < 0.1);
    }

    /// On the pretend device, which nobody hears.
    #[test]
    fn the_sounds_of_the_game_can_be_played() {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets/sounds");
        let mut audio = mock();
        let mut playing = Vec::new();
        for entry in std::fs::read_dir(&dir).unwrap() {
            let path = entry.unwrap().path();
            // Not the credits, nor the folder of candidates.
            if path.extension() != Some(OsStr::new("wav")) {
                continue;
            }
            let sound = Sound::load(&path).unwrap_or_else(|e| panic!("{e}"));
            playing.push((audio.start(sound.0).unwrap(), path));
        }
        assert!(playing.len() > 40, "{}", playing.len());
        let device = audio.manager.as_mut().unwrap().backend_mut();
        device.set_sample_rate(44_100);
        for _ in 0..4 {
            device.on_start_processing();
            device.process();
        }
        for (handle, path) in &playing {
            assert!(handle.position() > 0.0, "{path:?} stands still");
        }
    }

    #[test]
    fn missing_and_broken_files_are_errors() {
        let error = Sound::load("no/such.wav").unwrap_err().to_string();
        assert!(error.contains("such.wav"), "{error}");
        assert!(Sound::load(concat!(env!("CARGO_MANIFEST_DIR"), "/Cargo.toml")).is_err());
    }

    #[test]
    fn volumes_become_decibels() {
        assert_eq!(decibels(1.0), Decibels(0.0));
        assert!((decibels(0.5).0 + 6.0206).abs() < 1e-3);
        assert_eq!(decibels(0.0), Decibels::SILENCE);
        assert_eq!(decibels(1e-9), Decibels::SILENCE);
        assert_eq!(decibels(-1.0), Decibels::SILENCE);
        assert_eq!(decibels(f32::NAN), Decibels::SILENCE);
    }
}
