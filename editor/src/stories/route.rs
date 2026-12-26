//! The ways of the lines around the boxes: a line never passes behind a box
//! if there is any way around. As a plain function, and a table that keeps
//! what was found until something in the way of a line moves.

use std::cmp::Reverse;
use std::collections::{BinaryHeap, HashMap};
use std::hash::{DefaultHasher, Hash, Hasher};

use engine::egui::{pos2, vec2, Pos2, Rect, Vec2};

use story::NodeId;

use super::graph::Wire;

/// Where a line leaves its beginning to, or arrives at its end from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Side {
    Left,
    Right,
    Above,
    Below,
}

impl Side {
    fn out(self) -> Vec2 {
        match self {
            Self::Left => vec2(-1.0, 0.0),
            Self::Right => vec2(1.0, 0.0),
            Self::Above => vec2(0.0, -1.0),
            Self::Below => vec2(0.0, 1.0),
        }
    }

    fn is_level(self) -> bool {
        matches!(self, Self::Left | Self::Right)
    }
}

/// One end of a line.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Tip {
    pub at: Pos2,
    pub side: Side,
    /// So far it goes straight, before it may turn.
    pub straight: f32,
}

impl Tip {
    fn turn(self) -> Pos2 {
        self.at + self.side.out() * self.straight
    }
}

pub type Ends = (NodeId, Option<NodeId>);

/// A line that wants to go from one place to another.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Want {
    pub from: Tip,
    pub to: Tip,
    /// How far it stays from the boxes that it goes around. Different ones
    /// beside each other.
    pub apart: f32,
    /// What it leaves, and what it leads to if other lines may join it there.
    /// Those that share one of them may run together, others beside each other.
    pub ends: Ends,
}

/// The least that any line stays from a box.
const LEAST: f32 = 7.0;
/// What a corner costs, as a way of this length.
const CORNER: f32 = 34.0;
/// What it costs to go through something that it should rather not.
const THROUGH: f32 = 500.0;
/// How far around its two ends a line looks for a way.
const AROUND: f32 = 340.0;
/// Most boxes that one line looks at. More are only in stories that nobody
/// could read.
const MOST: usize = 160;

/// The part of the canvas in which a line looks for its way.
fn area(want: &Want) -> Rect {
    Rect::from_two_pos(want.from.at, want.to.at).expand(AROUND)
}

/// The corners of the way of a line, both ends included. `boxes`: what it goes
/// around. `rather`: what it goes around if that is not much farther. None:
/// there is no way, as something lies on one of its ends.
pub fn find(want: &Want, boxes: &[Rect], rather: &[Rect]) -> Option<Vec<Pos2>> {
    let area = area(want);
    let mut near: Vec<Rect> = boxes
        .iter()
        .copied()
        .filter(|rect| rect.intersects(area))
        .collect();
    if near.len() > MOST {
        let middle = Rect::from_two_pos(want.from.at, want.to.at);
        near.sort_by(|a, b| {
            let by = |rect: &Rect| middle.distance_sq_to_pos(rect.center());
            by(a).total_cmp(&by(b))
        });
        near.truncate(MOST);
    }
    let rather: Vec<Rect> = rather
        .iter()
        .copied()
        .filter(|rect| rect.intersects(area))
        .collect();
    let way = search(want, &near, &rather, want.apart);
    way.or_else(|| search(want, &near, &rather, LEAST))
}

/// The lines of a net: every way goes along them.
struct Net {
    x: Vec<f32>,
    y: Vec<f32>,
    /// For each place whether the way from there to the next one at its right,
    /// and to the next one below, is shut, and what it costs more.
    right: Vec<f32>,
    down: Vec<f32>,
}

const SHUT: f32 = f32::INFINITY;

fn sorted(mut all: Vec<f32>) -> Vec<f32> {
    all.sort_by(f32::total_cmp);
    all.dedup_by(|a, b| (*a - *b).abs() < 0.5);
    all
}

impl Net {
    fn new(want: &Want, boxes: &[Rect], rather: &[Rect], apart: f32) -> Self {
        let (start, stop) = (want.from.turn(), want.to.turn());
        let mut x = vec![start.x, stop.x];
        let mut y = vec![start.y, stop.y];
        for rect in boxes.iter().chain(rather) {
            x.extend([rect.left() - apart, rect.right() + apart]);
            y.extend([rect.top() - apart, rect.bottom() + apart]);
        }
        let (x, y) = (sorted(x), sorted(y));
        let many = x.len() * y.len();
        let mut net = Self {
            right: vec![0.0; many],
            down: vec![0.0; many],
            x,
            y,
        };
        // A little less than how far the lines of the net are from it.
        let shut = apart.min(LEAST) - 1.0;
        for (rects, cost, apart) in [(boxes, SHUT, shut), (rather, THROUGH, 0.0)] {
            for rect in rects {
                net.close(rect.expand(apart), cost);
            }
        }
        net
    }

    fn close(&mut self, rect: Rect, cost: f32) {
        let wide = self.x.len();
        let first = |all: &[f32], from: f32| all.partition_point(|at| *at <= from);
        let last = |all: &[f32], to: f32| all.partition_point(|at| *at < to);
        // Those that go through the inside.
        let (x0, x1) = (first(&self.x, rect.left()), last(&self.x, rect.right()));
        let (y0, y1) = (first(&self.y, rect.top()), last(&self.y, rect.bottom()));
        for y in y0..y1 {
            for x in x0.saturating_sub(1)..x1.min(wide - 1) {
                self.right[y * wide + x] += cost;
            }
        }
        for y in y0.saturating_sub(1)..y1.min(self.y.len() - 1) {
            for x in x0..x1 {
                self.down[y * wide + x] += cost;
            }
        }
    }
}

/// A place of the net, and whether the way arrived there sideways.
type Place = (usize, bool);

fn search(want: &Want, boxes: &[Rect], rather: &[Rect], apart: f32) -> Option<Vec<Pos2>> {
    let net = Net::new(want, boxes, rather, apart);
    let (wide, high) = (net.x.len(), net.y.len());
    let find = |at: Pos2| {
        let near = |all: &[f32], to: f32| all.iter().position(|at| (*at - to).abs() < 0.5);
        Some(near(&net.y, at.y)? * wide + near(&net.x, at.x)?)
    };
    let (start, stop) = (find(want.from.turn())?, find(want.to.turn())?);
    let at = |index: usize| pos2(net.x[index % wide], net.y[index / wide]);
    let slot = |(index, level): Place| index * 2 + usize::from(level);
    let mut costs = vec![f32::INFINITY; wide * high * 2];
    let mut before: Vec<Option<Place>> = vec![None; wide * high * 2];
    let mut open: BinaryHeap<(Reverse<u32>, Place)> = BinaryHeap::new();
    let goal = at(stop);
    // Whole tenths, as numbers with a point cannot be put in order.
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "a cast stops at the ends"
    )]
    let rank = |cost: f32, index: usize| {
        let left = at(index) - goal;
        Reverse(((cost + left.x.abs() + left.y.abs()) * 10.0) as u32)
    };
    let begin = (start, want.from.side.is_level());
    costs[slot(begin)] = 0.0;
    open.push((rank(0.0, start), begin));
    let ends_level = want.to.side.is_level();
    while let Some((guess, place)) = open.pop() {
        let (index, level) = place;
        let cost = costs[slot(place)];
        if index == stop && level == ends_level {
            let mut path = vec![want.to.at, goal];
            let mut now = place;
            while let Some(from) = before[slot(now)] {
                path.push(at(from.0));
                now = from;
            }
            path.push(want.from.at);
            path.reverse();
            return Some(straightened(path));
        }
        if rank(cost, index) > guess {
            // A shorter way there was found since.
            continue;
        }
        let mut reach = |to: Place, more: f32| {
            let new = cost + more;
            if new < costs[slot(to)] {
                costs[slot(to)] = new;
                before[slot(to)] = Some(place);
                open.push((rank(new, to.0), to));
            }
        };
        let (x, y) = (index % wide, index / wide);
        // A turn, where it stands.
        reach((index, !level), CORNER);
        if level {
            let mut go = |from: usize, to: usize| {
                let more = net.right[from] + (net.x[from % wide + 1] - net.x[from % wide]);
                if more.is_finite() {
                    reach((to, true), more);
                }
            };
            if x + 1 < wide {
                go(index, index + 1);
            }
            if x > 0 {
                go(index - 1, index - 1);
            }
        } else {
            let mut go = |from: usize, to: usize| {
                let more = net.down[from] + (net.y[from / wide + 1] - net.y[from / wide]);
                if more.is_finite() {
                    reach((to, false), more);
                }
            };
            if y + 1 < high {
                go(index, index + wide);
            }
            if y > 0 {
                go(index - wide, index - wide);
            }
        }
    }
    None
}

/// Without the places at which it only goes on.
fn straightened(path: Vec<Pos2>) -> Vec<Pos2> {
    let mut corners: Vec<Pos2> = Vec::new();
    for at in path {
        if corners.last().is_some_and(|last| last.distance(at) < 0.1) {
            continue;
        }
        if let [.., before, last] = corners[..] {
            let level = (before.y - last.y).abs() < 0.1 && (last.y - at.y).abs() < 0.1;
            let upright = (before.x - last.x).abs() < 0.1 && (last.x - at.x).abs() < 0.1;
            if level || upright {
                corners.pop();
            }
        }
        corners.push(at);
    }
    corners
}

/// Whether a way goes through any of these.
pub fn meets(path: &[Pos2], rects: &[Rect]) -> bool {
    let through = |rect: &Rect| path.windows(2).any(|part| crosses(rect, part[0], part[1]));
    rects.iter().any(through)
}

/// Whether a straight line goes through the inside of a box.
fn crosses(rect: &Rect, a: Pos2, b: Pos2) -> bool {
    let by = b - a;
    let (mut from, mut to) = (0.0_f32, 1.0_f32);
    for (start, way, low, high) in [
        (a.x, by.x, rect.min.x, rect.max.x),
        (a.y, by.y, rect.min.y, rect.max.y),
    ] {
        if way.abs() < 1e-6 {
            if start <= low || start >= high {
                return false;
            }
            continue;
        }
        let (one, two) = ((low - start) / way, (high - start) / way);
        from = from.max(one.min(two));
        to = to.min(one.max(two));
    }
    from < to
}

/// How close two lines may come before they look like one.
const TOGETHER: f32 = 3.5;
/// How far one of them is moved then.
const BESIDE: f32 = 5.0;

/// A straight part of a way that is drawn already.
struct Part {
    level: bool,
    /// Its height if it is level, otherwise how far to the right it is.
    at: f32,
    from: f32,
    to: f32,
    ends: Ends,
}

impl Part {
    fn of(a: Pos2, b: Pos2, ends: Ends) -> Option<Self> {
        let by = b - a;
        let (level, at, one, two) = if by.y.abs() < 0.1 {
            (true, a.y, a.x, b.x)
        } else if by.x.abs() < 0.1 {
            (false, a.x, a.y, b.y)
        } else {
            return None;
        };
        let (from, to) = (one.min(two), one.max(two));
        (to - from > 8.0).then_some(Self {
            level,
            at,
            from,
            to,
            ends,
        })
    }

    /// Whether the two would look like one line.
    fn hides(&self, other: &Self) -> bool {
        self.level == other.level
            && (self.at - other.at).abs() < TOGETHER
            && self.to.min(other.to) - self.from.max(other.from) > 8.0
            && self.ends.0 != other.ends.0
            && (self.ends.1.is_none() || self.ends.1 != other.ends.1)
    }
}

/// The ways moved a little where one would run on top of another that has
/// nothing to do with it. Never into a box.
fn spread(ways: &mut [(Wire, Ends, Vec<Pos2>)], boxes: &[Rect]) {
    let mut there: Vec<Part> = Vec::new();
    for (_, ends, path) in ways {
        // The first and the last part belong to the pins.
        for i in 1..path.len().saturating_sub(2) {
            let Some(part) = Part::of(path[i], path[i + 1], *ends) else {
                continue;
            };
            if !there.iter().any(|other| other.hides(&part)) {
                continue;
            }
            let aside = if part.level {
                vec2(0.0, BESIDE)
            } else {
                vec2(BESIDE, 0.0)
            };
            let moved = [1.0, -1.0, 2.0, -2.0, 3.0, -3.0].iter().find_map(|by| {
                let (a, b) = (path[i] + aside * *by, path[i + 1] + aside * *by);
                // Neither of the parts beside it may turn around.
                let before = (a - path[i - 1]).dot(path[i] - path[i - 1]) > 4.0;
                let after = (path[i + 2] - b).dot(path[i + 2] - path[i + 1]) > 4.0;
                let part = Part::of(a, b, *ends)?;
                let free = !there.iter().any(|other| other.hides(&part))
                    && !meets(&[path[i - 1], a, b, path[i + 2]], boxes);
                (before && after && free).then_some([a, b])
            });
            if let Some(moved) = moved {
                path[i..=i + 1].copy_from_slice(&moved);
            }
        }
        let parts = path.windows(2);
        there.extend(parts.filter_map(|part| Part::of(part[0], part[1], *ends)));
    }
}

/// The ways of all lines of a story.
#[derive(Default)]
pub struct Routes {
    /// Each found alone.
    ways: HashMap<Wire, Way>,
    /// As they are drawn: beside each other.
    drawn: HashMap<Wire, Vec<Pos2>>,
}

struct Way {
    /// For which ends, and with what around, it was found.
    of: u64,
    path: Vec<Pos2>,
}

fn round(at: f32) -> i32 {
    #[expect(clippy::cast_possible_truncation, reason = "a cast stops at the ends")]
    let at = (at * 4.0).round() as i32;
    at
}

fn fingerprint(want: &Want, near: &mut dyn Iterator<Item = &Rect>) -> u64 {
    let mut hasher = DefaultHasher::new();
    for tip in [want.from, want.to] {
        (round(tip.at.x), round(tip.at.y), round(tip.straight)).hash(&mut hasher);
    }
    for rect in near {
        let [min, max] = [rect.min, rect.max];
        [min.x, min.y, max.x, max.y].map(round).hash(&mut hasher);
    }
    hasher.finish()
}

impl Routes {
    /// Finds the ways of these lines, and of no other. `make` works out the
    /// way, for those for which something has changed.
    pub fn update(
        &mut self,
        wants: impl Iterator<Item = (Wire, Want)>,
        boxes: &[Rect],
        rather: &[Rect],
        make: impl Fn(Wire, &Want) -> Vec<Pos2>,
        finish: impl Fn(Vec<Pos2>) -> Vec<Pos2>,
    ) {
        let mut all_ways = Vec::new();
        let mut before = std::mem::take(&mut self.ways);
        for (wire, want) in wants {
            let area = area(&want);
            let all = boxes.iter().chain(rather);
            let of = fingerprint(&want, &mut all.filter(|rect| rect.intersects(area)));
            let known = before.remove(&wire).filter(|way| way.of == of);
            let way = known.unwrap_or_else(|| Way {
                of,
                path: make(wire, &want),
            });
            all_ways.push((wire, want.ends, way.path.clone()));
            self.ways.insert(wire, way);
        }
        spread(&mut all_ways, boxes);
        let drawn = all_ways.into_iter();
        self.drawn = drawn.map(|(wire, _, path)| (wire, finish(path))).collect();
    }

    /// Only these lines are looked at again: for while boxes are moved.
    pub fn follow(
        &mut self,
        wants: impl Iterator<Item = (Wire, Want)>,
        make: impl Fn(Wire, &Want) -> Vec<Pos2>,
    ) {
        for (wire, want) in wants {
            let path = make(wire, &want);
            self.drawn.insert(wire, path);
        }
    }

    pub fn get(&self, wire: Wire) -> Option<&[Pos2]> {
        self.drawn.get(&wire).map(Vec::as_slice)
    }

    pub fn iter(&self) -> impl Iterator<Item = (Wire, &[Pos2])> {
        self.drawn
            .iter()
            .map(|(wire, path)| (*wire, path.as_slice()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rect(x: f32, y: f32, w: f32, h: f32) -> Rect {
        Rect::from_min_size(pos2(x, y), vec2(w, h))
    }

    fn want(from: (f32, f32), to: (f32, f32)) -> Want {
        let tip = |(x, y), side| Tip {
            at: pos2(x, y),
            side,
            straight: 14.0,
        };
        Want {
            from: tip(from, Side::Right),
            to: tip(to, Side::Left),
            apart: 10.0,
            ends: (NodeId(1), None),
        }
    }

    fn check(want: &Want, boxes: &[Rect]) -> Vec<Pos2> {
        let path = find(want, boxes, &[]).expect("a way");
        assert_eq!((path[0], path[path.len() - 1]), (want.from.at, want.to.at));
        assert!(!meets(&path, boxes), "{path:?}");
        for part in path.windows(2) {
            let by = part[1] - part[0];
            assert!(by.x.abs() < 0.1 || by.y.abs() < 0.1, "{path:?}");
        }
        path
    }

    #[test]
    fn a_free_way_is_straight() {
        assert_eq!(check(&want((0.0, 0.0), (300.0, 0.0)), &[]).len(), 2);
        assert_eq!(check(&want((0.0, 0.0), (300.0, 90.0)), &[]).len(), 4);
    }

    #[test]
    fn a_line_goes_around_what_is_between() {
        let boxes = [
            rect(-200.0, -10.0, 200.0, 90.0),
            rect(60.0, -40.0, 200.0, 90.0),
            rect(320.0, -10.0, 200.0, 90.0),
        ];
        let path = check(&want((0.0, 0.0), (320.0, 0.0)), &boxes);
        // Above it, where it is shorter than below.
        assert!(path.iter().all(|at| at.y <= 0.0), "{path:?}");
    }

    #[test]
    fn a_line_back_leaves_the_boxes_in_front() {
        // From the last of three in a row to the first.
        let boxes: Vec<Rect> = (0..3_u8)
            .map(|i| rect(f32::from(i) * 260.0, 0.0, 200.0, 120.0))
            .collect();
        let path = check(&want((720.0, 60.0), (0.0, 12.0)), &boxes);
        assert!(path.iter().all(|at| at.y < 160.0 && at.y > -40.0));
        // The same out of a lane up to the row above it.
        let mut boxes = boxes;
        boxes.push(rect(100.0, 200.0, 200.0, 90.0));
        check(&want((300.0, 212.0), (0.0, 12.0)), &boxes);
    }

    #[test]
    fn what_should_rather_stay_free_is_left_free() {
        let line = want((0.0, 0.0), (300.0, 100.0));
        let word = [rect(-20.0, 40.0, 200.0, 14.0)];
        let path = find(&line, &[], &word).unwrap();
        assert!(!meets(&path, &word), "{path:?}");
        // But not at any price.
        let wall = [rect(-3000.0, 40.0, 6000.0, 14.0)];
        assert!(meets(&find(&line, &[], &wall).unwrap(), &wall));
    }

    #[test]
    fn an_end_below_a_box_has_no_way() {
        let boxes = [rect(200.0, -50.0, 200.0, 100.0)];
        assert_eq!(find(&want((0.0, 0.0), (300.0, 0.0)), &boxes, &[]), None);
    }

    #[test]
    fn lines_that_have_nothing_in_common_run_beside_each_other() {
        let path = |right: f32| {
            vec![
                pos2(0.0, 0.0),
                pos2(20.0, 0.0),
                pos2(20.0, 200.0),
                pos2(right, 200.0),
            ]
        };
        let wire = |id| Wire::Flow(NodeId(id), crate::stories::graph::Pin::Next);
        let mut ways = [
            (wire(1), (NodeId(1), Some(NodeId(2))), path(90.0)),
            (wire(3), (NodeId(3), Some(NodeId(4))), path(90.0)),
            (wire(1), (NodeId(1), Some(NodeId(5))), path(90.0)),
        ];
        // It cannot go to the right.
        let boxes = [rect(23.0, 50.0, 40.0, 60.0)];
        spread(&mut ways, &boxes);
        assert_eq!(ways[0].2, path(90.0));
        assert_eq!(ways[1].2[1..3], [pos2(15.0, 0.0), pos2(15.0, 200.0)]);
        // The first and the third come from the same box.
        assert_eq!(ways[2].2, path(90.0));
    }

    #[test]
    fn ways_are_kept_until_something_near_moves() {
        let line = want((0.0, 0.0), (300.0, 0.0));
        let wire = Wire::Flow(story::NodeId(1), crate::stories::graph::Pin::Next);
        let mut routes = Routes::default();
        let made = std::cell::Cell::new(0);
        let mut update = |boxes: &[Rect]| {
            routes.update(
                [(wire, line)].into_iter(),
                boxes,
                &[],
                |_, want| {
                    made.set(made.get() + 1);
                    find(want, boxes, &[]).unwrap_or_default()
                },
                |path| path,
            );
            made.get()
        };
        assert_eq!(update(&[]), 1);
        assert_eq!(update(&[rect(5000.0, 0.0, 10.0, 10.0)]), 1);
        assert_eq!(update(&[rect(100.0, -20.0, 50.0, 40.0)]), 2);
        assert_eq!(update(&[rect(100.0, -20.0, 50.0, 40.0)]), 2);
    }
}
