//! From map files to what the game goes by: keys become ids, things become obstacles and
//! marks become places. On the way everything is checked, over all maps together, and
//! every problem is reported, not only the first.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use ids::{ActivityId, AreaId, Id, MapId, MonsterId, NpcId, ObjectId, PersonId, SpotId};

use super::component::Components;
use super::file::{self, MapFile};
use super::inland::Inland;
use super::place::{blockers, place, Placed, Spot};
use super::problem::{At, Problem, Report};
use super::{is_key, Draft, Scene, FARTHEST};
use crate::people::{People, HOME};
use crate::{
    ActivityDef, Area, DayEntry, MapDef, MonsterDef, NpcDef, NpcPlacement, ObjectDef, Person,
    Portal, Registry, Spawner, Stay,
};

/// What maps refer to by key.
#[derive(Clone, Copy)]
pub struct Kinds<'a> {
    pub monsters: &'a Registry<MonsterDef>,
    pub npcs: &'a Registry<NpcDef>,
    pub activities: &'a Registry<ActivityDef>,
}

/// Numbers of what was deleted, from `retired.toml`.
#[derive(Debug, Clone, Default)]
pub struct RetiredIds {
    pub maps: HashSet<MapId>,
    pub areas: HashSet<AreaId>,
    pub objects: HashSet<ObjectId>,
}

/// All maps as far as they could be made. Only without errors are they to be played on.
#[derive(Debug, Default)]
pub struct Resolved {
    pub maps: Registry<MapDef>,
    /// Without steps and ways: see [`People::walk`].
    pub people: Registry<People>,
    pub problems: Vec<Problem>,
}

/// Ids and keys of one kind over all maps.
struct Known<I> {
    retired: HashSet<I>,
    ids: HashMap<String, I>,
    /// Which entry has an id.
    users: HashMap<I, String>,
}

impl<I: Id> Known<I> {
    fn new(retired: impl IntoIterator<Item = I>) -> Self {
        Self {
            retired: retired.into_iter().collect(),
            ids: HashMap::new(),
            users: HashMap::new(),
        }
    }

    fn add(&mut self, map: &str, id: I, key: &str) -> Option<String> {
        let kind = I::KIND;
        let user = format!("{key} of {map}.map");
        // The large map holds copies of the old ones, with the same people, places and quests.
        // An entry that is the same in number and key is the same one, not a second.
        if map == crate::areas::WORLD_KEY && self.ids.get(key) == Some(&id) {
            return None;
        }
        if let Err(invalid) = I::from_number(i64::from(id.number())) {
            return Some(invalid.to_string());
        }
        if !is_key(key) {
            return Some(format!(
                "{kind} key {key:?} must be lowercase letters, digits or _"
            ));
        }
        if self.retired.contains(&id) {
            return Some(format!(
                "id {id} was that of a deleted {kind} and cannot be used again"
            ));
        }
        if let Some(other) = self.users.insert(id, user) {
            return Some(format!("duplicate {kind} id {id}, also of {other}"));
        }
        if self.ids.insert(key.to_owned(), id).is_some() {
            return Some(format!("duplicate {kind} key {key:?}"));
        }
        None
    }
}

fn unknown(kind: &str, key: &str) -> String {
    format!("there is no {kind} {key:?}")
}

/// Whether it is a place on the map.
fn is_inside(map: &MapFile, at: [f32; 2]) -> bool {
    // Not a number is not inside either.
    (0..2).all(|i| at[i] > map.min[i] && at[i] < map.max[i])
}

struct Builder<'a> {
    file: &'a MapFile,
    draft: &'a Draft,
    kinds: Kinds<'a>,
    map_ids: &'a HashMap<String, MapId>,
    spot_ids: &'a HashMap<String, SpotId>,
    /// By the number of the thing.
    placed: HashMap<u32, Vec<Placed>>,
    report: Report<'a>,
}

pub fn resolve(
    drafts: &[Draft],
    components: &Components,
    kinds: Kinds,
    retired: &RetiredIds,
) -> Resolved {
    let files = || drafts.iter().map(|draft| &draft.file);
    let mut maps = Known::<MapId>::new(retired.maps.iter().copied());
    let mut areas = Known::<AreaId>::new(retired.areas.iter().copied());
    let mut objects = Known::<ObjectId>::new(retired.objects.iter().copied());
    let mut spots = Known::<SpotId>::new(files().flat_map(|f| f.retired.spots.iter().copied()));
    let mut people = Known::<PersonId>::new(files().flat_map(|f| f.retired.people.iter().copied()));
    // All ids have to be known before the first one is looked up.
    let mut reports: Vec<Report> = Vec::new();
    for file in files() {
        let mut report = Report::new(&file.key);
        let name = &file.key;
        if let Some(problem) = maps.add(name, file.id, name) {
            report.add(At::Map, "", problem);
        }
        for area in &file.areas {
            if let Some(problem) = areas.add(name, area.id, &area.key) {
                report.add(At::Area(area.id), format!("area {}", area.key), problem);
            }
        }
        for object in &file.objects {
            if let Some(problem) = objects.add(name, object.id, &object.key) {
                let entry = format!("object {}", object.key);
                report.add(At::Object(object.id), entry, problem);
            }
        }
        for spot in &file.spots {
            let mut problem = spots.add(name, spot.id, &spot.key);
            if spot.key == HOME {
                problem = Some(format!("a spot cannot be called {HOME:?}"));
            }
            if let Some(problem) = problem {
                report.add(At::Spot(spot.id), format!("spot {}", spot.key), problem);
            }
        }
        for person in &file.people {
            if let Some(problem) = people.add(name, person.id, &person.key) {
                let entry = format!("person {}", person.key);
                report.add(At::Person(person.id), entry, problem);
            }
        }
        reports.push(report);
    }
    let mut resolved = Resolved::default();
    for (draft, report) in drafts.iter().zip(reports) {
        let mut builder = Builder {
            file: &draft.file,
            draft,
            kinds,
            map_ids: &maps.ids,
            spot_ids: &spots.ids,
            placed: HashMap::new(),
            report,
        };
        let map = builder.map(components);
        let people = builder.people(&map);
        super::check::map(&draft.file, &map, &mut builder.report);
        resolved.problems.append(&mut builder.report.problems);
        resolved.maps.insert(map);
        if let Some(people) = people {
            resolved.people.insert(people);
        }
    }
    for draft in drafts {
        let mut report = Report::new(&draft.file.key);
        super::check::portals(&draft.file, &resolved.maps, &mut report);
        resolved.problems.append(&mut report.problems);
    }
    resolved
}

impl Builder<'_> {
    fn map(&mut self, components: &Components) -> MapDef {
        let file = self.file;
        let terrain = self.draft.terrain.as_deref();
        self.check_numbers();
        let mut things = Vec::with_capacity(file.things.len());
        for thing in &file.things {
            let entry = || format!("thing {} ({})", thing.n, thing.name);
            if let Some(problem) = super::check::thing(thing, components) {
                self.report.add(At::Thing(thing.n), entry(), problem);
                continue;
            }
            let placed = place(thing, components, terrain);
            things.extend(placed.iter().cloned());
            self.placed.insert(thing.n, placed);
        }
        let blockers = blockers(&things, &file.walls, file.min, file.max);
        let (soft, hard): (Vec<_>, Vec<_>) = blockers.into_iter().partition(|b| b.soft);
        let scene = Scene {
            look: file.look.clone(),
            things,
            hard_of: hard.iter().map(|b| b.thing).collect(),
            soft: soft.into_iter().map(|b| b.obstacle).collect(),
            waters: file.waters.clone(),
            inland: Arc::new(Inland::of(&file.waters)),
            bridges: file.bridges.clone(),
            painted: self.draft.painted.clone(),
        };
        MapDef {
            id: file.id,
            key: file.key.clone(),
            name: file.name.clone(),
            safe: file.safe,
            min: file.min,
            max: file.max,
            spawn: file.spawn.at,
            spawn_radius: file.spawn.radius,
            obstacle: hard.into_iter().map(|b| b.obstacle).collect(),
            spawner: self.spawners(),
            portal: self.portals(),
            npc: self.npcs(),
            area: file.areas.iter().map(area).collect(),
            object: self.objects(),
            terrain: self.draft.terrain.clone(),
            scene: Arc::new(scene),
        }
    }

    /// The numbers of things: each once, below `next`, and none of a removed one.
    fn check_numbers(&mut self) {
        let file = self.file;
        let retired: HashSet<u32> = file.retired.things.iter().copied().collect();
        let mut used = HashSet::new();
        for thing in &file.things {
            let n = thing.n;
            let problem = if n == 0 {
                "0 is no number for a thing"
            } else if !used.insert(n) {
                "two things have this number"
            } else if retired.contains(&n) {
                "this number was that of a removed thing and cannot be used again"
            } else if n >= file.next {
                "its number must be below `next`, the next free one"
            } else {
                continue;
            };
            let entry = format!("thing {n} ({})", thing.name);
            self.report.add(At::Thing(n), entry, problem);
        }
        let mut described = HashSet::new();
        let twice = file.groups.iter().filter(|g| !described.insert(g.n));
        let twice = twice.map(|group| (group.n, "it is described twice"));
        let circles = super::groups::circles(&file.groups).into_iter();
        for (n, problem) in twice.chain(circles.map(|n| (n, "it lies in itself"))) {
            self.report.add(At::Map, format!("group {n}"), problem);
        }
    }

    fn spawners(&mut self) -> Vec<Spawner> {
        let mut all = Vec::new();
        for (i, spawner) in self.file.spawners.iter().enumerate() {
            let Some(monster) = self.kinds.monsters.id_of(&spawner.monster) else {
                let entry = format!("spawner number {}", i + 1);
                let reason = unknown(MonsterId::KIND, &spawner.monster);
                self.report.add(At::Spawner(i), entry, reason);
                continue;
            };
            all.push(Spawner {
                monster,
                center: spawner.at,
                radius: spawner.radius,
                count: spawner.count,
            });
        }
        all
    }

    fn portals(&mut self) -> Vec<Portal> {
        let mut all = Vec::new();
        for (i, portal) in self.file.portals.iter().enumerate() {
            let Some(target_map) = self.map_ids.get(&portal.map).copied() else {
                let entry = format!("portal {:?}", portal.name);
                let reason = format!("it leads nowhere: {}", unknown(MapId::KIND, &portal.map));
                self.report.add(At::Portal(i), entry, reason);
                continue;
            };
            all.push(Portal {
                name: portal.name.clone(),
                center: portal.at,
                radius: portal.radius,
                target_map,
                target_pos: portal.to,
            });
        }
        all
    }

    fn npcs(&mut self) -> Vec<NpcPlacement> {
        let mut all = Vec::new();
        for (i, npc) in self.file.npcs.iter().enumerate() {
            let Some(id) = self.kinds.npcs.id_of(&npc.npc) else {
                let entry = format!("npc number {}", i + 1);
                let reason = unknown(NpcId::KIND, &npc.npc);
                self.report.add(At::Npc(i), entry, reason);
                continue;
            };
            all.push(NpcPlacement {
                npc: id,
                position: npc.at,
                yaw_degrees: npc.yaw,
            });
        }
        all
    }

    fn objects(&mut self) -> Vec<ObjectDef> {
        let mut all = Vec::new();
        for object in &self.file.objects {
            let place = match (object.at, object.of) {
                (Some(at), None) => Ok(Spot {
                    at,
                    yaw: object.yaw,
                }),
                (None, Some(n)) => match self.placed.get(&n).and_then(|parts| parts.first()) {
                    Some(thing) => Ok(Spot {
                        at: [thing.at[0], thing.at[2]],
                        yaw: thing.yaw + object.yaw,
                    }),
                    None => Err(format!("there is no thing {n}")),
                },
                _ => Err("needs either `at` or `of`, the number of a thing".into()),
            };
            match place {
                Ok(place) => all.push(ObjectDef {
                    id: object.id,
                    key: object.key.clone(),
                    name: object.name.clone(),
                    model: object.model.clone(),
                    position: place.at,
                    yaw_degrees: place.yaw,
                }),
                Err(reason) => {
                    let entry = format!("object {}", object.key);
                    self.report.add(At::Object(object.id), entry, reason);
                }
            }
        }
        all
    }

    /// Where a mark of a thing is, or its parts: the first one of this name.
    fn mark(&self, n: u32, key: &str) -> Result<Vec<Spot>, String> {
        let Some(parts) = self.placed.get(&n) else {
            return Err(format!("there is no thing {n}"));
        };
        let found = parts
            .iter()
            .find_map(|p| p.component.mark(key).map(|mark| p.spots(mark)));
        found.ok_or_else(|| {
            let is = parts.first().map_or("", |p| &p.component.name);
            format!("thing {n} ({is}) has no mark {key:?}")
        })
    }

    /// `at` or a mark, whichever is written.
    fn places(
        &self,
        free: (Option<[f32; 2]>, &[[f32; 2]], f32),
        of: Option<u32>,
        mark: Option<&str>,
    ) -> Result<Vec<Spot>, String> {
        match (free, of, mark) {
            ((None, [], _), Some(n), Some(mark)) => self.mark(n, mark),
            ((Some(at), beside, yaw), None, None) => {
                let places = [at].into_iter().chain(beside.iter().copied());
                Ok(places.map(|at| Spot { at, yaw }).collect())
            }
            _ => Err("needs either `at`, or `of` and `mark`: a thing and its mark".into()),
        }
    }

    fn activity(&mut self, at: At, entry: &str, key: &str) -> Option<ActivityId> {
        let id = self.kinds.activities.id_of(key);
        if id.is_none() {
            let reason = unknown(ActivityId::KIND, key);
            self.report.add(at, entry, reason);
        }
        id
    }

    /// A spot of this map, or home.
    fn stay(&mut self, person: &file::Person, key: &str) -> Option<Stay> {
        if key == HOME {
            if person.home.is_some() {
                return Some(Stay::Home);
            }
        } else if let Some(id) = self.spot_ids.get(key) {
            if self.file.spots.iter().any(|spot| spot.id == *id) {
                return Some(Stay::Spot(*id));
            }
        }
        let reason = if key == HOME {
            "goes home, but has no home".to_owned()
        } else {
            format!("there is no spot {key:?} on this map")
        };
        let entry = format!("person {}", person.key);
        self.report.add(At::Person(person.id), entry, reason);
        None
    }

    fn people(&mut self, map: &MapDef) -> Option<People> {
        let file = self.file;
        if file.spots.is_empty() && file.people.is_empty() {
            return None;
        }
        let mut spots = Vec::new();
        for spot in &file.spots {
            let (at, entry) = (At::Spot(spot.id), format!("spot {}", spot.key));
            let free = (spot.at, &spot.beside[..], spot.yaw);
            let places = self.places(free, spot.of, spot.mark.as_deref());
            let places = match places {
                Ok(places) => places,
                Err(reason) => {
                    self.report.add(at, entry, reason);
                    continue;
                }
            };
            let Some(doing) = self.activity(at, &entry, &spot.doing) else {
                continue;
            };
            spots.push(crate::Spot {
                id: spot.id,
                key: spot.key.clone(),
                name: spot.name.clone(),
                yaw_degrees: places.first().map_or(0.0, |p| p.yaw),
                step: middle(&places),
                places: places.into_iter().map(|p| p.at).collect(),
                pose: spot.pose,
                roof: spot.roof,
                doing,
            });
        }
        let mut persons = Vec::new();
        for person in &file.people {
            let (at, entry) = (At::Person(person.id), format!("person {}", person.key));
            let home = person.home.as_ref().map(|home| {
                let free = (home.at, &[][..], 0.0);
                self.places(free, home.of, home.mark.as_deref())
            });
            let home = match home.transpose() {
                Ok(places) => places.map(|places| middle(&places)),
                Err(reason) => {
                    self.report.add(at, entry, format!("home: {reason}"));
                    continue;
                }
            };
            let mut day = Vec::new();
            for hour in &person.day {
                let doing = self.activity(at, &entry, &hour.doing);
                let Some((spot, doing)) = self.stay(person, &hour.spot).zip(doing) else {
                    continue;
                };
                day.push(DayEntry {
                    from: hour.from,
                    spot,
                    doing,
                });
            }
            let mut stay = |key: &Option<String>| {
                let key = key.as_ref()?;
                self.stay(person, key)
            };
            let (rain, storm_at_night) = (stay(&person.rain), stay(&person.storm_at_night));
            let round = person.round.iter();
            persons.push(Person {
                id: person.id,
                key: person.key.clone(),
                name: person.name.clone(),
                role: person.role.clone(),
                kind: person.kind,
                home,
                day,
                round: round.filter_map(|key| self.stay(person, key)).collect(),
                rain,
                storm_at_night,
                carries: person.carries.clone(),
                routes: Vec::new(),
            });
        }
        let people = People::new(map, spots, persons);
        for (at, entry, reason) in people.check(map) {
            // What is missing is known already.
            let known = |p: &Problem| p.at == at;
            if !self.report.problems.iter().any(known) {
                self.report.add(at, entry, reason);
            }
        }
        Some(people)
    }
}

/// Between all places.
fn middle(places: &[Spot]) -> [f32; 2] {
    let count = places.len().max(1) as f32;
    [0, 1].map(|i| places.iter().map(|p| p.at[i]).sum::<f32>() / count)
}

fn area(area: &file::Area) -> Area {
    Area {
        id: area.id,
        key: area.key.clone(),
        name: area.name.clone(),
        shape: area.shape.clone(),
        safe: area.safe,
    }
}

/// Whether both are places that can be reached with a sound number.
pub(super) fn is_near(numbers: &[f32]) -> bool {
    numbers.iter().all(|v| v.abs() <= FARTHEST)
}

pub(super) fn inside(map: &MapFile, at: [f32; 2]) -> bool {
    is_inside(map, at)
}
