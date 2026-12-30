//! Moving, turning and pulling whatever is on a map: plain functions over its entries.

use gamedata::map::component::Solid;
use gamedata::map::edit::{tidy, tidy_degrees, Entry, Head, MapEdit};
use gamedata::map::file::{MapFile, Water};
use gamedata::{sin_cos_degrees, Shape};

use super::doc::Item;

pub type Place = [f32; 2];

/// Nothing is made smaller than this, in metres.
const SMALLEST: f32 = 0.1;

fn add(at: Place, by: Place) -> Place {
    [0, 1].map(|i| tidy(at[i] + by[i]))
}

fn distance(a: Place, b: Place) -> f32 {
    (a[0] - b[0]).hypot(a[1] - b[1])
}

/// Turns a place around another one: +z towards +x.
pub fn around(at: Place, middle: Place, degrees: f32) -> Place {
    let (sin, cos) = sin_cos_degrees(degrees);
    let [x, z] = [0, 1].map(|i| at[i] - middle[i]);
    [middle[0] + x * cos + z * sin, middle[1] + z * cos - x * sin]
}

/// Every place that an entry has of its own.
fn places(entry: &mut Entry) -> Vec<&mut Place> {
    match entry {
        Entry::Thing(e) => vec![&mut e.at],
        Entry::Wall(Solid::Box { center, .. } | Solid::Cylinder { center, .. }) => vec![center],
        Entry::Spawner(e) => vec![&mut e.at],
        Entry::Portal(e) => vec![&mut e.at],
        Entry::Npc(e) => vec![&mut e.at],
        Entry::Area(e) => match &mut e.shape {
            Shape::Circle { center, .. } => vec![center],
            Shape::Polygon(corners) => corners.iter_mut().collect(),
        },
        Entry::Object(e) => e.at.iter_mut().collect(),
        Entry::Spot(e) => e.at.iter_mut().chain(&mut e.beside).collect(),
        Entry::Person(e) => e.home.iter_mut().flat_map(|home| &mut home.at).collect(),
        Entry::Water(Water::Pond { at, .. }) => vec![at],
        // Its line has heights as well, see `line_of`.
        Entry::Water(Water::Stream { .. }) => Vec::new(),
        Entry::Bridge(e) => vec![&mut e.min, &mut e.max],
    }
}

fn line_of(entry: &mut Entry) -> &mut [[f32; 3]] {
    match entry {
        Entry::Water(Water::Stream { line, .. }) => line,
        _ => &mut [],
    }
}

/// The direction it looks in, if it has one of its own.
fn yaw(entry: &mut Entry) -> Option<&mut f32> {
    match entry {
        Entry::Thing(e) => Some(&mut e.yaw),
        Entry::Wall(Solid::Box { yaw, .. }) => Some(yaw),
        Entry::Npc(e) => Some(&mut e.yaw),
        Entry::Object(e) => Some(&mut e.yaw),
        Entry::Spot(e) if e.at.is_some() => Some(&mut e.yaw),
        _ => None,
    }
}

/// Where an entry is: its middle. None if it belongs to a thing and goes where that goes.
pub fn place(entry: &Entry) -> Option<Place> {
    let mut entry = entry.clone();
    let line: Vec<Place> = line_of(&mut entry).iter().map(|p| [p[0], p[1]]).collect();
    if let Some(middle) = line.get(line.len() / 2) {
        return Some(*middle);
    }
    let first_only = matches!(entry, Entry::Spot(_));
    let places = places(&mut entry);
    if first_only {
        return places.first().map(|p| **p);
    }
    middle(places.into_iter().map(|p| *p))
}

pub fn yaw_of(entry: &Entry) -> Option<f32> {
    yaw(&mut entry.clone()).copied()
}

/// The middle of the rectangle around places.
pub fn middle(places: impl IntoIterator<Item = Place>) -> Option<Place> {
    let mut places = places.into_iter();
    let first = places.next()?;
    let (low, high) = places.fold((first, first), |(low, high), at| {
        let low = [0, 1].map(|i| low[i].min(at[i]));
        (low, [0, 1].map(|i| high[i].max(at[i])))
    });
    Some([0, 1].map(|i| (low[i] + high[i]) / 2.0))
}

pub fn move_entry(entry: &mut Entry, by: Place) {
    places(entry).into_iter().for_each(|at| *at = add(*at, by));
    for point in line_of(entry) {
        [point[0], point[1]] = add([point[0], point[1]], by);
    }
}

pub fn turn_entry(entry: &mut Entry, middle: Place, degrees: f32) {
    if matches!(entry, Entry::Bridge(_)) {
        // It lies along the axes: only its place turns.
        if let Some(at) = place(entry) {
            let to = around(at, middle, degrees);
            move_entry(entry, [0, 1].map(|i| to[i] - at[i]));
        }
        return;
    }
    for at in places(entry) {
        *at = around(*at, middle, degrees).map(tidy);
    }
    for point in line_of(entry) {
        [point[0], point[1]] = around([point[0], point[1]], middle, degrees).map(tidy);
    }
    if let Some(yaw) = yaw(entry) {
        *yaw = tidy_degrees(*yaw + degrees);
    }
}

pub fn scale_entry(entry: &mut Entry, middle: Place, factor: f32) {
    for at in places(entry) {
        *at = [0, 1].map(|i| tidy(middle[i] + (at[i] - middle[i]) * factor));
    }
    for point in line_of(entry) {
        let at = [0, 1].map(|i| tidy(middle[i] + (point[i] - middle[i]) * factor));
        [point[0], point[1]] = at;
    }
    let larger = |size: &mut f32| *size = tidy(*size * factor).max(SMALLEST);
    match entry {
        Entry::Thing(e) => e.scale = tidy(e.scale * factor).clamp(0.01, 100.0),
        Entry::Wall(Solid::Box { half, .. }) => half.iter_mut().for_each(larger),
        Entry::Wall(Solid::Cylinder { radius, .. }) => larger(radius),
        Entry::Spawner(e) => larger(&mut e.radius),
        Entry::Portal(e) => larger(&mut e.radius),
        Entry::Area(e) => {
            if let Shape::Circle { radius, .. } = &mut e.shape {
                larger(radius);
            }
        }
        Entry::Water(Water::Pond { half, .. }) => half.iter_mut().for_each(larger),
        Entry::Water(Water::Stream { width, .. }) => larger(width),
        _ => {}
    }
}

/// Changes what is chosen in the same way.
pub fn change(map: &MapFile, items: &[Item], mut how: impl FnMut(&mut Entry)) -> MapEdit {
    let mut edit = MapEdit::default();
    for item in items {
        match item {
            Item::Spawn => {
                // Like a portal, as far as moving it is concerned.
                let mut head = Head::of(map);
                let mut stand_in = Entry::Portal(gamedata::map::file::Portal {
                    name: String::new(),
                    at: head.spawn.at,
                    radius: head.spawn.radius,
                    map: String::new(),
                    to: [0.0; 2],
                });
                how(&mut stand_in);
                if let Entry::Portal(changed) = stand_in {
                    (head.spawn.at, head.spawn.radius) = (changed.at, changed.radius);
                }
                edit.head = Some(head);
            }
            Item::Of(at) => {
                if let Some(mut entry) = map.entry(*at) {
                    how(&mut entry);
                    edit.changed.push((*at, entry));
                }
            }
        }
    }
    edit
}

/// A small square on the outline of an entry that changes its size or its shape.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Grip {
    /// A corner of an area, or a point of a stream.
    Point(usize),
    /// Between that point and the next one: pulling it makes a new one.
    Between(usize),
    Radius,
    /// The middle of a side: +x, -x, +z, -z as the entry is turned.
    Side(usize),
}

const SIDES: [Place; 4] = [[1.0, 0.0], [-1.0, 0.0], [0.0, 1.0], [0.0, -1.0]];

fn half(a: Place, b: Place) -> Place {
    [0, 1].map(|i| (a[i] + b[i]) / 2.0)
}

/// Middle, half the size, and direction of what is a rectangle.
fn rectangle(entry: &Entry) -> Option<(Place, Place, f32)> {
    match entry {
        Entry::Wall(Solid::Box {
            center, half, yaw, ..
        }) => Some((*center, *half, *yaw)),
        Entry::Water(Water::Pond { at, half, .. }) => Some((*at, *half, 0.0)),
        Entry::Bridge(e) => {
            let size = [0, 1].map(|i| (e.max[i] - e.min[i]) / 2.0);
            Some((half(e.min, e.max), size, 0.0))
        }
        _ => None,
    }
}

fn round(entry: &mut Entry) -> Option<(Place, &mut f32)> {
    match entry {
        Entry::Wall(Solid::Cylinder { center, radius, .. }) => Some((*center, radius)),
        Entry::Spawner(e) => Some((e.at, &mut e.radius)),
        Entry::Portal(e) => Some((e.at, &mut e.radius)),
        Entry::Area(e) => match &mut e.shape {
            Shape::Circle { center, radius } => Some((*center, radius)),
            Shape::Polygon(_) => None,
        },
        _ => None,
    }
}

pub fn grips(entry: &Entry) -> Vec<(Grip, Place)> {
    if let Some((middle, size, yaw)) = rectangle(entry) {
        let sides = SIDES.iter().enumerate().map(|(i, side)| {
            let at = [0, 1].map(|k| middle[k] + side[k] * size[k]);
            (Grip::Side(i), around(at, middle, yaw))
        });
        return sides.collect();
    }
    if let Some((middle, radius)) = round(&mut entry.clone()) {
        return vec![(Grip::Radius, [middle[0] + *radius, middle[1]])];
    }
    let (points, closed): (Vec<Place>, bool) = match entry {
        Entry::Area(e) => match &e.shape {
            Shape::Polygon(corners) => (corners.clone(), true),
            Shape::Circle { .. } => return Vec::new(),
        },
        Entry::Water(Water::Stream { line, .. }) => {
            (line.iter().map(|p| [p[0], p[1]]).collect(), false)
        }
        _ => return Vec::new(),
    };
    let next = points.iter().cycle().skip(1);
    let sides = points.len() - usize::from(!closed && !points.is_empty());
    let between = points.iter().zip(next).take(sides).enumerate();
    let between = between.map(|(i, (a, b))| (Grip::Between(i), half(*a, *b)));
    let corners = points.iter().enumerate();
    let corners = corners.map(|(i, at)| (Grip::Point(i), *at));
    // The corners first: where both are close together one gets the corner.
    corners.chain(between).collect()
}

/// The entry with one of its grips pulled to a place.
pub fn pull(entry: &mut Entry, grip: Grip, to: Place) {
    let to = to.map(tidy);
    match grip {
        Grip::Radius => {
            if let Some((middle, radius)) = round(entry) {
                *radius = tidy(distance(middle, to)).max(SMALLEST);
            }
        }
        Grip::Side(i) => {
            let Some((middle, size, yaw)) = rectangle(entry) else {
                return;
            };
            let side = SIDES[i.min(3)];
            let k = usize::from(side[0] == 0.0);
            let here = around(to, middle, -yaw);
            // The other side stays where it is.
            let away = (here[k] - middle[k]) * side[k];
            let wanted = ((away + size[k]) / 2.0).max(SMALLEST / 2.0);
            let mut new = size;
            new[k] = wanted;
            let mut moved = middle;
            moved[k] += side[k] * (wanted - size[k]);
            let moved = around(moved, middle, yaw).map(tidy);
            match entry {
                Entry::Wall(Solid::Box { center, half, .. })
                | Entry::Water(Water::Pond {
                    at: center, half, ..
                }) => (*center, *half) = (moved, new.map(tidy)),
                Entry::Bridge(e) => {
                    e.min = [0, 1].map(|i| tidy(moved[i] - new[i]));
                    e.max = [0, 1].map(|i| tidy(moved[i] + new[i]));
                }
                _ => {}
            }
        }
        Grip::Point(i) => match entry {
            Entry::Area(e) => {
                if let Shape::Polygon(corners) = &mut e.shape {
                    corners.get_mut(i).into_iter().for_each(|at| *at = to);
                }
            }
            Entry::Water(Water::Stream { line, .. }) => {
                if let Some([x, z, _]) = line.get_mut(i) {
                    (*x, *z) = (to[0], to[1]);
                }
            }
            _ => {}
        },
        Grip::Between(i) => match entry {
            Entry::Area(e) => {
                if let Shape::Polygon(corners) = &mut e.shape {
                    corners.insert((i + 1).min(corners.len()), to);
                }
            }
            Entry::Water(Water::Stream { line, .. }) => {
                if let (Some(a), Some(b)) = (line.get(i), line.get(i + 1)) {
                    let bed = tidy((a[2] + b[2]) / 2.0);
                    line.insert(i + 1, [to[0], to[1], bed]);
                }
            }
            _ => {}
        },
    }
}

/// Takes a corner or a point away. False if there would be too few left.
pub fn remove_point(entry: &mut Entry, i: usize) -> bool {
    match entry {
        Entry::Area(e) => match &mut e.shape {
            Shape::Polygon(corners) if corners.len() > 3 && i < corners.len() => {
                corners.remove(i);
                true
            }
            _ => false,
        },
        Entry::Water(Water::Stream { line, .. }) if line.len() > 2 && i < line.len() => {
            line.remove(i);
            true
        }
        _ => false,
    }
}

/// Points along an outline on the ground, not farther from each other than `step` metres.
pub fn outline(corners: &[Place], closed: bool, step: f32) -> Vec<Place> {
    let mut points = Vec::new();
    let sides = corners.len() - usize::from(!closed && !corners.is_empty());
    let next = corners.iter().cycle().skip(1);
    for (a, b) in corners.iter().zip(next).take(sides) {
        let pieces = (distance(*a, *b) / step).ceil().clamp(1.0, 200.0) as usize;
        let along = (0..pieces).map(|i| i as f32 / pieces as f32);
        points.extend(along.map(|t| [0, 1].map(|k| a[k] + (b[k] - a[k]) * t)));
    }
    let end = if closed {
        corners.first()
    } else {
        corners.last()
    };
    points.extend(end);
    points
}

pub fn circle(middle: Place, radius: f32) -> Vec<Place> {
    let pieces = (radius * 3.0).clamp(24.0, 96.0) as usize;
    let at = |i: usize| {
        let (sin, cos) = (std::f32::consts::TAU * i as f32 / pieces as f32).sin_cos();
        [middle[0] + radius * sin, middle[1] + radius * cos]
    };
    (0..=pieces).map(at).collect()
}

pub fn corners(middle: Place, half: Place, yaw: f32) -> [Place; 4] {
    let corner = [[1.0, 1.0], [-1.0, 1.0], [-1.0, -1.0], [1.0, -1.0]];
    corner.map(|c| {
        let at = [0, 1].map(|i| middle[i] + c[i] * half[i]);
        around(at, middle, yaw)
    })
}

/// The outline of an entry on the ground. Empty if it is only a place.
pub fn outline_of(entry: &Entry) -> Vec<Place> {
    if let Some((middle, half, yaw)) = rectangle(entry) {
        return outline(&corners(middle, half, yaw), true, 2.0);
    }
    if let Some((middle, radius)) = round(&mut entry.clone()) {
        return circle(middle, *radius);
    }
    match entry {
        Entry::Area(e) => match &e.shape {
            Shape::Polygon(corners) => outline(corners, true, 2.0),
            Shape::Circle { .. } => Vec::new(),
        },
        Entry::Water(Water::Stream { line, .. }) => {
            let line: Vec<Place> = line.iter().map(|p| [p[0], p[1]]).collect();
            outline(&line, false, 2.0)
        }
        _ => Vec::new(),
    }
}

#[cfg(test)]
mod tests {
    use gamedata::map::file::{Area, Bridge, Spawner, Thing};
    use gamedata::map::problem::At;
    use ids::{AreaId, AssetId};

    use super::*;

    fn wall() -> Entry {
        Entry::Wall(Solid::Box {
            center: [10.0, 5.0],
            half: [2.0, 1.0],
            height: 3.0,
            yaw: 90.0,
            soft: false,
            rigid: false,
        })
    }

    fn area(corners: Vec<Place>) -> Entry {
        Entry::Area(Area {
            id: AreaId(1),
            key: "yard".into(),
            name: "the yard".into(),
            shape: Shape::Polygon(corners),
            safe: false,
        })
    }

    fn near(a: Place, b: Place) -> bool {
        distance(a, b) < 2e-3
    }

    #[test]
    fn a_side_is_pulled_and_the_other_one_stays() {
        let mut entry = wall();
        // Turned by 90 degrees its +x side is at -z.
        let sides = grips(&entry);
        assert!(near(sides[0].1, [10.0, 3.0]), "{sides:?}");
        assert!(near(sides[1].1, [10.0, 7.0]));
        pull(&mut entry, Grip::Side(0), [14.0, 1.0]);
        let sides = grips(&entry);
        assert!(near(sides[0].1, [10.0, 1.0]), "{sides:?}");
        assert!(near(sides[1].1, [10.0, 7.0]));
        // Past the other side it does not turn over.
        pull(&mut entry, Grip::Side(0), [10.0, 50.0]);
        let (_, half, _) = rectangle(&entry).unwrap();
        assert!(half[0] > 0.0);
        let mut bridge = Entry::Bridge(Bridge {
            min: [0.0, 0.0],
            max: [4.0, 2.0],
        });
        pull(&mut bridge, Grip::Side(2), [9.0, 5.0]);
        assert!(matches!(&bridge, Entry::Bridge(b) if b.min == [0.0, 0.0] && b.max == [4.0, 5.0]));
    }

    #[test]
    fn corners_are_added_moved_and_removed() {
        let mut entry = area(vec![[0.0, 0.0], [10.0, 0.0], [10.0, 10.0]]);
        let all = grips(&entry);
        assert_eq!(all.len(), 6);
        assert_eq!(all[5], (Grip::Between(2), [5.0, 5.0]));
        pull(&mut entry, Grip::Between(2), [0.0, 10.0]);
        pull(&mut entry, Grip::Point(0), [-1.0, 0.0]);
        let square = vec![[-1.0, 0.0], [10.0, 0.0], [10.0, 10.0], [0.0, 10.0]];
        assert_eq!(entry, area(square));
        assert!(remove_point(&mut entry, 3));
        assert!(!remove_point(&mut entry, 0), "three corners must stay");
    }

    #[test]
    fn everything_moves_and_turns_as_one() {
        let mut map = MapFile::new(ids::MapId(9), "yard", "Yard", 40.0);
        let mut thing = Thing::new(1, AssetId::new_random(), "crate", [2.0, 0.0]);
        thing.yaw = 80.0;
        map.things.push(thing);
        map.spawners.push(Spawner {
            monster: "wolf".into(),
            at: [0.0, 0.0],
            radius: 4.0,
            count: 1,
        });
        let items = [
            Item::Of(At::Thing(1)),
            Item::Of(At::Spawner(0)),
            Item::Spawn,
        ];
        change(&map, &items, |e| turn_entry(e, [1.0, 0.0], 90.0)).apply(&mut map);
        assert_eq!((map.things[0].at, map.things[0].yaw), ([1.0, -1.0], 170.0));
        assert_eq!((map.spawners[0].at, map.spawn.at), ([1.0, 1.0], [1.0, 1.0]));
        change(&map, &items, |e| scale_entry(e, [1.0, 0.0], 2.0)).apply(&mut map);
        assert_eq!((map.things[0].at, map.things[0].scale), ([1.0, -2.0], 2.0));
        assert_eq!((map.spawners[0].radius, map.spawn.radius), (8.0, 6.0));
        change(&map, &items, |e| move_entry(e, [0.5, 1.0])).apply(&mut map);
        assert_eq!((map.things[0].at, map.spawn.at), ([1.5, -1.0], [1.5, 3.0]));
    }

    #[test]
    fn an_outline_follows_the_ground_closely() {
        let points = outline(&[[0.0, 0.0], [10.0, 0.0]], false, 2.0);
        assert_eq!((points.len(), points[5]), (6, [10.0, 0.0]));
        let closed = outline(&corners([0.0; 2], [1.0, 1.0], 0.0), true, 2.0);
        assert_eq!((closed.len(), closed[0]), (5, closed[4]));
        assert_eq!(outline(&[], false, 1.0), Vec::<Place>::new());
    }
}
