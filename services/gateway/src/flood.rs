//! Per-client message rate limits.

use std::time::Instant;

struct Bucket {
    tokens: f64,
    capacity: f64,
    per_second: f64,
    updated: Instant,
}

impl Bucket {
    fn new(per_second: f64, capacity: f64, now: Instant) -> Self {
        Self {
            tokens: capacity,
            capacity,
            per_second,
            updated: now,
        }
    }

    fn take(&mut self, now: Instant) -> bool {
        let elapsed = now.saturating_duration_since(self.updated).as_secs_f64();
        self.tokens = (self.tokens + elapsed * self.per_second).min(self.capacity);
        self.updated = now;
        if self.tokens < 1.0 {
            return false;
        }
        self.tokens -= 1.0;
        true
    }
}

#[derive(Debug, PartialEq, Eq)]
pub enum Verdict {
    Accept,
    /// Over the limit: ignore this message.
    Ignore,
    /// Over the limit for too long: disconnect the client.
    Kick,
}

/// Accepts messages up to a rate. Excess messages are ignored; a second
/// bucket measures how many there are, so that a hiccup is forgiven and
/// sustained flooding is not.
pub struct FloodGuard {
    allowed: Bucket,
    excess: Bucket,
}

impl FloodGuard {
    pub fn new(per_second: u32, burst: u32, now: Instant) -> Self {
        let (rate, burst) = (f64::from(per_second), f64::from(burst));
        Self {
            allowed: Bucket::new(rate, burst, now),
            excess: Bucket::new(rate / 2.0, burst * 2.0, now),
        }
    }

    pub fn check(&mut self, now: Instant) -> Verdict {
        if self.allowed.take(now) {
            Verdict::Accept
        } else if self.excess.take(now) {
            Verdict::Ignore
        } else {
            Verdict::Kick
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    /// Sends `rate` messages per second for `secs`; returns (accepted, kicked).
    fn run(rate: u32, secs: u32) -> (u32, bool) {
        let t0 = Instant::now();
        let mut guard = FloodGuard::new(30, 60, t0);
        let mut accepted = 0;
        for i in 0..rate * secs {
            match guard.check(t0 + Duration::from_secs_f64(f64::from(i) / f64::from(rate))) {
                Verdict::Accept => accepted += 1,
                Verdict::Ignore => {}
                Verdict::Kick => return (accepted, true),
            }
        }
        (accepted, false)
    }

    #[test]
    fn normal_rate_is_never_limited() {
        assert_eq!(run(30, 600), (18_000, false));
    }

    #[test]
    fn slight_excess_is_trimmed_but_tolerated() {
        let (accepted, kicked) = run(40, 60);
        assert!(!kicked);
        assert!((1850..=1870).contains(&accepted), "{accepted}");
    }

    #[test]
    fn flooding_is_kicked_quickly() {
        let (accepted, kicked) = run(1000, 10);
        assert!(kicked);
        assert!(accepted <= 66, "{accepted}");
    }

    #[test]
    fn burst_is_accepted_and_a_bigger_one_is_trimmed() {
        let t0 = Instant::now();
        let mut guard = FloodGuard::new(30, 60, t0);
        assert!((0..60).all(|_| guard.check(t0) == Verdict::Accept));
        assert!((0..120).all(|_| guard.check(t0) == Verdict::Ignore));
        assert_eq!(guard.check(t0), Verdict::Kick);
    }
}
