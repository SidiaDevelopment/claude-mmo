//! Slows down password guessing without letting the guesser lock the owner
//! out. Applies on top of the per-address limit on all requests.
//!
//! Only wrong passwords count, in two budgets:
//!
//! * per (username, address): a small one. It stops one guesser, and only at
//!   the guesser's own address.
//! * per username over all addresses: a much larger one, against guessing
//!   spread over many addresses. One address cannot use it up, because its
//!   attempts stop at the first budget. Addresses from which the account has
//!   logged in before are exempt, so even an attack that does use it up does
//!   not lock the owner out at home. (It does refuse the owner at a *new*
//!   address while it lasts; that is the price of limiting such an attack.)
//!
//! An attempt is charged when it starts and refunded unless the password was
//! wrong. Charging afterwards would let a burst of parallel guesses through.
//! A refused attempt is answered without looking at the password, so the
//! answer never tells a guesser that a guess was right.
//!
//! Clients that share an address (one household, or everybody if Docker's
//! port forwarding hides the real addresses) share the first budget too. The
//! server cannot tell them apart: there, a guesser can still get in the way
//! of an owner who is behind the same address.

use std::collections::HashMap;
use std::net::IpAddr;
use std::sync::Mutex;
use std::time::Instant;

use crate::rate_limit::{ip_key, RateLimiter};

pub struct LoginLimits {
    per_source: RateLimiter,
    per_username: RateLimiter,
    known: KnownSources,
}

/// A login attempt that has been charged and awaits its outcome. Dropping it
/// (wrong password, or the client hung up) leaves it charged.
pub struct Attempt {
    source: String,
    /// Set if the budget of the username was charged as well.
    username: Option<String>,
}

impl LoginLimits {
    /// Failures per minute (and burst) per (username, address) and per
    /// username; `max_keys` bounds each table.
    pub fn new(per_source: u32, per_username: u32, max_keys: usize) -> Self {
        Self {
            per_source: RateLimiter::per_minute(per_source, max_keys),
            per_username: RateLimiter::per_minute(per_username, max_keys),
            known: KnownSources::new(max_keys),
        }
    }

    /// Charges an attempt. `None`: refuse it without checking the password.
    pub fn begin(&self, username: &str, ip: IpAddr, now: Instant) -> Option<Attempt> {
        let username = username.to_ascii_lowercase();
        // Names contain only letters and digits, so the key is unambiguous.
        let source = format!("{username}|{}", ip_key(ip));
        if !self.per_source.allow(&source, now) {
            return None;
        }
        if self.known.contains(&source) {
            return Some(Attempt {
                source,
                username: None,
            });
        }
        if !self.per_username.allow(&username, now) {
            self.per_source.refund(&source);
            return None;
        }
        Some(Attempt {
            source,
            username: Some(username),
        })
    }

    /// The password was correct.
    pub fn succeeded(&self, attempt: Attempt, now: Instant) {
        self.refund(&attempt);
        self.known.remember(attempt.source, now);
    }

    /// The password could not be checked.
    pub fn undecided(&self, attempt: Attempt) {
        self.refund(&attempt);
    }

    fn refund(&self, attempt: &Attempt) {
        self.per_source.refund(&attempt.source);
        if let Some(username) = &attempt.username {
            self.per_username.refund(username);
        }
    }
}

/// (username, address) pairs with a successful login, and when the last one
/// was. Kept in memory only: after a restart each needs one new login.
struct KnownSources {
    max_keys: usize,
    last_login: Mutex<HashMap<String, Instant>>,
}

impl KnownSources {
    fn new(max_keys: usize) -> Self {
        Self {
            max_keys: max_keys.max(2),
            last_login: Mutex::default(),
        }
    }

    fn contains(&self, source: &str) -> bool {
        let known = self.last_login.lock().unwrap_or_else(|e| e.into_inner());
        known.contains_key(source)
    }

    fn remember(&self, source: String, now: Instant) {
        let mut known = self.last_login.lock().unwrap_or_else(|e| e.into_inner());
        if known.len() >= self.max_keys && !known.contains_key(&source) {
            // Forget the older half at once, so that this stays rare.
            let mut times: Vec<Instant> = known.values().copied().collect();
            let middle = times.len() / 2;
            let cutoff = *times.select_nth_unstable(middle).1;
            known.retain(|_, last| *last > cutoff);
        }
        known.insert(source, now);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    fn ip(n: u32) -> IpAddr {
        IpAddr::from((0x0a00_0000 + n).to_be_bytes())
    }

    /// Wrong guesses that get their password checked within `minutes` when
    /// `sources` addresses each try five times a second.
    fn guesses(limits: &LoginLimits, sources: u32, minutes: u64, t0: Instant) -> u64 {
        let mut checked = 0;
        for step in 0..minutes * 60 * 5 {
            let now = t0 + Duration::from_millis(step * 200);
            for n in 0..sources {
                checked += u64::from(limits.begin("alice", ip(n), now).is_some());
            }
        }
        checked
    }

    #[test]
    fn guessing_rates_with_the_default_limits() {
        let t0 = Instant::now();
        let hour = |sources| guesses(&LoginLimits::new(10, 100, 100_000), sources, 60, t0);
        let one = hour(1);
        assert!((600..=610).contains(&one), "one address: {one}");
        let many = hour(200);
        assert!((6_000..=6_100).contains(&many), "200 addresses: {many}");
    }

    #[test]
    fn one_address_never_uses_up_the_username() {
        let limits = LoginLimits::new(10, 100, 100_000);
        let t0 = Instant::now();
        guesses(&limits, 1, 60, t0);
        let now = t0 + Duration::from_secs(3600);
        assert!(limits.begin("alice", ip(99), now).is_some());
    }

    #[test]
    fn refused_attempts_cost_nothing_and_known_addresses_get_in() {
        let limits = LoginLimits::new(2, 3, 100);
        let t0 = Instant::now();
        let home = limits.begin("Alice", ip(1), t0).unwrap();
        limits.succeeded(home, t0);
        for n in 10..13 {
            assert!(limits.begin("alice", ip(n), t0).is_some());
        }
        // Used up: unknown addresses are refused, however often they ask.
        for _ in 0..5 {
            assert!(limits.begin("alice", ip(20), t0).is_none());
        }
        assert!(limits.begin("ALICE", ip(1), t0).is_some(), "at home");
        // One slot after 20 s; the refusals above did not use up the
        // address's own budget.
        let later = t0 + Duration::from_secs(21);
        assert!(limits.begin("alice", ip(20), later).is_some());
    }

    #[test]
    fn known_addresses_are_bounded_and_the_oldest_go_first() {
        let known = KnownSources::new(100);
        let t0 = Instant::now();
        for i in 0..1000u64 {
            known.remember(i.to_string(), t0 + Duration::from_secs(i));
            assert!(known.last_login.lock().unwrap().len() <= 100);
        }
        assert!(known.contains("999") && known.contains("960"));
        assert!(!known.contains("0"));
        // All equally old: still bounded.
        for i in 0..1000 {
            known.remember(format!("x{i}"), t0 + Duration::from_secs(5000));
            assert!(known.last_login.lock().unwrap().len() <= 100);
        }
    }
}
