//! Smooth movement of other entities.
//!
//! Their positions arrive 20 times per second, unevenly and with gaps. They
//! are drawn [`DELAY`] seconds in the past, so that there usually is a known
//! position on both sides of the moment being drawn.

use std::collections::VecDeque;

use engine::Vec3;
use protocol::TICK_DT;

use super::is_newer;

/// How far in the past other entities are drawn, in seconds.
pub const DELAY: f64 = 0.1;

/// The server repeats an entity every tick while it moves. A longer silence
/// than this many ticks (allowing for lost datagrams) means it stood still.
const MAX_GAP_TICKS: u32 = 5;
/// Movement between two updates longer than this (metres) is a teleport.
const TELEPORT_DISTANCE: f32 = 6.0;
const MAX_SAMPLES: usize = 32;

/// Estimates which server tick is "now", from when movement updates arrive.
#[derive(Debug, Default)]
pub struct ServerClock {
    /// Local time minus server time of the fastest recent updates.
    offset: Option<f64>,
}

impl ServerClock {
    /// An update of `tick` arrived at local time `now` (seconds).
    pub fn observe(&mut self, tick: u32, now: f64) {
        let sample = now - tick_time(tick);
        self.offset = Some(match self.offset {
            // Follow a faster packet quickly and slower ones reluctantly, so
            // that jitter does not shake the clock.
            Some(offset) if (sample - offset).abs() < 1.0 => {
                let rate = if sample < offset { 0.3 } else { 0.02 };
                offset + (sample - offset) * rate
            }
            _ => sample,
        });
    }

    /// Whether any update has arrived yet.
    pub fn is_known(&self) -> bool {
        self.offset.is_some()
    }

    /// The server time to draw other entities at.
    pub fn draw_time(&self, now: f64) -> f64 {
        self.offset.map_or(0.0, |offset| now - offset - DELAY)
    }
}

fn tick_time(tick: u32) -> f64 {
    f64::from(tick) * f64::from(TICK_DT)
}

#[derive(Debug, Clone, Copy)]
struct Sample {
    tick: u32,
    position: Vec3,
    yaw: f32,
}

/// Recent positions of one entity.
#[derive(Debug)]
pub struct Track {
    /// Where it is before the first sample: known from `Spawn`, which does
    /// not say at which tick.
    start: (Vec3, f32),
    /// Oldest first, ticks strictly increasing.
    samples: VecDeque<Sample>,
}

impl Track {
    pub fn new(position: Vec3, yaw: f32) -> Self {
        Self {
            start: (position, yaw),
            samples: VecDeque::new(),
        }
    }

    /// Adds a position from a movement update. Returns false and changes
    /// nothing if it is stale: not newer than the last one applied.
    pub fn push(&mut self, tick: u32, position: Vec3, yaw: f32) -> bool {
        if !position.is_finite() || !yaw.is_finite() {
            return false;
        }
        let last = self.samples.back().copied();
        if last.is_some_and(|last| !is_newer(tick, last.tick)) {
            return false;
        }
        let (old_position, old_yaw) = self.newest();
        let stood_still = last.is_none_or(|last| tick.wrapping_sub(last.tick) > MAX_GAP_TICKS);
        let teleported = old_position.distance(position) > TELEPORT_DISTANCE;
        if teleported {
            self.samples.clear();
            self.start = (position, yaw);
        } else if stood_still {
            // It only started to move now. Without this it would be drawn as
            // if it had been under way since the last sample.
            self.samples.push_back(Sample {
                tick: tick.wrapping_sub(1),
                position: old_position,
                yaw: old_yaw,
            });
        }
        self.samples.push_back(Sample {
            tick,
            position,
            yaw,
        });
        while self.samples.len() > MAX_SAMPLES {
            self.samples.pop_front();
        }
        true
    }

    /// Jumps there now (respawn). Older movement updates stay stale.
    pub fn teleport(&mut self, position: Vec3) {
        let yaw = self.newest().1;
        self.start = (position, yaw);
        if let Some(last) = self.samples.pop_back() {
            self.samples.clear();
            self.samples.push_back(Sample { position, ..last });
        }
    }

    /// The last known position and facing, not delayed.
    pub fn newest(&self) -> (Vec3, f32) {
        self.samples
            .back()
            .map_or(self.start, |s| (s.position, s.yaw))
    }

    /// Position and facing at a server time (see [`ServerClock::draw_time`]).
    pub fn at(&self, time: f64) -> (Vec3, f32) {
        let after = self.samples.iter().position(|s| tick_time(s.tick) > time);
        match after {
            None => self.newest(),
            Some(0) => {
                let first = self.samples[0];
                (first.position, first.yaw)
            }
            Some(i) => {
                let (a, b) = (self.samples[i - 1], self.samples[i]);
                let (from, to) = (tick_time(a.tick), tick_time(b.tick));
                let t = ((time - from) / (to - from)).clamp(0.0, 1.0) as f32;
                (a.position.lerp(b.position, t), lerp_angle(a.yaw, b.yaw, t))
            }
        }
    }
}

/// Interpolates between two angles the short way round.
pub fn lerp_angle(a: f32, b: f32, t: f32) -> f32 {
    use std::f32::consts::{PI, TAU};
    a + ((b - a + PI).rem_euclid(TAU) - PI) * t
}

#[cfg(test)]
mod tests {
    use super::*;

    fn x(x: f32) -> Vec3 {
        Vec3::new(x, 0.0, 0.0)
    }

    fn moving() -> Track {
        let mut track = Track::new(x(0.0), 0.0);
        for tick in 100..110u32 {
            assert!(track.push(tick, x((tick - 99) as f32 * 0.3), 1.0));
        }
        track
    }

    #[test]
    fn draws_between_two_updates() {
        let (p, _) = moving().at(tick_time(104) + 0.025);
        assert!((p.x - 5.5 * 0.3).abs() < 1e-3, "{p}");
    }

    #[test]
    fn stale_and_repeated_updates_are_ignored() {
        let mut track = moving();
        assert!(!track.push(109, x(-5.0), 0.0));
        assert!(!track.push(101, x(-5.0), 0.0));
        assert!(!track.push(120, x(f32::NAN), 0.0));
        assert!((track.newest().0.x - 3.0).abs() < 1e-5);
        assert!(track.push(110, x(3.3), 0.0));
    }

    #[test]
    fn a_lost_update_is_bridged() {
        let mut track = Track::new(x(0.0), 0.0);
        track.push(10, x(0.3), 0.0);
        track.push(13, x(1.2), 0.0);
        let (p, _) = track.at(tick_time(11));
        assert!((p.x - 0.6).abs() < 1e-3, "{p}");
    }

    #[test]
    fn starting_after_standing_still_does_not_jump() {
        let mut track = moving();
        track.push(500, x(3.3), 1.0);
        let (before, _) = track.at(tick_time(490));
        assert!((before.x - 3.0).abs() < 1e-3, "still standing: {before}");
        let (half, _) = track.at(tick_time(499) + 0.025);
        assert!((half.x - 3.15).abs() < 1e-3, "{half}");

        let mut fresh = Track::new(x(1.0), 0.0);
        fresh.push(50, x(1.3), 0.0);
        assert_eq!(fresh.at(tick_time(20)).0, x(1.0));
    }

    #[test]
    fn stops_at_the_last_known_position() {
        assert_eq!(moving().at(tick_time(200)).0, moving().newest().0);
    }

    #[test]
    fn far_jumps_are_not_drawn_as_sliding() {
        let mut track = moving();
        track.push(110, x(40.0), 0.0);
        assert_eq!(track.at(tick_time(109) + 0.025).0, x(40.0));

        let mut track = moving();
        track.teleport(x(-20.0));
        assert_eq!(track.at(tick_time(105)).0, x(-20.0));
        assert!(!track.push(109, x(3.0), 0.0), "from before the teleport");
    }

    #[test]
    fn angles_take_the_short_way() {
        let a = lerp_angle(3.0, -3.0, 0.5);
        assert!((a.sin()).abs() < 0.01 && a.cos() < 0.0, "{a}");
        assert!((lerp_angle(0.0, 1.0, 0.25) - 0.25).abs() < 1e-6);
    }

    #[test]
    fn clock_ignores_jitter_and_draws_in_the_past() {
        let mut clock = ServerClock::default();
        for tick in 0..400u32 {
            let jitter = f64::from(tick % 5) * 0.004;
            clock.observe(tick, 1000.0 + tick_time(tick) + 0.05 + jitter);
        }
        let now = 1000.0 + tick_time(400) + 0.05;
        let behind = tick_time(400) - clock.draw_time(now);
        assert!((DELAY - 0.002..DELAY + 0.02).contains(&behind), "{behind}");
    }

    #[test]
    fn clock_recovers_from_a_server_restart() {
        let mut clock = ServerClock::default();
        clock.observe(50_000, 10.0);
        clock.observe(3, 11.0);
        assert!((clock.draw_time(11.0) - (tick_time(3) - DELAY)).abs() < 1e-6);
    }
}
