//! How many pictures per second are drawn, and how many may be.

use std::time::Duration;

/// Long enough to be readable, short enough to notice a change.
const PERIOD: f64 = 0.5;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FrameLimit {
    /// One of the numbers in [`FrameLimit::ALL`].
    Fps(u32),
    Unlimited,
}

impl FrameLimit {
    pub const ALL: [Self; 7] = [
        Self::Fps(30),
        Self::Fps(60),
        Self::Fps(120),
        Self::Fps(144),
        Self::Fps(240),
        Self::Fps(500),
        Self::Unlimited,
    ];

    /// The number on offer that is nearest to this one.
    pub fn nearest(fps: f32) -> Self {
        let distance = |limit: &Self| match limit {
            Self::Fps(n) => (*n as f32 - fps).abs(),
            Self::Unlimited => f32::INFINITY,
        };
        Self::ALL
            .into_iter()
            .min_by(|a, b| distance(a).total_cmp(&distance(b)))
            .unwrap_or_default()
    }

    /// Shortest time between two frames. The engine never goes below 1 ms, so
    /// "unlimited" means 1000 frames per second.
    pub fn interval(self) -> Duration {
        match self {
            Self::Fps(fps) => Duration::from_secs(1) / fps.max(1),
            Self::Unlimited => Duration::ZERO,
        }
    }
}

impl Default for FrameLimit {
    fn default() -> Self {
        Self::Fps(500)
    }
}

impl std::fmt::Display for FrameLimit {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        match self {
            Self::Fps(fps) => write!(f, "{fps}"),
            Self::Unlimited => f.write_str("Unlimited"),
        }
    }
}

/// Counts frames and renews the result once per period.
#[derive(Default)]
pub struct FpsCounter {
    /// Start of the period that is being counted.
    since: Option<f64>,
    frames: u32,
    average: Option<f64>,
}

impl FpsCounter {
    /// Call once per frame.
    pub fn frame(&mut self, now: f64) {
        let since = *self.since.get_or_insert(now);
        let time = now - since;
        if time >= PERIOD {
            // The frame that ends the period is the first of the next one.
            self.average = Some(f64::from(self.frames) / time);
            self.since = Some(now);
            self.frames = 0;
        }
        self.frames += 1;
    }

    /// Frames per second. `None` until the first period is over.
    pub fn average(&self) -> Option<f64> {
        self.average
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn limits_become_frame_times() {
        let millis = |limit: FrameLimit| limit.interval().as_secs_f64() * 1000.0;
        let expected = [33.333, 16.667, 8.333, 6.944, 4.167, 2.0, 0.0];
        for (limit, expected) in FrameLimit::ALL.into_iter().zip(expected) {
            assert!((millis(limit) - expected).abs() < 0.001, "{limit}");
        }
        assert_eq!(FrameLimit::nearest(100.0), FrameLimit::Fps(120));
        assert_eq!(FrameLimit::nearest(9999.0), FrameLimit::Fps(500));
    }

    #[test]
    fn it_is_the_average_of_half_a_second() {
        let mut fps = FpsCounter::default();
        for i in 0..30 {
            fps.frame(f64::from(i) / 60.0);
        }
        assert_eq!(fps.average(), None);
        for i in 30..=64 {
            fps.frame(f64::from(i) / 60.0);
        }
        assert!((fps.average().unwrap() - 60.0).abs() < 1.0);
        // One frame takes a second.
        fps.frame(64.0 / 60.0 + 1.0);
        assert!(fps.average().unwrap() < 10.0);
    }
}
