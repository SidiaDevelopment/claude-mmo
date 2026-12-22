//! In-memory token buckets, one per key (client address or username).

use std::collections::HashMap;
use std::net::IpAddr;
use std::sync::Mutex;
use std::time::Instant;

/// Bound on memory: about 10 MB per limiter.
const MAX_KEYS: usize = 100_000;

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
    buckets: Mutex<Buckets>,
}

impl RateLimiter {
    pub fn per_minute(rate: u32) -> Self {
        let rate = f64::from(rate.max(1));
        Self {
            capacity: rate,
            per_second: rate / 60.0,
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
        if buckets.by_key.len() >= MAX_KEYS {
            // An attack with very many addresses. Refusing newcomers is
            // better than running out of memory or switching the limit off.
            return false;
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

    fn refilled(&self, bucket: &Bucket, now: Instant) -> f64 {
        let elapsed = now.saturating_duration_since(bucket.updated).as_secs_f64();
        (bucket.tokens + elapsed * self.per_second).min(self.capacity)
    }

    /// Forgets keys whose bucket is full again: they behave like unknown ones.
    fn sweep_if_due(&self, buckets: &mut Buckets, now: Instant) {
        let interval = if buckets.by_key.len() >= MAX_KEYS {
            1
        } else {
            60
        };
        let last = *buckets.last_sweep.get_or_insert(now);
        if now.saturating_duration_since(last).as_secs() >= interval {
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
        let limiter = RateLimiter::per_minute(6);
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
        let limiter = RateLimiter::per_minute(6);
        let t0 = Instant::now();
        for i in 0..100 {
            limiter.allow(&i.to_string(), t0);
        }
        limiter.allow("x", t0 + Duration::from_secs(120));
        assert_eq!(limiter.buckets.lock().unwrap().by_key.len(), 1);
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
