//! Which weather there is on a map at a time of the server's clock. A pure
//! function of the two: nothing is sent, and everybody sees the same clouds, the
//! same rain and every flash at the same moment. Knows neither engine nor network.
//!
//! Time is cut into fronts of about [`FRONT`] seconds, each with its own state,
//! and into short slots with at most one strike of lightning.

use super::{lerp, Numbers, State, BLEND};

/// Seconds from one front to the next, and how much earlier or later each can
/// begin: they last from 5 to 20 minutes.
const FRONT: f64 = 750.0;
const EARLIER_OR_LATER: f64 = 225.0;

/// How often each state is chosen, out of the sum.
const SHARES: [(State, u32); 7] = [
    (State::Clear, 26),
    (State::Fair, 34),
    (State::Overcast, 14),
    (State::Rain, 10),
    (State::HeavyRain, 5),
    (State::Thunderstorm, 6),
    (State::Mist, 5),
];

/// Seconds until everything is wet in heavy rain, and until it is dry again.
const WETTING: f64 = 60.0;
const DRYING: f64 = 300.0;
/// So far back it no longer matters how wet it was.
const REMEMBERED: f64 = 420.0;
const STEP: f64 = 10.0;

/// Seconds in which there is at most one strike, and how late in them it can
/// begin: the flickers of two never come together.
const SLOT: f64 = 5.0;
const LATEST: f64 = 3.4;
/// Seconds that a flash lasts.
pub const FLASH: f64 = 1.4;
/// Seconds that thunder needs for a kilometre.
const SOUND: f64 = 3.0;
/// Metres from the middle of the map: never in the town.
const NEAREST: f32 = 380.0;
const FARTHEST: f32 = 3600.0;

/// One weather after another on one map.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Schedule {
    seed: u64,
}

/// A stretch of one state. It blends into it during the first [`BLEND`] seconds.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Front {
    pub state: State,
    pub begins: f64,
    pub ends: f64,
}

/// A lightning strike.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Strike {
    /// In seconds, on the clock of whoever asks.
    pub time: f64,
    /// Metres from the middle of the map, along X and Z.
    pub place: [f32; 2],
    /// Decides how it flickers and what the bolt looks like.
    pub seed: u32,
    pub has_bolt: bool,
}

impl Schedule {
    pub fn of(map: &str) -> Self {
        // FNV; a hasher of the standard library may change.
        let seed = map.bytes().fold(0xcbf2_9ce4_8422_2325, |hash: u64, byte| {
            (hash ^ u64::from(byte)).wrapping_mul(0x0100_0000_01b3)
        });
        Self { seed }
    }

    /// From 0 to 1; always the same for the same numbers.
    fn random(&self, kind: u64, number: i64) -> f64 {
        let mut x = self.seed ^ kind.wrapping_mul(0x9e37_79b9_7f4a_7c15);
        x = x.wrapping_add((number as u64).wrapping_mul(0xd1b5_4a32_d192_ed03));
        for factor in [0xbf58_476d_1ce4_e5b9, 0x94d0_49bb_1331_11eb] {
            x = (x ^ (x >> 30)).wrapping_mul(factor);
        }
        ((x ^ (x >> 31)) >> 11) as f64 / (1u64 << 53) as f64
    }

    fn begin(&self, number: i64) -> f64 {
        let off = (self.random(1, number) * 2.0 - 1.0) * EARLIER_OR_LATER;
        number as f64 * FRONT + off
    }

    /// Those with odd numbers are never as the ones beside them, or a front would
    /// last twice as long.
    fn state(&self, number: i64) -> State {
        let even = number.rem_euclid(2) == 0;
        let taken = if even {
            [None; 2]
        } else {
            [number - 1, number + 1].map(|n| Some(self.state(n)))
        };
        let left = SHARES.iter().filter(|(s, _)| !taken.contains(&Some(*s)));
        let sum: u32 = left.clone().map(|(_, share)| share).sum();
        let mut chosen = self.random(2, number) * f64::from(sum);
        for (state, share) in left {
            chosen -= f64::from(*share);
            if chosen < 0.0 {
                return *state;
            }
        }
        State::Fair
    }

    fn number_at(&self, time: f64) -> i64 {
        let near = (time / FRONT).floor() as i64;
        // It can have begun late, or the next one early.
        let number = if time < self.begin(near) {
            near - 1
        } else {
            near
        };
        if time >= self.begin(number + 1) {
            number + 1
        } else {
            number
        }
    }

    fn front(&self, number: i64) -> Front {
        Front {
            state: self.state(number),
            begins: self.begin(number),
            ends: self.begin(number + 1),
        }
    }

    /// The front at a time, and the state before it.
    pub fn at(&self, time: f64) -> (State, Front) {
        let time = if time.is_finite() { time } else { 0.0 };
        let number = self.number_at(time);
        (self.state(number - 1), self.front(number))
    }

    /// The fronts that begin within so many seconds.
    pub fn upcoming(&self, time: f64, seconds: f64) -> Vec<Front> {
        let first = self.number_at(time) + 1;
        let fronts = (first..first + 32).map(|n| self.front(n));
        fronts.take_while(|f| f.begins < time + seconds).collect()
    }

    pub fn numbers(&self, time: f64) -> Numbers {
        let (before, front) = self.at(time);
        let part = blended(time - front.begins, BLEND);
        lerp(&before.numbers(), &front.state.numbers(), part)
    }

    /// How wet the ground is, from 0 to 1.
    pub fn wetness(&self, time: f64) -> f32 {
        let mut at = ((time - REMEMBERED) / STEP).floor() * STEP;
        let mut wet = 0.0;
        while at < time {
            let seconds = STEP.min(time - at);
            wet = soaked(wet, self.numbers(at).rain, seconds as f32);
            at += STEP;
        }
        wet
    }

    fn strike_in(&self, slot: i64) -> Option<Strike> {
        let begins = slot as f64 * SLOT;
        let time = begins + self.random(3, slot) * LATEST;
        let a_minute = f64::from(self.numbers(time).lightning);
        self.strike(slot, time, a_minute)
    }

    /// The strike of a slot, if there are so many in a minute.
    fn strike(&self, slot: i64, time: f64, a_minute: f64) -> Option<Strike> {
        if self.random(4, slot) >= a_minute * SLOT / 60.0 {
            return None;
        }
        // More of them far away than near: there is more room.
        let far = self.random(5, slot).powf(0.8) as f32;
        let distance = NEAREST + (FARTHEST - NEAREST) * far;
        let angle = self.random(6, slot) as f32 * std::f32::consts::TAU;
        Some(Strike {
            time,
            place: [distance * angle.sin(), distance * angle.cos()],
            seed: (self.random(7, slot) * f64::from(u32::MAX)) as u32,
            has_bolt: self.random(8, slot) < 0.65,
        })
    }

    /// All strikes that begin between two times, those in the past first.
    /// `a_minute`: instead of as many as the weather has.
    pub fn strikes(&self, from: f64, to: f64, a_minute: Option<f32>) -> Vec<Strike> {
        let slot = |time: f64| (time / SLOT).floor() as i64;
        let slots = slot(from)..=slot(to);
        let strikes = slots.filter_map(|slot| match a_minute {
            Some(rate) => {
                let time = slot as f64 * SLOT + self.random(3, slot) * LATEST;
                self.strike(slot, time, rate.into())
            }
            None => self.strike_in(slot),
        });
        strikes.filter(|s| s.time >= from && s.time <= to).collect()
    }

    /// Looks as far ahead as two fronts can last.
    pub fn next_strike(&self, time: f64, a_minute: Option<f32>) -> Option<Strike> {
        let mut from = time;
        while from < time + 2400.0 {
            // Without storms there is nothing to look for.
            let (before, front) = self.at(from);
            let none = |s: State| s.numbers().lightning <= 0.0;
            if a_minute.is_none() && none(before) && none(front.state) {
                from = front.ends;
                continue;
            }
            let to = from + 60.0;
            if let Some(next) = self.strikes(from, to, a_minute).first() {
                return Some(*next);
            }
            from = to;
        }
        None
    }
}

impl Strike {
    /// A strike at a place that somebody has chosen.
    pub fn at(time: f64, distance: f32, degrees: f32, seed: u32) -> Self {
        let angle = degrees.to_radians();
        Self {
            time,
            place: [distance * angle.sin(), distance * angle.cos()],
            seed,
            has_bolt: true,
        }
    }

    pub fn distance(&self) -> f32 {
        self.place[0].hypot(self.place[1])
    }

    /// When it is heard in the middle of the map.
    pub fn thunder(&self) -> f64 {
        self.time + f64::from(self.distance()) / 1000.0 * SOUND
    }

    /// How bright it is so many seconds after it began, from 0 to 1. Two or three
    /// flickers, a third of a second and more apart, each weaker than the last.
    pub fn light(&self, age: f64) -> f32 {
        if !(0.0..FLASH).contains(&age) {
            return 0.0;
        }
        let own = |shift: u32| ((self.seed >> shift) & 0xff) as f32 / 255.0;
        let age = age as f32;
        let second = 0.36 + 0.08 * own(0);
        let third = second + 0.38 + 0.08 * own(8);
        let flicker = |begins: f32, strength: f32, decay: f32| {
            let t = age - begins;
            if t < 0.0 {
                return 0.0;
            }
            // Not from one frame to the next: that hurts.
            strength * (t / 0.03).min(1.0) * (-(t - 0.03).max(0.0) / decay).exp()
        };
        let thrice = if own(16) > 0.45 { 0.5 } else { 0.0 };
        let sum = flicker(0.0, 1.0, 0.11)
            .max(flicker(second, 0.72 + 0.15 * own(24), 0.13))
            .max(flicker(third, thrice, 0.16));
        let end = ((FLASH as f32 - age) / 0.3).min(1.0);
        sum * end * self.nearness()
    }

    /// The same without any flickering.
    pub fn soft_light(&self, age: f64) -> f32 {
        if !(0.0..FLASH).contains(&age) {
            return 0.0;
        }
        let age = age as f32;
        let part = (age / 0.25).min(1.0) * ((FLASH as f32 - age) / 0.9).min(1.0);
        0.3 * part * self.nearness()
    }

    /// Far away it is a glow behind the clouds.
    fn nearness(&self) -> f32 {
        let far = ((self.distance() - NEAREST) / (FARTHEST - NEAREST)).clamp(0.0, 1.0);
        1.0 - 0.68 * far
    }
}

/// From 0 to 1 within so many seconds, without a corner at either end.
pub fn blended(passed: f64, seconds: f64) -> f32 {
    let part = (passed / seconds).clamp(0.0, 1.0) as f32;
    part * part * (3.0 - 2.0 * part)
}

/// How wet something is after some more seconds of this much rain.
pub fn soaked(wet: f32, rain: f32, seconds: f32) -> f32 {
    let most = (rain * 2.2).min(1.0);
    if most > wet {
        // A light rain also needs longer.
        let faster = 0.4 + 0.6 * most;
        (wet + seconds * faster / WETTING as f32).min(most)
    } else {
        (wet - seconds / DRYING as f32).max(most)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const DAY: f64 = 86_400.0;

    #[test]
    fn everybody_gets_the_same() {
        let (a, b) = (Schedule::of("town"), Schedule::of("town"));
        for i in 0..200 {
            let time = f64::from(i) * 977.3;
            assert_eq!(a.numbers(time), b.numbers(time));
            assert_eq!(a.wetness(time), b.wetness(time));
            let to = time + 60.0;
            assert_eq!(a.strikes(time, to, None), b.strikes(time, to, None));
        }
        let differ =
            |t: i32| a.at(f64::from(t) * 700.0) != Schedule::of("meadow").at(f64::from(t) * 700.0);
        assert!((0..20).any(differ));
        // These must never change by accident: clients of two versions would
        // see two weathers.
        assert_eq!(Schedule::of("").seed, 0xcbf2_9ce4_8422_2325);
    }

    #[test]
    fn fronts_last_from_five_to_twenty_minutes_and_differ() {
        for map in ["town", "meadow", "x"] {
            let schedule = Schedule::of(map);
            let mut time = -5000.0;
            for _ in 0..2000 {
                let (before, front) = schedule.at(time);
                assert!(front.begins <= time && time < front.ends);
                let minutes = (front.ends - front.begins) / 60.0;
                assert!((5.0..=20.0).contains(&minutes), "{minutes}");
                assert_ne!(before, front.state);
                time = front.ends;
            }
        }
    }

    #[test]
    fn it_is_mostly_clear_or_fair_and_storms_are_rare_but_come() {
        let schedule = Schedule::of("town");
        let samples = 100_000;
        let share = |wanted: &[State]| {
            let times = (0..samples).map(|i| f64::from(i) * 60.0);
            let hits = times.filter(|t| wanted.contains(&schedule.at(*t).1.state));
            hits.count() as f64 / f64::from(samples)
        };
        let good = share(&[State::Clear, State::Fair]);
        assert!((0.48..0.7).contains(&good), "{good}");
        let storms = share(&[State::Thunderstorm]);
        assert!((0.03..0.10).contains(&storms), "{storms}");
    }

    #[test]
    fn nothing_jumps() {
        let schedule = Schedule::of("town");
        let mut last = (schedule.numbers(0.0), schedule.wetness(0.0));
        for i in 1..40_000 {
            let time = f64::from(i);
            let now = (schedule.numbers(time), schedule.wetness(time));
            for (a, b) in last.0.all().into_iter().zip(now.0.all()) {
                // Strikes are counted by the minute, turns in degrees.
                assert!((a - b).abs() < 1.5, "{time}: {a} {b}");
            }
            assert!((last.0.light - now.0.light).abs() < 0.03, "{time}");
            assert!((last.0.cover - now.0.cover).abs() < 0.05, "{time}");
            assert!(
                (last.1 - now.1).abs() < 0.03,
                "{time}: {} {}",
                last.1,
                now.1
            );
            last = now;
        }
    }

    #[test]
    fn it_gets_wet_in_a_minute_and_dries_slowly() {
        let mut wet = 0.0;
        for _ in 0..60 {
            wet = soaked(wet, 1.0, 1.0);
        }
        assert!(wet > 0.95);
        let after = soaked(wet, 0.0, 60.0);
        assert!((0.7..0.9).contains(&after), "{after}");
        assert_eq!(soaked(wet, 0.0, 1000.0), 0.0);
        assert!(
            soaked(0.0, 0.3, 1000.0) < 0.8,
            "a light rain makes no puddles"
        );
    }

    #[test]
    fn lightning_only_in_storms_and_never_two_at_once() {
        let schedule = Schedule::of("town");
        let strikes = schedule.strikes(0.0, 4.0 * DAY, None);
        assert!(strikes.len() > 100, "{}", strikes.len());
        for pair in strikes.windows(2) {
            assert!(pair[1].time - pair[0].time > FLASH);
        }
        for strike in &strikes {
            assert!(schedule.numbers(strike.time).lightning > 0.0);
            let distance = strike.distance();
            assert!((NEAREST - 1.0..FARTHEST + 1.0).contains(&distance));
            let delay = strike.thunder() - strike.time;
            assert!((delay - f64::from(distance) * 0.003).abs() < 1e-3);
        }
        let first = strikes[0];
        assert_eq!(schedule.next_strike(first.time - 100.0, None), Some(first));
        assert!(schedule.strikes(0.0, 600.0, Some(0.0)).is_empty());
        assert!(schedule.strikes(0.0, 600.0, Some(6.0)).len() > 30);
    }

    #[test]
    fn flashes_do_not_flicker_more_than_three_times_a_second() {
        for seed in (0..400u32).map(|i| i.wrapping_mul(0x9e37_79b9)) {
            let strike = Strike::at(0.0, NEAREST, 0.0, seed);
            let light = |i: i32| strike.light(f64::from(i) * 0.005);
            let peaks = (1..300).filter(|i| light(*i) > light(i - 1) && light(*i) >= light(i + 1));
            let peaks: Vec<i32> = peaks.collect();
            assert!((2..=3).contains(&peaks.len()), "{seed}: {peaks:?}");
            assert!(peaks.windows(2).all(|p| p[1] - p[0] >= 66), "{peaks:?}");
            assert!(light(peaks[0]) > light(peaks[1]));
            assert_eq!((strike.light(-0.1), strike.light(FLASH)), (0.0, 0.0));
            assert!((0..300).all(|i| strike.soft_light(f64::from(i) * 0.005) <= 0.3));
        }
    }

    #[test]
    fn odd_times_break_nothing() {
        let schedule = Schedule::of("town");
        for time in [f64::NAN, f64::INFINITY, -1e9, 1e12] {
            let _ = (schedule.at(time), schedule.upcoming(0.0, 3600.0));
        }
        let hour = schedule.upcoming(0.0, 3600.0);
        assert!((3..=8).contains(&hour.len()));
    }
}
