//! Which animation a character plays. Only the decision; playing it is up to
//! the engine's `Animator`.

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
