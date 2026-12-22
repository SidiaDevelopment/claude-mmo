//! How many pictures per second are drawn.

/// Long enough to be readable, short enough to notice a change.
const PERIOD: f64 = 0.5;

/// Counts frames and renews the result once per period.
#[derive(Default)]
pub struct FpsCounter {
    /// Start of the period that is being counted.
    since: Option<f64>,
    frames: u32,
    average: Option<u32>,
}

impl FpsCounter {
    /// Call once per frame.
    pub fn frame(&mut self, now: f64) {
        let since = *self.since.get_or_insert(now);
        let time = now - since;
        if time >= PERIOD {
            // The frame that ends the period is the first of the next one.
            self.average = Some((f64::from(self.frames) / time).round() as u32);
            self.since = Some(now);
            self.frames = 0;
        }
        self.frames += 1;
    }

    /// `None` until the first period is over.
    pub fn average(&self) -> Option<u32> {
        self.average
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
        assert_eq!(fps.average(), Some(60));
        // One frame takes a second.
        fps.frame(64.0 / 60.0 + 1.0);
        assert!(fps.average().unwrap() < 10);
    }
}
