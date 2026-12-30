//! Who lives on a map, where they are at which hour, and the ways between. The first two
//! are in `maps/<key>.map`, the ways in `maps/<key>.ways`.

use std::borrow::Cow;
use std::collections::{HashMap, HashSet};

use ids::{ActivityId, MapId, PersonId, SpotId};
use serde::{Deserialize, Serialize};

use crate::map::file;
use crate::map::problem::At;
use crate::map::ways::Ways;
use crate::{MapDef, Registry};

/// In the files, instead of the key of a spot.
pub(crate) const HOME: &str = "home";

/// Where somebody of the townsfolk can be told to go.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Stay {
    /// Behind the own door, where nobody is seen.
    Home,
    Spot(SpotId),
}

impl Stay {
    pub fn spot(self) -> Option<SpotId> {
        match self {
            Stay::Home => None,
            Stay::Spot(id) => Some(id),
        }
    }
}

/// How far the end of a route may be from the place it leads to.
const ROUNDING: f32 = 0.01;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Pose {
    /// Stands, kneels or lies on the ground.
    Ground,
    /// Sits on a bench.
    Seat,
}

/// A place where something is done.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Spot {
    pub id: SpotId,
    pub key: String,
    /// As it stands in a sentence: "the gate post". Quest logs show it.
    pub name: String,
    /// Where one is while there, [x, z]; one for each who fits. Need not be walkable.
    pub places: Vec<[f32; 2]>,
    /// The walkable place in front of it, where all ways to it begin and end.
    pub step: [f32; 2],
    /// 0 looks along +z, 90 along +x.
    pub yaw_degrees: f32,
    pub pose: Pose,
    /// Dry in the rain.
    pub roof: bool,
    /// What is done there when no day says it, for example in the rain.
    pub doing: ActivityId,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PersonKind {
    Person,
    Child,
    Cat,
}

/// From an hour on, somebody is somewhere.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DayEntry {
    /// Hour of the day, 0 to below 24.
    pub from: f64,
    pub spot: Stay,
    pub doing: ActivityId,
}

/// A way that can be walked in both directions.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Route {
    pub from: Stay,
    pub to: Stay,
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

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Person {
    pub id: PersonId,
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
    pub round: Vec<Stay>,
    /// Where to go in the rain. None: goes on as always.
    #[serde(default)]
    pub rain: Option<Stay>,
    /// The same for a thunderstorm at night, instead of `rain`.
    #[serde(default)]
    pub storm_at_night: Option<Stay>,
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
    pub fn round_at(&self, hour: f64) -> Option<&[Stay]> {
        let first = self.round.first()?;
        let now = self.entry_at(hour);
        let (later, before) = (self.day.get(now + 1..)?, self.day.get(..=now)?);
        let back = before.iter().rev().chain(later.iter().rev());
        let mut round = back.take_while(|e| self.round.contains(&e.spot));
        round.any(|e| e.spot == *first).then_some(&self.round)
    }

    /// The points from one spot (or home) to another, both ends included. Known for
    /// all that follow each other in the day or in the round, from each spot of the
    /// round to where the day goes on after it, and between each place of the day (and
    /// home) and both shelters. None for others.
    pub fn way(&self, from: Stay, to: Stay) -> Option<Vec<[f32; 2]>> {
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

    /// How far it is to a spot (or home) from every other one that is connected with
    /// it, along the ways of [`Person::way`] and through other spots where there is no
    /// direct one. Each way counts a little more than its length, so that whoever always
    /// goes on to the spot that makes this least arrives, even over ways of no length.
    pub fn distances_to(&self, to: Stay) -> HashMap<Stay, f32> {
        let mut distances = HashMap::from([(to, 0.0)]);
        // Every round settles at least one more spot.
        for _ in 0..=self.routes.len() {
            let mut changed = false;
            for route in &self.routes {
                let length = route.length();
                for (a, b) in [(route.from, route.to), (route.to, route.from)] {
                    let Some(rest) = distances.get(&b) else {
                        continue;
                    };
                    let through = length + rest;
                    if distances.get(&a).is_none_or(|known| through < *known) {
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

    /// Where to go first on the shortest way from one spot (or home) to another, and
    /// the points to there. None if they are the same or not connected.
    pub fn first_way(&self, from: Stay, to: Stay) -> Option<(Stay, Vec<[f32; 2]>)> {
        if from == to {
            return None;
        }
        let distances = self.distances_to(to);
        let next = self.routes.iter().filter_map(|r| {
            let next = if r.from == from {
                r.to
            } else if r.to == from {
                r.from
            } else {
                return None;
            };
            Some((next, r.length() + distances.get(&next)?))
        });
        let (next, _) = next.min_by(|a, b| a.1.total_cmp(&b.1))?;
        Some((next, self.way(from, next)?))
    }

    /// All ways that [`Person::way`] promises, some of them twice or in both directions.
    pub fn needed(&self) -> Vec<(Stay, Stay)> {
        fn circle(stays: &[Stay]) -> Vec<(Stay, Stay)> {
            let next = stays.iter().cycle().skip(1);
            stays.iter().copied().zip(next.copied()).collect()
        }
        let day: Vec<Stay> = self.day.iter().map(|e| e.spot).collect();
        let round = &self.round;
        let mut needed = circle(&day);
        for (last, next) in circle(&day) {
            if round.contains(&last) && !round.contains(&next) {
                needed.extend(round.iter().map(|spot| (*spot, next)));
            }
        }
        needed.extend(circle(round));
        let mut stays = day;
        stays.extend(round);
        stays.extend(self.home.map(|_| Stay::Home));
        for shelter in [self.rain, self.storm_at_night].into_iter().flatten() {
            needed.extend(stays.iter().map(|spot| (*spot, shelter)));
            stays.push(shelter);
        }
        needed.retain(|(from, to)| from != to);
        needed
    }
}

/// Water that the people of the map do not step into.
#[derive(Debug, Clone, Serialize)]
struct Water {
    /// Its middle, [x, z].
    line: Vec<[f32; 2]>,
    /// Metres from there to the shore.
    half_width: f32,
}

impl Water {
    fn of(water: &file::Water) -> Self {
        match water {
            file::Water::Stream { line, width, .. } => Self {
                line: line.iter().map(|[x, z, _]| [*x, *z]).collect(),
                half_width: width / 2.0,
            },
            // A short line along the longer side, with round ends.
            file::Water::Pond {
                at: [x, z],
                half: [along_x, along_z],
                ..
            } => {
                let (x_more, z_more) = (along_x - along_z, along_z - along_x);
                let (dx, dz) = (x_more.max(0.0), z_more.max(0.0));
                Self {
                    line: vec![[x - dx, z - dz], [x + dx, z + dz]],
                    half_width: along_x.min(*along_z),
                }
            }
        }
    }
}

/// Everybody who lives on one map.
#[derive(Debug, Clone, Serialize)]
pub struct People {
    /// Id and key of the map.
    pub id: MapId,
    pub key: String,
    pub spots: Registry<Spot>,
    pub persons: Registry<Person>,
    water: Vec<Water>,
    bridges: Vec<file::Bridge>,
}

impl People {
    /// Without steps and ways: see [`People::walk`].
    pub(crate) fn new(map: &MapDef, spots: Vec<Spot>, persons: Vec<Person>) -> Self {
        Self {
            id: map.id,
            key: map.key.clone(),
            spots: spots.into_iter().collect(),
            persons: persons.into_iter().collect(),
            water: map.scene.waters.iter().map(Water::of).collect(),
            bridges: map.scene.bridges.clone(),
        }
    }

    /// Gives everybody their steps and ways, which must have been found for this map as it
    /// is: [`crate::map::ways::fingerprint`].
    pub fn walk(&mut self, map: &MapDef, ways: &Ways) -> Result<(), String> {
        for spot in self.spots.iter_mut() {
            let step = ways.steps.iter().find(|step| step.spot == spot.id);
            let step = step.ok_or_else(|| format!("there is no step for spot {}", spot.key))?;
            spot.step = step.at;
        }
        for person in self.persons.iter_mut() {
            if person.home.is_some() {
                let home = ways.homes.iter().find(|home| home.person == person.id);
                let home = home.ok_or_else(|| format!("there is no step for {}", person.key))?;
                person.home = Some(home.at);
            }
            let lines = ways.lines.iter().filter(|line| line.person == person.id);
            let routes = lines.map(|line| Route {
                from: line.from.into(),
                to: line.to.into(),
                line: line.line.clone(),
            });
            person.routes = routes.collect();
        }
        let walkable = |at: &[f32; 2]| is_walkable(map, at);
        if let Some(spot) = self.spots.iter().find(|spot| !walkable(&spot.step)) {
            return Err(format!("the step of spot {} is not walkable", spot.key));
        }
        for person in &self.persons {
            let checked = self.check_ways(person, walkable);
            checked.map_err(|e| format!("{}: {e}", person.key))?;
        }
        Ok(())
    }

    /// All numbers here that the ways depend on, for their fingerprint: before
    /// [`People::walk`], which moves homes to their steps.
    pub(crate) fn add_to(&self, add: &mut dyn FnMut(u32)) {
        let place = |add: &mut dyn FnMut(u32), at: &[f32; 2]| {
            at.iter().for_each(|v| add((v + 0.0).to_bits()));
        };
        for spot in &self.spots {
            add(spot.id.into());
            let count = spot.places.len() as u32;
            add(count);
            spot.places.iter().for_each(|at| place(add, at));
        }
        for person in &self.persons {
            add(person.id.into());
            person.home.iter().for_each(|at| place(add, at));
            for (from, to) in person.needed() {
                for end in [from, to] {
                    add(end.spot().map_or(0, u32::from));
                }
            }
        }
        for water in &self.water {
            water.line.iter().for_each(|at| place(add, at));
            add(water.half_width.to_bits());
        }
        for bridge in &self.bridges {
            place(add, &bridge.min);
            place(add, &bridge.max);
        }
    }

    /// Whether the middle of somebody at a place is in the water of a stream or a pond. The
    /// sea is not known here: see [`crate::Terrain::water_level`].
    pub fn is_in_water(&self, [x, z]: [f32; 2]) -> bool {
        let on = |b: &file::Bridge| x > b.min[0] && x < b.max[0] && z > b.min[1] && z < b.max[1];
        let within = |w: &Water| {
            // Ways are searched with millions of places, and a river has many legs.
            let near = |at: f32, a: f32, b: f32| {
                at > a.min(b) - w.half_width && at < a.max(b) + w.half_width
            };
            let mut legs = w.line.iter().zip(w.line.iter().skip(1));
            legs.any(|(a, b)| {
                near(x, a[0], b[0])
                    && near(z, a[1], b[1])
                    && from_leg([x, z], *a, *b) < w.half_width
            })
        };
        self.water.iter().any(within) && !self.bridges.iter().any(on)
    }

    /// Where the ways of a person to a spot or home end.
    pub fn step(&self, person: &Person, stay: Stay) -> Option<[f32; 2]> {
        match stay {
            Stay::Home => person.home,
            Stay::Spot(id) => self.spots.get(id).map(|s| s.step),
        }
    }

    /// What to call it in messages and logs.
    pub fn stay_label(&self, stay: Stay) -> Cow<'_, str> {
        match stay {
            Stay::Home => Cow::Borrowed(HOME),
            Stay::Spot(id) => self.spots.label(id),
        }
    }

    /// Everything that is wrong, but nothing about ways.
    pub(crate) fn check(&self, map: &MapDef) -> Vec<(At, String, String)> {
        let mut wrong = Vec::new();
        for spot in &self.spots {
            let mut add = |reason: &str| {
                let entry = format!("spot {}", spot.key);
                wrong.push((At::Spot(spot.id), entry, reason.to_owned()));
            };
            if spot.places.is_empty() || !spot.places.iter().all(|at| is_inside(map, at)) {
                add("needs places inside the map");
            }
            if spot.name.trim().is_empty() {
                add("has no name");
            }
            if !spot.yaw_degrees.is_finite() {
                add("its yaw is no direction");
            }
        }
        for person in &self.persons {
            if let Err(reason) = check_person(person, map) {
                let entry = format!("person {}", person.key);
                wrong.push((At::Person(person.id), entry, reason));
            }
        }
        wrong
    }

    /// Whether the routes are those that are needed, and lead where they should.
    fn check_ways(
        &self,
        person: &Person,
        walkable: impl Fn(&[f32; 2]) -> bool,
    ) -> Result<(), String> {
        if !person.home.as_ref().is_none_or(&walkable) {
            return Err("the step before the own door is not walkable".into());
        }
        let mut known = HashSet::new();
        for route in &person.routes {
            let ends = (route.from, route.to);
            let (from, to) = (self.stay_label(ends.0), self.stay_label(ends.1));
            if ends.0 == ends.1 || !known.insert(ends) || known.contains(&(ends.1, ends.0)) {
                return Err(format!("the route from {from} to {to} is there twice"));
            }
            for (end, spot) in [(route.line.first(), ends.0), (route.line.last(), ends.1)] {
                let near =
                    |a: &[f32; 2], b: [f32; 2]| (0..2).all(|i| (a[i] - b[i]).abs() < ROUNDING);
                let step = self.step(person, spot);
                if !end.zip(step).is_some_and(|(end, step)| near(end, step)) {
                    return Err(format!(
                        "the route from {from} to {to} does not end at {}",
                        self.stay_label(spot)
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
            .map(|(a, b)| format!("{} - {}", self.stay_label(a), self.stay_label(b)))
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

fn is_inside(map: &MapDef, at: &[f32; 2]) -> bool {
    // Not a number is not inside either.
    (0..2).all(|i| at[i] > map.min[i] && at[i] < map.max[i])
}

fn is_walkable(map: &MapDef, at: &[f32; 2]) -> bool {
    let ground = map.terrain.as_ref();
    is_inside(map, at) && ground.is_none_or(|t| t.is_walkable(at[0], at[1]))
}

fn check_person(person: &Person, map: &MapDef) -> Result<(), String> {
    if person.name.trim().is_empty() {
        return Err("has no name".into());
    }
    if !person.home.as_ref().is_none_or(|at| is_inside(map, at)) {
        return Err("the home is outside the map".into());
    }
    let hours = || person.day.iter().map(|e| e.from);
    if person.day.is_empty()
        || !hours().all(|h| (0.0..24.0).contains(&h))
        || !hours().zip(hours().skip(1)).all(|(a, b)| a < b)
    {
        return Err("the day needs entries with ascending hours from 0 to below 24".into());
    }
    let in_day = |spot: &Stay| person.day.iter().any(|e| e.spot == *spot);
    if !person.round.first().is_none_or(in_day) {
        return Err("the round never begins: its first spot is not in the day".into());
    }
    Ok(())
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
