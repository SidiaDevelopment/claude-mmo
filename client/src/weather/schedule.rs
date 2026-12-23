//! Which weather there is on a map at a time of the server's clock. A pure
//! function of the two: nothing is sent, and everybody sees the same clouds, the
//! same rain and every flash at the same moment. Knows neither engine nor network.
//!
//! Time is cut into fronts of about [`FRONT`] seconds, each with its own state,
//! and into short slots with at most one strike of lightning. How one state takes the
//! place of the last is in [`super::front`].

use super::front::{Front as Line, Passage};
use super::{Numbers, State};

/// Seconds from one front to the next, and how much earlier or later each can
/// begin: they last from 8 to 24 minutes. The shortest is as long as the longest
/// [`Passage`], so that nothing begins before the last thing is over.
const FRONT: f64 = 960.0;
const EARLIER_OR_LATER: f64 = 240.0;

/// States follow each other in groups that make sense: clouds before rain, rain
/// before a storm. How often each is chosen, out of the sum. All begin with fair
/// weather and end with something that can come before it.
const GROUPS: [(u32, [State; 6]); 8] = {
    use State::{Clear, Fair, HeavyRain, Mist, Overcast, Rain, Thunderstorm};
    [
        (18, [Fair, Clear, Fair, Clear, Fair, Clear]),
        (16, [Fair, Clear, Fair, Overcast, Fair, Clear]),
        (8, [Fair, Clear, Mist, Overcast, Fair, Clear]),
        (12, [Fair, Clear, Fair, Rain, Fair, Clear]),
        (9, [Fair, Overcast, Rain, Overcast, Fair, Clear]),
        (11, [Fair, Overcast, Rain, HeavyRain, Rain, Overcast]),
        (17, [Fair, Overcast, Rain, Thunderstorm, Rain, Overcast]),
        (9, [Fair, Overcast, HeavyRain, Thunderstorm, Rain, Overcast]),
    ]
};

/// Seconds until everything is wet in heavy rain, and until it is dry again.
const WETTING: f64 = 60.0;
const DRYING: f64 = 300.0;
/// So far back it no longer matters how wet it was.
const REMEMBERED: f64 = 420.0;
const STEP: f64 = 10.0;

/// Seconds in which there is at most one strike, and how late in them it can
/// begin: two are always some seconds apart.
const SLOT: f64 = 6.0;
const LATEST: f64 = 3.2;
/// Seconds that a flash lasts.
pub const FLASH: f64 = 0.9;
/// Seconds between the beginnings of two at least, wherever they come from.
pub const APART: f64 = 2.6;
/// Seconds that thunder needs for a kilometre.
const SOUND: f64 = 3.0;
/// Metres from the middle of the map: never in the town.
const NEAREST: f32 = 380.0;
const FARTHEST: f32 = 3600.0;
/// Those of a storm that is on its way are farther, but not so far that nobody would
/// notice them, and this many degrees to each side of its middle.
const DISTANT: f32 = 14_000.0;
const ASIDE: f32 = 38.0;

/// One weather after another on one map.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Schedule {
    seed: u64,
}

/// A stretch of one state, with the [`Passage`] to it at its beginning.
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

    fn state(&self, number: i64) -> State {
        let sum: u32 = GROUPS.iter().map(|(share, _)| share).sum();
        let mut chosen = self.random(2, number.div_euclid(6)) * f64::from(sum);
        let place = number.rem_euclid(6) as usize;
        for (share, states) in &GROUPS {
            chosen -= f64::from(*share);
            if chosen < 0.0 {
                return states[place];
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

    /// How the state of a time came, and how many seconds ago that began.
    pub fn passage(&self, time: f64) -> (Passage, f64) {
        let (before, front) = self.at(time);
        let passage = Passage::new(before.numbers(), front.state);
        (passage, time - front.begins)
    }

    pub fn numbers(&self, time: f64) -> Numbers {
        let (passage, since) = self.passage(time);
        passage.numbers(since)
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

    /// The strike of a slot, if there are so many in a minute.
    fn strike(&self, slot: i64, weather: impl Fn(f64) -> Sky) -> Option<Strike> {
        let time = slot as f64 * SLOT + self.random(3, slot) * LATEST;
        let sky = weather(time);
        if self.random(4, slot) >= f64::from(sky.a_minute) * SLOT / 60.0 {
            return None;
        }
        // More of them far away than near: there is more room.
        let far = self.random(5, slot).powf(0.8) as f32;
        let turn = self.random(6, slot) as f32;
        let place = match sky.line.and_then(|line| line.storm()) {
            Some((to, away)) => {
                let aside = ((turn * 2.0 - 1.0) * ASIDE).to_radians();
                let distance = away * 0.8 + 600.0 + 4500.0 * far;
                engine::Vec2::from_angle(aside).rotate(to) * distance.clamp(NEAREST, DISTANT)
            }
            None => {
                let distance = NEAREST + (FARTHEST - NEAREST) * far;
                engine::Vec2::from_angle(turn * std::f32::consts::TAU) * distance
            }
        };
        Some(Strike {
            time,
            place: place.to_array(),
            seed: (self.random(7, slot) * f64::from(u32::MAX)) as u32,
            has_bolt: self.random(8, slot) < 0.65,
        })
    }

    /// What the schedule has for lightning at a time.
    pub fn sky(&self, time: f64) -> Sky {
        let (passage, since) = self.passage(time);
        Sky {
            a_minute: passage.numbers(since).lightning,
            line: passage.front(since),
        }
    }

    /// All strikes that begin between two times, those in the past first. `weather`:
    /// at a time, [`Self::sky`] or what somebody has chosen.
    pub fn strikes(&self, from: f64, to: f64, weather: impl Fn(f64) -> Sky) -> Vec<Strike> {
        let slot = |time: f64| (time / SLOT).floor() as i64;
        let slots = slot(from)..=slot(to);
        let strikes = slots.filter_map(|slot| self.strike(slot, &weather));
        strikes.filter(|s| s.time >= from && s.time <= to).collect()
    }

    /// Looks as far ahead as two fronts can last. `a_minute`: instead of what the
    /// schedule has.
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
            let weather = |time| match a_minute {
                Some(a_minute) => Sky {
                    a_minute,
                    line: None,
                },
                None => self.sky(time),
            };
            if let Some(next) = self.strikes(from, to, weather).first() {
                return Some(*next);
            }
            from = to;
        }
        None
    }
}

/// How much lightning there is, and where the storm is if it is not here.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Sky {
    pub a_minute: f32,
    pub line: Option<Line>,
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

    /// How bright its light is everywhere so many seconds after it began, from 0 to 1.
    /// It comes and goes once: a whole picture that flickers hurts, and for some people
    /// it is dangerous. The flickering is in the bolt, see [`Self::channel`].
    pub fn light(&self, age: f64) -> f32 {
        if !(0.0..FLASH).contains(&age) {
            return 0.0;
        }
        let age = age as f32;
        let begins = (age / 0.03).min(1.0);
        // As long as the bolt is lit again and again it gets weaker only slowly.
        let decays = if age < 0.3 {
            1.0 - 0.45 * age / 0.3
        } else {
            0.55 * (-(age - 0.3) / 0.14).exp()
        };
        let end = ((FLASH as f32 - age) / 0.3).min(1.0);
        begins * decays * end * self.nearness()
    }

    /// When the bolt is lit, in seconds after the first time, and how bright: two to
    /// four times within a third of a second, always the same bolt, weaker each time.
    fn pulses(&self) -> impl Iterator<Item = (f32, f32)> {
        let own = |shift: u32| ((self.seed >> shift) & 0xff) as f32 / 255.0;
        let count = 2 + (own(16) * 2.99) as usize;
        let gaps = [0.0, 0.075 + 0.03 * own(0), 0.08 + 0.03 * own(8), 0.085];
        let mut time = 0.0;
        let strengths = [1.0, 0.62, 0.42, 0.28];
        gaps.into_iter()
            .zip(strengths)
            .take(count)
            .map(move |(gap, strength)| {
                time += gap;
                (time, strength)
            })
    }

    /// How bright the bolt itself is, from 0 to 1.
    pub fn channel(&self, age: f64) -> f32 {
        if !(0.0..FLASH).contains(&age) {
            return 0.0;
        }
        let age = age as f32;
        let lit = self.pulses().map(|(begins, strength)| {
            let t = age - begins;
            if t < 0.0 {
                return 0.0;
            }
            strength * (t / 0.008).min(1.0) * (-(t - 0.012).max(0.0) / 0.034).exp()
        });
        let lit = lit.fold(0.0, f32::max);
        // Nothing of it is left when the last light in the clouds goes.
        if lit < 0.01 {
            0.0
        } else {
            lit
        }
    }

    /// How bright the branches are, compared with the bolt: the first time only.
    pub fn branches(&self, age: f64) -> f32 {
        let second = self.pulses().nth(1).map_or(0.0, |(begins, _)| begins);
        (1.0 - age as f32 / (second - 0.005)).clamp(0.0, 1.0).sqrt()
    }

    /// The light without any flickering, also of the bolt.
    pub fn soft_light(&self, age: f64) -> f32 {
        if !(0.0..FLASH).contains(&age) {
            return 0.0;
        }
        let age = age as f32;
        let part = (age / 0.2).min(1.0) * ((FLASH as f32 - age) / 0.6).min(1.0);
        0.3 * part * self.nearness()
    }

    /// Far away it is a glow behind the clouds.
    fn nearness(&self) -> f32 {
        let distance = self.distance();
        let far = ((distance - NEAREST) / (FARTHEST - NEAREST)).clamp(0.0, 1.0);
        (1.0 - 0.68 * far) * (FARTHEST / distance.max(FARTHEST)).powf(0.7)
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
            assert_eq!(a.sky(time), b.sky(time));
            assert_eq!(a.wetness(time), b.wetness(time));
            let to = time + 60.0;
            assert_eq!(
                a.strikes(time, to, |t| a.sky(t)),
                b.strikes(time, to, |t| b.sky(t))
            );
        }
        let differ =
            |t: i32| a.at(f64::from(t) * 700.0) != Schedule::of("meadow").at(f64::from(t) * 700.0);
        assert!((0..20).any(differ));
        // These must never change by accident: clients of two versions would
        // see two weathers.
        assert_eq!(Schedule::of("").seed, 0xcbf2_9ce4_8422_2325);
    }

    #[test]
    fn fronts_last_from_eight_to_24_minutes_and_differ() {
        for map in ["town", "meadow", "x"] {
            let schedule = Schedule::of(map);
            let mut time = -5000.0;
            for _ in 0..2000 {
                let (before, front) = schedule.at(time);
                assert!(front.begins <= time && time < front.ends);
                let minutes = (front.ends - front.begins) / 60.0;
                assert!((8.0..=24.0).contains(&minutes), "{minutes}");
                assert_ne!(before, front.state);
                let (passage, since) = schedule.passage(time);
                assert!(passage.seconds() <= front.ends - front.begins, "{since}");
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
    fn a_storm_never_follows_good_weather() {
        use State::{Clear, Fair, HeavyRain, Overcast, Rain, Thunderstorm};
        let schedule = Schedule::of("meadow");
        let mut time = 0.0;
        for _ in 0..5000 {
            let (before, front) = schedule.at(time);
            match front.state {
                Thunderstorm => assert!([Rain, HeavyRain].contains(&before), "{before:?}"),
                HeavyRain => assert!([Rain, Overcast].contains(&before), "{before:?}"),
                Clear => assert!([Fair].contains(&before), "{before:?}"),
                _ => {}
            }
            time = front.ends;
        }
    }

    #[test]
    fn a_storm_is_heard_from_where_it_comes() {
        let schedule = Schedule::of("town");
        let storm = Passage::new(State::Overcast.numbers(), State::Thunderstorm);
        let weather = |since: f64| Sky {
            a_minute: storm.numbers(since).lightning,
            line: storm.front(since),
        };
        let coming = schedule.strikes(0.0, 200.0, weather);
        assert!(coming.len() > 3, "{}", coming.len());
        let from = -storm.front(1.0).unwrap().toward;
        for strike in &coming {
            let to = engine::Vec2::from(strike.place).normalize();
            assert!(to.dot(from) > 0.75);
            assert!(strike.light(0.05) < 0.4);
        }
        assert!(coming[0].thunder() - coming[0].time > 25.0);
        let last = coming.last().unwrap().distance();
        assert!(last < coming[0].distance());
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
        let strikes = schedule.strikes(0.0, 8.0 * DAY, |t| schedule.sky(t));
        assert!(strikes.len() > 100, "{}", strikes.len());
        for pair in strikes.windows(2) {
            assert!(pair[1].time - pair[0].time > APART);
        }
        for strike in &strikes {
            assert!(schedule.numbers(strike.time).lightning > 0.0);
            let distance = strike.distance();
            assert!((NEAREST - 1.0..DISTANT + 1.0).contains(&distance));
            let delay = strike.thunder() - strike.time;
            assert!((delay - f64::from(distance) * 0.003).abs() < 1e-3);
        }
        let first = strikes[0];
        assert_eq!(schedule.next_strike(first.time - 100.0, None), Some(first));
        let always = |a_minute| {
            move |_| Sky {
                a_minute,
                line: None,
            }
        };
        assert!(schedule.strikes(0.0, 600.0, always(0.0)).is_empty());
        assert!(schedule.strikes(0.0, 600.0, always(6.0)).len() > 30);
    }

    #[test]
    fn the_light_comes_once_and_only_the_bolt_flickers() {
        for seed in (0..400u32).map(|i| i.wrapping_mul(0x9e37_79b9)) {
            let strike = Strike::at(0.0, NEAREST, 0.0, seed);
            let peaks = |light: &dyn Fn(f64) -> f32| -> Vec<(f64, f32)> {
                let at = |i: i32| light(f64::from(i) * 0.002);
                let peaks = (1..450).filter(|i| at(*i) > at(i - 1) && at(*i) >= at(i + 1));
                peaks.map(|i| (f64::from(i) * 0.002, at(i))).collect()
            };
            let light = |age| strike.light(age);
            assert_eq!(peaks(&light).len(), 1, "a picture must not flicker");
            let bolt = peaks(&|age| strike.channel(age));
            assert!((2..=4).contains(&bolt.len()), "{seed}: {bolt:?}");
            assert!(bolt.windows(2).all(|p| p[0].1 > p[1].1), "{bolt:?}");
            assert!(bolt.last().unwrap().0 < 0.35, "{bolt:?}");
            assert!(strike.branches(0.01) > 0.8);
            assert_eq!(strike.branches(bolt[1].0), 0.0, "only the first time");
            assert_eq!((light(-0.1), light(FLASH)), (0.0, 0.0));
            assert_eq!(strike.channel(0.7), 0.0);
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
        assert!((2..=7).contains(&hour.len()));
    }
}
