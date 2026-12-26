//! What is heard at a place at an hour: numbers only, so that it can be tested. Where
//! the sounds come from follows from what the things of the map do; a map where nobody
//! lives is open country.

use engine::{Vec2, Vec3};

use gamedata::map::component::Behaviour;
use gamedata::MapDef;

use crate::view::fresh_water::courses;
use crate::view::settled::Settled;

/// Sounds that go on, in the order of [`Heard::parts`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Voice {
    /// Carts and people somewhere in the streets.
    Bustle,
    Market,
    Tavern,
    Birds,
    Crickets,
    Brook,
    Fountain,
    Forge,
    Mill,
}

pub const VOICES: [Voice; 9] = [
    Voice::Bustle,
    Voice::Market,
    Voice::Tavern,
    Voice::Birds,
    Voice::Crickets,
    Voice::Brook,
    Voice::Fountain,
    Voice::Forge,
    Voice::Mill,
];

/// How loud something is over the day: hours and what holds there, even in between.
type Day = [(f32, f32)];

// The sun rises at about 6 and sets at about 18. When the stalls are open and who sits
// outside in the evening is in `data/maps/town.map`.
const BUSTLE: &Day = &[
    (5.5, 0.0),
    (7.0, 0.6),
    (9.0, 1.0),
    (17.0, 1.0),
    (19.0, 0.4),
    (21.0, 0.1),
    (22.5, 0.0),
];
const MARKET: &Day = &[
    (6.5, 0.0),
    (8.5, 0.8),
    (10.0, 1.0),
    (16.0, 1.0),
    (17.5, 0.5),
    (18.5, 0.0),
];
const TAVERN: &Day = &[
    (11.0, 0.0),
    (12.0, 0.4),
    (14.0, 0.25),
    (17.0, 0.5),
    (18.5, 1.0),
    (21.0, 0.9),
    (22.5, 0.35),
    (23.5, 0.0),
];
const BIRDS: &Day = &[
    (4.8, 0.0),
    (6.2, 1.0),
    (9.0, 0.7),
    (16.0, 0.7),
    (17.5, 0.85),
    (18.7, 0.0),
];
const CRICKETS: &Day = &[
    (0.0, 1.0),
    (4.0, 0.8),
    (6.0, 0.0),
    (17.8, 0.0),
    (19.8, 1.0),
    (24.0, 1.0),
];
/// At night only embers; by day the bellows are heard as well.
const FORGE: &Day = &[(5.8, 0.25), (6.6, 1.0), (17.0, 1.0), (18.0, 0.25)];

/// Metres up to which something is at its loudest, and from which on it is silent.
type Reach = (f32, f32);
const AT_MARKET: Reach = (7.0, 45.0);
const AT_TAVERN: Reach = (8.0, 38.0);
const AT_BROOK: Reach = (3.5, 30.0);
const AT_FOUNTAIN: Reach = (3.5, 28.0);
const AT_FORGE: Reach = (3.0, 24.0);
const AT_MILL: Reach = (8.0, 48.0);
/// The streets are liveliest around the market, and this much is left far from it.
const LIVELY: Reach = (15.0, 75.0);
const QUIET_LANE: f32 = 0.35;
/// Metres inside the wall of the town and outside of it between which the town goes
/// over into the country.
const WALL: (f32, f32) = (-5.0, 25.0);
/// In a town there are fewer animals than outside.
const BIRDS_IN_TOWN: f32 = 0.6;
const CRICKETS_IN_TOWN: f32 = 0.6;
/// The wind of a fair day in the open, as a part of the strongest.
const BREEZE: f32 = 0.3;

#[derive(Debug, Clone, Copy)]
pub struct Now {
    /// Of the day that is shown, 0 to 24.
    pub hour: f32,
    /// 0 to 1.
    pub rain: f32,
    /// Besides that of a fair day, 0 to 1.
    pub wind: f32,
    /// How much of the sea is heard, 0 to 1.
    pub sea: f32,
}

#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Part {
    /// 0 to 1.
    pub level: f32,
    /// Where it comes from; `None` if from everywhere.
    pub from: Option<Vec3>,
}

/// What there is to hear at a place.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Heard {
    /// Of [`VOICES`].
    pub parts: [Part; VOICES.len()],
    /// The least that is heard of the wind, as in the sounds of the weather.
    pub breeze: f32,
    /// 1 in a town, 0 in the country.
    pub town: f32,
    pub church: Option<Vec3>,
}

/// Where sounds come from on a map.
#[derive(Default)]
pub struct Sources {
    /// Where people live, if somebody does.
    settled: Option<Settled>,
    market: Vec<Vec3>,
    taverns: Vec<Vec3>,
    brook: Vec<Vec3>,
    fountains: Vec<Vec3>,
    forges: Vec<Vec3>,
    mills: Vec<Vec3>,
    church: Option<Vec3>,
}

impl Sources {
    /// `forges`: where the fires of forges burn.
    pub fn new(map: &MapDef, forges: Vec<Vec3>) -> Self {
        let that_do = |counts: &[Behaviour]| -> Vec<Vec3> {
            let things = map.scene.things.iter();
            let things = things.filter(|t| t.behaviour.is_some_and(|b| counts.contains(&b)));
            things.map(|thing| thing.at.into()).collect()
        };
        let settled = Settled::of(map);
        Self {
            market: that_do(&[Behaviour::Market, Behaviour::MarketStall]),
            taverns: that_do(&[Behaviour::Tavern]),
            brook: courses(&map.scene.waters),
            fountains: that_do(&[Behaviour::Fountain]),
            forges,
            mills: that_do(&[Behaviour::Mill]),
            church: that_do(&[Behaviour::Church]).first().copied(),
            settled: (map.safe || settled.has_outline()).then_some(settled),
        }
    }

    pub fn heard(&self, ears: Vec3, now: &Now) -> Heard {
        let outside = self.settled.as_ref();
        let outside = outside.map_or(f32::INFINITY, |s| s.outside(Vec2::new(ears.x, ears.z)));
        let town = 1.0 - smooth(WALL.0, WALL.1, outside);
        let mixed = |in_town: f32| in_town * town + (1.0 - town);
        // Animals fall silent in the rain, and people go under a roof.
        let dry = 1.0 - smooth(0.0, 0.4, now.rain);
        let calm = 1.0 - 0.7 * now.wind.clamp(0.0, 1.0);
        let people = 1.0 - 0.7 * smooth(0.0, 0.8, now.rain);
        let land = 1.0 - 0.8 * now.sea.clamp(0.0, 1.0);
        let animals = dry * calm * land;
        let sails = 0.5 + 0.5 * now.wind.clamp(0.0, 1.0);
        let by_day = |day: &Day| over_the_day(day, now.hour);
        let near = |places: &[Vec3], reach: Reach, level: f32| {
            let place = nearest(places, ears);
            Part {
                level: place.map_or(0.0, |p| fading(level_distance(p, ears), reach)) * level,
                from: place,
            }
        };
        let everywhere = |level: f32| Part { level, from: None };
        let lively = near(&self.market, LIVELY, 1.0 - QUIET_LANE).level + QUIET_LANE;
        let parts = VOICES.map(|voice| match voice {
            Voice::Bustle => everywhere(by_day(BUSTLE) * town * lively * people),
            Voice::Market => near(&self.market, AT_MARKET, by_day(MARKET) * people),
            Voice::Tavern => near(&self.taverns, AT_TAVERN, by_day(TAVERN) * people),
            Voice::Birds => everywhere(by_day(BIRDS) * mixed(BIRDS_IN_TOWN) * animals),
            Voice::Crickets => everywhere(by_day(CRICKETS) * mixed(CRICKETS_IN_TOWN) * animals),
            Voice::Brook => near(&self.brook, AT_BROOK, 1.0),
            Voice::Fountain => near(&self.fountains, AT_FOUNTAIN, 1.0),
            Voice::Forge => near(&self.forges, AT_FORGE, by_day(FORGE)),
            Voice::Mill => near(&self.mills, AT_MILL, sails),
        });
        Heard {
            parts,
            breeze: BREEZE * (1.0 - town),
            town,
            church: self.church,
        }
    }
}

/// Without the height: a fountain is as loud at the top of its steps.
pub fn level_distance(a: Vec3, b: Vec3) -> f32 {
    Vec2::new(a.x - b.x, a.z - b.z).length()
}

fn nearest(places: &[Vec3], ears: Vec3) -> Option<Vec3> {
    let far = |p: &Vec3| level_distance(*p, ears);
    let places = places.iter().copied();
    places.min_by(|a, b| far(a).total_cmp(&far(b)))
}

/// As the engine makes single sounds quieter: like real ones, less what would be left
/// at the end.
pub fn fading(distance: f32, (full, silent): Reach) -> f32 {
    let (left, end) = (full / distance.max(full), full / silent);
    ((left - end) / (1.0 - end)).max(0.0)
}

fn smooth(from: f32, to: f32, at: f32) -> f32 {
    let x = ((at - from) / (to - from)).clamp(0.0, 1.0);
    x * x * (3.0 - 2.0 * x)
}

/// Before the first hour and after the last it stays as it is there.
fn over_the_day(day: &Day, hour: f32) -> f32 {
    let next = day.iter().position(|(at, _)| *at > hour);
    match next {
        Some(0) => day[0].1,
        Some(next) => {
            let ((from, a), (to, b)) = (day[next - 1], day[next]);
            a + (b - a) * (hour - from) / (to - from)
        }
        None => day.last().map_or(0.0, |last| last.1),
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use crate::game::testing;

    pub fn fair(hour: f32) -> Now {
        Now {
            hour,
            rain: 0.0,
            wind: 0.0,
            sea: 0.0,
        }
    }

    fn town() -> Sources {
        let data = testing::data();
        let [x, z] = data.people["town"].spots["anvil"].places[0];
        Sources::new(&data.maps["town"], vec![Vec3::new(x, 10.0, z)])
    }

    fn level(heard: &Heard, voice: Voice) -> f32 {
        heard.parts[voice as usize].level
    }

    const SQUARE: Vec3 = Vec3::new(-8.0, 5.5, -12.0);

    #[test]
    fn the_voices_are_in_their_order() {
        for (i, voice) in VOICES.into_iter().enumerate() {
            assert_eq!(voice as usize, i);
        }
    }

    #[test]
    fn every_source_of_the_town_is_found() {
        let town = town();
        assert!(town.market.len() > 2 && town.brook.len() > 100);
        for places in [&town.taverns, &town.fountains, &town.mills] {
            assert_eq!(places.len(), 1);
        }
        assert!(town.church.is_some());
        let at = |voice, x, z| level(&town.heard(Vec3::new(x, 0.0, z), &fair(12.0)), voice);
        assert!(at(Voice::Fountain, 6.6, -17.5) > 0.99);
        assert!(at(Voice::Brook, 29.0, -16.0) > 0.99);
        assert!(at(Voice::Forge, -1.0, -89.0) > 0.99);
        assert!(at(Voice::Mill, 57.0, -59.0) > 0.45);
        // Only near them.
        for voice in [Voice::Fountain, Voice::Brook, Voice::Forge, Voice::Mill] {
            assert_eq!(at(voice, -45.0, -30.0), 0.0, "{voice:?}");
        }
    }

    #[test]
    fn the_market_talks_by_day_and_crickets_sing_at_night() {
        let town = town();
        let (day, night) = (
            town.heard(SQUARE, &fair(11.0)),
            town.heard(SQUARE, &fair(1.0)),
        );
        assert!(level(&day, Voice::Market) > 0.8 && level(&day, Voice::Bustle) > 0.8);
        assert!(level(&day, Voice::Birds) > 0.3 && level(&day, Voice::Crickets) == 0.0);
        for voice in [Voice::Market, Voice::Bustle, Voice::Tavern, Voice::Birds] {
            assert_eq!(level(&night, voice), 0.0, "{voice:?}");
        }
        assert!(level(&night, Voice::Crickets) > 0.5);
        // In the evening at the tavern, and hardly across the town.
        let tavern = town.taverns[0] + Vec3::Z * 8.0;
        assert!(level(&town.heard(tavern, &fair(20.0)), Voice::Tavern) > 0.8);
        let church = Vec3::new(-47.0, 13.0, -28.0);
        assert_eq!(level(&town.heard(church, &fair(20.0)), Voice::Tavern), 0.0);
    }

    #[test]
    fn open_country_has_animals_and_wind_but_no_people() {
        let meadow = Sources::default();
        let day = meadow.heard(Vec3::ZERO, &fair(11.0));
        assert!(level(&day, Voice::Birds) > 0.6 && day.breeze > 0.0);
        for voice in VOICES {
            if voice != Voice::Birds {
                assert_eq!(level(&day, voice), 0.0, "{voice:?}");
            }
        }
        let night = meadow.heard(Vec3::ZERO, &fair(23.0));
        assert!(level(&night, Voice::Crickets) > 0.9 && level(&night, Voice::Birds) == 0.0);
        assert_eq!(day.town, 0.0);
        assert_eq!(town().heard(SQUARE, &fair(11.0)).breeze, 0.0);
    }

    #[test]
    fn rain_silences_animals_and_drives_people_away() {
        let town = town();
        let rain = Now {
            rain: 0.8,
            wind: 0.34,
            ..fair(11.0)
        };
        let (dry, wet) = (town.heard(SQUARE, &fair(11.0)), town.heard(SQUARE, &rain));
        assert_eq!(level(&wet, Voice::Birds), 0.0);
        let market = level(&wet, Voice::Market) / level(&dry, Voice::Market);
        assert!((0.2..0.5).contains(&market), "{market}");
    }

    #[test]
    fn nothing_jumps_on_the_way_nor_with_the_hour() {
        let town = town();
        let steps = |a: &Heard, b: &Heard| {
            let levels = a.parts.iter().zip(&b.parts);
            levels.fold(0.0f32, |most, (a, b)| most.max((a.level - b.level).abs()))
        };
        for hour in [6.0, 12.0, 20.0] {
            // From the meadow's gate to the end of the pier, and across to the mill.
            for (from, to) in [
                (Vec3::new(5.8, 0.0, -112.0), Vec3::new(8.0, 0.0, 70.0)),
                (Vec3::new(-60.0, 0.0, -30.0), Vec3::new(60.0, 0.0, -55.0)),
            ] {
                let at = |i: i32| town.heard(from.lerp(to, i as f32 / 900.0), &fair(hour));
                for i in 0..900 {
                    assert!(steps(&at(i), &at(i + 1)) < 0.07, "{hour} {i}");
                }
            }
        }
        for step in 0..1440 {
            let at = |minute: i32| town.heard(SQUARE, &fair((minute % 1440) as f32 / 60.0));
            assert!(steps(&at(step), &at(step + 1)) < 0.03, "{step}");
        }
    }
}
