//! Finds the ways of the townsfolk over a map: as people walk, not as a grid has it.
//!
//! A way is made in four steps:
//!
//! 1. A search over cells of a quarter of a metre finds the cheapest way. Every place has a price
//!    for a metre ([`field`]): streets are cheap, places close to a wall or a stall dear,
//!    water is closed.
//! 2. It is pulled taut: of its cells only those stay as corners that make it cheaper.
//! 3. The corners move to where the way is cheapest, and those that do not help go.
//! 4. Every corner becomes an arc, as wide as there is room.
//!
//! The same price decides everywhere, so that a way that was pulled taut does not leave
//! the street or brush along a wall for a few saved centimetres.
//!
//! This is for tools and the editor. The game reads what was found from
//! `maps/<key>.ways`, see [`gamedata::map::ways`].

mod field;
mod line;
mod search;

use std::collections::{BTreeMap, BTreeSet};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Mutex, PoisonError};

use gamedata::map::problem::{At, Problem};
use gamedata::map::ways::{around_people, fingerprint, Doorstep, Line, Step, Ways};
use gamedata::{sin_cos_degrees, MapDef, People, Person, Pose, Stay};

use field::Field;
use search::{Cell, Cells};

/// This far from walkable ground a spot or a door is reported, in metres. A seat may stand
/// deep in a yard.
const FAR: f64 = 1.7;
const FAR_SEAT: f64 = 3.0;
/// Metres from the middle of a seat to who stands before it.
const LEGS: f32 = 0.6;

/// The nearest place to walk to, and what is wrong with it.
type Stop = Option<Cell>;

/// The ways of everybody on a map as it is now, and what is wrong with them; errors among
/// that mean that the game would refuse the map. `people`: as they were resolved, without
/// steps.
pub fn find(map: &MapDef, people: &People) -> (Ways, Vec<Problem>) {
    let map = &*around_people(map, people);
    let field = Field::new(map, people);
    let cells = Cells::new(&field, map);
    let mut problems = Vec::new();
    let mut stop = |at: [f32; 2], far: f64, entry: At, name: String| -> Stop {
        let found = cells.nearest([f64::from(at[0]), f64::from(at[1])]);
        let reason = match found {
            Some((_, distance)) if distance <= far => return found.map(|(cell, _)| cell),
            Some((_, distance)) => {
                format!("the next place that people can walk to is {distance:.1} m away")
            }
            None => "nobody can walk there".to_owned(),
        };
        problems.push(Problem {
            map: map.key.clone(),
            at: entry,
            entry: name,
            reason,
            is_warning: found.is_some(),
        });
        found.map(|(cell, _)| cell)
    };
    let mut steps = BTreeMap::new();
    for spot in &people.spots {
        let (at, far) = match spot.pose {
            // One sits down from before the seat, not from the board or from behind.
            Pose::Seat => {
                let (sin, cos) = sin_cos_degrees(spot.yaw_degrees);
                let front = [spot.step[0] + sin * LEGS, spot.step[1] + cos * LEGS];
                (front, FAR_SEAT)
            }
            Pose::Ground => (spot.step, FAR),
        };
        let name = format!("spot {}", spot.key);
        if let Some(cell) = stop(at, far, At::Spot(spot.id), name) {
            steps.insert(spot.id, cell);
        }
    }
    let mut homes = BTreeMap::new();
    for person in &people.persons {
        let Some(home) = person.home else { continue };
        let name = format!("home of {}", person.key);
        if let Some(cell) = stop(home, FAR, At::Person(person.id), name) {
            homes.insert(person.id, cell);
        }
    }

    let end = |person: &Person, stay: Stay| match stay {
        Stay::Home => homes.get(&person.id).copied(),
        Stay::Spot(id) => steps.get(&id).copied(),
    };
    // Everybody's ways, each once, and the pairs of places between which they lead.
    let mut wanted = Vec::new();
    let mut pairs = BTreeSet::new();
    for person in &people.persons {
        let mut known = BTreeSet::new();
        for (from, to) in person.needed() {
            let number = |stay: Stay| stay.spot().map_or(0, |id| id.0);
            let both = (number(from), number(to));
            let (Some(a), Some(b)) = (end(person, from), end(person, to)) else {
                continue; // Reported above.
            };
            if known.insert((both.0.min(both.1), both.0.max(both.1))) {
                pairs.insert((a.min(b), a.max(b)));
                wanted.push((person, from, to, a, b));
            }
        }
    }
    let pairs: Vec<(Cell, Cell)> = pairs.into_iter().collect();
    let found = at_once(&pairs, |(a, b)| {
        let way = cells.find(*a, *b)?;
        Some(line::smooth(&field, way))
    });
    let mut lines = Vec::new();
    for (person, from, to, a, b) in wanted {
        let pair = (a.min(b), a.max(b));
        let way = pairs.binary_search(&pair).ok().and_then(|i| found.get(i));
        let Some(mut line) = way.cloned().flatten() else {
            let name = |stay: Stay| {
                let spot = stay.spot().and_then(|id| people.spots.get(id));
                spot.map_or("home", |spot| &spot.key).to_owned()
            };
            problems.push(Problem {
                map: map.key.clone(),
                at: At::Person(person.id),
                entry: format!("person {}", person.key),
                reason: format!("there is no way from {} to {}", name(from), name(to)),
                is_warning: false,
            });
            continue;
        };
        if pair.0 != a {
            line.reverse();
        }
        lines.push(Line {
            person: person.id,
            from: from.into(),
            to: to.into(),
            line,
        });
    }
    let place = |cell: &Cell| cells.place(*cell).map(|v| v as f32);
    let ways = Ways {
        fingerprint: fingerprint(map, people),
        steps: steps
            .iter()
            .map(|(spot, cell)| Step {
                spot: *spot,
                at: place(cell),
            })
            .collect(),
        homes: homes
            .iter()
            .map(|(person, cell)| Doorstep {
                person: *person,
                at: place(cell),
            })
            .collect(),
        lines,
    };
    (ways, problems)
}

/// Does the same with all of them, on all processor cores. The results are in their order.
fn at_once<A: Sync, B: Send + Clone>(
    all: &[A],
    work: impl Fn(&A) -> Option<B> + Sync,
) -> Vec<Option<B>> {
    let next = AtomicUsize::new(0);
    let done = Mutex::new(vec![None; all.len()]);
    let run = || {
        while let Some((i, one)) = {
            let i = next.fetch_add(1, Ordering::Relaxed);
            all.get(i).map(|one| (i, one))
        } {
            let result = work(one);
            let mut done = done.lock().unwrap_or_else(PoisonError::into_inner);
            if let Some(slot) = done.get_mut(i) {
                *slot = result;
            }
        }
    };
    let threads = std::thread::available_parallelism().map_or(4, usize::from);
    std::thread::scope(|scope| {
        for _ in 0..threads.min(all.len()) {
            scope.spawn(run);
        }
    });
    done.into_inner().unwrap_or_else(PoisonError::into_inner)
}

/// How near a line comes to anything that is in the way of people, solid things measured
/// themselves, and where that is; for tests and reports.
pub fn least_room(map: &MapDef, line: &[[f32; 2]]) -> Option<(f32, [f32; 2])> {
    let solids: Vec<field::Shape> = field::shapes(map).collect();
    let mut least: Option<(f64, [f64; 2])> = None;
    for (a, b) in line.iter().zip(line.iter().skip(1)) {
        let (a, b) = (a.map(f64::from), b.map(f64::from));
        let pieces = (line::distance(a, b) / 0.05).ceil().max(1.0);
        for i in 0..=pieces as u32 {
            let part = f64::from(i) / pieces;
            let at = [0, 1].map(|k| a[k] + (b[k] - a[k]) * part);
            let room = solids.iter().map(|solid| solid.distance(at));
            let room = room.fold(f64::INFINITY, f64::min);
            if least.is_none_or(|(known, _)| room < known) {
                least = Some((room, at));
            }
        }
    }
    least.map(|(room, at)| (room as f32, at.map(|v| v as f32)))
}
