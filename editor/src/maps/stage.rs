//! A map as it is shown: what the game would make of it, and its picture. It follows the
//! changes, and does as little for each as it can.

use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{channel, Receiver, TryRecvError};
use std::sync::Arc;
use std::time::Duration;

use assets::laps::timed;
use assets::{Loading, Progress};
use engine::{Context, Ray, Vec2, Vec3};
use gamedata::map::file::{MapFile, Thing};
use gamedata::map::pictures::{Cells, Flat, Pictures};
use gamedata::map::place::{blockers, place, Blocker, Placed};
use gamedata::map::Draft;
use gamedata::{MapDef, Obstacle, People, Portal};
use scenery::afar::Afar;
use scenery::raycast;
use scenery::scene::{Making, Scenery, SeaClock, Settled, Touched, Workshop};

use super::acts::others;
use super::camera::FAR;
use super::doc::Doc;
use super::store::{self, Store};

/// How long the window works in one frame for a thread that makes a picture, and for one
/// that works out what follows from a change.
const BUILDING: Duration = Duration::from_millis(6);
const SETTLING: Duration = Duration::from_millis(1);

/// The hour at sea in pictures of scripts, and how far it goes on in one frame at most.
const STILL: f64 = 12.0;
const LONGEST_FRAME: f64 = 0.1;

/// What has to be done so that the picture shows another state of the map.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Work {
    /// Size, water, coast: all is made again.
    pub all: bool,
    pub things: bool,
    pub objects: bool,
    pub look: bool,
}

impl Work {
    /// `painted`: whether the ground is.
    pub fn between(old: &MapFile, new: &MapFile, painted: bool) -> Self {
        if std::ptr::eq(old, new) {
            return Self::default();
        }
        let (a, b) = (&old.look, &new.look);
        let grown = a.seed != b.seed
            || a.border != b.border
            || a.beyond != b.beyond
            || a.coast != b.coast
            || a.settled != b.settled;
        // Without a painted ground there are paths to the portals.
        let paths = !painted
            && (old.spawn != new.spawn || old.portals != new.portals || old.npcs != new.npcs);
        let things = old.things != new.things;
        Self {
            all: grown
                || paths
                || old.min != new.min
                || old.max != new.max
                || old.safe != new.safe
                || old.terrain != new.terrain
                || old.waters != new.waters,
            things,
            objects: old.objects != new.objects
                || things && new.objects.iter().any(|object| object.of.is_some()),
            look: a != b,
        }
    }
}

/// More things than this are quicker placed together than one by one.
const FEW: usize = 64;

/// Corners of a part of the map.
type Area = (Vec2, Vec2);

/// So much farther a change of the ground is seen in the grass.
const WANDERS: f32 = 1.0;

/// So far from a thing the ground may lie that it stands on: larger ones are placed again
/// when the change is over.
const STANDS: f32 = 6.0;
/// So far around something the grass is another because of it.
const BESIDE: f32 = 4.0;

fn area(cells: Option<Cells>, ground: &Pictures) -> Option<Area> {
    let (low, high) = cells?.area(ground.grid()?);
    Some((low.into(), high.into()))
}

fn around(at: [f32; 2], radius: f32) -> Area {
    let at = Vec2::from(at);
    (at - radius - BESIDE, at + radius + BESIDE)
}

/// Where grass grows otherwise because something stands elsewhere, or because feet tread
/// elsewhere.
fn beside(store: &Store, old: &MapFile, new: &MapFile) -> Vec<Area> {
    let mut areas = Vec::new();
    let components = &store.base.components;
    let (was, is) = others(old, new, Thing::stands_like);
    for placed in was
        .iter()
        .chain(&is)
        .flat_map(|t| place(t, components, None))
    {
        areas.extend(placed.bare().map(|obstacle| match obstacle {
            Obstacle::Box {
                center,
                half_extents: [x, z],
                ..
            } => around(center, x.hypot(z)),
            Obstacle::Cylinder { center, radius, .. } => around(center, radius),
        }));
    }
    if old.walls != new.walls {
        let walls = old.walls.iter().chain(&new.walls);
        areas.extend(walls.map(|wall| match wall {
            gamedata::map::component::Solid::Box { center, half, .. } => {
                around(*center, half[0].hypot(half[1]))
            }
            gamedata::map::component::Solid::Cylinder { center, radius, .. } => {
                around(*center, *radius)
            }
        }));
    }
    if old.spawn != new.spawn {
        areas.extend([old, new].map(|map| around(map.spawn.at, map.spawn.radius)));
    }
    if old.npcs != new.npcs {
        let npcs = old.npcs.iter().chain(&new.npcs);
        areas.extend(npcs.map(|npc| around(npc.at, 0.0)));
    }
    if old.portals != new.portals {
        let portals = old.portals.iter().chain(&new.portals);
        areas.extend(portals.map(|portal| around(portal.at, portal.radius)));
    }
    areas
}

/// Whether two states differ in nothing but their things and what is said about groups, and
/// nobody and no object belongs to one of the things that are others. Then all else that the
/// game makes of the map stays as it is.
fn only_things(old: &MapFile, new: &MapFile) -> bool {
    if std::ptr::eq(old, new) {
        return true;
    }
    let same = old.id == new.id
        && old.name == new.name
        && old.safe == new.safe
        && (old.min, old.max) == (new.min, new.max)
        && old.spawn == new.spawn
        && old.look == new.look
        && old.terrain == new.terrain
        && old.waters == new.waters
        && old.bridges == new.bridges
        && old.walls == new.walls
        && old.spawners == new.spawners
        && old.portals == new.portals
        && old.npcs == new.npcs
        && old.areas == new.areas
        && old.objects == new.objects
        && old.spots == new.spots
        && old.people == new.people;
    if !same {
        return false;
    }
    let objects = new.objects.iter().filter_map(|object| object.of);
    let spots = new.spots.iter().filter_map(|spot| spot.of);
    let homes = new.people.iter().filter_map(|p| p.home.as_ref()?.of);
    let used: HashSet<u32> = objects.chain(spots).chain(homes).collect();
    let (was, is) = others(old, new, Thing::eq);
    !was.iter().chain(&is).any(|thing| used.contains(&thing.n))
}

/// The pictures of the ground in one piece, for the picture of the map. What shows them keeps
/// those of its last picture, so that there are several to write into by turns: only what
/// was changed is written.
struct Sheets {
    of: Pictures,
    front: Flat,
    others: Vec<(Flat, Pictures)>,
    /// More of them are being made, before a brush needs them.
    copying: Option<Receiver<(Flat, Pictures)>>,
}

/// How many there are besides the front one when a brush is taken, and at most: threads that
/// build still hold those of some pictures before.
const SHEETS: usize = 3;
const MOST_SHEETS: usize = 6;

impl Sheets {
    fn new(of: Pictures, front: Flat) -> Self {
        Self {
            of,
            front,
            others: Vec::new(),
            copying: None,
        }
    }

    /// Nobody but this may have `front` any more, or it is copied. `heights`: whether where
    /// one walks is another as well.
    fn turn_to(&mut self, ground: &Pictures, heights: bool) {
        self.take_copies();
        let is_ready = |flat: &Flat, of: &Pictures| flat.is_free(of) && flat.is_own(of, heights);
        if is_ready(&self.front, &self.of) {
            ground.lay_into(&mut self.front, &self.of);
            self.of = ground.clone();
            return;
        }
        let ready = self.others.iter().position(|(flat, of)| is_ready(flat, of));
        let (mut flat, of) = match ready {
            Some(i) => self.others.swap_remove(i),
            None => (self.front.clone(), self.of.clone()),
        };
        ground.lay_into(&mut flat, &of);
        let front = std::mem::replace(&mut self.front, flat);
        let of = std::mem::replace(&mut self.of, ground.clone());
        // What was read is there anyway.
        if front.is_own(&of, false) {
            self.keep((front, of));
        }
        // One more before it is needed, made of one that somebody holds anyway.
        let is_free = |(flat, of): &(Flat, Pictures)| is_ready(flat, of);
        let is_short = !self.others.iter().any(is_free) && self.others.len() < MOST_SHEETS;
        if let Some((flat, of)) = self.others.last().filter(|_| is_short) {
            self.copy(flat.clone(), of.clone(), heights, 1);
        }
    }

    fn keep(&mut self, sheet: (Flat, Pictures)) {
        if self.others.len() == MOST_SHEETS {
            self.others.remove(0);
        }
        self.others.push(sheet);
    }

    fn take_copies(&mut self) {
        let Some(copying) = &self.copying else {
            return;
        };
        let mut copies = Vec::new();
        loop {
            match copying.try_recv() {
                Ok(copy) => copies.push(copy),
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => {
                    self.copying = None;
                    break;
                }
            }
        }
        for copy in copies {
            self.keep(copy);
        }
    }

    /// A brush was taken: soon they are written into. `heights`: also those where one walks.
    fn prepare(&mut self, heights: bool) {
        self.take_copies();
        let others = self.others.iter().map(|(flat, of)| (flat, of));
        let all = others.chain([(&self.front, &self.of)]);
        let own = all.filter(|(flat, of)| flat.is_own(of, heights)).count();
        if self.copying.is_some() || own >= SHEETS {
            return;
        }
        self.copy(self.front.clone(), self.of.clone(), heights, SHEETS);
    }

    fn copy(&mut self, flat: Flat, of: Pictures, heights: bool, count: usize) {
        if self.copying.is_some() {
            return;
        }
        let (give, take) = channel();
        std::thread::spawn(move || {
            for _ in 0..count {
                if give.send((flat.copied(heights), of.clone())).is_err() {
                    return;
                }
            }
        });
        self.copying = Some(take);
    }
}

/// The picture of a map that a thread is making.
struct Building {
    making: Making,
    /// What it is a picture of.
    of: Arc<MapFile>,
    ground: Pictures,
    ghost: Option<Thing>,
}

/// What the game would make of a map, which a thread works out.
struct Defining {
    /// For which state.
    of: Arc<MapFile>,
    ground: Pictures,
    ghost: Option<Thing>,
    made: Receiver<Option<Made>>,
}

/// The stage of a map that was not shown before. It takes a moment until it is there.
pub struct Coming(Defining);

pub struct Stage {
    /// The state that all of this is about.
    of: Arc<MapFile>,
    ground: Pictures,
    ghost: Option<Thing>,
    pub def: MapDef,
    pub people: Option<People>,
    pub blockers: Vec<Blocker>,
    /// Where the parts of a thing are among all that is placed.
    parts: HashMap<u32, (usize, usize)>,
    sheets: Sheets,
    /// Only the things, the ground and the look are those of now if not; the rest follows
    /// when it is worked out.
    exact: bool,
    /// Only the lists of what blocks still have to be made for that: nothing else follows
    /// from what was changed.
    nearly: bool,
    /// `def` is what the game makes of the map, or of an earlier state of it.
    sound: bool,
    defining: Option<Defining>,
    scenery: Option<Scenery>,
    /// All of the map, if the scenery is built only around the eye.
    afar: Option<Afar>,
    /// The map that this shows, and where its ground was changed since.
    afar_of: Arc<MapFile>,
    afar_ground: Vec<Area>,
    building: Option<Building>,
    /// All of the picture is to be made again.
    again: bool,
    /// The state that the picture shows.
    drawn: Arc<MapFile>,
    drawn_ground: Pictures,
    /// The map around whose things the grass grows, and where it has to grow again.
    grown: Arc<MapFile>,
    grass: Vec<Area>,
    /// The ground was changed under them.
    late_things: bool,
    pictures: usize,
    drawn_ghost: Option<Thing>,
    /// Shade, smoke, lanterns, trees and bushes are still those from before a change.
    unsettled: bool,
    /// A thread works out what they are now.
    settling: Option<Loading<Settled>>,
    /// The same for the objects of stories.
    late_objects: bool,
    /// Seconds that it was shown, as bits. The sea stands still while something else is
    /// shown: where boats float is worked out from moment to moment.
    sea: Arc<AtomicU64>,
    pub problem: Option<String>,
}

/// The first of all things that a ray meets.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Hit {
    pub thing: u32,
    pub distance: f32,
}

struct Made {
    def: MapDef,
    people: Option<People>,
    blockers: Vec<Blocker>,
    parts: HashMap<u32, (usize, usize)>,
    flat: Flat,
}

/// Works out on a thread what the game would make of a map. `ghost`: something that is only
/// held over it. `flat`: the ground of the map in one piece, if that is there.
fn define(store: &Store, doc: &Doc, ghost: Option<&Thing>, flat: Option<Flat>) -> Defining {
    // Where the portals lead is known only with all maps.
    let portals = doc.map.portals.iter().filter_map(|portal| {
        let target = &store.docs[store.by_key(&portal.map)?].map;
        Some(Portal {
            name: portal.name.clone(),
            center: portal.at,
            radius: portal.radius,
            target_map: target.id,
            target_pos: portal.to,
        })
    });
    let portals: Vec<Portal> = portals.collect();
    let (base, state, held) = (store.base.clone(), doc.state(), ghost.cloned());
    let (give, made) = channel();
    std::thread::spawn(move || {
        let mut map = (*state.map).clone();
        if let Some(ghost) = held {
            let n = map.next;
            map.next += 1;
            map.things.push(Thing { n, ..ghost });
        }
        let flat = flat.unwrap_or_else(|| state.ground.flat());
        let mut draft = Draft::new(map);
        draft.ways = state.ways.as_deref().cloned();
        (draft.terrain, draft.painted) = (flat.terrain.clone(), flat.painted.clone());
        let made = store::define(&base, draft).map(|(mut def, people)| {
            def.portal = portals;
            let things = &def.scene.things;
            let blockers = blockers(things, &state.map.walls, def.min, def.max);
            Made {
                parts: parts(things),
                blockers,
                def,
                people,
                flat,
            }
        });
        // Nobody waits for it any more if the map was changed meanwhile.
        let _ = give.send(made);
    });
    Defining {
        of: doc.map.clone(),
        ground: doc.ground.clone(),
        ghost: ghost.cloned(),
        made,
    }
}

impl Defining {
    fn is_of(&self, doc: &Doc, ghost: Option<&Thing>) -> bool {
        Arc::ptr_eq(&self.of, &doc.map)
            && self.ground.is(&doc.ground)
            && self.ghost.as_ref() == ghost
    }

    /// Some once, when it is there. `wait`: until then.
    fn done(&self, wait: bool) -> Option<Option<Made>> {
        if wait {
            return Some(self.made.recv().ok().flatten());
        }
        match self.made.try_recv() {
            Ok(made) => Some(made),
            Err(TryRecvError::Empty) => None,
            Err(TryRecvError::Disconnected) => Some(None),
        }
    }
}

impl Coming {
    pub fn new(store: &Store, doc: &Doc) -> Self {
        Self(define(store, doc, None, None))
    }

    pub fn is_of(&self, doc: &Doc) -> bool {
        self.0.is_of(doc, None)
    }

    /// The stage once, when it is there. `wait`: until then. Err: it still takes a moment.
    /// None in it: the game can make nothing of the map.
    pub fn done(&self, wait: bool) -> Result<Option<Stage>, ()> {
        let made = self.0.done(wait).ok_or(())?;
        Ok(made.map(|made| Stage::new(&self.0, made)))
    }
}

fn parts(things: &[Placed]) -> HashMap<u32, (usize, usize)> {
    let mut parts = HashMap::new();
    for (i, placed) in things.iter().enumerate() {
        parts.entry(placed.n).or_insert((i, i)).1 = i + 1;
    }
    parts
}

impl Stage {
    fn new(from: &Defining, made: Made) -> Self {
        let Made {
            def,
            people,
            blockers,
            parts,
            flat,
        } = made;
        Self {
            sheets: Sheets::new(from.ground.clone(), flat),
            nearly: false,
            sound: true,
            of: from.of.clone(),
            ground: from.ground.clone(),
            ghost: None,
            def,
            people,
            blockers,
            parts,
            exact: true,
            defining: None,
            scenery: None,
            afar: None,
            afar_of: from.of.clone(),
            afar_ground: Vec::new(),
            building: None,
            again: false,
            drawn: from.of.clone(),
            drawn_ground: from.ground.clone(),
            grown: from.of.clone(),
            grass: Vec::new(),
            late_things: false,
            pictures: 0,
            drawn_ghost: None,
            unsettled: false,
            settling: None,
            late_objects: false,
            sea: Arc::default(),
            problem: None,
        }
    }

    /// Goes on to the state that is worked on now. `ghost`: something that is only held
    /// over the map. `resting`: nothing is being dragged.
    ///
    /// What is seen follows at once. The rest is worked out by a thread as soon as
    /// something rests.
    pub fn follow(&mut self, store: &Store, doc: &Doc, ghost: Option<&Thing>, resting: bool) {
        self.follow_or_wait(store, doc, ghost, resting, false);
    }

    /// The same, and waits until all is that of now.
    pub fn follow_now(&mut self, store: &Store, doc: &Doc) {
        self.follow_or_wait(store, doc, None, true, false);
        self.follow_or_wait(store, doc, None, true, true);
    }

    fn follow_or_wait(
        &mut self,
        store: &Store,
        doc: &Doc,
        ghost: Option<&Thing>,
        resting: bool,
        wait: bool,
    ) {
        // What was begun for another state is of no use.
        self.defining.take_if(|d| !d.is_of(doc, ghost));
        let made = self.defining.as_ref().and_then(|d| d.done(wait));
        if let Some(made) = made {
            self.defining = None;
            self.take(store, doc, ghost, made);
        }
        let same = Arc::ptr_eq(&self.of, &doc.map)
            && self.ground.is(&doc.ground)
            && self.ghost.as_ref() == ghost;
        if same && self.exact || self.defining.is_some() {
            return;
        }
        if !same {
            let nearly =
                self.sound && (self.exact || self.nearly) && only_things(&self.of, &doc.map);
            let follows = timed("follow", || self.follow_things(store, doc, ghost));
            if follows {
                self.go_to(doc, ghost);
            }
            self.exact = false;
            self.nearly = follows && nearly;
        }
        if !resting {
            return;
        }
        if self.nearly {
            timed("blocks", || self.block());
            self.be_exact(store, doc);
        } else {
            let flat = self.sheets.of.is(&doc.ground);
            let flat = flat.then(|| self.sheets.front.clone());
            self.defining = Some(define(store, doc, ghost, flat));
        }
    }

    fn go_to(&mut self, doc: &Doc, ghost: Option<&Thing>) {
        self.of = doc.map.clone();
        self.ground = doc.ground.clone();
        self.ghost = ghost.cloned();
    }

    /// `made`: None if the game could make nothing of it. Then what was known stays.
    fn take(&mut self, store: &Store, doc: &Doc, ghost: Option<&Thing>, made: Option<Made>) {
        self.sound = made.is_some();
        if let Some(made) = made {
            self.def = made.def;
            self.people = made.people;
            self.blockers = made.blockers;
            self.parts = made.parts;
            if !self.sheets.of.is(&doc.ground) {
                self.sheets = Sheets::new(doc.ground.clone(), made.flat);
            }
        }
        self.go_to(doc, ghost);
        self.be_exact(store, doc);
    }

    fn be_exact(&mut self, store: &Store, doc: &Doc) {
        (self.exact, self.nearly) = (true, false);
        if !Arc::ptr_eq(&self.grown, &doc.map) {
            let beside = timed("beside", || beside(store, &self.grown, &doc.map));
            self.grass.extend(beside);
            self.grown = doc.map.clone();
        }
    }

    /// What blocks, in the lists that the game has of it.
    fn block(&mut self) {
        let hard = || self.blockers.iter().filter(|blocker| !blocker.soft);
        let soft = self.blockers.iter().filter(|blocker| blocker.soft);
        self.def.obstacle = hard().map(|b| b.obstacle.clone()).collect();
        let scene = Arc::make_mut(&mut self.def.scene);
        scene.hard_of = hard().map(|b| b.thing).collect();
        scene.soft = soft.map(|b| b.obstacle.clone()).collect();
    }

    /// A brush was taken. `heights`: one that shapes the ground.
    pub fn expect_brush(&mut self, heights: bool) {
        self.sheets.prepare(heights);
    }

    /// No brush is in hand. What is only there for the next one takes much room; but grass
    /// also gives way to a thing that is placed, for which one is enough.
    pub fn expect_no_brush(&mut self) {
        let sheets = &mut self.sheets;
        sheets.take_copies();
        if sheets.others.is_empty() {
            sheets.copy(sheets.front.clone(), sheets.of.clone(), false, 1);
        } else if sheets.others.len() > 1 {
            sheets.copying = None;
            let more = sheets.others.split_off(1);
            // That takes a moment.
            std::thread::spawn(move || drop(more));
        }
    }

    /// Places only the things that are others now: quick enough for every picture of a drag.
    /// False: more than that has changed.
    fn follow_things(&mut self, store: &Store, doc: &Doc, ghost: Option<&Thing>) -> bool {
        let map = &*doc.map;
        let work = Work::between(&self.of, map, doc.ground.is_painted());
        let changes = self.ground.changes(&doc.ground);
        if work.all || changes.all {
            return false;
        }
        if work.look {
            let scene = Arc::make_mut(&mut self.def.scene);
            scene.look.clone_from(&map.look);
        }
        if !self.sheets.of.is(&doc.ground) {
            // Given back first, so that they can be written into.
            let scene = Arc::make_mut(&mut self.def.scene);
            (self.def.terrain, scene.painted) = (None, None);
            timed("sheets", || {
                let heights = changes.heights.is_some();
                self.sheets.turn_to(&doc.ground, heights);
            });
            self.def.terrain.clone_from(&self.sheets.front.terrain);
            scene.painted.clone_from(&self.sheets.front.painted);
        }
        let shaped = area(changes.heights, &doc.ground);
        let same_walls = self.of.walls == map.walls;
        let same_ghost = self.ghost.as_ref() == ghost && self.of.next == map.next;
        if !work.things && same_walls && shaped.is_none() && same_ghost {
            return true;
        }
        let stands_there = |thing: &Thing| {
            let at = Vec2::from(thing.at);
            shaped.is_some_and(|(low, high)| {
                at.cmpge(low - STANDS).all() && at.cmple(high + STANDS).all()
            })
        };
        let of = self.of.clone();
        if self.ghost.is_some() {
            self.put(of.next, Vec::new());
        }
        let terrain = self.def.terrain.clone();
        let components = &store.base.components;
        let (old, mut new) = others(&of, map, Thing::eq);
        if shaped.is_some() {
            let known: HashSet<u32> = new.iter().map(|thing| thing.n).collect();
            let there = map.things.iter().filter(|t| stands_there(t));
            new.extend(there.filter(|t| !known.contains(&t.n)));
        }
        let is_in_place = same_walls
            && old.len() + new.len() < FEW
            && of.things.len() == map.things.len()
            && of.things.iter().zip(&map.things).all(|(a, b)| a.n == b.n);
        if is_in_place {
            for thing in new {
                self.put(thing.n, place(thing, components, terrain.as_deref()));
            }
        } else {
            let others: HashSet<u32> = new.iter().map(|thing| thing.n).collect();
            let mut things = Vec::with_capacity(self.def.scene.things.len() + 4);
            for thing in &map.things {
                if others.contains(&thing.n) {
                    things.extend(place(thing, components, terrain.as_deref()));
                } else {
                    things.extend_from_slice(self.placed(thing.n));
                }
            }
            self.blockers = blockers(&things, &map.walls, map.min, map.max);
            self.parts = parts(&things);
            Arc::make_mut(&mut self.def.scene).things = things;
        }
        if let Some(ghost) = ghost {
            let ghost = Thing {
                n: map.next,
                ..ghost.clone()
            };
            self.put(ghost.n, place(&ghost, components, terrain.as_deref()));
        }
        true
    }

    /// Another state of one thing. It comes after all others if it was not there.
    fn put(&mut self, n: u32, placed: Vec<Placed>) {
        let blocks = blockers(&placed, &[], self.of.min, self.of.max);
        let is_of = |blocker: &Blocker| blocker.thing == Some(n);
        // Walls come last.
        let first = self.blockers.iter().position(is_of).or_else(|| {
            let is_wall = |blocker: &Blocker| blocker.thing.is_none();
            self.blockers.iter().position(is_wall)
        });
        let first = first.unwrap_or(self.blockers.len());
        let count = self.blockers[first..]
            .iter()
            .take_while(|b| is_of(b))
            .count();
        let is_new = count == 0 && !blocks.is_empty();
        self.blockers.splice(first..first + count, blocks);
        let things = &mut Arc::make_mut(&mut self.def.scene).things;
        let end = (things.len(), things.len());
        let (from, to) = self.parts.get(&n).copied().unwrap_or(end);
        let (was, is) = (to - from, placed.len());
        things.splice(from..to, placed);
        if to == end.0 {
            // Nothing comes after it.
            self.parts.insert(n, (from, from + is));
        } else if was != is {
            self.parts = parts(things);
        }
        if is == 0 {
            self.parts.remove(&n);
        }
        if is_new && to != end.0 {
            // It did not block before: where it comes among the others is not known.
            self.blockers = blockers(&*things, &self.of.walls, self.of.min, self.of.max);
        }
    }

    /// Whether all of this is about this state, down to what blocks.
    pub fn is_exact(&self, doc: &Doc) -> bool {
        self.exact && Arc::ptr_eq(&self.of, &doc.map) && self.ground.is(&doc.ground)
    }

    /// Whether something is still being worked out that will change what is known of the map
    /// or its picture. `drawn`: whether there is to be a picture. `resting`: nothing is
    /// being dragged; what waits for that does not count otherwise.
    pub fn is_busy(&self, drawn: bool, resting: bool) -> bool {
        let defines = self.defining.is_some() || resting && !self.exact;
        let draws = self.building.is_some()
            || self.scenery.is_none()
            || self.settling.is_some()
            || self.scenery.as_ref().is_some_and(|s| s.missing() > 0)
            || self.afar.as_ref().is_some_and(Afar::is_busy)
            || resting && (self.unsettled || self.again || self.is_other());
        defines || drawn && self.problem.is_none() && draws
    }

    /// Whether so much has changed that the picture has to be made again.
    fn is_other(&self) -> bool {
        self.drawn_ground.changes(&self.ground).all
            || Work::between(&self.drawn, &self.of, self.ground.is_painted()).all
    }

    /// Makes all of the picture again. The one that is there is shown until then.
    pub fn forget(&mut self) {
        self.again = true;
        self.building = None;
        self.problem = None;
    }

    /// The same, and nothing of what is known of the map holds any more.
    pub fn outdated(&mut self) {
        self.forget();
        self.exact = false;
        self.defining = None;
    }

    /// Another picture of it is drawn after so many seconds. None: for a script, whose
    /// pictures are the same each time.
    pub fn pass(&self, seconds: Option<f32>) {
        let time = seconds.map_or(STILL, |seconds| {
            self.sea() + f64::from(seconds).clamp(0.0, LONGEST_FRAME)
        });
        self.sea.store(time.to_bits(), Ordering::Relaxed);
    }

    pub fn sea(&self) -> f64 {
        f64::from_bits(self.sea.load(Ordering::Relaxed))
    }

    fn sea_clock(&self) -> SeaClock {
        let sea = self.sea.clone();
        Arc::new(move || f64::from_bits(sea.load(Ordering::Relaxed)))
    }

    /// Whether the picture is being made.
    pub fn is_building(&self) -> bool {
        self.building.is_some()
    }

    /// How far that is.
    pub fn progress(&self) -> Option<Progress> {
        self.building.as_ref().map(|b| b.making.progress())
    }

    /// Goes on with a picture that is being made. True: it still is.
    pub fn go_on(&mut self, ctx: &Context, workshop: &mut Workshop) -> bool {
        let Some(building) = &mut self.building else {
            return false;
        };
        let made = timed("serve", || {
            workshop.serve(ctx, &mut building.making, BUILDING)
        });
        let Some(made) = made else {
            return true;
        };
        if let Some(building) = self.building.take() {
            self.drawn = building.of;
            self.drawn_ground = building.ground;
            self.drawn_ghost = building.ghost;
        }
        match made {
            Ok(scenery) => {
                self.scenery = Some(scenery);
                (self.unsettled, self.settling) = (false, None);
                (self.late_things, self.late_objects) = (false, false);
                self.afar_ground.clear();
                self.afar = None;
            }
            Err(error) => self.fail(format!("{error:#}")),
        }
        false
    }

    /// Brings the picture up to date. `resting`: nothing is being dragged, so that there is
    /// time for what follows from the changes.
    ///
    /// Nothing here takes long: what does is done by threads, which only ask for what goes
    /// to the graphics card.
    ///
    /// `afar`: all of a large map is looked at, from high above.
    pub fn show(&mut self, ctx: &Context, workshop: &mut Workshop, resting: bool, afar: bool) {
        let painted = self.ground.is_painted();
        if self.go_on(ctx, workshop) {
            let old = self.building.as_ref().is_some_and(|building| {
                building.ground.changes(&self.ground).all
                    || Work::between(&building.of, &self.of, painted).all
            });
            if !(old && resting && self.exact) {
                return;
            }
            // It would be thrown away as soon as it is there.
            self.building = None;
        }
        if self.problem.is_some() && self.scenery.is_none() {
            return;
        }
        if self.scenery.is_none() || self.again || self.is_other() {
            if resting && self.exact {
                if self.again {
                    // Files of models may be others too.
                    workshop.forget_models();
                }
                self.again = false;
                self.settling = None;
                self.grass.clear();
                self.building = Some(Building {
                    making: workshop.begin(self.def.clone(), self.sea_clock()),
                    of: self.of.clone(),
                    ground: self.ground.clone(),
                    ghost: self.ghost.clone(),
                });
            }
            return;
        }
        // Whatever the map is after some more pictures is built then at once: otherwise the
        // threads that build would run after it, and hold every state of it.
        let is_late = !afar && self.scenery.as_ref().is_some_and(Scenery::is_catching_up);
        if resting || !is_late {
            if let Err(error) = self.change(ctx, resting) {
                self.fail(error.to_string());
            }
        }
        if resting || afar {
            timed("afar", || self.show_afar(ctx));
        }
    }

    /// Lets the picture of the whole map follow.
    fn show_afar(&mut self, ctx: &Context) {
        if !self.scenery.as_ref().is_some_and(Scenery::is_streamed) {
            return;
        }
        let Some(afar) = &mut self.afar else {
            self.afar = Some(Afar::new(ctx.uploads(), &self.def));
            self.afar_of = self.of.clone();
            return;
        };
        afar.change(self.afar_ground.drain(..));
        if !Arc::ptr_eq(&self.afar_of, &self.of) {
            let (was, is) = others(&self.afar_of, &self.of, Thing::eq);
            afar.change(was.iter().chain(&is).map(|thing| around(thing.at, STANDS)));
            self.afar_of = self.of.clone();
        }
        afar.go_on(ctx.uploads(), &self.def);
    }

    pub fn afar(&self) -> Option<&Afar> {
        self.afar.as_ref()
    }

    /// Makes only that again which was changed.
    fn change(&mut self, ctx: &Context, resting: bool) -> Result<(), engine::ModelError> {
        let clock = self.sea_clock();
        // While a brush is at work the ground follows in one picture, and what grows and
        // stands on it in the next: both would take too long.
        self.pictures = self.pictures.wrapping_add(1);
        let is_turn = resting || self.pictures.is_multiple_of(2);
        let ground = if is_turn {
            self.ground.clone()
        } else {
            self.drawn_ground.clone()
        };
        let changes = self.drawn_ground.changes(&ground);
        let mut work = Work::between(&self.drawn, &self.of, self.ground.is_painted());
        let mut touched = Touched {
            heights: area(changes.heights, &ground),
            cover: area(changes.cover, &ground),
            grass: Vec::new(),
        };
        self.grass.extend(area(changes.grass, &ground));
        for (low, high) in touched.heights.into_iter().chain(touched.cover) {
            self.grass.push((low - WANDERS, high + WANDERS));
            self.afar_ground.push((low - WANDERS, high + WANDERS));
        }
        // What stands on the ground goes up and down with it.
        self.late_things |= touched.heights.is_some();
        self.late_objects |= work.objects || touched.heights.is_some();
        if resting || !is_turn {
            touched.grass.append(&mut self.grass);
            work.things |= std::mem::take(&mut self.late_things);
        }
        let Some(scenery) = &mut self.scenery else {
            return Ok(());
        };
        self.drawn = self.of.clone();
        self.drawn_ground = ground;
        let ghost = self.drawn_ghost != self.ghost;
        self.drawn_ghost.clone_from(&self.ghost);
        if work.look {
            scenery.set_look(&self.def.scene.look);
        }
        let mut changed = false;
        if touched != Touched::default() {
            timed("ground", || scenery.set_ground(ctx, &self.def, &touched))?;
            changed = true;
        }
        if work.things || ghost {
            timed("things", || scenery.set_things(ctx, &self.def))?;
            changed = true;
        }
        if self.late_objects && self.exact {
            timed("objects", || scenery.set_objects(ctx, &self.def))?;
            self.late_objects = false;
            changed = true;
        }
        if changed {
            // What a thread works out is about the state before.
            self.settling = None;
            self.unsettled = true;
        }
        if let Some(settling) = &self.settling {
            let settled = timed("serve", || settling.serve(ctx, Some(SETTLING)));
            match settled {
                None => {}
                Some(Ok(settled)) => {
                    timed("settled", || scenery.settled(settled));
                    self.settling = None;
                }
                Some(Err(error)) => {
                    self.settling = None;
                    return Err(engine::ModelError::InvalidMesh(format!("{error:#}")));
                }
            }
        } else if self.unsettled && resting && self.exact {
            let settling = scenery.settling(&self.def, Some(clock));
            self.settling = Some(settling.begin());
            self.unsettled = false;
        }
        Ok(())
    }

    fn fail(&mut self, problem: String) {
        (self.scenery, self.building, self.settling) = (None, None, None);
        self.problem = Some(problem);
    }

    /// The picture. The first one is shown while it is being made, as far as it is.
    pub fn scenery(&self) -> Option<&Scenery> {
        let begun = || self.building.as_ref()?.making.so_far();
        self.scenery.as_ref().or_else(begun)
    }

    /// The same once all things stand in it.
    fn standing(&self) -> Option<&Scenery> {
        self.scenery().filter(|scenery| !scenery.is_bare())
    }

    #[cfg(test)]
    pub fn parts_in_order(&self) -> std::collections::BTreeMap<u32, (usize, usize)> {
        self.parts.clone().into_iter().collect()
    }

    pub fn placed(&self, n: u32) -> &[Placed] {
        let (from, to) = self.parts.get(&n).copied().unwrap_or_default();
        &self.def.scene.things[from..to]
    }

    pub fn height(&self, x: f32, z: f32) -> f32 {
        self.ground.height_at(x, z)
    }

    pub fn on(&self, at: [f32; 2]) -> Vec3 {
        Vec3::new(at[0], self.height(at[0], at[1]), at[1])
    }

    /// Where the mouse points to on the ground.
    pub fn ground_under(&self, ray: &Ray) -> Option<Vec3> {
        let far = raycast::ground(ray, FAR, |x, z| self.height(x, z));
        far.map(|far| ray.at(far)).filter(|at| at.is_finite())
    }

    /// The thing under the mouse, if no ground is before it.
    pub fn hit(&self, ray: &Ray) -> Option<Hit> {
        let first = match self.standing() {
            Some(scenery) => {
                let built = scenery.first_on(ray);
                let farther = scenery.is_streamed().then(|| {
                    let is_built = |at: [f32; 2]| scenery.is_built(at.into());
                    self.first_block(ray, is_built)
                });
                let all = built.into_iter().chain(farther.flatten());
                all.min_by(|a, b| a.1.total_cmp(&b.1))
            }
            None => self.first_block(ray, |_| false),
        };
        let (thing, distance) = first?;
        let ghost = self.ghost.as_ref().map(|_| self.of.next);
        // A flat stone in the ground is still that stone.
        let ground = raycast::ground(ray, FAR, |x, z| self.height(x, z) - 0.25);
        let before = ground.is_none_or(|ground| distance <= ground);
        (before && Some(thing) != ghost).then_some(Hit { thing, distance })
    }

    /// Without a picture: what blocks, and a small ball where something stands. `is_built`:
    /// whether there is one of what stands at a place.
    fn first_block(&self, ray: &Ray, is_built: impl Fn([f32; 2]) -> bool) -> Option<(u32, f32)> {
        let solid = self.blockers.iter().filter_map(|blocker| {
            let far = raycast::obstacle(ray, &blocker.obstacle)?;
            let (Obstacle::Box { center, .. } | Obstacle::Cylinder { center, .. }) =
                &blocker.obstacle;
            (!is_built(*center)).then_some((blocker.thing?, far))
        });
        let small = self.def.scene.things.iter().filter_map(|thing| {
            let far = ray.intersect_sphere(Vec3::from(thing.at), 0.5)?;
            let [x, _, z] = thing.at;
            (!is_built([x, z])).then_some((thing.n, far))
        });
        solid.chain(small).min_by(|a, b| a.1.total_cmp(&b.1))
    }

    /// The smallest box around a thing on the map.
    pub fn bounds(&self, n: u32) -> Option<(Vec3, Vec3)> {
        let mut points: Vec<Vec3> = Vec::new();
        if let Some(scenery) = self.standing() {
            for (place, low, high) in scenery.boxes(n) {
                points.extend(corners(low, high).map(|at| place.transform_point3(at)));
            }
        }
        if points.is_empty() {
            for placed in self.placed(n) {
                let at = Vec3::from(placed.at);
                points.extend([at - Vec3::splat(0.6), at + Vec3::splat(0.6)]);
            }
        }
        let low = points.iter().copied().reduce(Vec3::min)?;
        let high = points.iter().copied().reduce(Vec3::max)?;
        Some((low, high))
    }

    /// The middles of all things and the balls around them, for a frame that is drawn.
    pub fn balls(&self) -> Vec<(u32, Vec3, f32)> {
        let standing = self.standing();
        let mut balls = standing.map_or_else(Vec::new, Scenery::balls);
        let is_built = |thing: &Placed| {
            let at = Vec2::new(thing.at[0], thing.at[2]);
            standing.is_some_and(|scenery| scenery.is_built(at))
        };
        let others = self.def.scene.things.iter().filter(|t| !is_built(t));
        balls.extend(others.map(|t| (t.n, Vec3::from(t.at), 0.5)));
        balls
    }
}

pub fn corners(low: Vec3, high: Vec3) -> impl Iterator<Item = Vec3> {
    let pick = |on: bool, low: f32, high: f32| if on { high } else { low };
    (0..8).map(move |i| {
        Vec3::new(
            pick(i & 1 != 0, low.x, high.x),
            pick(i & 2 != 0, low.y, high.y),
            pick(i & 4 != 0, low.z, high.z),
        )
    })
}

#[cfg(test)]
mod tests {
    use ids::{AssetId, MapId};

    use super::*;

    #[test]
    fn only_what_changed_is_made_again() {
        let old = MapFile::new(MapId(9), "yard", "Yard", 40.0);
        let work = |change: &dyn Fn(&mut MapFile)| {
            let mut new = old.clone();
            change(&mut new);
            Work::between(&old, &new, true)
        };
        let nothing = Work::default();
        assert_eq!(work(&|_| {}), nothing);
        assert_eq!(work(&|map| map.name.push('s')), nothing);
        assert_eq!(work(&|map| map.spawn.at = [3.0, 0.0]), nothing);
        let look = Work {
            look: true,
            ..nothing
        };
        assert_eq!(work(&|map| map.look.haze = 2.0), look);
        let all = Work { all: true, ..look };
        assert_eq!(work(&|map| map.look.seed += 1), all);
        // Without a painted ground there are paths to the portals.
        let mut moved = old.clone();
        moved.spawn.at = [3.0, 0.0];
        assert!(Work::between(&old, &moved, false).all);
        let things = Work {
            things: true,
            ..nothing
        };
        let crates = AssetId::new_random();
        assert_eq!(
            work(&|map| map.things.push(Thing::new(1, crates, "crate", [1.0; 2]))),
            things
        );
    }
}
