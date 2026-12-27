//! The real town, as the game loads it: one can stand and walk where one should.

use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use collision::path::Region;
use collision::{distance, CollisionWorld};
use gamedata::map::component::MarkKind;
use gamedata::map::file::Water;
use gamedata::{GameData, Heightfield, MapDef};
use protocol::Vec3;
use serde_json::Value;

/// Distance between the places looked at, in metres.
const STEP: f32 = 0.25;

fn repository() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn data() -> &'static GameData {
    static DATA: OnceLock<GameData> = OnceLock::new();
    DATA.get_or_init(|| GameData::load(repository().join("data")).unwrap())
}

fn json(path: &str) -> Value {
    serde_json::from_slice(&std::fs::read(repository().join(path)).unwrap()).unwrap()
}

fn town() -> &'static MapDef {
    &data().maps["town"]
}

fn pair(v: &Value) -> [f32; 2] {
    [0, 1].map(|i| v[i].as_f64().unwrap() as f32)
}

/// Every place where a player fits, and whether one can walk there from the
/// spawn.
struct Walk {
    world: CollisionWorld,
    min: [f32; 2],
    size: [usize; 2],
    free: Vec<bool>,
    reached: Vec<bool>,
}

impl Walk {
    fn new(map: &MapDef) -> Self {
        let world = CollisionWorld::new(map);
        let size = [0, 1].map(|i| ((map.max[i] - map.min[i]) / STEP) as usize);
        let mut walk = Self {
            world,
            min: map.min,
            size,
            free: vec![],
            reached: vec![false; size[0] * size[1]],
        };
        let radius = data().game.player.radius;
        walk.free = (0..walk.reached.len())
            .map(|i| walk.world.is_free(walk.place(i), radius))
            .collect();
        let mut next = vec![walk.index(map.spawn)];
        assert!(walk.free[next[0]], "the spawn is blocked");
        walk.reached[next[0]] = true;
        while let Some(i) = next.pop() {
            for n in walk.beside(i) {
                let there = walk.place(n);
                if walk.free[n]
                    && !walk.reached[n]
                    && walk.world.is_path_free(walk.place(i), there, radius)
                {
                    walk.reached[n] = true;
                    next.push(n);
                }
            }
        }
        walk
    }

    fn town() -> &'static Self {
        static TOWN: OnceLock<Walk> = OnceLock::new();
        TOWN.get_or_init(|| Self::new(self::town()))
    }

    fn index(&self, at: [f32; 2]) -> usize {
        let [x, z] = [0, 1].map(|i| ((at[i] - self.min[i]) / STEP) as usize);
        z * self.size[0] + x
    }

    fn place(&self, i: usize) -> Vec3 {
        let part = |v: usize, min: f32| min + (v as f32 + 0.5) * STEP;
        let (x, z) = (i % self.size[0], i / self.size[0]);
        Vec3::new(part(x, self.min[0]), 0.0, part(z, self.min[1]))
    }

    fn beside(&self, i: usize) -> impl Iterator<Item = usize> {
        let (x, z, width) = (i % self.size[0], i / self.size[0], self.size[0]);
        [
            (x > 0).then(|| i - 1),
            (x + 1 < width).then(|| i + 1),
            (z > 0).then(|| i - width),
            (z + 1 < self.size[1]).then(|| i + width),
        ]
        .into_iter()
        .flatten()
    }

    /// Distance to the nearest place that can be reached from the spawn.
    fn way_to(&self, [x, z]: [f32; 2]) -> f32 {
        let at = Vec3::new(x, 0.0, z);
        (0..self.reached.len())
            .filter(|i| self.reached[*i])
            .map(|i| distance(self.place(i), at))
            .fold(f32::MAX, f32::min)
    }
}

/// Whether one can stand exactly there and walk there from the spawn.
fn stands(walk: &Walk, at: [f32; 2]) -> bool {
    let radius = data().game.player.radius;
    walk.world.is_free(walk.world.ground_at(at), radius) && walk.way_to(at) < 0.3
}

fn in_polygon(points: &[[f32; 2]], [x, z]: [f32; 2]) -> bool {
    let ends = points.iter().zip(points.iter().cycle().skip(1));
    ends.filter(|([x0, z0], [x1, z1])| {
        (*z0 > z) != (*z1 > z) && x < (x1 - x0) * (z - z0) / (z1 - z0) + x0
    })
    .count()
        % 2
        == 1
}

/// Inside the town wall, which is open towards the sea.
fn inside_the_walls(at: [f32; 2]) -> bool {
    let things = town().scene.things.iter();
    let wall = things.filter(|t| t.component.name == "town_wall");
    let mut wall: Vec<[f32; 2]> = wall.map(|t| [t.at[0], t.at[2]]).collect();
    // Around the middle of the town, starting where the sea is.
    let angle = |p: &[f32; 2]| (p[0]).atan2(p[1] + 30.0);
    wall.sort_by(|a, b| angle(a).total_cmp(&angle(b)));
    in_polygon(&wall, at)
}

#[test]
fn every_place_can_be_reached() {
    let (walk, map) = (Walk::town(), town());
    let mut wrong = vec![];
    let mut check = |what: String, at: [f32; 2]| {
        if !stands(walk, at) {
            wrong.push(format!("{what} at {at:?}: {:.2} m away", walk.way_to(at)));
        }
    };
    check("the spawn".into(), map.spawn);
    for portal in &map.portal {
        check(portal.name.clone(), portal.center);
    }
    for npc in &map.npc {
        check(data().npcs.label(npc.npc).to_string(), npc.position);
    }
    check("the end of the pier".into(), [8.2, 69.4]);
    check("the beach in the west".into(), [-20.0, 45.0]);
    check("the beach in the east".into(), [30.0, 55.0]);
    // The stream and the pond are shallow: one wades through them. Under the
    // bridges the ground for feet is the deck.
    let on_bridge = |[x, z]: [f32; 2]| {
        let mut bridges = map.scene.bridges.iter();
        bridges.any(|b| {
            x > b.min[0] - 2.0 && x < b.max[0] + 2.0 && z > b.min[1] - 2.0 && z < b.max[1] + 2.0
        })
    };
    for water in &map.scene.waters {
        match water {
            Water::Stream { line, .. } => {
                for at in line
                    .iter()
                    .map(|[x, z, _]| [*x, *z])
                    .filter(|at| !on_bridge(*at))
                {
                    check("the stream".into(), at);
                }
            }
            Water::Pond { at, .. } => check("the pond".into(), *at),
        }
    }
    // The light stands on a rock in the sea.
    let things = map.scene.things.iter();
    let things = things.filter(|t| t.component.name != "harbour_light");
    let doors = things.flat_map(|thing| {
        let doors = thing
            .component
            .marks
            .iter()
            .filter(|m| m.kind == MarkKind::Door);
        doors.flat_map(move |mark| {
            thing
                .spots(mark)
                .into_iter()
                .map(move |spot| (thing, spot.at))
        })
    });
    let doors: Vec<_> = doors.collect();
    assert!(doors.len() > 40, "{}", doors.len());
    let ground = map.terrain.as_ref().unwrap();
    for (thing, at) in doors {
        // Things may lean beside a door: a step from the middle is near enough.
        if !ground.is_walkable(at[0], at[1]) || walk.way_to(at) > 0.5 {
            let (is, far) = (&thing.component.name, walk.way_to(at));
            wrong.push(format!("the door of {is} at {at:?}: {far:.2} m away"));
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

#[test]
fn no_place_inside_the_walls_is_cut_off_and_nobody_gets_behind_them() {
    let walk = Walk::town();
    let mut seen = walk.reached.clone();
    let mut pockets = vec![];
    for start in 0..seen.len() {
        if !walk.free[start] || seen[start] {
            continue;
        }
        let (mut next, mut count) = (vec![start], 0);
        seen[start] = true;
        while let Some(i) = next.pop() {
            count += 1;
            for n in walk.beside(i) {
                if walk.free[n] && !std::mem::replace(&mut seen[n], true) {
                    next.push(n);
                }
            }
        }
        // One cannot get into less than that: gaps between things.
        let area = count as f32 * STEP * STEP;
        let p = walk.place(start);
        if area > 0.25 && inside_the_walls([p.x, p.z]) {
            pockets.push(format!("{area:.2} m2 at {:.1}, {:.1}", p.x, p.z));
        }
    }
    assert!(pockets.is_empty(), "{pockets:#?}");

    let gate = town().portal[0].center;
    let behind = (0..seen.len())
        .filter(|i| walk.reached[*i])
        .map(|i| walk.place(i))
        .find(|p| {
            let way_out = (p.x - gate[0]).abs() < 10.0 && p.z < -97.0;
            p.z < 30.0 && !way_out && !inside_the_walls([p.x, p.z])
        });
    assert_eq!(behind, None);
}

/// Characters whose saved place is outside of the region are moved to the
/// spawn, so it has to be everything that one can get to.
#[test]
fn the_region_around_the_spawn_is_what_one_can_reach() {
    let (walk, map) = (Walk::town(), town());
    let radius = data().game.player.radius;
    let start = walk.world.ground_at(map.spawn);
    let region = Region::around(map, &walk.world, radius, start);
    for i in (0..walk.free.len()).filter(|i| walk.free[*i]) {
        let p = walk.place(i);
        let inside = region.contains(&walk.world, p);
        assert!(inside || !walk.reached[i], "{p:?} would be left");
        // The region also knows ways that lead diagonally.
        assert!(
            !inside || walk.reached[i] || walk.way_to([p.x, p.z]) < 0.5,
            "{p:?}"
        );
    }
}

/// A single steep square would be a post that nobody sees.
#[test]
fn nothing_steep_lies_on_a_street() {
    let terrain = town().terrain.as_ref().unwrap();
    let painted = town().scene.painted.as_ref().unwrap();
    // Not the frayed edges, and not bare earth, which is also on slopes that nobody walks.
    let on_street = |at: [f32; 2]| painted.depths(at).0 > 0.3;
    let [columns, rows] = terrain.cells();
    // Beside a bridge is its railing, and under a wall nobody walks.
    let mut open = town().clone();
    open.terrain = None;
    let open = CollisionWorld::new(&open);
    let on_bridge = |[x, z]: [f32; 2]| {
        let mut bridges = town().scene.bridges.iter();
        bridges.any(|b| {
            x > b.min[0] - 2.0 && x < b.max[0] + 2.0 && z > b.min[1] - 2.0 && z < b.max[1] + 2.0
        })
    };
    // Between two flights of stairs one sees the slope of the terrace.
    let by_stairs = |[x, z]: [f32; 2]| {
        let mut things = town().scene.things.iter();
        things.any(|t| {
            t.component.name.starts_with("stairs") && (x - t.at[0]).hypot(z - t.at[2]) < 3.0
        })
    };
    let steep: Vec<[f32; 2]> = (0..columns * rows)
        .map(|n| (n % columns, n / columns))
        .filter(|(i, j)| !terrain.is_cell_walkable(*i, *j))
        .map(|(i, j)| terrain.heights().position(i, j).map(|v| v + STEP / 2.0))
        .filter(|at| at[1] < 41.0 && on_street(*at) && !on_bridge(*at) && !by_stairs(*at))
        .filter(|[x, z]| open.is_free(Vec3::new(*x, 0.0, *z), 0.2))
        .collect();
    assert!(steep.is_empty(), "{} squares: {steep:?}", steep.len());
}

/// The server walks the townsfolk along these lines without looking.
#[test]
fn the_ways_of_the_townsfolk_are_free() {
    let walk = Walk::town();
    let people = &data().people["town"];
    let radius = data().game.player.radius;
    let ground = |at: [f32; 2]| walk.world.ground_at(at);
    let mut wrong = vec![];
    for spot in &people.spots {
        if !stands(walk, spot.step) {
            wrong.push(format!("{}: {:?}", spot.key, spot.step));
        }
    }
    for person in &people.persons {
        for route in &person.routes {
            let name = format!(
                "{}, {} to {}",
                person.key,
                people.stay_label(route.from),
                people.stay_label(route.to)
            );
            for at in &route.line {
                if !walk.world.is_free(ground(*at), radius) {
                    wrong.push(format!("{name}: {at:?}"));
                }
            }
            for ends in route.line.windows(2) {
                if !walk
                    .world
                    .is_path_free(ground(ends[0]), ground(ends[1]), radius)
                {
                    wrong.push(format!("{name}: {ends:?}"));
                }
            }
        }
    }
    assert!(wrong.is_empty(), "{} {wrong:#?}", wrong.len());
}

/// Points every 10 cm along a line.
fn samples(line: &[[f32; 2]]) -> Vec<[f32; 2]> {
    let pieces = line.windows(2).flat_map(|w| {
        let count = ((w[1][0] - w[0][0]).hypot(w[1][1] - w[0][1]) / 0.1).ceil();
        let part =
            move |n: u16| [0, 1].map(|i| w[0][i] + (w[1][i] - w[0][i]) * f32::from(n) / count);
        (0..count as u16).map(part)
    });
    pieces.chain(line.last().copied()).collect()
}

/// Whether there is water at a place: stream, pond or sea, but not under a bridge.
fn is_wet(at: [f32; 2]) -> bool {
    let ground = town().terrain.as_ref().unwrap();
    let sea = ground.water_level().unwrap();
    data().people["town"].is_in_water(at) || ground.heights().height_at(at[0], at[1]) < sea
}

/// Players may wade, the townsfolk have more sense.
#[test]
fn the_townsfolk_keep_their_feet_dry() {
    let mut wrong = vec![];
    let people = &data().people["town"];
    for person in &people.persons {
        for route in &person.routes {
            if let Some(at) = samples(&route.line).into_iter().find(|at| is_wet(*at)) {
                wrong.push(format!(
                    "{}, {} to {}: {at:?}",
                    person.key,
                    people.stay_label(route.from),
                    people.stay_label(route.to)
                ));
            }
        }
    }
    assert!(wrong.is_empty(), "{} {wrong:#?}", wrong.len());
}

/// The shortest line over some of the points of a way that a player could walk with dry feet.
fn taut(world: &CollisionWorld, line: &[[f32; 2]]) -> f32 {
    let radius = data().game.player.radius;
    let points: Vec<Vec3> = line.iter().map(|at| world.ground_at(*at)).collect();
    let mut best = vec![f32::MAX; points.len()];
    best[0] = 0.0;
    for to in 1..points.len() {
        for from in 0..to {
            let long = best[from] + distance(points[from], points[to]);
            if long < best[to]
                && world.is_path_free(points[from], points[to], radius)
                && !samples(&[line[from], line[to]]).into_iter().any(is_wet)
            {
                best[to] = long;
            }
        }
    }
    best[points.len() - 1]
}

/// They go round things with some room and stay on the streets, but make no detours.
#[test]
fn the_ways_of_the_townsfolk_are_hardly_longer_than_a_taut_string() {
    let world = &Walk::town().world;
    let (mut all, mut least) = (0.0, 0.0);
    let people = &data().people["town"];
    for person in &people.persons {
        for route in &person.routes {
            let pieces = route.line.windows(2);
            let long: f32 = pieces
                .map(|w| (w[1][0] - w[0][0]).hypot(w[1][1] - w[0][1]))
                .sum();
            let short = taut(world, &route.line);
            let name = format!(
                "{}, {} to {}",
                person.key,
                people.stay_label(route.from),
                people.stay_label(route.to)
            );
            assert!(long < short * 1.2 + 1.5, "{name}: {long} m, not {short} m");
            all += long;
            least += short;
        }
    }
    assert!(all < least * 1.05, "{all} m, not {least} m");
}

#[test]
fn portals_lead_to_places_one_can_leave() {
    for (from, to) in [("town", "meadow"), ("meadow", "town")] {
        let mut portals = data().maps[from].portal.iter();
        let portal = portals
            .find(|p| p.target_map == data().maps[to].id)
            .unwrap();
        let meadow;
        let walk = if to == "town" {
            Walk::town()
        } else {
            meadow = Walk::new(&data().maps[to]);
            &meadow
        };
        assert!(stands(walk, portal.target_pos), "{from} to {to}");
    }
}

/// The shore is drawn from its own height map; feet have to be on it.
#[test]
fn the_beach_is_the_one_that_is_drawn() {
    let about = json("assets/models/beach.height.json");
    let png = std::fs::read(repository().join("assets/models/beach.height.png")).unwrap();
    let range = ["height_min", "height_max"].map(|k| about[k].as_f64().unwrap() as f32);
    let beach =
        Heightfield::from_png(&png, pair(&about["min"]), pair(&about["max"]), range).unwrap();
    let ground = town().terrain.as_ref().unwrap().heights();
    let edge = town().scene.look.coast.as_ref().unwrap().edge;
    for i in 0..=240 {
        for j in 0..=64 {
            let (x, z) = (i as f32 * 0.5 - 60.0, j as f32 * 0.5);
            if (x - 8.0).abs() < 2.0 {
                continue; // The pier.
            }
            let (drawn, walked) = (beach.height_at(x, z), ground.height_at(x, z + edge));
            assert!((drawn - walked).abs() < 0.002, "{x} {z}: {drawn} {walked}");
        }
    }
    assert_eq!(
        (ground.height_at(8.0, 65.0) * 100.0).round(),
        0.0,
        "the deck"
    );
}
