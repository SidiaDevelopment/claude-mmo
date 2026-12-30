//! What is done with whole entries: new ones, copies, deleting. Plain functions over the
//! maps, which say what is to be changed or why it cannot be.

use std::collections::{BTreeMap, HashMap, HashSet};

use gamedata::map::bare;
use gamedata::map::component::{Components, MarkKind, Solid};
use gamedata::map::edit::{self, tidy, tidy_degrees, Entry, MapEdit, Unfit};
use gamedata::map::file::{
    Area, Bridge, Home, Hour, MapFile, Npc, Object, Person, Portal, Spawner, Spot, Thing, Water,
};
use gamedata::map::groups::{Copies, Group};
use gamedata::map::pictures::Pictures;
use gamedata::map::place::{place, Placed};
use gamedata::map::problem::At;
use gamedata::{PersonKind, Pose, Shape};
use ids::{AreaId, AssetId, Id, ObjectId, PersonId, SpotId};

use super::days;
use super::doc::Item;
use super::names;
use super::shapes::{self, Place};
use super::stage::Stage;
use super::store::Store;

/// What can be made from the menu.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum New {
    Circle,
    Outline,
    Spawner,
    Portal,
    Npc,
    Object,
    Spot,
    Person,
    BoxWall,
    RoundWall,
    Stream,
    Pond,
    Bridge,
}

impl New {
    pub const ALL: [(Self, &'static str, &'static str); 13] = [
        (Self::Circle, "Area, a circle", "circle"),
        (Self::Outline, "Area, an outline", "outline"),
        (Self::Spot, "Spot", "spot"),
        (Self::Person, "Person", "person"),
        (Self::Npc, "NPC", "npc"),
        (Self::Spawner, "Monsters", "monsters"),
        (Self::Portal, "Portal", "portal"),
        (Self::Object, "Object of stories", "object"),
        (Self::BoxWall, "Invisible wall, a box", "box"),
        (Self::RoundWall, "Invisible wall, a cylinder", "cylinder"),
        (Self::Stream, "Stream", "stream"),
        (Self::Pond, "Pond", "pond"),
        (Self::Bridge, "Bridge over water", "bridge"),
    ];
}

/// A new entry at a place, with the numbers and names that are free.
pub fn new_entry(store: &Store, map: &MapFile, what: New, at: Place, height: f32) -> Option<Entry> {
    let at = at.map(tidy);
    let off = |x: f32, z: f32| [tidy(at[0] + x), tidy(at[1] + z)];
    let data = &store.base.data;
    let area = |shape| {
        let id = store.free_area()?;
        let key = store.free_key(At::Area(id), "area");
        Some(Entry::Area(Area {
            id,
            name: "a new area".to_owned(),
            key,
            shape,
            safe: false,
        }))
    };
    Some(match what {
        New::Circle => area(Shape::Circle {
            center: at,
            radius: 6.0,
        })?,
        New::Outline => {
            let corners = [
                off(-5.0, -5.0),
                off(5.0, -5.0),
                off(5.0, 5.0),
                off(-5.0, 5.0),
            ];
            area(Shape::Polygon(corners.to_vec()))?
        }
        New::Spawner => Entry::Spawner(Spawner {
            monster: data.monsters.iter().next()?.key.clone(),
            at,
            radius: 6.0,
            count: 3,
        }),
        New::Portal => {
            let others = store.docs.iter().filter(|doc| doc.key() != map.key);
            let to = others.map(|doc| &doc.map).next()?;
            // Beside where players appear there: that is a place where one can stand.
            Entry::Portal(Portal {
                name: format!("To {}", to.name),
                at,
                radius: 2.0,
                map: to.key.clone(),
                to: to.spawn.at,
            })
        }
        New::Npc => Entry::Npc(Npc {
            npc: data.npcs.iter().next()?.key.clone(),
            at,
            yaw: 0.0,
        }),
        New::Object => {
            let id = store.free_object()?;
            Entry::Object(Object {
                id,
                key: store.free_key(At::Object(id), "object"),
                name: "a new object".to_owned(),
                model: Some("models/barrel.glb".to_owned()),
                at: Some(at),
                yaw: 0.0,
                of: None,
            })
        }
        New::Spot => {
            let id = store.free_spot()?;
            Entry::Spot(Spot {
                id,
                key: store.free_key(At::Spot(id), "spot"),
                name: "a new spot".to_owned(),
                at: Some(at),
                yaw: 0.0,
                beside: Vec::new(),
                of: None,
                mark: None,
                group: None,
                pose: Pose::Ground,
                roof: false,
                doing: data.activities.iter().next()?.key.clone(),
            })
        }
        New::Person => {
            let id = store.free_person()?;
            let game = &data.game.townsfolk;
            let doing = |id| data.activities.get(id).map(|a| a.key.clone());
            let far = |spot: &&Spot| {
                let to = spot.at.unwrap_or([f32::MAX; 2]);
                (to[0] - at[0]).hypot(to[1] - at[1])
            };
            let near = map.spots.iter().min_by(|a, b| far(a).total_cmp(&far(b)));
            let mut day = vec![Hour {
                from: 21.0,
                spot: days::HOME.to_owned(),
                doing: doing(game.indoors)?,
            }];
            if let Some(spot) = near {
                let hour = Hour {
                    from: 7.0,
                    spot: spot.key.clone(),
                    doing: spot.doing.clone(),
                };
                day.insert(0, hour);
            }
            Entry::Person(Person {
                id,
                key: store.free_key(At::Person(id), "person"),
                name: "Somebody new".to_owned(),
                role: "townsperson".to_owned(),
                kind: PersonKind::Person,
                home: Some(Home {
                    at: Some(at),
                    of: None,
                    mark: None,
                }),
                day,
                round: Vec::new(),
                rain: None,
                storm_at_night: None,
                carries: None,
            })
        }
        New::BoxWall => Entry::Wall(Solid::Box {
            center: at,
            half: [2.0, 0.5],
            height: 2.0,
            yaw: 0.0,
            soft: false,
            rigid: false,
        }),
        New::RoundWall => Entry::Wall(Solid::Cylinder {
            center: at,
            radius: 1.0,
            height: 2.0,
            soft: false,
        }),
        New::Stream => {
            let bed = tidy(height - 0.3);
            let point = |x: f32| {
                let [x, z] = off(x, 0.0);
                [x, z, bed]
            };
            Entry::Water(Water::Stream {
                line: vec![point(-6.0), point(0.0), point(6.0)],
                width: 2.5,
                depth: 0.35,
            })
        }
        New::Pond => Entry::Water(Water::Pond {
            at,
            half: [4.0, 3.0],
            level: tidy(height - 0.1),
        }),
        New::Bridge => Entry::Bridge(Bridge {
            min: off(-1.5, -3.0),
            max: off(1.5, 3.0),
        }),
    })
}

/// How high instances of a component usually are above the ground: what hangs at a wall
/// does not lie on the ground.
pub fn usual_lift(store: &Store, id: ids::AssetId) -> f32 {
    let things = store.docs.iter().flat_map(|doc| &doc.map.things);
    let mut lifts: Vec<f32> = things.filter(|t| t.is == id).map(|t| t.lift).collect();
    lifts.sort_by(f32::total_cmp);
    if let Some(lift) = lifts.get(lifts.len() / 2) {
        return *lift;
    }
    let mount = store.base.components.get(id).map(|c| c.mount.as_str());
    match mount {
        Some("wall") => 2.2,
        Some("hung") => 2.6,
        Some("sill") => 1.2,
        _ => 0.0,
    }
}

pub fn instance(store: &Store, id: ids::AssetId, at: Place, yaw: f32) -> Option<Thing> {
    let component = store.base.components.get(id)?;
    let mut thing = Thing::new(0, id, component.name.clone(), at.map(tidy));
    thing.yaw = tidy_degrees(yaw);
    thing.lift = tidy(usual_lift(store, id));
    Some(thing)
}

/// What was copied: whole entries, so that it does not matter what becomes of them.
#[derive(Clone, Debug, Default)]
pub struct Clip {
    pub entries: Vec<Entry>,
    /// The key of the map it is from.
    map: String,
    /// What was said about the groups there.
    groups: Vec<Group>,
    pub middle: Place,
}

impl Clip {
    /// The place where players appear cannot be copied.
    pub fn of(map: &MapFile, items: &[Item]) -> Option<Self> {
        let entries = items.iter().filter_map(|item| match item {
            Item::Spawn => None,
            Item::Of(at) => map.entry(*at),
        });
        let entries: Vec<Entry> = entries.collect();
        let middle = shapes::middle(entries.iter().filter_map(shapes::place));
        (!entries.is_empty()).then(|| Self {
            middle: middle.unwrap_or_default(),
            map: map.key.clone(),
            groups: map.groups.clone(),
            entries,
        })
    }

    /// Copies of it, moved by so much, with numbers, groups and keys of their own.
    pub fn paste(&self, store: &Store, map: &MapFile, by: Place) -> MapEdit {
        let mut groups = Copies::new(map);
        let mut numbers = BTreeMap::new();
        let mut next = map.next;
        let mut with_things = HashSet::new();
        for entry in &self.entries {
            if let Entry::Thing(thing) = entry {
                with_things.extend(thing.group);
                numbers.insert(thing.n, next);
                next += 1;
            }
        }
        let mut areas = store.free_area();
        let mut objects = store.free_object();
        let mut spots = store.free_spot();
        let mut people = store.free_person();
        // Copied people go to the copies of the spots that were copied with them.
        let mut goes_to: HashMap<String, String> = HashMap::new();
        if self.map == map.key {
            goes_to.extend(map.spots.iter().map(|s| (s.key.clone(), s.key.clone())));
        }
        goes_to.insert(days::HOME.to_owned(), days::HOME.to_owned());
        let mut keys = HashSet::new();
        let mut key = |at: At, old: &str| {
            let mut key = store.free_key(at, old);
            let mut n = 2;
            // Not twice within what is pasted either.
            while !keys.insert(key.clone()) {
                key = store.free_key(at, &format!("{key}_{n}"));
                n += 1;
            }
            key
        };
        let mut added = Vec::new();
        let is_person = |entry: &&Entry| matches!(entry, Entry::Person(_));
        let others = self.entries.iter().filter(|entry| !is_person(entry));
        for entry in others.chain(self.entries.iter().filter(is_person)) {
            let mut entry = entry.clone();
            shapes::move_entry(&mut entry, by);
            // What belongs to an instance goes with a copy of that instance, or stays with
            // the original on the same map.
            let follow = |of: &mut Option<u32>| match *of {
                Some(n) => {
                    *of = numbers.get(&n).copied();
                    of.is_some()
                        || self.map == map.key && {
                            *of = Some(n);
                            map.thing(n).is_some()
                        }
                }
                None => true,
            };
            let fits = match &mut entry {
                Entry::Thing(e) => {
                    e.n = numbers[&e.n];
                    e.group = e.group.map(|group| groups.number(group));
                    true
                }
                Entry::Area(e) => give(&mut areas, &mut e.id, |id: AreaId| {
                    e.key = key(At::Area(id), &e.key);
                }),
                Entry::Object(e) => {
                    follow(&mut e.of)
                        && give(&mut objects, &mut e.id, |id: ObjectId| {
                            e.key = key(At::Object(id), &e.key);
                        })
                }
                Entry::Spot(e) => {
                    // Its group is one of its own only together with things of it.
                    let group = e.group.filter(|group| with_things.contains(group));
                    e.group = group.map(|group| groups.number(group));
                    follow(&mut e.of)
                        && give(&mut spots, &mut e.id, |id: SpotId| {
                            let new = key(At::Spot(id), &e.key);
                            goes_to.insert(std::mem::replace(&mut e.key, new.clone()), new);
                        })
                }
                Entry::Person(e) => {
                    let lives = e.home.as_mut().is_none_or(|home| follow(&mut home.of));
                    // What is not on this map is no part of the day any more.
                    let there = |spot: &mut String| match goes_to.get(spot) {
                        Some(key) => {
                            spot.clone_from(key);
                            true
                        }
                        None => false,
                    };
                    e.day.retain_mut(|hour| there(&mut hour.spot));
                    e.round.retain_mut(|spot| there(spot));
                    for shelter in [&mut e.rain, &mut e.storm_at_night] {
                        if shelter.as_mut().is_some_and(|spot| !there(spot)) {
                            *shelter = None;
                        }
                    }
                    lives
                        && !e.day.is_empty()
                        && give(&mut people, &mut e.id, |id: PersonId| {
                            e.key = key(At::Person(id), &e.key);
                        })
                }
                _ => true,
            };
            if fits {
                added.push(entry);
            }
        }
        MapEdit {
            added,
            groups: Some(groups.list(map, &self.groups)),
            ..MapEdit::default()
        }
    }
}

/// Gives an entry the next free number.
fn give<I: Id>(free: &mut Option<I>, to: &mut I, named: impl FnOnce(I)) -> bool {
    let Some(id) = *free else {
        return false;
    };
    *to = id;
    named(id);
    *free = I::from_number(i64::from(id.number()) + 1).ok();
    true
}

/// Why something cannot be deleted or renamed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Refusal {
    pub title: String,
    /// What still needs it.
    pub users: Vec<String>,
    /// The entries on the map among them.
    pub entries: Vec<At>,
    /// These would do if what belongs to an instance were set free from it.
    pub by_freeing: Option<Vec<At>>,
}

/// Deletes entries, or says what still needs them.
pub fn delete(store: &Store, map: &MapFile, entries: &[At]) -> Result<MapEdit, Refusal> {
    let mut in_stories = Vec::new();
    for at in entries {
        for story in store.stories_with(*at, map) {
            if !in_stories.contains(&story) {
                in_stories.push(story);
            }
        }
    }
    let title = match entries {
        [one] => format!(
            "\"{}\" is still needed",
            names::item(store, map, Item::Of(*one))
        ),
        _ => "Some of these are still needed".to_owned(),
    };
    let edit = edit::remove(map, entries);
    let mut used = Vec::new();
    match &edit {
        Err(Unfit::Used(list)) => used.clone_from(list),
        Err(other) => {
            return Err(Refusal {
                title: other.to_string(),
                users: Vec::new(),
                entries: Vec::new(),
                by_freeing: None,
            })
        }
        Ok(_) => {}
    }
    if let (Ok(edit), true) = (&edit, in_stories.is_empty()) {
        return Ok(edit.clone());
    }
    let only_things = entries.iter().all(|at| matches!(at, At::Thing(_)));
    let by_freeing = (only_things && in_stories.is_empty()).then(|| entries.to_vec());
    let mut users: Vec<String> = Vec::new();
    for (at, text) in &used {
        // By the name that the lists show, not by the key.
        let name = names::item(store, map, Item::Of(*at));
        let said = match at {
            At::Spot(_) => format!("the spot \"{name}\""),
            At::Object(_) => format!("the object \"{name}\""),
            _ => text.clone(),
        };
        if !users.contains(&said) {
            users.push(said);
        }
    }
    users.extend(in_stories);
    let mut entries: Vec<At> = used.into_iter().map(|(at, _)| at).collect();
    entries.dedup();
    Err(Refusal {
        title,
        users,
        entries,
        by_freeing,
    })
}

/// What belongs to these instances stays where it is, and belongs to nothing any more.
pub fn set_free(map: &MapFile, stage: &Stage, things: &[u32]) -> MapEdit {
    let mut changed = Vec::new();
    let is = |of: Option<u32>| of.is_some_and(|n| things.contains(&n));
    for spot in map.spots.iter().filter(|spot| is(spot.of)) {
        let at = At::Spot(spot.id);
        let mut spot = spot.clone();
        free_spot(stage, &mut spot);
        changed.push((at, Entry::Spot(spot)));
    }
    for object in map.objects.iter().filter(|object| is(object.of)) {
        let mut free = object.clone();
        free_object(stage, &mut free);
        changed.push((At::Object(object.id), Entry::Object(free)));
    }
    for person in &map.people {
        let Some(home) = person.home.as_ref().filter(|home| is(home.of)) else {
            continue;
        };
        let place = home.of.zip(home.mark.as_deref());
        let place = place.and_then(|(n, mark)| places(stage, n, mark).first().copied());
        let mut person = person.clone();
        person.home = place.map(|(at, _)| gamedata::map::file::Home {
            at: Some(at.map(tidy)),
            of: None,
            mark: None,
        });
        changed.push((At::Person(person.id), Entry::Person(person)));
    }
    MapEdit {
        changed,
        ..MapEdit::default()
    }
}

/// The places of a mark of an instance, and the direction there.
pub fn places(stage: &Stage, n: u32, mark: &str) -> Vec<(Place, f32)> {
    let found = stage
        .placed(n)
        .iter()
        .find_map(|p| p.component.mark(mark).map(|mark| p.spots(mark)));
    let found = found.unwrap_or_default().into_iter();
    found.map(|spot| (spot.at, spot.yaw)).collect()
}

pub fn free_spot(stage: &Stage, spot: &mut Spot) {
    let of = spot.of.take().zip(spot.mark.take());
    let places = of.map(|(n, mark)| places(stage, n, &mark));
    let mut places = places.unwrap_or_default().into_iter();
    let (at, yaw) = places.next().unwrap_or_default();
    spot.at = Some(at.map(tidy));
    spot.yaw = tidy_degrees(yaw);
    spot.beside = places.map(|(at, _)| at.map(tidy)).collect();
}

pub fn free_object(stage: &Stage, object: &mut Object) {
    let of = object.of.take();
    let thing = of.and_then(|n| stage.placed(n).first());
    if let Some(thing) = thing {
        object.at = Some([thing.at[0], thing.at[2]].map(tidy));
        object.yaw = tidy_degrees(thing.yaw + object.yaw);
    } else {
        object.at.get_or_insert([0.0; 2]);
    }
}

/// A mark of an instance near a place.
#[derive(Clone, Debug, PartialEq)]
pub struct Near {
    pub thing: u32,
    pub mark: String,
    pub kind: MarkKind,
    /// What the part is called that has the mark.
    pub name: String,
    pub distance: f32,
}

/// The marks around a place, the nearest first.
pub fn marks_near(stage: &Stage, at: Place, most: usize) -> Vec<Near> {
    let mut near = Vec::new();
    let mut seen = HashSet::new();
    for placed in &stage.def.scene.things {
        for mark in &placed.component.marks {
            // The first one of a name is the one that is meant.
            if !seen.insert((placed.n, mark.key.clone())) {
                continue;
            }
            let [x, z] = placed.to_map(mark.at);
            near.push(Near {
                thing: placed.n,
                mark: mark.key.clone(),
                kind: mark.kind,
                name: names::words(placed.component.shown()),
                distance: (x - at[0]).hypot(z - at[1]),
            });
        }
    }
    near.sort_by(|a, b| a.distance.total_cmp(&b.distance));
    near.truncate(most);
    near
}

/// All of the group of a thing, or only itself if one is inside of that group.
pub fn with_group(map: &MapFile, n: u32, inside: Option<u32>) -> Vec<Item> {
    match map.whole(n, inside) {
        Some(group) => all_in(map, group),
        None => vec![Item::Of(At::Thing(n))],
    }
}

/// The things of a group, and the spots that go with it.
pub fn all_in(map: &MapFile, group: u32) -> Vec<Item> {
    let things = map.things_in(group).into_iter().map(At::Thing);
    let spots = map.spots_in(group).into_iter().map(At::Spot);
    things.chain(spots).map(Item::Of).collect()
}

/// The things that differ in two states of a map, as they were and as they are. `same`: which
/// of them count as equal.
pub fn others<'a>(
    was: &'a MapFile,
    is: &'a MapFile,
    same: impl Fn(&Thing, &Thing) -> bool,
) -> (Vec<&'a Thing>, Vec<&'a Thing>) {
    let (mut old, mut new) = (&was.things[..], &is.things[..]);
    // Mostly one of them was changed, or some came at the end.
    if old.len() == new.len() && old.iter().zip(new).all(|(a, b)| a.n == b.n) {
        let others = old.iter().zip(new).filter(|(a, b)| !same(a, b));
        return others.unzip();
    }
    let first = old.iter().zip(new).take_while(|(a, b)| a == b).count();
    (old, new) = (&old[first..], &new[first..]);
    let last = old.iter().rev().zip(new.iter().rev());
    let last = last.take_while(|(a, b)| a == b).count();
    (old, new) = (&old[..old.len() - last], &new[..new.len() - last]);
    fn without<'a>(
        list: &'a [Thing],
        than: &[Thing],
        same: impl Fn(&Thing, &Thing) -> bool,
    ) -> Vec<&'a Thing> {
        let than: HashMap<u32, &Thing> = than.iter().map(|t| (t.n, t)).collect();
        let is_there = |t: &Thing| than.get(&t.n).is_some_and(|other| same(other, t));
        list.iter().filter(|t| !is_there(t)).collect()
    }
    (without(old, new, &same), without(new, old, &same))
}

/// The ground after some of the things of a map were changed. None: it is the same.
pub fn grass_after(
    ground: &Pictures,
    was: &MapFile,
    is: &MapFile,
    components: &Components,
) -> Option<Pictures> {
    let grid = ground.grid()?;
    let (old, new) = others(was, is, Thing::stands_like);
    if old.is_empty() && new.is_empty() {
        return None;
    }
    let placed = |things: &[&Thing]| -> Vec<Placed> {
        let things = things.iter();
        things.flat_map(|t| place(t, components, None)).collect()
    };
    // Only those that reach to where something stood can have to do with it.
    let mut known: HashMap<AssetId, f32> = HashMap::new();
    let mut reach = |thing: &Thing| {
        let usual = *known.entry(thing.is).or_insert_with(|| {
            let alone = Thing::new(thing.n, thing.is, "", [0.0; 2]);
            bare::reach(&place(&alone, components, None))
        });
        if thing.set.solid.is_some() {
            return bare::reach(&place(thing, components, None));
        }
        usual * thing.scale.max(1.0) * thing.stretch.max(1.0)
    };
    let gone: Vec<(Place, f32)> = old.iter().map(|t| (t.at, reach(t))).collect();
    let near = is.things.iter().filter(|thing| {
        let far = reach(thing);
        gone.iter().any(|(at, reach)| {
            let away = [0, 1].map(|i| (at[i] - thing.at[i]).abs());
            away[0].max(away[1]) <= far + reach
        })
    });
    let near = placed(&near.collect::<Vec<_>>());
    let columns = grid.size()[0];
    let at = |index: usize| [index % columns, index / columns];
    let free = |index: usize| ground.pixel(at(index)).map_or(0, |pixel| pixel[2]);
    let (old, new) = (placed(&old), placed(&new));
    let changes = bare::changes(grid, free, &old, &new, &near, &is.waters);
    if changes.is_empty() {
        return None;
    }
    let mut after = ground.clone();
    for (index, free) in changes {
        if let Some([cobbles, earth, _]) = ground.pixel(at(index)) {
            after.set_pixel(at(index), [cobbles, earth, free]);
        }
    }
    Some(after)
}
