//! Groups of things, which can lie in each other: a garden in the group of its house.

use std::collections::{BTreeMap, BTreeSet};

use ids::SpotId;
use serde::{Deserialize, Serialize};

use super::edit::{change_things, Entry, MapEdit, Unfit};
use super::file::MapFile;
use super::problem::At;

/// What there is to say about a group, for those of which there is something to say.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Group {
    /// The number that its things have.
    pub n: u32,
    /// The group that it lies in.
    #[serde(default, rename = "in", skip_serializing_if = "Option::is_none")]
    pub within: Option<u32>,
    /// None: it is called like the most important thing in it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
}

impl Group {
    fn says_something(&self) -> bool {
        self.within.is_some() || self.name.is_some()
    }
}

impl MapFile {
    pub fn group(&self, n: u32) -> Option<&Group> {
        self.groups.iter().find(|group| group.n == n)
    }

    /// A group and those around it, from the inside to the outside.
    pub fn groups_around(&self, group: Option<u32>) -> Vec<u32> {
        let mut around = Vec::new();
        let mut next = group;
        while let Some(n) = next.filter(|n| !around.contains(n)) {
            around.push(n);
            next = self.group(n).and_then(|group| group.within);
        }
        around
    }

    /// Everything in a group, and in the groups in it.
    pub fn things_in(&self, group: u32) -> Vec<u32> {
        let mut known = BTreeMap::new();
        let things = self.things.iter().filter(|thing| {
            thing.group.is_some_and(|n| {
                let is_in = || self.groups_around(Some(n)).contains(&group);
                *known.entry(n).or_insert_with(is_in)
            })
        });
        things.map(|thing| thing.n).collect()
    }

    /// The free spots that go with a group.
    pub fn spots_in(&self, group: u32) -> Vec<SpotId> {
        let spots = self
            .spots
            .iter()
            .filter(|spot| spot.group.is_some() && self.groups_around(spot.group).contains(&group));
        spots.map(|spot| spot.id).collect()
    }

    /// The largest group that a thing belongs to, for whoever looks at what is in the group
    /// `inside`. None: it is there by itself.
    pub fn whole(&self, thing: u32, inside: Option<u32>) -> Option<u32> {
        let around = self.groups_around(self.thing(thing)?.group);
        let i = inside.and_then(|inside| around.iter().position(|n| *n == inside));
        around
            .get(i.unwrap_or(around.len()).checked_sub(1)?)
            .copied()
    }

    /// A number that no group has.
    pub fn free_group(&self) -> u32 {
        let of_things = self.things.iter().filter_map(|thing| thing.group);
        let of_spots = self.spots.iter().filter_map(|spot| spot.group);
        let highest = of_things
            .chain(of_spots)
            .chain(self.groups.iter().map(|g| g.n))
            .max();
        highest.unwrap_or(0).saturating_add(1)
    }

    /// Takes groups off the list that have nothing in them any more.
    pub(super) fn tidy_groups(&mut self) {
        if self.groups.is_empty() {
            return;
        }
        let used: BTreeSet<u32> = self.things.iter().filter_map(|t| t.group).collect();
        let around = used.iter().flat_map(|n| self.groups_around(Some(*n)));
        let used: BTreeSet<u32> = around.collect();
        self.groups
            .retain(|group| used.contains(&group.n) && group.says_something());
        self.groups.sort_by_key(|group| group.n);
    }
}

/// Says something else about a group.
fn describe(groups: &mut Vec<Group>, n: u32, how: impl FnOnce(&mut Group)) {
    let i = groups.iter().position(|group| group.n == n);
    let i = i.unwrap_or_else(|| {
        groups.push(Group {
            n,
            ..Group::default()
        });
        groups.len() - 1
    });
    how(&mut groups[i]);
}

/// The groups that are chosen as a whole, and the other things.
fn wholes(map: &MapFile, things: &[u32], inside: Option<u32>) -> (BTreeSet<u32>, Vec<u32>) {
    let groups: BTreeSet<u32> = things
        .iter()
        .filter_map(|n| map.whole(*n, inside))
        .collect();
    let is_whole = |group: &u32| map.things_in(*group).iter().all(|n| things.contains(n));
    let groups: BTreeSet<u32> = groups.into_iter().filter(is_whole).collect();
    let loose = things.iter().copied().filter(|n| {
        let whole = map.whole(*n, inside);
        whole.is_none_or(|group| !groups.contains(&group))
    });
    let loose = loose.collect();
    (groups, loose)
}

/// The spots with another group.
fn move_spots(
    map: &MapFile,
    edit: &mut MapEdit,
    which: impl Fn(SpotId, Option<u32>) -> bool,
    to: impl Fn(Option<u32>) -> Option<u32>,
) {
    let spots = map.spots.iter().filter(|spot| which(spot.id, spot.group));
    edit.changed.extend(spots.map(|spot| {
        let mut spot = spot.clone();
        spot.group = to(spot.group);
        (At::Spot(spot.id), Entry::Spot(spot))
    }));
}

/// Makes one group of things and free spots. Groups that are among them as a whole lie in it then; single
/// ones are taken out of theirs. `inside`: the group that one is looking into.
pub fn group(
    map: &MapFile,
    things: &[u32],
    spots: &[SpotId],
    inside: Option<u32>,
) -> Result<MapEdit, Unfit> {
    let new = map.free_group();
    let (whole, loose) = wholes(map, things, inside);
    let mut edit = change_things(map, &loose, |thing| thing.group = Some(new))?;
    let goes_along = |group: Option<u32>| {
        let around = map.groups_around(group);
        around.iter().any(|n| whole.contains(n))
    };
    let free = |id: SpotId| map.spots.iter().any(|s| s.id == id && s.of.is_none());
    let is_loose = |id, group| spots.contains(&id) && free(id) && !goes_along(group);
    move_spots(map, &mut edit, is_loose, |_| Some(new));
    let mut groups = map.groups.clone();
    for n in whole {
        describe(&mut groups, n, |group| group.within = Some(new));
    }
    if inside.is_some() {
        describe(&mut groups, new, |group| group.within = inside);
    }
    edit.groups = Some(groups);
    Ok(edit)
}

/// Takes groups apart that are among the things as a whole, but not those in them, and
/// single things out of their group.
pub fn ungroup(map: &MapFile, things: &[u32], inside: Option<u32>) -> Result<MapEdit, Unfit> {
    let (whole, loose) = wholes(map, things, inside);
    let outer = |n: u32| map.group(n).and_then(|group| group.within);
    let direct = map.things.iter().filter(|thing| {
        let group = thing.group.is_some_and(|n| whole.contains(&n));
        group || loose.contains(&thing.n)
    });
    let direct: Vec<u32> = direct.map(|thing| thing.n).collect();
    let mut edit = change_things(map, &direct, |thing| {
        thing.group = thing.group.and_then(outer);
    })?;
    let was_in = |_, group: Option<u32>| group.is_some_and(|n| whole.contains(&n));
    move_spots(map, &mut edit, was_in, |group| group.and_then(outer));
    let mut groups = map.groups.clone();
    for group in &mut groups {
        if group.within.is_some_and(|n| whole.contains(&n)) {
            group.within = group.within.and_then(outer);
        }
    }
    groups.retain(|group| !whole.contains(&group.n));
    edit.groups = Some(groups);
    Ok(edit)
}

/// Another name for a group; an empty one takes it away.
pub fn name_group(map: &MapFile, n: u32, name: &str) -> MapEdit {
    let mut groups = map.groups.clone();
    let name = (!name.trim().is_empty()).then(|| name.to_owned());
    describe(&mut groups, n, |group| group.name = name);
    MapEdit {
        groups: Some(groups),
        ..MapEdit::default()
    }
}

/// Numbers for copies of groups, and what is to be said about them.
pub struct Copies {
    next: u32,
    numbers: BTreeMap<u32, u32>,
}

impl Copies {
    pub fn new(map: &MapFile) -> Self {
        Self {
            next: map.free_group(),
            numbers: BTreeMap::new(),
        }
    }

    pub fn number(&mut self, group: u32) -> u32 {
        *self.numbers.entry(group).or_insert_with(|| {
            self.next += 1;
            self.next - 1
        })
    }

    /// The list of groups of the map with the copies. `from`: what is said about those that
    /// were copied. A group stays in the one around it if that was copied too.
    pub fn list(self, map: &MapFile, from: &[Group]) -> Vec<Group> {
        let copies = from.iter().filter_map(|group| {
            let within = group.within.and_then(|n| self.numbers.get(&n));
            Some(Group {
                n: *self.numbers.get(&group.n)?,
                within: within.copied(),
                name: group.name.clone(),
            })
        });
        map.groups.iter().cloned().chain(copies).collect()
    }
}

/// Those of the groups that lie in themselves over some corners.
pub(super) fn circles(groups: &[Group]) -> Vec<u32> {
    let outer: BTreeMap<u32, u32> = groups
        .iter()
        .filter_map(|group| Some((group.n, group.within?)))
        .collect();
    let is_circle = |n: u32| {
        let mut at = n;
        for _ in 0..=outer.len() {
            match outer.get(&at) {
                Some(next) if *next == n => return true,
                Some(next) => at = *next,
                None => return false,
            }
        }
        false
    };
    outer.keys().copied().filter(|n| is_circle(*n)).collect()
}
