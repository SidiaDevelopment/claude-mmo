//! What one can only say about the days of the people of a map once their ways are known:
//! whether there is time for them, and where somebody is at an hour.

use super::problem::{At, Problem};
use super::ways::{End, Ways};
use crate::{GameConfig, People, Person, Pose, Stay};

/// Hours of the day that a walk of so many metres takes somebody.
fn hours(metres: f32, person: &Person, game: &GameConfig) -> f64 {
    let seconds = f64::from(metres / game.townsfolk.speed(person.kind));
    seconds * 24.0 / (f64::from(game.world.day_minutes) * 60.0)
}

fn length(line: &[[f32; 2]]) -> f32 {
    let legs = line.iter().zip(line.iter().skip(1));
    legs.map(|(a, b)| (b[0] - a[0]).hypot(b[1] - a[1])).sum()
}

impl Ways {
    /// The points from one spot (or home) of somebody to another, if that way was found.
    pub fn between(&self, person: &Person, from: Stay, to: Stay) -> Option<Vec<[f32; 2]>> {
        let (from, to) = (End::from(from), End::from(to));
        self.lines.iter().find_map(|line| {
            let ends = (line.person == person.id).then_some((line.from, line.to))?;
            if ends == (from, to) {
                Some(line.line.clone())
            } else if ends == (to, from) {
                Some(line.line.iter().rev().copied().collect())
            } else {
                None
            }
        })
    }
}

/// "7:30"
pub fn clock(hour: f64) -> String {
    let minutes = (hour * 60.0).round() as u32 % (24 * 60);
    format!("{}:{:02}", minutes / 60, minutes % 60)
}

/// How long the entry of a day lasts, in hours.
fn lasts(person: &Person, entry: usize) -> f64 {
    let from = person.day.get(entry).map_or(0.0, |entry| entry.from);
    match person.day.get(entry + 1) {
        Some(next) => next.from - from,
        None => 24.0 + person.day.first().map_or(24.0, |first| first.from) - from,
    }
}

/// Where the day goes on from when an entry begins.
fn before(person: &Person, entry: usize) -> Option<Stay> {
    let before = entry.checked_sub(1).unwrap_or(person.day.len() - 1);
    person.day.get(before).map(|entry| entry.spot)
}

/// What the game would load, but what does not come out as it is written: a walk longer than
/// the time for it, and two on the same seat. All of them warnings.
pub fn doubts(map: &str, people: &People, ways: &Ways, game: &GameConfig) -> Vec<Problem> {
    let mut doubts = Vec::new();
    let mut doubt = |person: &Person, reason: String| {
        doubts.push(Problem {
            map: map.to_owned(),
            at: At::Person(person.id),
            entry: format!("person {}", person.key),
            reason,
            is_warning: true,
        });
    };
    for person in &people.persons {
        for (i, entry) in person.day.iter().enumerate() {
            let way = before(person, i).and_then(|from| ways.between(person, from, entry.spot));
            let walk = hours(way.map_or(0.0, |way| length(&way)), person, game);
            let time = lasts(person, i);
            if walk > time {
                let minutes = |hours: f64| (hours * 60.0).round();
                doubt(
                    person,
                    format!(
                        "never arrives at {} at {}: the walk takes {} minutes, and after {} the \
                         day goes on",
                        people.stay_label(entry.spot),
                        clock(entry.from),
                        minutes(walk),
                        minutes(time),
                    ),
                );
            }
        }
    }
    // Around any other spot there is room for more; the game finds a place beside it.
    for spot in people.spots.iter().filter(|s| s.pose == Pose::Seat) {
        let mut sitting: Vec<(f64, f64, &Person)> = Vec::new();
        for person in &people.persons {
            for (i, entry) in person.day.iter().enumerate() {
                if entry.spot == Stay::Spot(spot.id) {
                    sitting.push((entry.from, entry.from + lasts(person, i), person));
                }
            }
        }
        for (from, _, person) in &sitting {
            let there = sitting.iter().filter(|(a, b, _)| {
                // The last entry of a day goes on after midnight.
                (a..b).contains(&from) || (a..b).contains(&&(from + 24.0))
            });
            let others: Vec<&str> = there
                .filter(|(_, _, other)| other.id != person.id)
                .map(|(_, _, other)| other.name.as_str())
                .collect();
            if others.len() >= spot.places.len() && !others.is_empty() {
                doubt(
                    person,
                    format!(
                        "wants to sit at {} at {}, where {} sits already",
                        spot.key,
                        clock(*from),
                        others.join(" and "),
                    ),
                );
            }
        }
    }
    doubts
}

/// Where somebody is.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Whereabouts {
    pub at: [f32; 2],
    /// Which entry of the day it is.
    pub entry: usize,
    /// Still on the way there.
    pub walks: bool,
}

/// Where somebody is at an hour when nothing holds them up. None: no way was found.
pub fn whereabouts(
    person: &Person,
    people: &People,
    ways: &Ways,
    game: &GameConfig,
    hour: f64,
) -> Option<Whereabouts> {
    let entry = person.day.iter().rposition(|entry| entry.from <= hour);
    let entry = entry.or(person.day.len().checked_sub(1))?;
    let stay = person.day.get(entry)?.spot;
    let since = (hour - person.day.get(entry)?.from).rem_euclid(24.0);
    let way = before(person, entry).and_then(|from| ways.between(person, from, stay));
    if let Some(way) = way {
        let seconds = since * f64::from(game.world.day_minutes) * 60.0 / 24.0;
        let mut left = seconds as f32 * game.townsfolk.speed(person.kind);
        for (a, b) in way.iter().zip(way.iter().skip(1)) {
            let leg = (b[0] - a[0]).hypot(b[1] - a[1]);
            if left < leg {
                let share = left / leg;
                let at = [0, 1].map(|i| a[i] + (b[i] - a[i]) * share);
                let walks = true;
                return Some(Whereabouts { at, entry, walks });
            }
            left -= leg;
        }
    }
    let at = match stay {
        Stay::Home => person.home?,
        Stay::Spot(id) => {
            let spot = people.spots.get(id)?;
            spot.places.first().copied().unwrap_or(spot.step)
        }
    };
    Some(Whereabouts {
        at,
        entry,
        walks: false,
    })
}
