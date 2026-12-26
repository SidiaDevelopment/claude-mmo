//! How long the parts of something took, for the log.

use std::time::Instant;

/// Says after each part how long it took. `MMO_LAPS=1` turns it on.
pub struct Laps {
    of: &'static str,
    begun: Instant,
    last: Instant,
    on: bool,
}

impl Laps {
    pub fn of(of: &'static str) -> Self {
        Self {
            of,
            begun: Instant::now(),
            last: Instant::now(),
            on: std::env::var_os("MMO_LAPS").is_some(),
        }
    }

    /// The part that just ended.
    pub fn done(&mut self, part: &str) {
        if self.on {
            let took = self.last.elapsed().as_secs_f32() * 1000.0;
            println!("lap {:<8} {part:<14} {took:>8.1} ms", self.of);
        }
        self.last = Instant::now();
    }

    /// Something that happened just now: how long after the beginning.
    pub fn since_start(&self, what: &str) {
        if self.on {
            let after = self.begun.elapsed().as_secs_f32() * 1000.0;
            println!("at  {:<8} {what:<14} {after:>8.1} ms", self.of);
        }
    }
}
