//! In-memory token buckets, one per key (such as a client address).

use std::collections::HashMap;
use std::net::IpAddr;
use std::sync::Mutex;
use std::time::Instant;

struct Bucket {
    tokens: f64,
    updated: Instant,
}

struct Buckets {
    by_key: HashMap<String, Bucket>,
    last_sweep: Option<Instant>,
}

/// Allows `rate` requests per minute per key, all of which may come at once.
pub struct RateLimiter {
    capacity: f64,
    per_second: f64,
    max_keys: usize,
    buckets: Mutex<Buckets>,
}

impl RateLimiter {
    /// Remembers at most `max_keys` keys.
    pub fn per_minute(rate: u32, max_keys: usize) -> Self {
        let rate = f64::from(rate.max(1));
        Self {
            capacity: rate,
            per_second: rate / 60.0,
            max_keys: max_keys.max(2),
            buckets: Mutex::new(Buckets {
                by_key: HashMap::new(),
                last_sweep: None,
            }),
        }
    }

    pub fn allow(&self, key: &str, now: Instant) -> bool {
        let mut buckets = self.buckets.lock().unwrap_or_else(|e| e.into_inner());
        self.sweep_if_due(&mut buckets, now);
        if let Some(bucket) = buckets.by_key.get_mut(key) {
            bucket.tokens = self.refilled(bucket, now);
            bucket.updated = now;
            if bucket.tokens < 1.0 {
                return false;
            }
            bucket.tokens -= 1.0;
            return true;
        }
        if buckets.by_key.len() >= self.max_keys {
            self.make_room(&mut buckets, now);
        }
        buckets.by_key.insert(
            key.to_owned(),
            Bucket {
                tokens: self.capacity - 1.0,
                updated: now,
            },
        );
        true
    }

    /// Takes back one `allow`.
    pub fn refund(&self, key: &str) {
        let mut buckets = self.buckets.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(bucket) = buckets.by_key.get_mut(key) {
            bucket.tokens = (bucket.tokens + 1.0).min(self.capacity);
        }
    }

    /// Somebody is inventing keys. Refusing new ones would let them lock
    /// everybody out, so forget the half with the most tokens left: that
    /// forgives the least, and keys being limited right now stay limited.
    /// Emptying half the table at once keeps the cost per request small.
    fn make_room(&self, buckets: &mut Buckets, now: Instant) {
        let mut by_tokens: Vec<(f64, String)> = buckets
            .by_key
            .iter()
            .map(|(key, bucket)| (self.refilled(bucket, now), key.clone()))
            .collect();
        let keep = self.max_keys / 2;
        by_tokens.select_nth_unstable_by(keep, |a, b| a.0.total_cmp(&b.0));
        for (_, key) in by_tokens.drain(keep..) {
            buckets.by_key.remove(&key);
        }
    }

    fn refilled(&self, bucket: &Bucket, now: Instant) -> f64 {
        let elapsed = now.saturating_duration_since(bucket.updated).as_secs_f64();
        (bucket.tokens + elapsed * self.per_second).min(self.capacity)
    }

    /// Forgets keys whose bucket is full again: they behave like unknown ones.
    fn sweep_if_due(&self, buckets: &mut Buckets, now: Instant) {
        let last = *buckets.last_sweep.get_or_insert(now);
        if now.saturating_duration_since(last).as_secs() >= 60 {
            buckets.last_sweep = Some(now);
            buckets
                .by_key
                .retain(|_, b| self.refilled(b, now) < self.capacity);
        }
    }
}

/// One IPv6 customer usually controls a whole /64, so that is the unit.
pub fn ip_key(ip: IpAddr) -> String {
    match ip.to_canonical() {
        IpAddr::V4(v4) => v4.to_string(),
        IpAddr::V6(v6) => {
            let [a, b, c, d, ..] = v6.segments();
            format!("{a:x}:{b:x}:{c:x}:{d:x}::/64")
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn burst_then_steady_rate_per_key() {
        let limiter = RateLimiter::per_minute(6, 1000);
        let t0 = Instant::now();
        assert!((0..6).all(|_| limiter.allow("a", t0)));
        assert!(!limiter.allow("a", t0));
        assert!(limiter.allow("b", t0), "keys are independent");
        assert!(!limiter.allow("a", t0 + Duration::from_secs(9)));
        assert!(limiter.allow("a", t0 + Duration::from_secs(11)));
        assert!(!limiter.allow("a", t0 + Duration::from_secs(11)));
    }

    #[test]
    fn idle_keys_are_forgotten() {
        let limiter = RateLimiter::per_minute(6, 1000);
        let t0 = Instant::now();
        for i in 0..100 {
            limiter.allow(&i.to_string(), t0);
        }
        limiter.allow("x", t0 + Duration::from_secs(120));
        assert_eq!(limiter.buckets.lock().unwrap().by_key.len(), 1);
    }

    #[test]
    fn invented_keys_neither_fill_memory_nor_lock_out_nor_reset_a_limit() {
        let limiter = RateLimiter::per_minute(5, 1000);
        let t0 = Instant::now();
        assert_eq!((0..9).filter(|_| limiter.allow("guessed", t0)).count(), 5);
        for i in 0..20_000 {
            assert!(limiter.allow(&format!("invented{i}"), t0));
            assert!(limiter.buckets.lock().unwrap().by_key.len() <= 1000);
        }
        assert!(!limiter.allow("guessed", t0));
    }

    #[test]
    fn refund_restores_one_request() {
        let limiter = RateLimiter::per_minute(2, 10);
        let t0 = Instant::now();
        assert!(limiter.allow("a", t0) && limiter.allow("a", t0));
        limiter.refund("a");
        limiter.refund("unknown");
        assert!(limiter.allow("a", t0));
        assert!(!limiter.allow("a", t0));
    }

    #[test]
    fn ipv6_is_grouped_by_network() {
        assert_eq!(
            ip_key("2001:db8:1:2::1".parse().unwrap()),
            ip_key("2001:db8:1:2:ffff::9".parse().unwrap())
        );
        assert_ne!(
            ip_key("2001:db8:1:2::1".parse().unwrap()),
            ip_key("2001:db8:1:3::1".parse().unwrap())
        );
        assert_eq!(ip_key("::ffff:10.0.0.1".parse().unwrap()), "10.0.0.1");
    }
}
