//! Which weather there is on a map at a world time. A pure function of the two:
//! nothing is sent, and everybody has the same rain at the same moment.
//!
//! Time is cut into fronts of about [`FRONT`] seconds, each with its own state. What
//! it looks like, and how one state takes the place of the last, is up to the client.

/// Seconds from one front to the next, and how much earlier or later each can
/// begin: they last from 8 to 24 minutes. The shortest is as long as the longest
/// passage from one state to the next in the client's picture, so that nothing begins
/// before the last thing is over.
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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum State {
    Clear,
    Fair,
    Overcast,
    Mist,
    Rain,
    HeavyRain,
    Thunderstorm,
}

impl State {
    pub const ALL: [Self; 7] = [
        Self::Clear,
        Self::Fair,
        Self::Overcast,
        Self::Mist,
        Self::Rain,
        Self::HeavyRain,
        Self::Thunderstorm,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Self::Clear => "Clear",
            Self::Fair => "Fair",
            Self::Overcast => "Overcast",
            Self::Mist => "Mist",
            Self::Rain => "Rain",
            Self::HeavyRain => "Heavy rain",
            Self::Thunderstorm => "Thunderstorm",
        }
    }

    /// Of any strength, also in a thunderstorm.
    pub fn is_rain(self) -> bool {
        matches!(self, Self::Rain | Self::HeavyRain | Self::Thunderstorm)
    }
}

/// One weather after another on one map.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Schedule {
    seed: u64,
}

/// A stretch of one state; the client shows the passage to it at its beginning.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Front {
    pub state: State,
    pub begins: f64,
    pub ends: f64,
}

impl Schedule {
    pub fn of(map: &str) -> Self {
        // FNV; a hasher of the standard library may change.
        let seed = map.bytes().fold(0xcbf2_9ce4_8422_2325, |hash: u64, byte| {
            (hash ^ u64::from(byte)).wrapping_mul(0x0100_0000_01b3)
        });
        Self { seed }
    }

    /// From 0 to 1; always the same for the same map and numbers. Kinds 1 and 2 are
    /// used here, the client has others for its lightning.
    pub fn random(&self, kind: u64, number: i64) -> f64 {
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

    /// The state that is really here: a front first has to come over the map, and until
    /// then it is as it was before.
    pub fn overhead(&self, time: f64) -> State {
        let (before, front) = self.at(time);
        let rain = before.is_rain() || front.state.is_rain();
        let storm = front.state == State::Thunderstorm;
        if time < front.begins + lead(rain, storm) {
            before
        } else {
            front.state
        }
    }

    /// Whether rain falls here, in a thunderstorm or without one. In the client's
    /// picture it begins and ends within some seconds of that.
    pub fn is_raining(&self, time: f64) -> bool {
        self.overhead(time).is_rain()
    }

    pub fn is_thunderstorm(&self, time: f64) -> bool {
        self.overhead(time) == State::Thunderstorm
    }
}

/// Seconds from the beginning of a front until its clouds are overhead. `rain`: there
/// is some before it or after it; `storm`: it brings a thunderstorm.
pub fn lead(rain: bool, storm: bool) -> f64 {
    if storm {
        240.0
    } else if rain {
        200.0
    } else {
        150.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn everybody_gets_the_same() {
        use State::{Clear, Fair, Overcast, Rain};
        let differ = |t: i32| {
            Schedule::of("town").at(f64::from(t) * 700.0)
                != Schedule::of("meadow").at(f64::from(t) * 700.0)
        };
        assert!((0..20).any(differ));
        // These must never change by accident: clients of two versions, or a client
        // and the server, would see two weathers.
        assert_eq!(Schedule::of("").seed, 0xcbf2_9ce4_8422_2325);
        let town = Schedule::of("town");
        let states: Vec<State> = (0..12)
            .map(|i| town.at(1.8e9 + f64::from(i) * 960.0).1.state)
            .collect();
        assert_eq!(
            states,
            [Overcast, Clear, Clear, Fair, Rain, Fair, Clear, Fair, Fair, Fair, Fair, Clear]
        );
    }

    #[test]
    fn fronts_last_from_eight_to_24_minutes_and_differ() {
        for map in ["town", "meadow", "x"] {
            let schedule = Schedule::of(map);
            for start in [-5000.0, 1.8e9] {
                let mut time = start;
                for _ in 0..2000 {
                    let (before, front) = schedule.at(time);
                    assert!(front.begins <= time && time < front.ends);
                    let minutes = (front.ends - front.begins) / 60.0;
                    assert!((8.0..=24.0).contains(&minutes), "{minutes}");
                    assert_ne!(before, front.state);
                    time = front.ends;
                }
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
    fn it_rains_in_three_of_the_states() {
        let schedule = Schedule::of("town");
        let mut seen = [0; 3];
        for i in 0..2000 {
            let time = 1.8e9 + f64::from(i) * 300.0;
            let state = schedule.overhead(time);
            let (rain, storm) = (schedule.is_raining(time), schedule.is_thunderstorm(time));
            let wanted = match state {
                State::Rain | State::HeavyRain => (true, false),
                State::Thunderstorm => (true, true),
                _ => (false, false),
            };
            assert_eq!((rain, storm), wanted, "{state:?}");
            seen[usize::from(rain) + usize::from(storm)] += 1;
        }
        assert!(seen.iter().all(|n| *n > 0), "{seen:?}");
    }

    #[test]
    fn a_front_has_to_arrive_first() {
        let schedule = Schedule::of("town");
        let mut time = 1.8e9;
        for _ in 0..500 {
            let (before, front) = schedule.at(time);
            assert_eq!(schedule.overhead(front.begins + 149.0), before);
            assert_eq!(schedule.overhead(front.begins + 241.0), front.state);
            time = front.ends;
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
