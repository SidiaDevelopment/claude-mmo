//! Keeps movement inputs of the previous map away from the new one.
//!
//! Input numbers start again with every `EnteredWorld`. Datagrams the client
//! sent before it has read that message still carry the old, higher numbers.
//! If the core took one of them for new, it would ignore the real inputs
//! until their numbers have caught up, and the player would stand still.

use std::time::{Duration, Instant};

/// How long old datagrams may still arrive after `EnteredWorld` was sent.
const WINDOW: Duration = Duration::from_secs(1);
/// New inputs cannot get this far within the window (20 per second).
const REACH: u32 = 40;

#[derive(Default)]
pub struct InputGate {
    /// Highest number seen since the last `EnteredWorld`.
    highest: u32,
    /// Numbers from here on are old, until then.
    closed: Option<(u32, Instant)>,
}

impl InputGate {
    /// The client has been sent an `EnteredWorld` with this first number.
    pub fn restart(&mut self, next_input_seq: u32, now: Instant) {
        let old = std::mem::replace(&mut self.highest, 0);
        let jumped_back = old > next_input_seq.saturating_add(REACH);
        self.closed = jumped_back.then(|| (old - REACH / 2, now + WINDOW));
    }

    /// Whether inputs up to this number belong to the current map.
    pub fn admits(&mut self, newest_seq: u32, now: Instant) -> bool {
        match self.closed {
            Some((from, until)) if now < until => {
                if newest_seq >= from {
                    return false;
                }
            }
            _ => self.closed = None,
        }
        self.highest = self.highest.max(newest_seq);
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn old_numbers_are_refused_for_a_while() {
        let t0 = Instant::now();
        let mut gate = InputGate::default();
        gate.restart(1, t0);
        assert!((1..=113).all(|seq| gate.admits(seq, t0)));
        gate.restart(1, t0);
        assert!(!gate.admits(114, t0) && !gate.admits(112, t0));
        // The new inputs pass, in spite of the old ones between them.
        for step in 1..=60 {
            let now = t0 + Duration::from_millis(50) * step;
            assert!(gate.admits(step, now), "{step}");
        }
        assert!(gate.admits(114, t0 + Duration::from_secs(4)));
    }

    #[test]
    fn continued_numbers_are_not_refused() {
        let t0 = Instant::now();
        let mut gate = InputGate::default();
        assert!(gate.admits(500, t0));
        gate.restart(501, t0);
        assert!(gate.admits(501, t0));
        gate.restart(1, t0);
        assert!(!gate.admits(502, t0) && gate.admits(1, t0));
        // After a very short visit the two cannot be told apart.
        gate.restart(1, t0);
        assert!(gate.admits(2, t0));
    }
}
