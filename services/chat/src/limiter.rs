//! At most 5 messages in any 5 seconds per character.

use std::collections::{HashMap, VecDeque};
use std::time::{Duration, Instant};

use uuid::Uuid;

const MESSAGES: usize = 5;
const WINDOW: Duration = Duration::from_secs(5);
/// Above this many entries, those of silent characters are removed.
const TIDY_ABOVE: usize = 1024;

/// Kept by character and not by session, so that leaving and entering the
/// world does not reset it.
#[derive(Default)]
pub struct Limiter {
    sent: HashMap<Uuid, VecDeque<Instant>>,
}

impl Limiter {
    /// Counts a message at `now`, or returns false if it is one too many.
    /// Refused messages do not count.
    pub fn allow(&mut self, character: Uuid, now: Instant) -> bool {
        let recent = |at: &Instant| now.duration_since(*at) < WINDOW;
        if self.sent.len() > TIDY_ABOVE {
            self.sent.retain(|_, sent| sent.back().is_some_and(recent));
        }
        let sent = self.sent.entry(character).or_default();
        while sent.front().is_some_and(|at| !recent(at)) {
            sent.pop_front();
        }
        if sent.len() >= MESSAGES {
            return false;
        }
        sent.push_back(now);
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn five_in_any_five_seconds() {
        let (mut limiter, id, start) = (Limiter::default(), Uuid::new_v4(), Instant::now());
        let mut at = |ms| limiter.allow(id, start + Duration::from_millis(ms));
        assert!([0, 1000, 2000, 3000, 4000]
            .map(&mut at)
            .iter()
            .all(|ok| *ok));
        assert!(!at(4900));
        assert!(at(5000), "the first one is 5 s old");
        assert!(!at(5999));
        assert!(at(6000));
        assert!(limiter.allow(Uuid::new_v4(), start + Duration::from_secs(6)));
    }

    #[test]
    fn forgets_silent_characters() {
        let (mut limiter, start) = (Limiter::default(), Instant::now());
        for _ in 0..=TIDY_ABOVE {
            limiter.allow(Uuid::new_v4(), start);
        }
        limiter.allow(Uuid::new_v4(), start + WINDOW);
        assert_eq!(limiter.sent.len(), 1);
    }
}
