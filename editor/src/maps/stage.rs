//! A map as it is shown: what the game would make of it, and its picture. It follows the
//! changes, and does as little for each as it can.

use std::collections::HashMap;
use std::sync::Arc;

use engine::{Context, Ray, Vec2, Vec3};
use gamedata::map::file::{MapFile, Thing};
use gamedata::map::pictures::{Cells, Pictures};
use gamedata::map::place::{blockers, place, Blocker, Placed};
use gamedata::{MapDef, Obstacle, People, Portal};
use scenery::raycast;
use scenery::scene::{Scenery, Touched, Workshop};

use super::doc::Doc;
use super::store::Store;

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
    scenery: Option<Scenery>,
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
    /// Shade, smoke and lanterns are still those from before a change.
    unsettled: bool,
    /// The same for the objects of stories.
    late_objects: bool,
    /// Only the things are those of now, as something is being dragged.
    rough: bool,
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

fn make(store: &Store, doc: &Doc, ghost: Option<&Thing>) -> Option<Made> {
    let mut with_ghost;
    let map = match ghost {
        Some(ghost) => {
            with_ghost = (*doc.map).clone();
            let ghost = Thing {
                n: with_ghost.next,
                ..ghost.clone()
            };
            with_ghost.next += 1;
            with_ghost.things.push(ghost);
            &with_ghost
        }
        None => &*doc.map,
    };
    let (mut def, people) = store.define(doc, map)?;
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
    def.portal = portals.collect();
    let things = &def.scene.things;
    let blockers = blockers(things, &map.walls, map.min, map.max);
    let parts = parts(things);
    Some((def, people, blockers, parts))
}

fn parts(things: &[Placed]) -> HashMap<u32, (usize, usize)> {
    let mut parts = HashMap::new();
    for (i, placed) in things.iter().enumerate() {
        parts.entry(placed.n).or_insert((i, i)).1 = i + 1;
    }
    parts
}

impl Stage {
    pub fn new(store: &Store, doc: &Doc) -> Option<Self> {
        let (def, people, blockers, parts) = make(store, doc, None)?;
        Some(Self {
            of: doc.map.clone(),
            ground: doc.ground.clone(),
            ghost: None,
            def,
            people,
            blockers,
            parts,
            scenery: None,
            drawn: doc.map.clone(),
            drawn_ground: doc.ground.clone(),
            grown: doc.map.clone(),
            grass: Vec::new(),
            late_things: false,
            pictures: 0,
            drawn_ghost: None,
            unsettled: false,
            late_objects: false,
            rough: false,
            problem: None,
        })
    }

    /// Goes on to the state that is worked on now. `ghost`: something that is only held
    /// over the map. `resting`: nothing is being dragged.
    pub fn follow(&mut self, store: &Store, doc: &Doc, ghost: Option<&Thing>, resting: bool) {
        let same = Arc::ptr_eq(&self.of, &doc.map)
            && self.ground.is(&doc.ground)
            && self.ghost.as_ref() == ghost;
        if same && !(self.rough && resting) {
            return;
        }
        self.rough = !resting && self.follow_things(store, doc, ghost);
        if self.rough {
            self.of = doc.map.clone();
            self.ground = doc.ground.clone();
            self.ghost = ghost.cloned();
            return;
        }
        if resting && !Arc::ptr_eq(&self.grown, &doc.map) {
            self.grass.extend(beside(store, &self.grown, &doc.map));
            self.grown = doc.map.clone();
        }
        if let Some((def, people, blockers, parts)) = make(store, doc, ghost) {
            self.def = def;
            self.people = people;
            self.blockers = blockers;
            self.parts = parts;
        }
        self.of = doc.map.clone();
        self.ground = doc.ground.clone();
        self.ghost = ghost.cloned();
    }

    /// Places only the things that are others now: quick enough for every picture of a drag.
    /// False: more than that has changed.
    fn follow_things(&mut self, store: &Store, doc: &Doc, ghost: Option<&Thing>) -> bool {
        let map = &*doc.map;
        let work = Work::between(&self.of, map, doc.ground.painted.is_some());
        let changes = self.ground.changes(&doc.ground);
        if work.all || changes.all || work.look || self.of.walls != map.walls {
            return false;
        }
        if !changes.is_empty() {
            self.def.terrain.clone_from(&doc.ground.terrain);
            Arc::make_mut(&mut self.def.scene)
                .painted
                .clone_from(&doc.ground.painted);
        }
        let shaped = area(changes.heights, &doc.ground);
        if !work.things && shaped.is_none() && self.ghost.as_ref() == ghost {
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

    /// All has to be read and made, which takes seconds.
    pub fn is_bare(&self) -> bool {
        self.scenery.is_none() && self.problem.is_none()
    }

    /// The picture will be made again, which takes a moment.
    pub fn will_build(&self, resting: bool) -> bool {
        self.problem.is_none() && (self.scenery.is_none() || resting && self.is_other())
    }

    /// Whether so much has changed that the picture has to be made again.
    fn is_other(&self) -> bool {
        self.drawn_ground.changes(&self.ground).all
            || Work::between(&self.drawn, &self.of, self.ground.painted.is_some()).all
    }

    /// Makes all of the picture again the next time.
    pub fn forget(&mut self) {
        self.scenery = None;
        self.problem = None;
    }

    /// Brings the picture up to date. `resting`: nothing is being dragged, so that there is
    /// time for what follows from the changes.
    pub fn show(&mut self, ctx: &Context, workshop: &Workshop, resting: bool) {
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
        work.all |= changes.all;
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
        work.objects |= touched.heights.is_some();
        if resting || !is_turn {
            touched.grass.append(&mut self.grass);
            work.things |= std::mem::take(&mut self.late_things);
        }
        let made = match &mut self.scenery {
            None if self.problem.is_some() => return,
            Some(scenery) if !(work.all && resting) => {
                let ghost = self.drawn_ghost != self.ghost;
                let mut change = || {
                    if work.look {
                        scenery.set_look(&self.def.scene.look);
                    }
                    if touched != Touched::default() && !work.all {
                        self.unsettled |= touched.heights.is_some()
                            || touched.cover.is_some()
                            || !touched.grass.is_empty();
                        scenery.set_ground(ctx, &self.def, &touched)?;
                    }
                    if work.things || ghost {
                        scenery.set_things(ctx, &self.def)?;
                        self.unsettled = true;
                    }
                    self.late_objects |= work.objects;
                    if self.late_objects && !self.rough {
                        scenery.set_objects(ctx, &self.def)?;
                        self.late_objects = false;
                        self.unsettled = true;
                    }
                    if self.unsettled && resting {
                        scenery.settle(ctx, &self.def)?;
                        self.unsettled = false;
                    }
                    Ok(())
                };
                let changed = change();
                if work.all {
                    // The rest waits for the end of the change.
                    self.drawn_ghost.clone_from(&self.ghost);
                    if let Err(error) = changed {
                        self.fail(error);
                    }
                    return;
                }
                changed
            }
            _ => workshop.build(ctx, &self.def).map(|made| {
                self.scenery = Some(made);
                self.unsettled = false;
                self.grass.clear();
            }),
        };
        self.drawn = self.of.clone();
        self.drawn_ground = ground;
        self.drawn_ghost.clone_from(&self.ghost);
        if let Err(error) = made {
            self.fail(error);
        }
    }

    fn fail(&mut self, error: engine::ModelError) {
        self.scenery = None;
        self.problem = Some(error.to_string());
    }

    pub fn scenery(&self) -> Option<&Scenery> {
        self.scenery.as_ref()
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
        let first = match &self.scenery {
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
        if let Some(scenery) = &self.scenery {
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
        match &self.scenery {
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
