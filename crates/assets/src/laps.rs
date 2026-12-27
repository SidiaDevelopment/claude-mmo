//! How long the parts of something took, for the log.

use std::cell::RefCell;
use std::sync::OnceLock;
use std::time::{Duration, Instant};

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

/// Frames that take longer are listed with what was done in them: `MMO_FRAMES=30` for all
/// above 30 ms.
fn longest() -> Option<f32> {
    static LONGEST: OnceLock<Option<f32>> = OnceLock::new();
    *LONGEST.get_or_init(|| std::env::var("MMO_FRAMES").ok()?.parse().ok())
}

thread_local! {
    /// What was done in this frame on this thread, and how long it took.
    static DONE: RefCell<Vec<(&'static str, Duration)>> = const { RefCell::new(Vec::new()) };
}

/// Does something, and notes for [`Frames`] how long it took.
pub fn timed<T>(what: &'static str, work: impl FnOnce() -> T) -> T {
    if longest().is_none() {
        return work();
    }
    let start = Instant::now();
    let made = work();
    let took = start.elapsed();
    DONE.with_borrow_mut(
        |done| match done.iter_mut().find(|(name, _)| *name == what) {
            Some((_, sum)) => *sum += took,
            None => done.push((what, took)),
        },
    );
    made
}

/// Lists the frames of a window that took long.
#[derive(Default)]
pub struct Frames {
    last: Option<Instant>,
    count: u32,
}

impl Frames {
    /// Call at the beginning of every frame. `rest`: what else is known of the frame before.
    pub fn next(&mut self, rest: &[(&'static str, Duration)]) {
        let Some(longest) = longest() else {
            return;
        };
        let now = Instant::now();
        let done = DONE.take();
        self.count += 1;
        let Some(last) = self.last.replace(now) else {
            return;
        };
        let ms = |took: Duration| took.as_secs_f32() * 1000.0;
        let took = ms(now - last);
        if took < longest {
            return;
        }
        let parts = done.iter().chain(rest).filter(|(_, took)| ms(*took) >= 0.5);
        let parts: Vec<String> = parts
            .map(|(what, took)| format!("{what} {:.1}", ms(*took)))
            .collect();
        println!(
            "frame {}: {took:.1} ms = {}",
            self.count - 1,
            parts.join(", ")
        );
    }
}
