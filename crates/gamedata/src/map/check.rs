//! The checks of a map that need no other file than those of the maps. What the core would
//! refuse is an error; what only looks wrong is a warning.

use super::component::{is_asset, Components, Solid};
use super::file::{MapFile, Thing, Water};
use super::problem::{At, Report};
use super::resolve::{inside, is_near};
use crate::{MapDef, Obstacle, Registry};

/// What is wrong with a thing alone.
pub(super) fn thing(thing: &Thing, components: &Components) -> Option<String> {
    if components.get(thing.is).is_none() {
        return Some(ids::asset::missing("component", thing.is, &thing.name));
    }
    if !is_near(&[thing.at[0], thing.at[1], thing.yaw, thing.lift, thing.slope]) {
        return Some("it stands nowhere".into());
    }
    let factor = |v: f32| (0.01..=100.0).contains(&v);
    if !factor(thing.scale) || !factor(thing.stretch) {
        return Some("scale and stretch must be 0.01 to 100".into());
    }
    let set = &thing.set;
    if set.model.as_deref().is_some_and(|m| !is_asset(m)) {
        return Some("the model must be a path under assets like models/well.glb".into());
    }
    if !set.solid.iter().flatten().all(Solid::is_valid) {
        return Some("a solid needs a place and a size above 0".into());
    }
    if !set.sway.iter().flatten().all(|v| (0.0..=100.0).contains(v)) {
        return Some("sway must be three numbers from 0 on".into());
    }
    None
}

fn size(v: f32) -> bool {
    v.is_finite() && v > 0.0
}

/// All but the entries that [`super::resolve`] looks at itself.
pub(super) fn map(file: &MapFile, map: &MapDef, report: &mut Report) {
    let mut whole = |reason: &str| report.add(At::Map, "", reason);
    if file.name.trim().is_empty() {
        whole("it has no name");
    }
    let corners = [file.min, file.max].concat();
    if !is_near(&corners) || (0..2).any(|i| file.min[i] >= file.max[i]) {
        whole("min must be below max");
        // Everything else would be wrong as well.
        return;
    }
    let radius = file.spawn.radius;
    if !inside(file, file.spawn.at) || !radius.is_finite() || radius < 0.0 {
        whole("the spawn must be inside the map");
    }
    if let Some(problem) = file.look.problem() {
        whole(&format!("look: {problem}"));
    }
    if let Some(terrain) = &map.terrain {
        let (low, high) = terrain.heights().bounds();
        if (0..2).any(|i| low[i] > file.min[i] || high[i] < file.max[i]) {
            whole("the height picture must cover the whole map");
        }
    }
    // What characters have to get to must not lie on ground that is too steep or under
    // water.
    let on_ground = |[x, z]: [f32; 2]| {
        let terrain = map.terrain.as_ref();
        terrain.is_none_or(|t| t.is_walkable(x, z))
    };
    const NO_GROUND: &str = "it is on ground that is too steep or too deep under water";
    if !on_ground(file.spawn.at) {
        whole("the spawn is on ground that is too steep or too deep under water");
    }
    for (i, wall) in file.walls.iter().enumerate() {
        if !wall.is_valid() || !inside(file, wall.center()) {
            let entry = format!("wall number {}", i + 1);
            let reason = "needs a size above 0 and its middle inside the map";
            report.add(At::Wall(i), entry, reason);
        }
    }
    for (i, spawner) in file.spawners.iter().enumerate() {
        let entry = || format!("spawner number {} ({})", i + 1, spawner.monster);
        let mut add = |reason: &str| report.add(At::Spawner(i), entry(), reason);
        if file.safe {
            add("a safe map cannot have monster spawners");
        }
        if !inside(file, spawner.at) || !size(spawner.radius) || spawner.count == 0 {
            add("needs a place inside the map, a radius and a count above 0");
        } else if !on_ground(spawner.at) {
            add(NO_GROUND);
        } else if map.is_safe_at(spawner.at[0], spawner.at[1]) && !file.safe {
            add("it is in a safe area");
        }
    }
    for (i, npc) in file.npcs.iter().enumerate() {
        let entry = || format!("npc number {} ({})", i + 1, npc.npc);
        if !inside(file, npc.at) || !npc.yaw.is_finite() {
            report.add(At::Npc(i), entry(), "it is outside the map");
        } else if !on_ground(npc.at) {
            report.add(At::Npc(i), entry(), NO_GROUND);
        }
    }
    for area in &file.areas {
        if area.name.trim().is_empty() || !area.shape.is_valid(|at| inside(file, at)) {
            let reason =
                "needs a name, and a circle, or a polygon of at least 3 points, inside the map";
            report.add(At::Area(area.id), format!("area {}", area.key), reason);
        }
    }
    for object in &map.object {
        let entry = || format!("object {}", object.key);
        let model = object.model.as_deref();
        let is_named = !object.name.trim().is_empty() && model.is_none_or(is_asset);
        if !is_named || !inside(file, object.position) || !object.yaw_degrees.is_finite() {
            let reason = "needs a name, a place inside the map, and no broken path of a model";
            report.add(At::Object(object.id), entry(), reason);
        } else if !on_ground(object.position) {
            report.add(At::Object(object.id), entry(), NO_GROUND);
        }
    }
    for (i, water) in file.waters.iter().enumerate() {
        let sound = match water {
            Water::Stream { line, width, depth } => {
                line.len() > 1
                    && is_near(line.as_flattened())
                    && size(*width)
                    && (0.0..=100.0).contains(depth)
            }
            Water::Pond { at, half, level } => {
                is_near(at) && is_near(&[*level]) && half.iter().all(|v| size(*v))
            }
        };
        if !sound {
            let entry = format!("water number {}", i + 1);
            let reason = "a stream needs a line, a width and a depth, a pond a place and a size";
            report.add(At::Water(i), entry, reason);
        }
    }
    for (i, bridge) in file.bridges.iter().enumerate() {
        let sound = is_near(&[bridge.min, bridge.max].concat())
            && (0..2).all(|i| bridge.min[i] < bridge.max[i]);
        if !sound {
            let entry = format!("bridge number {}", i + 1);
            report.add(At::Bridge(i), entry, "min must be below max");
        }
    }
    overlaps(file, map, report);
}

/// Where portals lead, which needs the other maps.
pub(super) fn portals(file: &MapFile, maps: &Registry<MapDef>, report: &mut Report) {
    for (i, portal) in file.portals.iter().enumerate() {
        // Reported already.
        let Some(target) = maps.by_key(&portal.map) else {
            continue;
        };
        let here = maps.by_key(&file.key);
        let on_ground = |map: Option<&MapDef>, [x, z]: [f32; 2]| {
            let terrain = map.and_then(|m| m.terrain.as_ref());
            terrain.is_none_or(|t| t.is_walkable(x, z))
        };
        let to = portal.to;
        let arrives = (0..2).all(|i| to[i] > target.min[i] && to[i] < target.max[i]);
        let mut add = |reason: String| {
            report.add(At::Portal(i), format!("portal {:?}", portal.name), reason);
        };
        if portal.name.trim().is_empty() || !size(portal.radius) || !inside(file, portal.at) {
            add("needs a name, a radius and a place inside the map".into());
        } else if portal.map == file.key {
            add("it leads to its own map".into());
        } else if !arrives {
            add(format!("it arrives outside of {}", target.key));
        } else if !on_ground(here, portal.at) {
            add("it is on ground that is too steep or too deep under water".into());
        } else if !on_ground(Some(target), to) {
            let key = &target.key;
            add(format!(
                "in {key} it arrives on ground that is too steep or too deep under water"
            ));
        }
        // Arriving must not put the character straight into a portal back.
        let far = |c: [f32; 2]| ((c[0] - to[0]).powi(2) + (c[1] - to[1]).powi(2)).sqrt();
        if target.portal.iter().any(|b| far(b.center) < b.radius + 2.0) {
            add(format!("it arrives inside a portal of {}", target.key));
        }
    }
}

/// Things this deep in each other, in metres, are worth a look.
const DEEP: f32 = 0.35;

/// Things that stand in each other without belonging together: probably a mistake.
fn overlaps(file: &MapFile, map: &MapDef, report: &mut Report) {
    let owners = &map.scene.hard_of;
    let solids: Vec<(u32, Outline)> = map
        .obstacle
        .iter()
        .zip(owners)
        .filter_map(|(obstacle, owner)| Some(((*owner)?, Outline::of(obstacle))))
        .collect();
    let outermost = |group| file.groups_around(group).last().copied();
    let groups: std::collections::HashMap<u32, Option<u32>> = file
        .things
        .iter()
        .map(|t| (t.n, outermost(t.group)))
        .collect();
    let group = |n: &u32| groups.get(n).copied().flatten();
    let mut known = std::collections::BTreeSet::new();
    // Only those that share a square of the ground: a large map has tens of thousands.
    const SQUARE: f32 = 8.0;
    let mut squares = std::collections::HashMap::<[i32; 2], Vec<usize>>::new();
    for (i, (_, outline)) in solids.iter().enumerate() {
        let far = outline.farthest();
        let [from, to] = [-far, far].map(|by| {
            let corner = outline.center.map(|v| (v + by) / SQUARE);
            corner.map(|v| v.floor() as i32)
        });
        for x in from[0]..=to[0] {
            for z in from[1]..=to[1] {
                squares.entry([x, z]).or_default().push(i);
            }
        }
    }
    for among in squares.values() {
        for (k, first) in among.iter().enumerate() {
            for second in among.iter().skip(k + 1) {
                let ((a, first), (b, second)) = (&solids[*first], &solids[*second]);
                let together = a == b || group(a).is_some_and(|g| group(b) == Some(g));
                if !together && first.depth_in(second) > DEEP {
                    known.insert((*a.min(b), *a.max(b)));
                }
            }
        }
    }
    for (a, b) in known {
        let is = |n: u32| file.thing(n).map_or("", |t| &t.name);
        report.warn(
            At::Thing(a),
            format!("thing {a} ({})", is(a)),
            format!(
                "it stands in thing {b} ({}); group them if that is meant",
                is(b)
            ),
        );
    }
}

/// A box, or a circle as a point with a radius.
struct Outline {
    center: [f32; 2],
    half: [f32; 2],
    radius: f32,
    /// Sine and cosine of its turn.
    turn: (f32, f32),
}

impl Outline {
    fn of(obstacle: &Obstacle) -> Self {
        match obstacle {
            Obstacle::Box {
                center,
                half_extents,
                rotation,
                ..
            } => Self {
                center: *center,
                half: *half_extents,
                radius: 0.0,
                turn: crate::sin_cos_degrees(*rotation),
            },
            Obstacle::Cylinder { center, radius, .. } => Self {
                center: *center,
                half: [0.0; 2],
                radius: *radius,
                turn: (0.0, 1.0),
            },
        }
    }

    fn axes(&self) -> [[f32; 2]; 2] {
        let (sin, cos) = self.turn;
        [[cos, -sin], [sin, cos]]
    }

    /// No part of it is farther from its middle.
    fn farthest(&self) -> f32 {
        (self.half[0] * self.half[0] + self.half[1] * self.half[1]).sqrt() + self.radius
    }

    /// How far it reaches along a direction, from its middle.
    fn reach(&self, along: [f32; 2]) -> f32 {
        let [x, z] = self
            .axes()
            .map(|a| (a[0] * along[0] + a[1] * along[1]).abs());
        x * self.half[0] + z * self.half[1] + self.radius
    }

    /// How far they would have to be moved apart; not above 0 if they do not touch.
    fn depth_in(&self, other: &Self) -> f32 {
        let between = [0, 1].map(|i| other.center[i] - self.center[i]);
        let length = (between[0] * between[0] + between[1] * between[1]).sqrt();
        let straight = (length > 1e-6).then(|| between.map(|v| v / length));
        let axes = self.axes().into_iter().chain(other.axes()).chain(straight);
        let depths = axes.map(|axis| {
            let apart = (between[0] * axis[0] + between[1] * axis[1]).abs();
            self.reach(axis) + other.reach(axis) - apart
        });
        depths.fold(f32::INFINITY, f32::min)
    }
}
