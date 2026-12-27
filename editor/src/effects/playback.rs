//! The one effect that the preview plays: play, pause, another speed, any
//! moment again. It works on any stage, so it is tested without a graphics card.

use std::sync::Arc;

use engine::Vec3;
use ids::AssetId;
use vfx::{Effect, EffectId, LayerKind, Library, Player, Shake, Stage};

use super::swing;

/// What the shown effect is played as: a copy of the chosen one, with only one layer left on
/// if that is wanted. No file has this id, and none can have this name.
pub const PREVIEW: AssetId = AssetId::known("9d1f5b36-7c0e-4b8a-8f27-3a6f1c2e9b40");
const PREVIEW_NAME: &str = "<preview>";

pub const SPEEDS: [f64; 4] = [0.1, 0.25, 0.5, 1.0];

/// The longest time after the end of an effect for which its last particles
/// and trails are still shown before it begins again.
const LONGEST_TAIL: f64 = 4.0;

pub struct Playback {
    player: Player,
    id: Option<EffectId>,
    chosen: Option<AssetId>,
    /// What is playing was made from this.
    source: Option<Arc<Effect>>,
    /// Only this layer is shown.
    pub solo: Option<usize>,
    /// What `solo` was when the copy was made.
    solo_played: Option<usize>,
    /// The clock of the player: it only stands or runs forwards.
    clock: f64,
    /// Seconds after the beginning of the effect.
    time: f64,
    pub playing: bool,
    /// Begins again at its end.
    pub looping: bool,
    pub speed: f64,
    /// Go to this time in the next frame.
    wanted: Option<f64>,
    /// The next change of the effect is one of its settings: it goes on
    /// from where it is.
    tuned: bool,
    /// What the player had to say, each thing once.
    pub warnings: Vec<String>,
}

impl Default for Playback {
    fn default() -> Self {
        Self {
            player: Player::new(),
            id: None,
            chosen: None,
            source: None,
            solo: None,
            solo_played: None,
            clock: 0.0,
            time: 0.0,
            playing: true,
            looping: true,
            speed: 1.0,
            wanted: None,
            tuned: false,
            warnings: Vec::new(),
        }
    }
}

/// Seconds for which something lives on after the end of the effect: the
/// longest life of a particle or the longest trail.
pub fn tail(effect: &Effect) -> f64 {
    let of = |layer: &vfx::Layer| match &layer.kind {
        LayerKind::Particles(particles) => f64::from(engine::longest_life(&particles.style)),
        LayerKind::Ribbon(ribbon) => ribbon.trail,
        _ => 0.0,
    };
    let longest = effect.layers.iter().map(of).fold(0.0, f64::max);
    if longest.is_finite() {
        longest.clamp(0.0, LONGEST_TAIL)
    } else {
        0.0
    }
}

impl Playback {
    pub fn chosen(&self) -> Option<AssetId> {
        self.chosen
    }

    /// The effect as its file has it, if it is sound.
    pub fn effect(&self) -> Option<&Arc<Effect>> {
        self.source.as_ref()
    }

    /// Seconds after the beginning; for an effect that loops they count on.
    pub fn time(&self) -> f64 {
        self.time
    }

    /// Where the playhead is on the effect's line of time.
    pub fn shown_time(&self) -> f64 {
        match &self.source {
            Some(effect) if effect.looping => self.time % effect.length,
            Some(effect) => self.time.min(effect.length),
            None => 0.0,
        }
    }

    /// What changes next is a setting, not the file: it plays on from where
    /// it is instead of from its beginning.
    pub fn keep_time(&mut self) {
        self.tuned = true;
    }

    /// Shows another effect from its beginning.
    pub fn choose(&mut self, id: AssetId) {
        if self.chosen != Some(id) {
            self.chosen = Some(id);
            self.source = None;
            self.solo = None;
            self.warnings.clear();
            self.wanted = Some(0.0);
        }
    }

    /// Goes to this time at the next step, forwards or backwards.
    pub fn seek(&mut self, time: f64) {
        if time.is_finite() {
            self.wanted = Some(time.max(0.0));
        }
    }

    pub fn restart(&mut self) {
        self.wanted = Some(0.0);
        self.playing = true;
    }

    pub fn toggle_solo(&mut self, layer: usize) {
        self.solo = if self.solo == Some(layer) {
            None
        } else {
            Some(layer)
        };
    }

    /// Makes the copy that is played, when the file was read again or another
    /// layer is alone. `true` if there is something to play.
    fn prepare(&mut self, library: &mut Library) -> bool {
        let Some(chosen) = self.chosen else {
            return false;
        };
        let Some(now) = library.get(&chosen.into()).cloned() else {
            // The file is gone or was never sound.
            if self.source.take().is_some() {
                self.player.cut_all();
                self.id = None;
            }
            return false;
        };
        let same = self.source.as_ref().is_some_and(|s| Arc::ptr_eq(s, &now));
        if same && self.solo == self.solo_played {
            return true;
        }
        if self.solo.is_some_and(|layer| layer >= now.layers.len()) {
            self.solo = None;
        }
        let mut copy = Effect::clone(&now);
        if let Some(alone) = self.solo {
            for (number, layer) in copy.layers.iter_mut().enumerate() {
                layer.enabled &= number == alone;
            }
        }
        library.insert(PREVIEW, PREVIEW_NAME, copy);
        if self.source.is_none() {
            // Newly chosen: from its beginning, unless a time was asked for.
            self.wanted = self.wanted.or(Some(0.0));
        } else if !same && std::mem::take(&mut self.tuned) {
            self.wanted = self.wanted.or(Some(self.time));
        } else if !same {
            // A file that was written again plays from its beginning by itself.
            self.wanted = Some(0.0);
            self.playing = true;
        } else {
            self.wanted = self.wanted.or(Some(self.time));
        }
        self.source = Some(now);
        self.solo_played = self.solo;
        true
    }

    /// One frame: `seconds` have passed. Call it in every frame, also while
    /// nothing is chosen. Returns how the camera at `camera` shakes.
    pub fn step<S: Stage>(
        &mut self,
        stage: &mut S,
        library: &mut Library,
        seconds: f64,
        camera: Vec3,
    ) -> Shake {
        if !self.prepare(library) {
            // Still once in every frame: it says what time it is for particles.
            return self.player.update(stage, library, self.clock, camera);
        }
        let Some(effect) = self.source.clone() else {
            return Shake::NONE;
        };
        let alive = self.id.is_some_and(|id| self.player.is_playing(id));
        if !alive {
            self.player.cut_all();
            let points = swing::points(&effect, 0.0);
            self.id = self.player.play(library, PREVIEW, points, self.clock).ok();
            if let Some(id) = self.id {
                self.player.set_held(id, true);
            }
            self.wanted = self.wanted.or(Some(self.time));
        }
        let Some(id) = self.id else {
            return Shake::NONE;
        };

        let passed = if self.playing && seconds.is_finite() {
            seconds.max(0.0) * self.speed
        } else {
            0.0
        };
        let end = effect.length + tail(&effect);
        let mut jump = self.wanted.take();
        if jump.is_none() {
            self.time += passed;
            self.clock += passed;
            if !effect.looping && self.time >= end {
                if self.looping {
                    jump = Some(0.0);
                } else {
                    self.time = end;
                    self.playing = false;
                }
            }
        }
        if let Some(to) = jump {
            self.time = to;
            let moving = |time: f64, points: &mut vfx::Points| swing::place(&effect, time, points);
            self.player
                .seek_with(stage, library, id, to, self.clock, moving);
        }
        self.player
            .set_points(id, swing::points(&effect, self.time));
        let shake = self.player.update(stage, library, self.clock, camera);
        for warning in self.player.take_warnings() {
            let chosen = self.chosen.and_then(|id| library.name(&id.into()));
            let chosen = chosen.as_deref().unwrap_or(PREVIEW_NAME);
            let warning = warning.replace(PREVIEW_NAME, chosen);
            if !self.warnings.contains(&warning) {
                self.warnings.push(warning);
            }
        }
        shake
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use vfx::{Call, Recording};

    fn effect(text: &str) -> Effect {
        let (effect, problems) = Effect::parse(text, None);
        effect.unwrap_or_else(|| panic!("{:?}", problems.errors))
    }

    const SHOWN: AssetId = AssetId::known("00000000-0000-4000-8000-000000000001");

    const GLOW: &str = r#"{"description": "a test", "length": 1.0, "layers": [
        {"name": "glow", "kind": "surface", "shape": "quad", "size": [[0, 1], [1, 3]]},
        {"name": "lamp", "kind": "light", "start": 0.5, "length": 0.5},
        {"name": "dust", "kind": "particles", "rate": 60,
         "style": {"preset": "sparks", "life": [0.2, 0.5]}}]}"#;

    fn run() -> (Playback, Library) {
        let mut library = Library::empty();
        library.insert(SHOWN, "glow", effect(GLOW));
        let mut playback = Playback::default();
        playback.choose(SHOWN);
        (playback, library)
    }

    fn frame(playback: &mut Playback, library: &mut Library, seconds: f64) -> Vec<Call> {
        let mut stage = Recording::new();
        playback.step(&mut stage, library, seconds, Vec3::ZERO);
        stage.calls
    }

    fn surfaces(calls: &[Call]) -> usize {
        let surface = |call: &&Call| matches!(call, Call::Surface { .. });
        calls.iter().filter(surface).count()
    }

    fn lights(calls: &[Call]) -> usize {
        let light = |call: &&Call| matches!(call, Call::Light(_));
        calls.iter().filter(light).count()
    }

    #[test]
    fn it_plays_forwards_at_its_speed_and_stands_when_paused() {
        let (mut playback, mut library) = run();
        frame(&mut playback, &mut library, 0.0);
        assert_eq!(playback.time(), 0.0);
        frame(&mut playback, &mut library, 0.25);
        assert!((playback.time() - 0.25).abs() < 1e-9);
        playback.speed = 0.1;
        frame(&mut playback, &mut library, 1.0);
        assert!((playback.time() - 0.35).abs() < 1e-9);
        playback.playing = false;
        let calls = frame(&mut playback, &mut library, 1.0);
        assert!((playback.time() - 0.35).abs() < 1e-9);
        // It is still drawn while it stands, and nothing is played again.
        assert_eq!(surfaces(&calls), 1);
        assert!(!calls.contains(&Call::ClearParticles));
    }

    #[test]
    fn a_jump_back_plays_again_from_the_beginning() {
        let (mut playback, mut library) = run();
        frame(&mut playback, &mut library, 0.0);
        let calls = frame(&mut playback, &mut library, 0.8);
        assert_eq!(lights(&calls), 1);
        assert!(!calls.contains(&Call::ClearParticles));
        playback.seek(0.3);
        let calls = frame(&mut playback, &mut library, 0.016);
        assert!((playback.time() - 0.3).abs() < 1e-9);
        assert!(calls.contains(&Call::ClearParticles));
        // The lamp begins at 0.5.
        assert_eq!(lights(&calls), 0);
        assert_eq!(surfaces(&calls), 1);
    }

    #[test]
    fn at_its_end_it_begins_again_or_stops() {
        let (mut playback, mut library) = run();
        frame(&mut playback, &mut library, 0.0);
        // The last sparks live for half a second after the end.
        frame(&mut playback, &mut library, 1.2);
        assert!((playback.time() - 1.2).abs() < 1e-9);
        assert_eq!(playback.shown_time(), 1.0);
        frame(&mut playback, &mut library, 0.4);
        assert_eq!(playback.time(), 0.0);
        assert!(playback.playing);

        playback.looping = false;
        frame(&mut playback, &mut library, 1.3);
        let calls = frame(&mut playback, &mut library, 0.3);
        assert!(!playback.playing);
        assert_eq!(playback.time(), 1.5);
        assert_eq!(surfaces(&calls), 0);
        // It can still be looked at.
        playback.seek(0.5);
        let calls = frame(&mut playback, &mut library, 0.016);
        assert_eq!(surfaces(&calls), 1);
    }

    #[test]
    fn one_layer_alone_and_all_of_them_again() {
        let (mut playback, mut library) = run();
        frame(&mut playback, &mut library, 0.0);
        frame(&mut playback, &mut library, 0.7);
        playback.toggle_solo(1);
        let calls = frame(&mut playback, &mut library, 0.0);
        assert_eq!((surfaces(&calls), lights(&calls)), (0, 1));
        // It stays where it was.
        assert!((playback.time() - 0.7).abs() < 1e-9);
        playback.toggle_solo(1);
        let calls = frame(&mut playback, &mut library, 0.0);
        assert_eq!((surfaces(&calls), lights(&calls)), (1, 1));
        // The file itself is as it was.
        let kept = library.get(&SHOWN.into()).expect("still there");
        assert!(kept.layers.iter().all(|layer| layer.enabled));
    }

    #[test]
    fn a_changed_effect_plays_from_its_beginning_by_itself() {
        let (mut playback, mut library) = run();
        frame(&mut playback, &mut library, 0.0);
        frame(&mut playback, &mut library, 0.6);
        playback.playing = false;
        library.insert(SHOWN, "glow", effect(&GLOW.replace("1.0", "2.0")));
        frame(&mut playback, &mut library, 0.0);
        assert_eq!(playback.time(), 0.0);
        assert!(playback.playing);
        assert_eq!(playback.effect().map(|effect| effect.length), Some(2.0));
    }

    #[test]
    fn an_effect_that_is_not_there_shows_nothing() {
        let mut library = Library::empty();
        let mut playback = Playback::default();
        assert!(frame(&mut playback, &mut library, 0.016).len() <= 1);
        playback.choose(SHOWN);
        let calls = frame(&mut playback, &mut library, 0.016);
        assert_eq!(surfaces(&calls), 0);
        assert!(playback.effect().is_none());
    }

    #[test]
    fn the_blade_moves_while_it_plays_and_when_it_is_sought() {
        let text = r#"{"description": "a test", "length": 0.5,
            "points": ["blade_base", "blade_tip"], "layers": [
            {"name": "trail", "kind": "ribbon", "from": "blade_base", "to": "blade_tip",
             "trail": 0.25}]}"#;
        let mut library = Library::empty();
        library.insert(SHOWN, "trail", effect(text));
        let mut playback = Playback::default();
        playback.choose(SHOWN);
        playback.playing = false;
        playback.seek(0.2);
        let calls = frame(&mut playback, &mut library, 0.0);
        let ribbon = calls.iter().find_map(|call| match call {
            Call::Ribbon { points, .. } => Some(points.clone()),
            _ => None,
        });
        let ribbon = ribbon.expect("a trail after a seek");
        assert!(ribbon.len() > 4, "{} edges", ribbon.len());
        // The newest edge is where the blade is at that time.
        let (base, tip) = swing::Swing::of(playback.effect().expect("chosen")).blade(0.2);
        assert!(ribbon[0].a.distance(base.position) < 1e-3);
        assert!(ribbon[0].b.distance(tip.position) < 1e-3);
    }

    #[test]
    fn the_tail_is_the_longest_life() {
        assert_eq!(tail(&effect(GLOW)), 0.5);
    }
}
