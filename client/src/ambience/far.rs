//! Single sounds from far away: a gull, a dog, the church bell. Never in a rhythm:
//! how long until the next is drawn anew each time, and none is quite like the last.

use std::f32::consts::TAU;

use engine::{Vec2, Vec3};

use super::heard::{fading, level_distance, Heard, Now};

/// With the volume of the sound effects at its highest.
const GULL: f32 = 0.13;
const DOG: f32 = 0.10;
const BELL: f32 = 0.18;
/// Seconds between two of them.
const GULLS: (f32, f32) = (35.0, 150.0);
const DOGS: (f32, f32) = (90.0, 380.0);
/// Gulls stay this near to the water: loudest and silent, in metres.
const AT_SEA: (f32, f32) = (18.0, 60.0);
/// The bell is heard in the whole town.
const AT_CHURCH: (f32, f32) = (18.0, 150.0);
const FAR_BELL: f32 = 0.35;
/// It rings in the morning, at noon and in the evening. An hour lasts only a few
/// minutes: with every one of them it would be a clockwork.
const RINGS: [f32; 3] = [6.0, 12.0, 18.0];
const STROKES: usize = 3;
/// Seconds from one stroke to the next, about.
const SWING: f32 = 3.3;
/// More hours than this in one frame are another time that was chosen, not one that
/// has come.
const PASSING: f32 = 0.5;
/// They are silent in rain from this strength on.
const WET: f32 = 0.3;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Caller {
    Gull,
    Dog,
    Bell,
}

/// To be played now.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Call {
    pub who: Caller,
    pub volume: f32,
    /// Seen from the listener, of length 1.
    pub direction: Vec3,
    /// How fast it is played, and so how high it sounds.
    pub speed: f32,
}

pub struct Far {
    random: Random,
    gull: f32,
    dog: f32,
    hour: Option<f32>,
    /// Seconds until each of the strokes that are still to come.
    strokes: Vec<f32>,
}

impl Far {
    pub fn new(seed: u32) -> Self {
        let mut random = Random(seed.max(1));
        Self {
            // One can come soon after somebody enters.
            gull: random.range(8.0, GULLS.1),
            dog: random.range(20.0, DOGS.1),
            random,
            hour: None,
            strokes: Vec::new(),
        }
    }

    /// Outside the world.
    pub fn stop(&mut self) {
        self.hour = None;
        self.strokes.clear();
    }

    /// `to_shore`: from the listener to the nearest water of the sea.
    pub fn due(
        &mut self,
        seconds: f32,
        ears: Vec3,
        heard: &Heard,
        now: &Now,
        to_shore: Option<Vec2>,
    ) -> Vec<Call> {
        let mut calls = Vec::new();
        self.gull -= seconds;
        if self.gull <= 0.0 {
            self.gull = self.random.range(GULLS.0, GULLS.1);
            // Drawn in any case, so that none waits for somebody to come.
            let speed = self.random.range(0.92, 1.08);
            let part = self.random.range(0.5, 1.0);
            let aside = self.random.range(-1.0, 1.0);
            let by_day = (5.5..19.0).contains(&now.hour) && now.rain < WET;
            if let Some(shore) = to_shore.filter(|_| by_day) {
                let volume = GULL * part * fading(shore.length(), AT_SEA);
                let to_sea = Vec2::from_angle(aside).rotate(shore.normalize_or(Vec2::Y));
                calls.push(Call {
                    who: Caller::Gull,
                    volume,
                    direction: Vec3::new(to_sea.x, 0.0, to_sea.y),
                    speed,
                });
            }
        }
        self.dog -= seconds;
        if self.dog <= 0.0 {
            self.dog = self.random.range(DOGS.0, DOGS.1);
            let speed = self.random.range(0.92, 1.06);
            let part = self.random.range(0.5, 1.0);
            let direction = Vec2::from_angle(self.random.range(0.0, TAU));
            if now.rain < WET {
                calls.push(Call {
                    who: Caller::Dog,
                    volume: DOG * part * heard.town,
                    direction: Vec3::new(direction.x, 0.0, direction.y),
                    speed,
                });
            }
        }
        self.ring(seconds, ears, heard, now, &mut calls);
        calls.retain(|call| call.volume > 0.005);
        calls
    }

    fn ring(&mut self, seconds: f32, ears: Vec3, heard: &Heard, now: &Now, calls: &mut Vec<Call>) {
        let before = self.hour.replace(now.hour).unwrap_or(now.hour);
        let has_come = |ring: &f32| before < *ring && now.hour >= *ring;
        if now.hour - before < PASSING && RINGS.iter().any(has_come) {
            self.strokes.clear();
            let mut at = 0.0;
            for _ in 0..STROKES {
                self.strokes.push(at);
                at += SWING * self.random.range(0.97, 1.04);
            }
        }
        let Some(church) = heard.church else {
            self.strokes.clear();
            return;
        };
        for stroke in &mut self.strokes {
            *stroke -= seconds;
        }
        let waiting = self.strokes.len();
        self.strokes.retain(|stroke| *stroke > 0.0);
        if self.strokes.len() < waiting {
            let near = fading(level_distance(church, ears), AT_CHURCH);
            calls.push(Call {
                who: Caller::Bell,
                volume: BELL * (FAR_BELL + (1.0 - FAR_BELL) * near),
                direction: (church - ears).with_y(0.0).normalize_or(Vec3::Z),
                speed: 1.0,
            });
        }
    }
}

/// Repeatable random numbers (xorshift).
pub struct Random(pub u32);

impl Random {
    pub fn range(&mut self, from: f32, to: f32) -> f32 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 17;
        self.0 ^= self.0 << 5;
        from + (to - from) * ((self.0 >> 8) as f32 / (1u32 << 24) as f32)
    }
}

#[cfg(test)]
mod tests {
    use super::super::heard::tests::fair;
    use super::*;

    const FRAME: f32 = 0.05;

    fn in_town() -> Heard {
        Heard {
            town: 1.0,
            church: Some(Vec3::new(-47.0, 13.0, -43.0)),
            ..Heard::default()
        }
    }

    /// When whom is heard, in seconds.
    fn listen(far: &mut Far, seconds: f32, now: &Now, shore: Option<Vec2>) -> Vec<(f32, Call)> {
        let mut all = Vec::new();
        for frame in 0..(seconds / FRAME) as usize {
            let calls = far.due(FRAME, Vec3::ZERO, &in_town(), now, shore);
            all.extend(calls.into_iter().map(|c| (frame as f32 * FRAME, c)));
        }
        all
    }

    #[test]
    fn nobody_calls_in_a_rhythm() {
        let mut far = Far::new(77);
        let shore = Some(Vec2::Y * 10.0);
        let calls = listen(&mut far, 6.0 * 3600.0, &fair(10.0), shore);
        for (who, (least, most)) in [(Caller::Gull, GULLS), (Caller::Dog, DOGS)] {
            let times: Vec<f32> = calls
                .iter()
                .filter(|(_, c)| c.who == who)
                .map(|(at, _)| *at)
                .collect();
            assert!(times.len() > 40, "{who:?}: {}", times.len());
            let gaps: Vec<f32> = times.windows(2).map(|t| t[1] - t[0]).collect();
            let around = |gap: &f32| (least - 1.0..most + 1.0).contains(gap);
            assert!(gaps.iter().all(around), "{gaps:?}");
            let alike = gaps.windows(2).filter(|g| (g[0] - g[1]).abs() < 3.0);
            assert!(alike.count() * 6 < gaps.len(), "{gaps:?}");
        }
        assert!(calls.iter().all(|(_, c)| c.volume <= GULL.max(DOG)));
    }

    #[test]
    fn gulls_are_at_the_sea_by_day_in_dry_weather() {
        let gulls = |now: Now, shore: Option<Vec2>| {
            let calls = listen(&mut Far::new(5), 3600.0, &now, shore);
            calls.iter().filter(|(_, c)| c.who == Caller::Gull).count()
        };
        assert!(gulls(fair(12.0), Some(Vec2::Y * 20.0)) > 10);
        assert_eq!(gulls(fair(12.0), Some(Vec2::Y * 80.0)), 0);
        assert_eq!(gulls(fair(12.0), None), 0);
        assert_eq!(gulls(fair(23.0), Some(Vec2::Y)), 0);
        let wet = Now {
            rain: 0.8,
            ..fair(12.0)
        };
        assert_eq!(gulls(wet, Some(Vec2::Y)), 0);
    }

    #[test]
    fn the_bell_rings_when_its_hour_comes_and_not_when_one_is_chosen() {
        let mut far = Far::new(9);
        let mut strokes = |hour: f32, seconds: f32| {
            let calls = listen(&mut far, seconds, &fair(hour), None);
            let bells = calls.into_iter().filter(|(_, c)| c.who == Caller::Bell);
            bells.map(|(at, _)| at).collect::<Vec<_>>()
        };
        assert!(strokes(11.99, 5.0).is_empty());
        let noon = strokes(12.0, 30.0);
        assert_eq!(noon.len(), STROKES, "{noon:?}");
        assert!(noon.windows(2).all(|t| t[1] - t[0] > 3.0));
        assert!(strokes(13.0, 30.0).is_empty());
        // Somebody chooses the night, and then the morning.
        assert!(strokes(22.0, 30.0).is_empty());
        assert!(strokes(7.0, 30.0).is_empty());
    }
}
