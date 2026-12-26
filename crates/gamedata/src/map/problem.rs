//! What is wrong with a map, in words for whoever makes it.

use std::fmt;

use ids::{AreaId, ObjectId, PersonId, SpotId};

/// One entry of a map file. What has no number of its own goes by its place in its list.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum At {
    /// Size, spawn, look, ground: what there is once.
    Map,
    Thing(u32),
    Wall(usize),
    Spawner(usize),
    Portal(usize),
    Npc(usize),
    Area(AreaId),
    Object(ObjectId),
    Spot(SpotId),
    Person(PersonId),
    Water(usize),
    Bridge(usize),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Problem {
    /// The key of the map.
    pub map: String,
    pub at: At,
    /// How people call that entry: "thing 17 (mill)", "spot anvil". Empty for the map.
    pub entry: String,
    pub reason: String,
    /// The map can be loaded all the same.
    pub is_warning: bool,
}

impl fmt::Display for Problem {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}.map: ", self.map)?;
        if !self.entry.is_empty() {
            write!(f, "{}: ", self.entry)?;
        }
        f.write_str(&self.reason)
    }
}

pub(crate) fn lines(problems: &[Problem]) -> String {
    let lines: Vec<String> = problems.iter().map(|p| format!("  {p}")).collect();
    lines.join("\n")
}

/// Collects the problems of one map.
pub(super) struct Report<'a> {
    pub map: &'a str,
    pub problems: Vec<Problem>,
}

impl<'a> Report<'a> {
    pub fn new(map: &'a str) -> Self {
        Self {
            map,
            problems: Vec::new(),
        }
    }

    pub fn add(&mut self, at: At, entry: impl Into<String>, reason: impl Into<String>) {
        self.problems.push(Problem {
            map: self.map.to_owned(),
            at,
            entry: entry.into(),
            reason: reason.into(),
            is_warning: false,
        });
    }

    pub fn warn(&mut self, at: At, entry: impl Into<String>, reason: impl Into<String>) {
        self.add(at, entry, reason);
        if let Some(last) = self.problems.last_mut() {
            last.is_warning = true;
        }
    }
}
