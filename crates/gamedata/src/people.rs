//! Who lives on a map: `maps/<key>.people.toml`. The town's is written by
//! tools/blender/town_export.py; its head explains every field.

use std::collections::{HashMap, HashSet};

use serde::Deserialize;

use crate::{index, DataError, MapDef};

/// Instead of the key of a spot: behind the own door, where nobody is seen.
pub const HOME: &str = "home";

/// How far the end of a route may be from the place it leads to.
const ROUNDING: f32 = 0.01;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Pose {
    /// Stands, kneels or lies on the ground.
    Ground,
    /// Sits on a bench.
    Seat,
}

/// A place where something is done.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Spot {
    pub key: String,
    /// Where one is while there, [x, z]; one for each who fits. Need not be walkable.
    pub places: Vec<[f32; 2]>,
    /// The walkable place in front of it, where all ways to it begin and end.
    pub step: [f32; 2],
    /// Unlike the yaw of an `[[npc]]` in degrees: 0 looks along +z, 90 along +x.
    pub yaw_degrees: f32,
    pub pose: Pose,
    /// Dry in the rain.
    pub roof: bool,
    /// Activity key: what is done there when no day says it, for example in the rain.
    pub doing: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PersonKind {
    Person,
    Child,
    Cat,
}

/// From an hour on, somebody is somewhere.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DayEntry {
    /// Hour of the day, 0 to below 24.
    pub from: f64,
    /// Key of a spot, or [`HOME`].
    pub spot: String,
    /// Activity key.
    pub doing: String,
}

/// A way that can be walked in both directions.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Route {
    /// Keys of spots, or [`HOME`].
    pub from: String,
    pub to: String,
    /// Points [x, z], from the [`Spot::step`] of one to that of the other.
    pub line: Vec<[f32; 2]>,
}

impl Route {
    /// Metres, and a little more: see [`Person::distances_to`].
    fn length(&self) -> f32 {
        let legs = self.line.iter().zip(self.line.iter().skip(1));
        legs.map(|(a, b)| (b[0] - a[0]).hypot(b[1] - a[1]))
            .sum::<f32>()
            + 0.01
    }
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Person {
    pub key: String,
    pub name: String,
    pub role: String,
    pub kind: PersonKind,
    /// The walkable place before the own door. None: always on the map.
    #[serde(default)]
    pub home: Option<[f32; 2]>,
    /// By hour, ascending. The last entry goes on after midnight.
    pub day: Vec<DayEntry>,
    /// Spots to go round again and again, see [`Person::round_at`].
    #[serde(default)]
    pub round: Vec<String>,
    /// Where to go in the rain: a spot or [`HOME`]. None: goes on as always.
    #[serde(default)]
    pub rain: Option<String>,
    /// The same for a thunderstorm at night, instead of `rain`.
    #[serde(default)]
    pub storm_at_night: Option<String>,
    /// In words, what they have with them on their ways.
    #[serde(default)]
    pub carries: Option<String>,
    #[serde(default)]
    pub routes: Vec<Route>,
}

impl Person {
    fn entry_at(&self, hour: f64) -> usize {
        let begun = self.day.iter().rposition(|e| e.from <= hour);
        begun.unwrap_or(self.day.len().saturating_sub(1))
    }

    /// What the day has them do at an hour. A loaded person always has an entry.
    pub fn at(&self, hour: f64) -> Option<&DayEntry> {
        self.day.get(self.entry_at(hour))
    }

    /// The spots to go round at an hour, over and over in this order, instead of
    /// staying at the one of [`Person::at`]. It begins when the day has them at the
    /// first of these spots, and ends when it has them at one that is not among them.
    pub fn round_at(&self, hour: f64) -> Option<&[String]> {
        let first = self.round.first()?;
        let now = self.entry_at(hour);
        let (later, before) = (self.day.get(now + 1..)?, self.day.get(..=now)?);
        let back = before.iter().rev().chain(later.iter().rev());
        let mut round = back.take_while(|e| self.round.contains(&e.spot));
        round.any(|e| e.spot == *first).then_some(&self.round)
    }

    /// The points from one spot (or [`HOME`]) to another, both ends included. Known for
    /// all that follow each other in the day or in the round, from each spot of the
    /// round to where the day goes on after it, and between each place of the day (and
    /// home) and both shelters. None for others.
    pub fn way(&self, from: &str, to: &str) -> Option<Vec<[f32; 2]>> {
        self.routes.iter().find_map(|r| {
            if r.from == from && r.to == to {
                Some(r.line.clone())
            } else if r.from == to && r.to == from {
                Some(r.line.iter().rev().copied().collect())
            } else {
                None
            }
        })
    }

    /// How far it is to a spot (or [`HOME`]) from every other one that is connected with
    /// it, along the ways of [`Person::way`] and through other spots where there is no
    /// direct one. Each way counts a little more than its length, so that whoever always
    /// goes on to the spot that makes this least arrives, even over ways of no length.
    pub fn distances_to<'a>(&'a self, to: &'a str) -> HashMap<&'a str, f32> {
        let mut distances = HashMap::from([(to, 0.0)]);
        // Every round settles at least one more spot.
        for _ in 0..=self.routes.len() {
            let mut changed = false;
            for route in &self.routes {
                let length = route.length();
                for (a, b) in [(&route.from, &route.to), (&route.to, &route.from)] {
                    let Some(rest) = distances.get(b.as_str()) else {
                        continue;
                    };
                    let through = length + rest;
                    if distances
                        .get(a.as_str())
                        .is_none_or(|known| through < *known)
                    {
                        distances.insert(a, through);
                        changed = true;
                    }
                }
            }
            if !changed {
                break;
            }
        }
        distances
    }

    /// Where to go first on the shortest way from one spot (or [`HOME`]) to another, and
    /// the points to there. None if they are the same or not connected.
    pub fn first_way(&self, from: &str, to: &str) -> Option<(&str, Vec<[f32; 2]>)> {
        if from == to {
            return None;
        }
        let distances = self.distances_to(to);
        let next = self.routes.iter().filter_map(|r| {
            let next = if r.from == from {
                r.to.as_str()
            } else if r.to == from {
                r.from.as_str()
            } else {
                return None;
            };
            Some((next, r.length() + distances.get(next)?))
        });
        let (next, _) = next.min_by(|a, b| a.1.total_cmp(&b.1))?;
        Some((next, self.way(from, next)?))
    }

    /// All ways that [`Person::way`] promises.
    fn needed(&self) -> Vec<(&str, &str)> {
        fn circle<'a>(keys: &[&'a str]) -> Vec<(&'a str, &'a str)> {
            let next = keys.iter().cycle().skip(1);
            keys.iter().copied().zip(next.copied()).collect()
        }
        let day: Vec<&str> = self.day.iter().map(|e| e.spot.as_str()).collect();
        let round: Vec<&str> = self.round.iter().map(String::as_str).collect();
        let mut needed = circle(&day);
        for (last, next) in circle(&day) {
            if round.contains(&last) && !round.contains(&next) {
                needed.extend(round.iter().map(|spot| (*spot, next)));
            }
        }
        needed.extend(circle(&round));
        let mut stays = day;
        stays.extend(&round);
        stays.extend(self.home.map(|_| HOME));
        for shelter in [&self.rain, &self.storm_at_night].into_iter().flatten() {
            needed.extend(stays.iter().map(|spot| (*spot, shelter.as_str())));
            stays.push(shelter);
        }
        needed.retain(|(from, to)| from != to);
        needed
    }
}

/// A stream or a pond that players may wade through. The people of the map do not.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
struct Water {
    /// Its middle, [x, z].
    line: Vec<[f32; 2]>,
    /// Metres from there to the shore.
    half_width: f32,
}

/// A dry deck over a [`Water`], along the axes.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
struct Bridge {
    min: [f32; 2],
    max: [f32; 2],
}

/// Everybody who lives on one map.
#[derive(Debug, Clone)]
pub struct People {
    pub spots: HashMap<String, Spot>,
    /// As in the file.
    pub persons: Vec<Person>,
    water: Vec<Water>,
    bridges: Vec<Bridge>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct PeopleFile {
    #[serde(default)]
    spot: Vec<Spot>,
    #[serde(default)]
    person: Vec<Person>,
    #[serde(default)]
    water: Vec<Water>,
    #[serde(default)]
    bridge: Vec<Bridge>,
}

impl People {
    pub(crate) fn new(file: PeopleFile, map: &MapDef) -> Result<Self, DataError> {
        index("person", file.person.iter().collect(), |p| &p.key)?;
        let people = Self {
            spots: index("spot", file.spot, |s| &s.key)?,
            persons: file.person,
            water: file.water,
            bridges: file.bridge,
        };
        let checked = people.check(map);
        checked.map_err(|e| DataError::Invalid(format!("people of map {}: {e}", map.key)))?;
        Ok(people)
    }

    /// Whether the middle of somebody at a place is in the water of a stream or a pond. The
    /// sea is not known here: see [`crate::Terrain::water_level`].
    pub fn is_in_water(&self, [x, z]: [f32; 2]) -> bool {
        let on = |b: &Bridge| x > b.min[0] && x < b.max[0] && z > b.min[1] && z < b.max[1];
        let within = |w: &Water| {
            let mut legs = w.line.iter().zip(w.line.iter().skip(1));
            legs.any(|(a, b)| from_leg([x, z], *a, *b) < w.half_width)
        };
        self.water.iter().any(within) && !self.bridges.iter().any(on)
    }

    pub fn person(&self, key: &str) -> Option<&Person> {
        self.persons.iter().find(|p| p.key == key)
    }

    /// Where the ways of a person to a spot or [`HOME`] end.
    pub fn step(&self, person: &Person, spot: &str) -> Option<[f32; 2]> {
        if spot == HOME {
            person.home
        } else {
            self.spots.get(spot).map(|s| s.step)
        }
    }

    fn check(&self, map: &MapDef) -> Result<(), String> {
        // Not a number is not inside either.
        let inside = |p: &[f32; 2]| (0..2).all(|i| p[i] > map.min[i] && p[i] < map.max[i]);
        let walkable = |p: &[f32; 2]| {
            let ground = map.terrain.as_ref();
            inside(p) && ground.is_none_or(|t| t.is_walkable(p[0], p[1]))
        };
        for spot in self.spots.values() {
            let key = &spot.key;
            if key == HOME {
                return Err(format!("a spot cannot be called {HOME:?}"));
            }
            if spot.places.is_empty() || !spot.places.iter().all(inside) {
                return Err(format!("spot {key}: needs places inside the map"));
            }
            if !walkable(&spot.step) {
                return Err(format!("spot {key}: its step is not on walkable ground"));
            }
            if !spot.yaw_degrees.is_finite() || spot.doing.is_empty() {
                return Err(format!("spot {key}: yaw_degrees or doing is invalid"));
            }
        }
        for water in &self.water {
            let numbers = water.line.iter().flatten().chain([&water.half_width]);
            if water.line.len() < 2 || !numbers.copied().all(f32::is_finite) {
                return Err("water needs a line of points and a half_width".into());
            }
        }
        for person in &self.persons {
            let checked = self.check_person(person, walkable);
            checked.map_err(|e| format!("{}: {e}", person.key))?;
        }
        Ok(())
    }

    fn check_person(
        &self,
        person: &Person,
        walkable: impl Fn(&[f32; 2]) -> bool,
    ) -> Result<(), String> {
        if person.name.is_empty() {
            return Err("has no name".into());
        }
        if !person.home.as_ref().is_none_or(&walkable) {
            return Err("home is not on walkable ground".into());
        }
        let hours = || person.day.iter().map(|e| e.from);
        if person.day.is_empty()
            || !hours().all(|h| (0.0..24.0).contains(&h))
            || !hours().zip(hours().skip(1)).all(|(a, b)| a < b)
        {
            return Err("the day needs entries with ascending hours from 0 to below 24".into());
        }
        if person.day.iter().any(|e| e.doing.is_empty()) {
            return Err("an entry of the day says nothing about what is done".into());
        }
        let shelters = [&person.rain, &person.storm_at_night].into_iter().flatten();
        let ends = person.routes.iter().flat_map(|r| [&r.from, &r.to]);
        let named = person.day.iter().map(|e| &e.spot).chain(&person.round);
        for spot in named.chain(shelters).chain(ends) {
            if self.step(person, spot).is_none() {
                return Err(format!("there is no spot {spot:?}"));
            }
        }
        let in_day = |spot: &String| person.day.iter().any(|e| e.spot == *spot);
        if !person.round.first().is_none_or(in_day) {
            return Err("the round never begins: its first spot is not in the day".into());
        }

        let mut known = HashSet::new();
        for route in &person.routes {
            let (from, to) = (route.from.as_str(), route.to.as_str());
            if from == to || !known.insert((from, to)) || known.contains(&(to, from)) {
                return Err(format!("the route from {from} to {to} is there twice"));
            }
            for (end, spot) in [(route.line.first(), from), (route.line.last(), to)] {
                let near =
                    |a: &[f32; 2], b: [f32; 2]| (0..2).all(|i| (a[i] - b[i]).abs() < ROUNDING);
                let step = self.step(person, spot);
                if !end.zip(step).is_some_and(|(end, step)| near(end, step)) {
                    return Err(format!(
                        "the route from {from} to {to} does not end at {spot}"
                    ));
                }
            }
            if let Some([x, z]) = route.line.iter().find(|p| !walkable(p)) {
                return Err(format!(
                    "the route from {from} to {to} leaves walkable ground at [{x}, {z}]"
                ));
            }
        }
        let mut missing: Vec<String> = person
            .needed()
            .into_iter()
            .filter(|(a, b)| !known.contains(&(*a, *b)) && !known.contains(&(*b, *a)))
            .map(|(a, b)| format!("{a} - {b}"))
            .collect();
        missing.sort();
        missing.dedup();
        if missing.is_empty() {
            Ok(())
        } else {
            Err(format!("routes are missing: {}", missing.join(", ")))
        }
    }
}

/// From a point to a straight piece between two others.
fn from_leg(p: [f32; 2], a: [f32; 2], b: [f32; 2]) -> f32 {
    let along = [b[0] - a[0], b[1] - a[1]];
    let square = along[0] * along[0] + along[1] * along[1];
    let share = if square > 0.0 {
        (((p[0] - a[0]) * along[0] + (p[1] - a[1]) * along[1]) / square).clamp(0.0, 1.0)
    } else {
        0.0
    };
    (a[0] + along[0] * share - p[0]).hypot(a[1] + along[1] * share - p[1])
}
