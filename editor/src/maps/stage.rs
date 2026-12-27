//! A map as it is shown: what the game would make of it, and its picture. It follows the
//! changes, and does as little for each as it can.

use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{channel, Receiver, TryRecvError};
use std::sync::Arc;
use std::time::Duration;

use assets::laps::timed;
use assets::{Loading, Progress};
use engine::{Context, Ray, Vec2, Vec3};
use gamedata::map::file::{MapFile, Thing};
use gamedata::map::pictures::{Cells, Pictures};
use gamedata::map::place::{blockers, place, Blocker, Placed};
use gamedata::{MapDef, Obstacle, People, Portal};
use scenery::raycast;
use scenery::scene::{Making, Scenery, SeaClock, Settled, Touched, Workshop};

use super::doc::Doc;
use super::store::Store;

/// How long the window works in one frame for a thread that makes a picture, and for one
/// that works out what follows from a change.
const BUILDING: Duration = Duration::from_millis(6);
const SETTLING: Duration = Duration::from_millis(1);

/// The hour at sea in pictures of scripts, and how far it goes on in one frame at most.
const STILL: f64 = 12.0;
const LONGEST_FRAME: f64 = 0.1;

/// How far a ray is followed over the ground.
const FAR: f32 = 1500.0;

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
    if old.things != new.things {
        let mut add = |list: &[Thing], others: &[Thing]| {
            let others: HashMap<u32, &Thing> = others.iter().map(|t| (t.n, t)).collect();
            let same = |t: &Thing| others.get(&t.n).is_some_and(|other| other.stands_like(t));
            let changed = list.iter().filter(|t| !same(t));
            for placed in changed.flat_map(|thing| place(thing, components, None)) {
                areas.extend(placed.bare().map(|obstacle| match obstacle {
                    Obstacle::Box {
                        center,
                        half_extents: [x, z],
                        ..
                    } => around(center, x.hypot(z)),
                    Obstacle::Cylinder { center, radius, .. } => around(center, radius),
                }));
            }
        };
        add(&old.things, &new.things);
        add(&new.things, &old.things);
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
    /// Only the things, the ground and the look are those of now if not; the rest follows
    /// when it is worked out.
    exact: bool,
    defining: Option<Defining>,
    scenery: Option<Scenery>,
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

type Made = (
    MapDef,
    Option<People>,
    Vec<Blocker>,
    HashMap<u32, (usize, usize)>,
);

/// Works out on a thread what the game would make of a map. `ghost`: something that is only
/// held over it.
fn define(store: &Store, doc: &Doc, ghost: Option<&Thing>) -> Defining {
    let mut map = (*doc.map).clone();
    if let Some(ghost) = ghost {
        let n = map.next;
        map.next += 1;
        map.things.push(Thing { n, ..ghost.clone() });
    }
    // Where the portals lead is known only with all maps.
    let portals = map.portals.iter().filter_map(|portal| {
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
    let alone = store.alone(doc, &map);
    let (give, made) = channel();
    std::thread::spawn(move || {
        let made = alone.define().map(|(mut def, people)| {
            def.portal = portals;
            let things = &def.scene.things;
            let blockers = blockers(things, &map.walls, map.min, map.max);
            let parts = parts(things);
            (def, people, blockers, parts)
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
        Self(define(store, doc, None))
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
    fn new(from: &Defining, (def, people, blockers, parts): Made) -> Self {
        Self {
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
        if !same && self.follow_things(store, doc, ghost) {
            self.go_to(doc, ghost);
            self.exact = false;
        }
        if resting {
            self.defining = Some(define(store, doc, ghost));
        }
    }

    fn go_to(&mut self, doc: &Doc, ghost: Option<&Thing>) {
        self.of = doc.map.clone();
        self.ground = doc.ground.clone();
        self.ghost = ghost.cloned();
    }

    /// `made`: None if the game could make nothing of it. Then what was known stays.
    fn take(&mut self, store: &Store, doc: &Doc, ghost: Option<&Thing>, made: Option<Made>) {
        if let Some((def, people, blockers, parts)) = made {
            self.def = def;
            self.people = people;
            self.blockers = blockers;
            self.parts = parts;
        }
        self.go_to(doc, ghost);
        self.exact = true;
        if !Arc::ptr_eq(&self.grown, &doc.map) {
            let beside = timed("beside", || beside(store, &self.grown, &doc.map));
            self.grass.extend(beside);
            self.grown = doc.map.clone();
        }
    }

    /// Places only the things that are others now: quick enough for every picture of a drag.
    /// False: more than that has changed.
    fn follow_things(&mut self, store: &Store, doc: &Doc, ghost: Option<&Thing>) -> bool {
        let map = &*doc.map;
        let work = Work::between(&self.of, map, doc.ground.painted.is_some());
        let changes = self.ground.changes(&doc.ground);
        if work.all || changes.all {
            return false;
        }
        if work.look {
            let scene = Arc::make_mut(&mut self.def.scene);
            scene.look.clone_from(&map.look);
        }
        if !changes.is_empty() {
            self.def.terrain.clone_from(&doc.ground.terrain);
            Arc::make_mut(&mut self.def.scene)
                .painted
                .clone_from(&doc.ground.painted);
        }
        let shaped = area(changes.heights, &doc.ground);
        let same_walls = self.of.walls == map.walls;
        if !work.things && same_walls && shaped.is_none() && self.ghost.as_ref() == ghost {
            return true;
        }
        let stands_there = |thing: &Thing| {
            let at = Vec2::from(thing.at);
            shaped.is_some_and(|(low, high)| {
                at.cmpge(low - STANDS).all() && at.cmple(high + STANDS).all()
            })
        };
        let terrain = self.def.terrain.clone();
        let components = &store.base.components;
        let before: HashMap<u32, &Thing> = self.of.things.iter().map(|t| (t.n, t)).collect();
        let mut things = Vec::with_capacity(self.def.scene.things.len() + 4);
        for thing in &map.things {
            if before.get(&thing.n) == Some(&thing) && !stands_there(thing) {
                things.extend_from_slice(self.placed(thing.n));
            } else {
                things.extend(place(thing, components, terrain.as_deref()));
            }
        }
        if let Some(ghost) = ghost {
            let ghost = Thing {
                n: map.next,
                ..ghost.clone()
            };
            things.extend(place(&ghost, components, terrain.as_deref()));
        }
        self.blockers = blockers(&things, &map.walls, map.min, map.max);
        self.parts = parts(&things);
        Arc::make_mut(&mut self.def.scene).things = things;
        true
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
            || resting && (self.unsettled || self.again || self.is_other());
        defines || drawn && self.problem.is_none() && draws
    }

    /// Whether so much has changed that the picture has to be made again.
    fn is_other(&self) -> bool {
        self.drawn_ground.changes(&self.ground).all
            || Work::between(&self.drawn, &self.of, self.ground.painted.is_some()).all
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
    pub fn show(&mut self, ctx: &Context, workshop: &mut Workshop, resting: bool) {
        let painted = self.ground.painted.is_some();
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
        if let Err(error) = self.change(ctx, resting) {
            self.fail(error.to_string());
        }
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
        let mut work = Work::between(&self.drawn, &self.of, self.ground.painted.is_some());
        let mut touched = Touched {
            heights: area(changes.heights, &ground),
            cover: area(changes.cover, &ground),
            grass: Vec::new(),
        };
        self.grass.extend(area(changes.grass, &ground));
        for (low, high) in touched.heights.into_iter().chain(touched.cover) {
            self.grass.push((low - WANDERS, high + WANDERS));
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
        self.scenery()
            .filter(|scenery| !scenery.things().is_empty())
    }

    pub fn placed(&self, n: u32) -> &[Placed] {
        let (from, to) = self.parts.get(&n).copied().unwrap_or_default();
        &self.def.scene.things[from..to]
    }

    pub fn height(&self, x: f32, z: f32) -> f32 {
        gamedata::map::place::ground(self.def.terrain.as_deref(), [x, z])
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
            Some(scenery) => scenery.things().first_on(ray),
            None => self.first_block(ray),
        };
        let (thing, distance) = first?;
        let ghost = self.ghost.as_ref().map(|_| self.of.next);
        // A flat stone in the ground is still that stone.
        let ground = raycast::ground(ray, FAR, |x, z| self.height(x, z) - 0.25);
        let before = ground.is_none_or(|ground| distance <= ground);
        (before && Some(thing) != ghost).then_some(Hit { thing, distance })
    }

    /// Without a picture: what blocks, and a small ball where something stands.
    fn first_block(&self, ray: &Ray) -> Option<(u32, f32)> {
        let solid = self.blockers.iter().filter_map(|blocker| {
            let far = raycast::obstacle(ray, &blocker.obstacle)?;
            Some((blocker.thing?, far))
        });
        let small = self.def.scene.things.iter().filter_map(|thing| {
            let far = ray.intersect_sphere(Vec3::from(thing.at), 0.5)?;
            Some((thing.n, far))
        });
        solid.chain(small).min_by(|a, b| a.1.total_cmp(&b.1))
    }

    /// The smallest box around a thing on the map.
    pub fn bounds(&self, n: u32) -> Option<(Vec3, Vec3)> {
        let mut points: Vec<Vec3> = Vec::new();
        if let Some(scenery) = self.standing() {
            for (place, low, high) in scenery.things().boxes(n) {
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
        match self.standing() {
            Some(scenery) => scenery.things().balls().collect(),
            None => {
                let things = self.def.scene.things.iter();
                things.map(|t| (t.n, Vec3::from(t.at), 0.5)).collect()
            }
        }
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
