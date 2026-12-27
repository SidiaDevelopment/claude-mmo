//! Which animation a character plays, and how fast.

use engine::{AnimatedModel, Animator, PlayMode, Vec3};

/// The server reports a blow when it lands; the picture catches up a little.
const ATTACK_SPEED: f32 = 1.3;
/// How fast a character's body follows its facing.
const TURN_RATE: f32 = 14.0;

/// What the game says about a character in this frame.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Moment {
    pub dead: bool,
    /// Metres per second over the ground.
    pub speed: f32,
    /// Changes with every blow (see `Effects::swing_count`).
    pub swings: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Clip {
    Idle,
    Walk,
    Attack,
    Death,
}

impl Clip {
    pub fn name(self) -> &'static str {
        match self {
            Self::Idle => "idle",
            Self::Walk => "walk",
            Self::Attack => "attack",
            Self::Death => "death",
        }
    }
}

/// Slower than this counts as standing.
const STANDING: f32 = 0.4;

/// What one character plays.
#[derive(Debug, Clone, Copy)]
pub struct Playing {
    clip: Clip,
    swings: u32,
}

impl Playing {
    /// For a character that has just come into view: blows from before do not
    /// count.
    pub fn new(swings: u32) -> Self {
        Self {
            clip: Clip::Idle,
            swings,
        }
    }

    /// The clip to start now, if another one than before (or the same blow
    /// again). `finished`: the current clip has reached its end.
    pub fn next(&mut self, now: Moment, finished: bool) -> Option<Clip> {
        let struck = std::mem::replace(&mut self.swings, now.swings) != now.swings;
        let clip = if now.dead {
            Clip::Death
        } else if struck {
            // Also in the middle of the blow before.
            self.clip = Clip::Attack;
            return Some(Clip::Attack);
        } else if self.clip == Clip::Attack && !finished {
            Clip::Attack
        } else if now.speed > STANDING {
            Clip::Walk
        } else {
            Clip::Idle
        };
        let changed = clip != self.clip;
        self.clip = clip;
        changed.then_some(clip)
    }

    pub fn clip(&self) -> Clip {
        self.clip
    }
}

/// The animation of a body from one frame to the next.
pub struct Motion {
    animator: Animator,
    playing: Playing,
    last: Vec3,
    /// Smoothed, metres per second.
    speed: f32,
}

impl Motion {
    /// `lying`: it was dead already when it came into view.
    pub fn new(model: &AnimatedModel, at: Vec3, swings: u32, lying: bool) -> Self {
        let mut animator = model.animator();
        let mut playing = Playing::new(swings);
        animator.play(Clip::Idle.name(), PlayMode::Loop, 0.0);
        if lying {
            let dead = Moment {
                dead: true,
                speed: 0.0,
                swings,
            };
            playing.next(dead, false);
            animator.play(Clip::Death.name(), PlayMode::Once, 0.0);
            animator.seek(f32::MAX);
        } else {
            // Not everybody breathes in step.
            let phase = (at.x * 1.7 + at.z * 2.9).rem_euclid(2.5);
            animator.seek(phase);
        }
        Self {
            animator,
            playing,
            last: at,
            speed: 0.0,
        }
    }

    /// `stride`: metres per second at which the feet do not slide. Returns whether a
    /// blow began.
    pub fn advance(&mut self, stride: f32, at: Vec3, dead: bool, swings: u32, dt: f32) -> bool {
        if dt > 0.0 {
            // A jump is not running.
            let moved = (self.last.x - at.x).hypot(self.last.z - at.z);
            let speed = (moved / dt).min(12.0);
            self.speed += (speed - self.speed) * (1.0 - (-15.0 * dt).exp());
        }
        self.last = at;
        let moment = Moment {
            dead,
            speed: self.speed,
            swings,
        };
        let next = self.playing.next(moment, self.animator.finished());
        if let Some(clip) = next {
            let (mode, fade) = match clip {
                Clip::Idle | Clip::Walk => (PlayMode::Loop, 0.18),
                Clip::Attack => (PlayMode::Once, 0.06),
                Clip::Death => (PlayMode::Once, 0.1),
            };
            self.animator.play(clip.name(), mode, fade);
        }
        match self.playing.clip() {
            Clip::Walk => {
                let pace = (self.speed / stride).clamp(0.5, 1.8);
                self.animator.set_speed(pace);
            }
            Clip::Attack => self.animator.set_speed(ATTACK_SPEED),
            Clip::Idle | Clip::Death => {}
        }
        self.animator.update(dt);
        next == Some(Clip::Attack)
    }

    pub fn animator(&self) -> &Animator {
        &self.animator
    }

    pub fn clip(&self) -> Clip {
        self.playing.clip()
    }

    /// Where it was in the newest frame.
    pub fn last(&self) -> Vec3 {
        self.last
    }
}

/// Interpolates between two angles the short way round.
pub fn lerp_angle(a: f32, b: f32, t: f32) -> f32 {
    use std::f32::consts::{PI, TAU};
    a + ((b - a + PI).rem_euclid(TAU) - PI) * t
}

/// The angle of a body on its way to its facing.
pub fn turned(from: f32, facing: f32, dt: f32) -> f32 {
    lerp_angle(from, facing, 1.0 - (-TURN_RATE * dt).exp())
}

#[cfg(test)]
mod tests {
    use super::*;

    const STILL: Moment = Moment {
        dead: false,
        speed: 0.0,
        swings: 3,
    };

    #[test]
    fn walking_and_standing() {
        let mut p = Playing::new(3);
        assert_eq!(p.next(STILL, false), None, "old blows do not count");
        let walking = Moment {
            speed: 5.0,
            ..STILL
        };
        assert_eq!(p.next(walking, false), Some(Clip::Walk));
        assert_eq!(p.next(walking, false), None, "goes on");
        assert_eq!(p.next(STILL, false), Some(Clip::Idle));
    }

    #[test]
    fn a_blow_is_not_cut_short() {
        let mut p = Playing::new(3);
        let blow = Moment { swings: 4, ..STILL };
        assert_eq!(p.next(blow, false), Some(Clip::Attack));
        let running = Moment { speed: 6.0, ..blow };
        assert_eq!(p.next(blow, false), None);
        assert_eq!(p.next(running, false), None, "not even by running");
        assert_eq!(p.next(running, true), Some(Clip::Walk));
        let again = Moment { swings: 5, ..blow };
        assert_eq!(p.next(again, false), Some(Clip::Attack));
        let and_again = Moment { swings: 6, ..blow };
        assert_eq!(p.next(and_again, false), Some(Clip::Attack), "restarts");
    }

    #[test]
    fn death_wins_and_ends_with_coming_back() {
        let mut p = Playing::new(3);
        let killed = Moment {
            dead: true,
            swings: 4,
            speed: 2.0,
        };
        assert_eq!(p.next(killed, false), Some(Clip::Death));
        assert_eq!(p.next(killed, true), None, "stays down");
        let back = Moment { swings: 4, ..STILL };
        assert_eq!(p.next(back, true), Some(Clip::Idle));
    }
}
