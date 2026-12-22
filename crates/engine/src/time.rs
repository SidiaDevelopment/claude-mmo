use std::time::Duration;

/// Turns irregular frame times into a whole number of fixed simulation steps.
///
/// The engine owns one and drives [`App::fixed_update`](crate::App::fixed_update)
/// with it; it is public because it is also useful on its own.
#[derive(Debug, Clone)]
pub struct FixedTimestep {
    step: Duration,
    accumulator: Duration,
    max_steps: u32,
}

impl FixedTimestep {
    /// `max_steps` limits how many steps one frame may catch up. Time beyond
    /// that is discarded, so a long stall (debugger, laptop sleep) does not
    /// cause a burst of hundreds of steps.
    ///
    /// # Panics
    /// If `hz` is not a positive finite number or `max_steps` is 0.
    pub fn new(hz: f64, max_steps: u32) -> Self {
        assert!(hz.is_finite() && hz > 0.0, "fixed_hz must be positive");
        assert!(max_steps > 0, "max_steps must be at least 1");
        Self {
            step: Duration::from_secs_f64(1.0 / hz),
            accumulator: Duration::ZERO,
            max_steps,
        }
    }

    /// Adds elapsed time and returns how many steps to run now.
    pub fn advance(&mut self, elapsed: Duration) -> u32 {
        self.accumulator = self.accumulator.saturating_add(elapsed);
        let mut steps = 0;
        while self.accumulator >= self.step && steps < self.max_steps {
            self.accumulator -= self.step;
            steps += 1;
        }
        if self.accumulator >= self.step {
            // Drop whole missed steps but keep the phase, so `alpha` stays valid.
            let rest = self.accumulator.as_nanos() % self.step.as_nanos().max(1);
            self.accumulator = Duration::from_nanos(rest as u64);
        }
        steps
    }

    /// How far the present is between the last step (0.0) and the next (1.0).
    /// Always in `0.0..1.0`.
    pub fn alpha(&self) -> f32 {
        let alpha = self.accumulator.as_secs_f64() / self.step.as_secs_f64();
        // Rounding to f32 could otherwise yield exactly 1.0.
        (alpha as f32).min(1.0 - f32::EPSILON)
    }

    pub fn step(&self) -> Duration {
        self.step
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ms(v: u64) -> Duration {
        Duration::from_millis(v)
    }

    #[test]
    fn accumulates_partial_frames() {
        let mut t = FixedTimestep::new(20.0, 5);
        assert_eq!(t.advance(ms(20)), 0);
        assert!((t.alpha() - 0.4).abs() < 1e-5);
        assert_eq!(t.advance(ms(20)), 0);
        assert_eq!(t.advance(ms(20)), 1);
        assert!((t.alpha() - 0.2).abs() < 1e-5);
        assert_eq!(t.advance(ms(100)), 2);
        assert!((t.alpha() - 0.2).abs() < 1e-5);
    }

    #[test]
    fn step_count_matches_real_time_at_an_uneven_frame_rate() {
        let mut t = FixedTimestep::new(20.0, 5);
        let steps: u32 = (0..1440)
            .map(|_| t.advance(Duration::from_nanos(6_944_444)))
            .sum();
        assert!((199..=200).contains(&steps), "10 s at 20 Hz, got {steps}");
    }

    #[test]
    fn long_stall_is_capped_and_then_recovers() {
        let mut t = FixedTimestep::new(20.0, 5);
        assert_eq!(t.advance(Duration::from_secs(3600) + ms(10)), 5);
        assert!((0.0..1.0).contains(&t.alpha()));
        assert!((t.alpha() - 0.2).abs() < 1e-4, "phase is kept");
        assert_eq!(t.advance(ms(16)), 0, "no backlog left after a stall");
        assert_eq!(t.advance(ms(50)), 1);
        assert_eq!(t.advance(Duration::MAX), 5);
        assert!((0.0..1.0).contains(&t.alpha()));
    }

    #[test]
    fn alpha_never_reaches_one() {
        let mut t = FixedTimestep::new(20.0, 5);
        t.advance(Duration::from_nanos(49_999_999));
        assert!(t.alpha() < 1.0);
    }
}
