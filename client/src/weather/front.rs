//! How one weather takes the place of another: a front, that is a line of clouds
//! which comes from where the wind comes from, goes over the map and leaves on the
//! other side. Everything follows from how long ago the front began ([`Passage`]):
//! where the line is, and from that the light, the wind, the sea and the rain here, in
//! the order in which they really come. Knows neither engine nor network.

use engine::Vec2;

use super::schedule::{blended, soaked};
use super::{lerp, Numbers, State, PREVAILING};

/// How far away the line is when it begins, and when it is gone, in metres. Clouds
/// that are farther are behind the trees.
pub const FAR: f64 = 14_000.0;
/// Seconds after the clouds have come overhead.
pub const FIRST_DROPS: f64 = 14.0;

/// From one weather to another.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Passage {
    /// What it was here before.
    pub from: Numbers,
    pub to: State,
    /// Seconds from its beginning until the line is overhead.
    pub lead: f64,
}

/// Where the line is now, for whoever draws it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Front {
    /// Where it moves to, with length 1.
    pub toward: Vec2,
    /// Metres that it has gone past the middle of the map; below 0 it has not come yet.
    pub gone: f32,
    /// Metres in which one weather becomes the other.
    pub width: f32,
    /// What it is like where the line has not been, and where it has.
    pub ahead: Numbers,
    pub behind: Numbers,
}

/// From 0 to 1 between two times.
fn between(time: f64, from: f64, to: f64) -> f32 {
    blended(time - from, to - from)
}

impl Passage {
    pub fn new(from: Numbers, to: State) -> Self {
        let numbers = to.numbers();
        let lead = if numbers.lightning > 0.0 {
            240.0
        } else if numbers.rain > 0.0 || from.rain > 0.0 {
            200.0
        } else {
            150.0
        };
        Self { from, to, lead }
    }

    /// Seconds after which all of it is over.
    pub fn seconds(&self) -> f64 {
        2.0 * self.lead
    }

    /// Metres a second.
    fn speed(&self) -> f64 {
        FAR / self.lead
    }

    /// What it is like here so many seconds after it began.
    pub fn numbers(&self, since: f64) -> Numbers {
        let (from, to) = (&self.from, &self.to.numbers());
        if since <= 0.0 {
            return *from;
        }
        if since >= self.seconds() {
            return *to;
        }
        // Seconds since the line was overhead.
        let s = since - self.lead;
        let mix = |a: f32, b: f32, begin: f64, end: f64| a + (b - a) * between(s, begin, end);
        // The sun goes as soon as the first clouds are in front of it, and only comes
        // back when the last ones have left.
        let sun = if to.sun < from.sun {
            (-35.0, 10.0)
        } else {
            (-5.0, 45.0)
        };
        let wetter = to.rain > from.rain;
        // First single drops for half a minute, then it gets denser for more than one.
        // It ends just before the sky opens.
        let rain = if wetter {
            let first = 0.10 * between(s, FIRST_DROPS, 34.0);
            let all = 0.90 * between(s, 40.0, 120.0);
            from.rain + (to.rain - from.rain) * (first + all)
        } else {
            mix(from.rain, to.rain, -75.0, 12.0)
        };
        // Rain hides what is far away, not the clouds.
        let view = if wetter {
            mix(from.view, to.view, 10.0, 115.0)
        } else {
            mix(from.view, to.view, -75.0, 40.0)
        };
        // In front of rain the wind is strongest for a moment.
        let gust = if wetter {
            let near = (1.0 - (s - 8.0).abs() as f32 / 45.0).max(0.0);
            0.35 * (to.rain - from.rain) * near * near * (3.0 - 2.0 * near)
        } else {
            0.0
        };
        // Lightning is seen long before and after.
        let lightning = if to.lightning > from.lightning {
            mix(from.lightning, to.lightning, 40.0 - self.lead, 0.0)
        } else {
            mix(from.lightning, to.lightning, 20.0, self.lead - 10.0)
        };
        Numbers {
            cover: mix(from.cover, to.cover, -30.0, 35.0),
            sun: mix(from.sun, to.sun, sun.0, sun.1),
            light: mix(from.light, to.light, -40.0, 55.0),
            gloom: mix(from.gloom, to.gloom, -40.0, 55.0),
            view,
            wind: (mix(from.wind, to.wind, -75.0, 20.0) + gust).min(1.0),
            turn: mix(from.turn, to.turn, -75.0, 45.0),
            rain,
            sea: mix(from.sea, to.sea, -70.0, 115.0),
            lightning,
        }
    }

    /// How wet the ground is, if the weather before had been there for long.
    pub fn wetness(&self, since: f64) -> f32 {
        const STEP: f64 = 5.0;
        let mut wet = soaked(1.0, self.from.rain, 1e6);
        let mut at = 0.0;
        while at < since {
            wet = soaked(wet, self.numbers(at).rain, STEP.min(since - at) as f32);
            at += STEP;
        }
        wet
    }

    /// `None` before it begins and when it is gone.
    pub fn front(&self, since: f64) -> Option<Front> {
        if since <= 0.0 || since >= self.seconds() {
            return None;
        }
        let to = self.to.numbers();
        // It comes up slowly, and does not end from one moment to the next.
        let begun = between(since, 0.0, 25.0);
        let left = between(since, self.seconds() - 25.0, self.seconds());
        // A storm is a wall.
        let width = if to.lightning > 0.0 {
            2200.0
        } else if to.rain > 0.0 {
            3500.0
        } else {
            6000.0
        };
        Some(Front {
            toward: blows_to(self.to.numbers().turn),
            gone: ((since - self.lead) * self.speed()) as f32,
            width,
            ahead: lerp(&self.from, &to, left),
            behind: lerp(&self.from, &to, begun),
        })
    }
}

/// Where a wind blows to that has turned by so many degrees.
pub fn blows_to(turn: f32) -> Vec2 {
    Vec2::from_angle(turn.to_radians())
        .rotate(PREVAILING)
        .normalize()
}

impl Front {
    /// How much faster than usual the clouds move: more, the nearer it is.
    pub fn hurry(&self) -> f32 {
        let near = 1.0 - (self.gone.abs() / FAR as f32).min(1.0);
        1.0 + 3.0 * near * near * (3.0 - 2.0 * near)
    }

    /// Metres to the line.
    pub fn distance(&self) -> f32 {
        self.gone.abs()
    }

    /// Where the line is from here: before it comes, and after.
    pub fn direction(&self) -> Vec2 {
        if self.gone < 0.0 {
            -self.toward
        } else {
            self.toward
        }
    }

    /// Rain that is seen somewhere else: where, how many metres away, how much.
    pub fn distant_rain(&self) -> Option<(Vec2, f32, f32)> {
        let (ahead, behind) = (self.ahead.rain, self.behind.rain);
        // It begins some way behind the line, and ends before it.
        let (to, metres, rain) = if behind > ahead {
            (-self.toward, 2500.0 - self.gone, behind - ahead)
        } else {
            (self.toward, self.gone + 1500.0, ahead - behind)
        };
        // Near by one is in it.
        let part = ((metres - 1800.0) / 3500.0).clamp(0.0, 1.0);
        let far = 1.0 - 0.5 * (metres / FAR as f32).clamp(0.0, 1.0);
        let amount = (rain * 1.3).min(1.0) * part * far;
        (amount > 0.0).then_some((to, metres, amount))
    }

    /// Where lightning is while the storm is not here: the middle of it and how far
    /// away it is. `None`: all around.
    pub fn storm(&self) -> Option<(Vec2, f32)> {
        let coming = self.behind.lightning > self.ahead.lightning;
        let away = if coming { -self.gone } else { self.gone };
        (away > 0.0).then(|| (self.direction(), away))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn passage(from: State, to: State) -> Passage {
        Passage::new(from.numbers(), to)
    }

    /// Seconds until something is true.
    fn first(passage: &Passage, found: impl Fn(&Numbers) -> bool) -> f64 {
        let times = (0..5000).map(|i| f64::from(i) * 0.1);
        let mut found = times.filter(|t| found(&passage.numbers(*t)));
        found.next().expect("it never comes")
    }

    #[test]
    fn a_storm_comes_in_the_right_order() {
        let storm = passage(State::Fair, State::Thunderstorm);
        let lightning = first(&storm, |n| n.lightning > 0.5);
        let wind = first(&storm, |n| n.wind > 0.1);
        let dark = first(&storm, |n| n.light < 0.8);
        let drops = first(&storm, |n| n.rain > 0.0);
        let dense = first(&storm, |n| n.rain > 0.5);
        assert!(lightning < 120.0, "seen from far away: {lightning}");
        let order = [lightning, wind, dark, drops, dense];
        assert!(order.is_sorted(), "{order:?}");
        assert!(dense - drops > 45.0, "it gets denser slowly");
        // The line is overhead when it gets dark, not when it begins to rain.
        let gone = storm.front(drops).unwrap().gone;
        assert!(gone > 500.0, "{gone}");
        assert!(storm.front(60.0).unwrap().gone < -9_000.0);
    }

    #[test]
    fn when_it_leaves_the_rain_ends_first() {
        let leaving = passage(State::HeavyRain, State::Fair);
        let dry = first(&leaving, |n| n.rain == 0.0);
        let sunny = first(&leaving, |n| n.sun > 0.9);
        assert!(dry < sunny, "{dry} {sunny}");
        let front = leaving.front(leaving.lead + 60.0).unwrap();
        assert!(front.behind.cover < front.ahead.cover);
        let (to, _, amount) = front.distant_rain().unwrap();
        assert!(to.dot(front.toward) > 0.99 && amount > 0.0, "{amount}");
        // The thunder goes on behind it.
        let rumbling = passage(State::Thunderstorm, State::Rain);
        assert!(rumbling.numbers(rumbling.lead + 100.0).lightning > 1.0);
    }

    #[test]
    fn it_begins_and_ends_with_exactly_the_two() {
        for from in State::ALL {
            for to in State::ALL {
                let passage = passage(from, to);
                let end = passage.seconds();
                assert_eq!(passage.numbers(0.0), from.numbers());
                assert_eq!(passage.numbers(end), to.numbers());
                assert!((passage.front(0.0), passage.front(end)) == (None, None));
                let mut last = passage.numbers(0.0);
                let steps = (1..=(end * 2.0) as u32).map(|i| f64::from(i) * 0.5);
                for time in steps {
                    let now = passage.numbers(time);
                    for (a, b) in last.all().into_iter().zip(now.all()).take(6) {
                        assert!((a - b).abs() < 0.05, "{from:?} {to:?} {time}: {a} {b}");
                    }
                    assert!((last.rain - now.rain).abs() < 0.02, "{time}");
                    last = now;
                }
                assert!(last.wind <= 1.0);
            }
        }
    }
}
