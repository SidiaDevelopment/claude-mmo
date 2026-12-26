//! What an editor does with a map: nothing here touches the file; what changes something
//! returns a [`MapEdit`], to be applied as one step of the history.

use std::collections::{BTreeMap, BTreeSet};

use ids::Id;

use super::component::Solid;
use super::file::{
    Area, Bridge, Ground, Home, MapFile, Npc, Object, Person, Portal, Spawn, Spawner, Spot, Thing,
    Water,
};
use super::look::Look;
use super::problem::At;
use crate::people::HOME;
use crate::sin_cos_degrees;

/// One entry of any list of a map.
#[derive(Debug, Clone, PartialEq)]
pub enum Entry {
    Thing(Thing),
    Wall(Solid),
    Spawner(Spawner),
    Portal(Portal),
    Npc(Npc),
    Area(Area),
    Object(Object),
    Spot(Spot),
    Person(Person),
    Water(Water),
    Bridge(Bridge),
}

/// What there is once in a map, without its number and key.
#[derive(Debug, Clone, PartialEq)]
pub struct Head {
    pub name: String,
    pub safe: bool,
    pub min: [f32; 2],
    pub max: [f32; 2],
    pub spawn: Spawn,
    pub look: Look,
    pub terrain: Option<Ground>,
}

impl Head {
    pub fn of(map: &MapFile) -> Self {
        Self {
            name: map.name.clone(),
            safe: map.safe,
            min: map.min,
            max: map.max,
            spawn: map.spawn.clone(),
            look: map.look.clone(),
            terrain: map.terrain.clone(),
        }
    }
}

/// A change of one map.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct MapEdit {
    pub added: Vec<Entry>,
    /// Entries that were there before, as they are afterwards.
    pub changed: Vec<(At, Entry)>,
    /// Numbers of things, spots and people among them are retired. Those of areas and
    /// objects are for `retired.toml`, as they belong to all maps.
    pub removed: Vec<At>,
    pub head: Option<Head>,
}

/// Why something is not possible, in words for whoever asked for it.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum Unfit {
    #[error("That is not on this map.")]
    Missing,
    #[error("This is no entry of that kind.")]
    Kind,
    #[error("It is still used by {}.", names(.0))]
    Used(Vec<(At, String)>),
    #[error("{0:?} is no key: it needs lowercase letters, digits or _.")]
    Key(String),
    #[error("{0:?} is there already.")]
    Taken(String),
}

fn names(used: &[(At, String)]) -> String {
    let names: Vec<&str> = used.iter().map(|(_, name)| name.as_str()).collect();
    names.join(", ")
}

/// Millimetres and thousandths of a degree: more is only noise in the file.
pub fn tidy(value: f32) -> f32 {
    let rounded = (f64::from(value) * 1000.0).round() / 1000.0;
    rounded as f32 + 0.0
}

/// A direction, from -180 to 180.
pub fn tidy_degrees(degrees: f32) -> f32 {
    let rest = tidy(degrees).rem_euclid(360.0);
    tidy(if rest > 180.0 { rest - 360.0 } else { rest })
}

impl MapEdit {
    /// Changes the map, and says where the added entries are.
    pub fn apply(self, map: &mut MapFile) -> Vec<At> {
        if let Some(head) = self.head {
            map.name = head.name;
            map.safe = head.safe;
            (map.min, map.max) = (head.min, head.max);
            map.spawn = head.spawn;
            map.look = head.look;
            map.terrain = head.terrain;
        }
        for (at, entry) in self.changed {
            map.replace(at, entry);
        }
        // From the last to the first: the places of the others stay as they are.
        let removed: BTreeSet<At> = self.removed.into_iter().collect();
        for at in removed.into_iter().rev() {
            map.take(at);
        }
        self.added
            .into_iter()
            .map(|entry| map.push(entry))
            .collect()
    }
}

impl MapFile {
    pub fn entry(&self, at: At) -> Option<Entry> {
        Some(match at {
            At::Map => return None,
            At::Thing(n) => Entry::Thing(self.thing(n)?.clone()),
            At::Wall(i) => Entry::Wall(self.walls.get(i)?.clone()),
            At::Spawner(i) => Entry::Spawner(self.spawners.get(i)?.clone()),
            At::Portal(i) => Entry::Portal(self.portals.get(i)?.clone()),
            At::Npc(i) => Entry::Npc(self.npcs.get(i)?.clone()),
            At::Area(id) => Entry::Area(self.areas.iter().find(|a| a.id == id)?.clone()),
            At::Object(id) => Entry::Object(self.objects.iter().find(|o| o.id == id)?.clone()),
            At::Spot(id) => Entry::Spot(self.spots.iter().find(|s| s.id == id)?.clone()),
            At::Person(id) => Entry::Person(self.people.iter().find(|p| p.id == id)?.clone()),
            At::Water(i) => Entry::Water(self.waters.get(i)?.clone()),
            At::Bridge(i) => Entry::Bridge(self.bridges.get(i)?.clone()),
        })
    }

    fn replace(&mut self, at: At, entry: Entry) {
        fn put<T>(slot: Option<&mut T>, new: T) {
            if let Some(slot) = slot {
                *slot = new;
            }
        }
        match (at, entry) {
            (At::Thing(n), Entry::Thing(new)) => {
                put(self.things.iter_mut().find(|t| t.n == n), new);
            }
            (At::Wall(i), Entry::Wall(new)) => put(self.walls.get_mut(i), new),
            (At::Spawner(i), Entry::Spawner(new)) => put(self.spawners.get_mut(i), new),
            (At::Portal(i), Entry::Portal(new)) => put(self.portals.get_mut(i), new),
            (At::Npc(i), Entry::Npc(new)) => put(self.npcs.get_mut(i), new),
            (At::Area(id), Entry::Area(new)) => {
                put(self.areas.iter_mut().find(|a| a.id == id), new);
            }
            (At::Object(id), Entry::Object(new)) => {
                put(self.objects.iter_mut().find(|o| o.id == id), new);
            }
            (At::Spot(id), Entry::Spot(new)) => {
                put(self.spots.iter_mut().find(|s| s.id == id), new);
            }
            (At::Person(id), Entry::Person(new)) => {
                put(self.people.iter_mut().find(|p| p.id == id), new);
            }
            (At::Water(i), Entry::Water(new)) => put(self.waters.get_mut(i), new),
            (At::Bridge(i), Entry::Bridge(new)) => put(self.bridges.get_mut(i), new),
            // Not of the same kind: `change` refuses it.
            _ => {}
        }
    }

    fn take(&mut self, at: At) {
        fn drop_at<T>(list: &mut Vec<T>, i: usize) {
            if i < list.len() {
                list.remove(i);
            }
        }
        match at {
            At::Map => {}
            At::Thing(n) => {
                self.things.retain(|t| t.n != n);
                self.retired.things.push(n);
                self.retired.things.sort_unstable();
            }
            At::Wall(i) => drop_at(&mut self.walls, i),
            At::Spawner(i) => drop_at(&mut self.spawners, i),
            At::Portal(i) => drop_at(&mut self.portals, i),
            At::Npc(i) => drop_at(&mut self.npcs, i),
            At::Area(id) => self.areas.retain(|a| a.id != id),
            At::Object(id) => self.objects.retain(|o| o.id != id),
            At::Spot(id) => {
                self.spots.retain(|s| s.id != id);
                self.retired.spots.push(id);
                self.retired.spots.sort_unstable();
            }
            At::Person(id) => {
                self.people.retain(|p| p.id != id);
                self.retired.people.push(id);
                self.retired.people.sort_unstable();
            }
            At::Water(i) => drop_at(&mut self.waters, i),
            At::Bridge(i) => drop_at(&mut self.bridges, i),
        }
    }

    fn push(&mut self, entry: Entry) -> At {
        fn add<T>(list: &mut Vec<T>, new: T) -> usize {
            list.push(new);
            list.len() - 1
        }
        match entry {
            Entry::Thing(new) => {
                let n = new.n;
                self.next = self.next.max(n.saturating_add(1));
                self.things.push(new);
                At::Thing(n)
            }
            Entry::Wall(new) => At::Wall(add(&mut self.walls, new)),
            Entry::Spawner(new) => At::Spawner(add(&mut self.spawners, new)),
            Entry::Portal(new) => At::Portal(add(&mut self.portals, new)),
            Entry::Npc(new) => At::Npc(add(&mut self.npcs, new)),
            Entry::Area(new) => {
                let id = new.id;
                self.areas.push(new);
                At::Area(id)
            }
            Entry::Object(new) => {
                let id = new.id;
                self.objects.push(new);
                At::Object(id)
            }
            Entry::Spot(new) => {
                let id = new.id;
                self.spots.push(new);
                At::Spot(id)
            }
            Entry::Person(new) => {
                let id = new.id;
                self.people.push(new);
                At::Person(id)
            }
            Entry::Water(new) => At::Water(add(&mut self.waters, new)),
            Entry::Bridge(new) => At::Bridge(add(&mut self.bridges, new)),
        }
    }
}

/// The first number above all that are or were used: `used` are those of all maps and the
/// retired ones. None if there are no more.
pub fn next_id<I: Id>(used: impl IntoIterator<Item = I>) -> Option<I> {
    let highest = used.into_iter().map(Id::number).max().unwrap_or(0);
    I::from_number(i64::from(highest) + 1).ok()
}

/// A new entry. A thing gets the next number of the map; the ids of areas, objects, spots
/// and people come from [`next_id`], as they are numbered over all maps.
pub fn add(map: &MapFile, mut entry: Entry) -> MapEdit {
    if let Entry::Thing(thing) = &mut entry {
        thing.n = map.next;
    }
    MapEdit {
        added: vec![entry],
        ..MapEdit::default()
    }
}

/// An entry with other values. Its number stays; for keys see [`rename`].
pub fn change(map: &MapFile, at: At, new: Entry) -> Result<MapEdit, Unfit> {
    let old = map.entry(at).ok_or(Unfit::Missing)?;
    if std::mem::discriminant(&old) != std::mem::discriminant(&new) {
        return Err(Unfit::Kind);
    }
    let same_number = match (&old, &new) {
        (Entry::Thing(a), Entry::Thing(b)) => a.n == b.n,
        (Entry::Area(a), Entry::Area(b)) => a.id == b.id,
        (Entry::Object(a), Entry::Object(b)) => a.id == b.id,
        (Entry::Spot(a), Entry::Spot(b)) => a.id == b.id,
        (Entry::Person(a), Entry::Person(b)) => a.id == b.id,
        _ => true,
    };
    if !same_number {
        return Err(Unfit::Kind);
    }
    Ok(MapEdit {
        changed: vec![(at, new)],
        ..MapEdit::default()
    })
}

pub fn change_head(head: Head) -> MapEdit {
    MapEdit {
        head: Some(head),
        ..MapEdit::default()
    }
}

/// These things and all that are in a group with one of them.
pub fn with_groups(map: &MapFile, things: &[u32]) -> Vec<u32> {
    let chosen = |t: &&Thing| things.contains(&t.n);
    let groups: BTreeSet<u32> = map
        .things
        .iter()
        .filter(chosen)
        .filter_map(|t| t.group)
        .collect();
    let all = map.things.iter().filter(|t| {
        let in_group = t.group.is_some_and(|g| groups.contains(&g));
        in_group || things.contains(&t.n)
    });
    all.map(|t| t.n).collect()
}

/// Changes several things in the same way.
pub fn change_things(
    map: &MapFile,
    things: &[u32],
    mut how: impl FnMut(&mut Thing),
) -> Result<MapEdit, Unfit> {
    let changed = things.iter().map(|n| {
        let mut thing = map.thing(*n).ok_or(Unfit::Missing)?.clone();
        how(&mut thing);
        thing.n = *n;
        Ok((At::Thing(*n), Entry::Thing(thing)))
    });
    Ok(MapEdit {
        changed: changed.collect::<Result<_, _>>()?,
        ..MapEdit::default()
    })
}

pub fn move_things(map: &MapFile, things: &[u32], by: [f32; 2]) -> Result<MapEdit, Unfit> {
    change_things(map, things, |thing| {
        thing.at = [0, 1].map(|i| tidy(thing.at[i] + by[i]));
    })
}

/// Turns things together around a place: that of a single one, or the middle of several.
pub fn turn_things(map: &MapFile, things: &[u32], degrees: f32) -> Result<MapEdit, Unfit> {
    let around = middle(map, things).ok_or(Unfit::Missing)?;
    let (sin, cos) = sin_cos_degrees(degrees);
    change_things(map, things, |thing| {
        let [x, z] = [0, 1].map(|i| thing.at[i] - around[i]);
        let turned = [x * cos + z * sin, z * cos - x * sin];
        thing.at = [0, 1].map(|i| tidy(around[i] + turned[i]));
        thing.yaw = tidy_degrees(thing.yaw + degrees);
    })
}

/// Makes things larger, and farther from each other as much.
pub fn scale_things(map: &MapFile, things: &[u32], factor: f32) -> Result<MapEdit, Unfit> {
    let around = middle(map, things).ok_or(Unfit::Missing)?;
    change_things(map, things, |thing| {
        thing.at = [0, 1].map(|i| tidy(around[i] + (thing.at[i] - around[i]) * factor));
        thing.scale = tidy(thing.scale * factor).clamp(0.01, 100.0);
    })
}

/// The middle of the rectangle around things.
pub fn middle(map: &MapFile, things: &[u32]) -> Option<[f32; 2]> {
    let mut places = things.iter().filter_map(|n| map.thing(*n)).map(|t| t.at);
    let first = places.next()?;
    let (low, high) = places.fold((first, first), |(low, high), at| {
        (
            [0, 1].map(|i| low[i].min(at[i])),
            [0, 1].map(|i| high[i].max(at[i])),
        )
    });
    Some([0, 1].map(|i| (low[i] + high[i]) / 2.0))
}

/// Copies of things beside them, with numbers and groups of their own. Spots stay with the
/// originals.
pub fn duplicate_things(map: &MapFile, things: &[u32], by: [f32; 2]) -> Result<MapEdit, Unfit> {
    let mut free_group = next_group(map);
    let mut groups = BTreeMap::new();
    let copies = things.iter().zip(map.next..).map(|(n, number)| {
        let mut copy = map.thing(*n).ok_or(Unfit::Missing)?.clone();
        copy.n = number;
        copy.at = [0, 1].map(|i| tidy(copy.at[i] + by[i]));
        copy.group = copy.group.map(|group| {
            *groups.entry(group).or_insert_with(|| {
                free_group += 1;
                free_group - 1
            })
        });
        Ok(Entry::Thing(copy))
    });
    Ok(MapEdit {
        added: copies.collect::<Result<_, _>>()?,
        ..MapEdit::default()
    })
}

fn next_group(map: &MapFile) -> u32 {
    let highest = map.things.iter().filter_map(|t| t.group).max();
    highest.unwrap_or(0).saturating_add(1)
}

/// Makes one group of things, and takes them out of others.
pub fn group(map: &MapFile, things: &[u32]) -> Result<MapEdit, Unfit> {
    let group = next_group(map);
    change_things(map, things, |thing| thing.group = Some(group))
}

pub fn ungroup(map: &MapFile, things: &[u32]) -> Result<MapEdit, Unfit> {
    change_things(map, things, |thing| thing.group = None)
}

/// Which entries of the map need this one: the spots, homes and objects of a thing, and
/// the people who go to a spot. What stories need is in [`super::uses`].
pub fn users(map: &MapFile, at: At) -> Vec<(At, String)> {
    let mut used = Vec::new();
    match at {
        At::Thing(n) => {
            let spots = map.spots.iter().filter(|s| s.of == Some(n));
            used.extend(spots.map(|s| (At::Spot(s.id), format!("the spot {}", s.key))));
            let lives = |home: &Home| home.of == Some(n);
            let people = map.people.iter();
            let people = people.filter(|p| p.home.as_ref().is_some_and(lives));
            used.extend(people.map(|p| (At::Person(p.id), format!("{}, who lives there", p.name))));
            let objects = map.objects.iter().filter(|o| o.of == Some(n));
            used.extend(objects.map(|o| (At::Object(o.id), format!("the object {}", o.key))));
        }
        At::Spot(id) => {
            let Some(spot) = map.spots.iter().find(|s| s.id == id) else {
                return used;
            };
            let people = map.people.iter().filter(|p| goes_to(p, &spot.key));
            used.extend(people.map(|p| (At::Person(p.id), p.name.clone())));
        }
        _ => {}
    }
    used
}

fn goes_to(person: &Person, spot: &str) -> bool {
    let day = person.day.iter().map(|hour| &hour.spot);
    let shelters = person.rain.iter().chain(&person.storm_at_night);
    let mut all = day.chain(&person.round).chain(shelters);
    all.any(|key| key == spot)
}

/// Removes entries. Refused while something that stays needs one of them.
pub fn remove(map: &MapFile, entries: &[At]) -> Result<MapEdit, Unfit> {
    let mut used = Vec::new();
    for at in entries {
        if *at == At::Map || map.entry(*at).is_none() {
            return Err(Unfit::Missing);
        }
        let left = users(map, *at).into_iter();
        used.extend(left.filter(|(user, _)| !entries.contains(user)));
    }
    if !used.is_empty() {
        return Err(Unfit::Used(used));
    }
    Ok(MapEdit {
        removed: entries.to_vec(),
        ..MapEdit::default()
    })
}

/// Gives an area, an object, a spot or a person another key. The days of people follow;
/// stories have to be changed as well.
pub fn rename(map: &MapFile, at: At, key: &str) -> Result<MapEdit, Unfit> {
    if !super::is_key(key) || key == HOME {
        return Err(Unfit::Key(key.into()));
    }
    let mut entry = map.entry(at).ok_or(Unfit::Missing)?;
    let (slot, taken) = match &mut entry {
        Entry::Area(e) => (&mut e.key, map.areas.iter().any(|o| o.key == key)),
        Entry::Object(e) => (&mut e.key, map.objects.iter().any(|o| o.key == key)),
        Entry::Spot(e) => (&mut e.key, map.spots.iter().any(|o| o.key == key)),
        Entry::Person(e) => (&mut e.key, map.people.iter().any(|o| o.key == key)),
        _ => return Err(Unfit::Kind),
    };
    if taken {
        return Err(Unfit::Taken(key.into()));
    }
    let old = std::mem::replace(slot, key.into());
    let mut changed = vec![(at, entry)];
    if matches!(at, At::Spot(_)) {
        for person in map.people.iter().filter(|p| goes_to(p, &old)) {
            let mut person = person.clone();
            let day = person.day.iter_mut().map(|hour| &mut hour.spot);
            let shelters = person.rain.iter_mut().chain(&mut person.storm_at_night);
            let all = day.chain(&mut person.round).chain(shelters);
            all.filter(|k| **k == old).for_each(|k| *k = key.into());
            changed.push((At::Person(person.id), Entry::Person(person)));
        }
    }
    Ok(MapEdit {
        changed,
        ..MapEdit::default()
    })
}
