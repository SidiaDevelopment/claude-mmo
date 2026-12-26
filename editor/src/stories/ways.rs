//! The lines of a story as they are drawn: where each begins and ends, and a
//! curve or a way with round corners between.

use std::collections::{BTreeSet, HashMap};
use std::hash::{DefaultHasher, Hash, Hasher};

use engine::egui::{epaint::CubicBezierShape, pos2, vec2, Color32, Pos2, Rect, Stroke};
use story::file::StoryFile;
use story::{Held, NodeId, SlotAt, SlotType};

use super::boxes::{Boxes, Drawn};
use super::graph::{self, Pin, Wire};
use super::groups::Folds;
use super::route::{self, Routes, Side, Tip, Want};

/// The ways of the lines of the open story.
#[derive(Default)]
pub struct Ways {
    routes: Routes,
    /// For which places of the boxes they were found.
    of: u64,
}

type Ats = HashMap<NodeId, [i32; 2]>;

impl Ways {
    /// To be called once in every frame. `titles`: where the lanes are named.
    /// `moving`: boxes that are held; the lines of all others wait until they
    /// are let go.
    pub fn update(
        &mut self,
        story: &StoryFile,
        boxes: &Boxes,
        titles: &[Rect],
        moving: Option<&BTreeSet<NodeId>>,
        folds: &Folds,
    ) {
        let mut hasher = DefaultHasher::new();
        boxes.version.hash(&mut hasher);
        for node in &story.nodes {
            node.at.hash(&mut hasher);
        }
        moving.is_some().hash(&mut hasher);
        folds.mark(&mut hasher);
        for title in titles {
            // Notes are among them, and can be moved.
            title.min.x.to_bits().hash(&mut hasher);
            title.min.y.to_bits().hash(&mut hasher);
            title.max.x.to_bits().hash(&mut hasher);
        }
        let of = hasher.finish();
        if self.of == of {
            return;
        }
        self.of = of;
        let ats: Ats = story.nodes.iter().map(|node| (node.id, node.at)).collect();
        let mut rects: Vec<Rect> = folds.blocks.iter().map(|block| block.rect).collect();
        for node in story.nodes.iter().filter(|n| !folds.hides(n.id)) {
            let Some(drawn) = boxes.get(node.id) else {
                continue;
            };
            rects.push(drawn.rect(node.at));
            let empty = node.kind.slots().into_iter();
            let empty = empty.filter(|slot| slot.holds == Held::Empty);
            rects.extend(empty.filter_map(|slot| drawn.always(node.at, slot.at)));
        }
        let ids = |wire: &Wire| match *wire {
            Wire::Flow(id, pin) => {
                let kind = graph::node(story, id).map(|node| &node.kind);
                [Some(id), kind.and_then(|kind| graph::target(kind, pin))]
            }
            Wire::Value(id, at) => {
                let kind = graph::node(story, id).map(|node| &node.kind);
                [Some(id), kind.and_then(|kind| graph::fed(kind, at))]
            }
        };
        let mut wants = wants(story, boxes, &ats);
        fold(&mut wants, folds, ids);
        if let Some(moving) = moving {
            let near = |(wire, _): &(Wire, Want)| {
                let ends = ids(wire);
                ends.iter().flatten().any(|id| moving.contains(id))
            };
            let make = |_: Wire, want: &Want| draft(want);
            self.routes.follow(wants.into_iter().filter(near), make);
        } else {
            let make = |_: Wire, want: &Want| shape(want, &rects, titles);
            self.routes
                .update(wants.into_iter(), &rects, titles, make, finished);
        }
    }

    pub fn get(&self, wire: Wire) -> Option<&[Pos2]> {
        self.routes.get(wire)
    }

    /// How far to the right words at a place have to begin, so that no line goes
    /// down through their beginning.
    pub fn beside(&self, at: Pos2, most: f32) -> f32 {
        let mut lines: Vec<f32> = Vec::new();
        for (_, path) in self.routes.iter() {
            for part in path.windows(2) {
                let (a, b) = (part[0], part[1]);
                let upright = (a.x - b.x).abs() < 0.1 && a.y.min(b.y) < at.y && a.y.max(b.y) > at.y;
                if upright && a.x > at.x - 5.0 && a.x < at.x + most {
                    lines.push(a.x);
                }
            }
        }
        lines.sort_by(f32::total_cmp);
        let first = lines.into_iter().fold(at.x, |first, line| {
            // Far enough from the beginning they may be crossed.
            if line < first + 30.0 {
                line + 7.0
            } else {
                first
            }
        });
        first.min(at.x + most)
    }

    /// The line at a place, if one is not farther away than this.
    pub fn near(&self, at: Pos2, within: f32) -> Option<Wire> {
        let by = |path: &[Pos2]| {
            if !Rect::from_points(path).expand(within).contains(at) {
                return None;
            }
            let parts = path.windows(2);
            parts
                .map(|part| distance_to(at, part[0], part[1]))
                .min_by(f32::total_cmp)
                .filter(|by| *by <= within)
        };
        let near = self.routes.iter();
        let near = near.filter_map(|(wire, path)| Some((wire, by(path)?)));
        near.min_by(|a, b| a.1.total_cmp(&b.1))
            .map(|(wire, _)| wire)
    }
}

/// Lines to folded groups end at their edges, and those inside are gone.
fn fold(wants: &mut Vec<(Wire, Want)>, folds: &Folds, ids: impl Fn(&Wire) -> [Option<NodeId>; 2]) {
    if folds.blocks.is_empty() {
        return;
    }
    wants.retain_mut(|(wire, want)| {
        let [Some(a), Some(b)] = ids(wire) else {
            return true;
        };
        let (from, to) = match wire {
            Wire::Flow(..) => (a, b),
            Wire::Value(..) => (b, a),
        };
        let Some([start, end]) = folds.ends(*wire, from, to) else {
            return false;
        };
        if let Some(at) = start {
            want.from = Tip {
                at,
                side: Side::Right,
                straight: 14.0,
            };
        }
        if let Some(at) = end {
            want.to = Tip {
                at,
                side: Side::Left,
                straight: 14.0,
            };
        }
        true
    });
}

/// All lines of a story, each with its ends.
fn wants(story: &StoryFile, boxes: &Boxes, ats: &Ats) -> Vec<(Wire, Want)> {
    let mut wants = Vec::new();
    for node in &story.nodes {
        let Some(from) = boxes.get(node.id) else {
            continue;
        };
        for (pin, to) in graph::outputs(&node.kind) {
            let (Some(end), Some(at)) = (boxes.get(to), ats.get(&to)) else {
                continue;
            };
            wants.extend(
                flow((from, node.at), pin, (end, *at)).map(|w| (Wire::Flow(node.id, pin), w)),
            );
        }
        let mut lines: Vec<(SlotAt, NodeId)> = graph::attached(&node.kind).collect();
        // The first is the nearest to the box, so that no line crosses another.
        lines.sort_by_key(|(slot, _)| !matches!(slot, SlotAt::Answer(_)));
        let (mut beside, mut answers) = (0_u8, 0_u8);
        // Beside the words at the answers that have no condition.
        let words = node
            .kind
            .slots()
            .iter()
            .any(|slot| matches!(slot.at, SlotAt::Answer(_)) && slot.holds == Held::Empty);
        for (slot, value) in lines {
            let (Some(start), Some(at)) = (boxes.get(value), ats.get(&value)) else {
                continue;
            };
            let straight = match slot {
                SlotAt::When | SlotAt::Input(_) => 8.0,
                SlotAt::Answer(_) => {
                    answers += 1;
                    let least = if words { 56.0 } else { 14.0 };
                    least + f32::from(answers.min(6) - 1) * 5.0
                }
                _ => {
                    beside += 1;
                    9.0 + f32::from(beside.min(5) - 1) * 5.0
                }
            };
            let want = fed(start, *at, from, node.at, slot, straight);
            wants.extend(want.map(|want| (Wire::Value(node.id, slot), want)));
        }
    }
    wants
}

fn apart(id: NodeId, step: f32) -> f32 {
    f32::from(u8::try_from(id.0 % 3).unwrap_or(0)) * step
}

fn flow((from, at): (&Drawn, [i32; 2]), pin: Pin, (to, to_at): (&Drawn, [i32; 2])) -> Option<Want> {
    let place = from.outputs.iter().position(|(known, _)| *known == pin)?;
    let below = u8::try_from((from.outputs.len() - 1 - place).min(3)).unwrap_or(0);
    Some(Want {
        from: Tip {
            at: from.output(at, pin)?,
            side: if pin == Pin::Done {
                Side::Below
            } else {
                Side::Right
            },
            // Lines to the same box may run together, others beside each
            // other.
            straight: 13.0 + 5.0 * f32::from(below) + apart(to.id, 4.0),
        },
        to: Tip {
            at: to.input(to_at)?,
            side: Side::Left,
            straight: 14.0,
        },
        apart: 16.0 + apart(to.id, 5.0),
        ends: (from.id, Some(to.id)),
    })
}

/// Where the line of a value box leaves it to.
pub fn gives_to(from: &Drawn) -> Side {
    if from.type_ == Some(SlotType::YesNo) {
        Side::Below
    } else {
        Side::Right
    }
}

/// Where the line to a slot comes from.
pub fn comes_from(slot: SlotAt) -> Side {
    match slot {
        SlotAt::When | SlotAt::Input(_) => Side::Above,
        _ => Side::Left,
    }
}

fn fed(
    from: &Drawn,
    at: [i32; 2],
    to: &Drawn,
    to_at: [i32; 2],
    slot: SlotAt,
    straight: f32,
) -> Option<Want> {
    Some(Want {
        from: Tip {
            at: from.gives(at)?,
            side: gives_to(from),
            straight: 8.0,
        },
        to: Tip {
            at: to.slot(to_at, slot)?,
            side: comes_from(slot),
            straight,
        },
        apart: 8.0 + apart(from.id, 3.0),
        ends: (from.id, None),
    })
}

/// A way around everything.
fn shape(want: &Want, boxes: &[Rect], titles: &[Rect]) -> Vec<Pos2> {
    let by = want.to.at - want.from.at;
    let simple = match (want.from.side, want.to.side) {
        (Side::Right, Side::Left) => by.x >= 16.0 && by.y.abs() <= 70.0,
        (Side::Below, Side::Above) => by.y >= 16.0 && by.x.abs() <= 40.0,
        _ => false,
    };
    if simple {
        let curve = draft(want);
        if !route::meets(&curve, boxes) {
            return curve;
        }
    }
    match route::find(want, boxes, titles) {
        Some(corners) => corners,
        // Something lies on one of its ends.
        None => draft(want),
    }
}

/// Round corners for a way that has corners.
fn finished(path: Vec<Pos2>) -> Vec<Pos2> {
    let straight = |part: &[Pos2]| {
        let by = part[1] - part[0];
        by.x.abs() < 0.1 || by.y.abs() < 0.1
    };
    if path.windows(2).all(straight) {
        rounded(&path)
    } else {
        path
    }
}

/// A curve that minds nothing: while an end is moved.
pub fn draft(want: &Want) -> Vec<Pos2> {
    let by = want.to.at - want.from.at;
    if (want.from.side, want.to.side) == (Side::Right, Side::Left) && by.y.abs() < 0.6 && by.x > 0.0
    {
        return vec![want.from.at, want.to.at];
    }
    let pull = |side: Side| match side {
        Side::Left | Side::Right if by.x >= 0.0 => (by.x * 0.5).clamp(18.0, 140.0),
        Side::Left | Side::Right => (by.x.abs() * 0.4 + 40.0).min(220.0),
        Side::Above | Side::Below if by.y >= 0.0 => (by.y * 0.5).clamp(10.0, 120.0),
        Side::Above | Side::Below => (by.y.abs() * 0.4 + 40.0).min(200.0),
    };
    let away = |tip: Tip| {
        let pull = pull(tip.side);
        tip.at
            + match tip.side {
                Side::Left => vec2(-pull, 0.0),
                Side::Right => vec2(pull, 0.0),
                Side::Above => vec2(0.0, -pull),
                Side::Below => vec2(0.0, pull),
            }
    };
    curved([want.from.at, away(want.from), away(want.to), want.to.at])
}

pub fn distance_to(point: Pos2, a: Pos2, b: Pos2) -> f32 {
    let (way, to) = (b - a, point - a);
    let along = to.dot(way) / way.length_sq().max(1e-6);
    (to - way * along.clamp(0.0, 1.0)).length()
}

/// Points along a curve.
pub fn curved(points: [Pos2; 4]) -> Vec<Pos2> {
    let none = (Color32::TRANSPARENT, Stroke::NONE);
    let curve = CubicBezierShape::from_points_stroke(points, false, none.0, none.1);
    (0..=24_u8)
        .map(|step| curve.sample(f32::from(step) / 24.0))
        .collect()
}

/// Straight lines with round corners.
fn rounded(points: &[Pos2]) -> Vec<Pos2> {
    let mut path: Vec<Pos2> = points.first().copied().into_iter().collect();
    for corner in points.windows(3) {
        let [before, at, after] = [corner[0], corner[1], corner[2]];
        let (back, on) = (before - at, after - at);
        let radius = 12.0_f32.min(back.length() * 0.5).min(on.length() * 0.5);
        let start = at + back.normalized() * radius;
        let end = at + on.normalized() * radius;
        path.extend((0..=5_u8).map(|step| {
            let t = f32::from(step) / 5.0;
            start.lerp(at, t).lerp(at.lerp(end, t), t)
        }));
    }
    path.extend(points.last());
    path
}

/// How long a way is, and the place in its middle.
pub fn middle(path: &[Pos2]) -> (f32, Pos2) {
    let parts = || path.windows(2).map(|part| (part[0], part[1]));
    let length: f32 = parts().map(|(a, b)| a.distance(b)).sum();
    let mut left = length * 0.5;
    for (a, b) in parts() {
        let by = a.distance(b);
        if by >= left && by > 0.0 {
            return (length, a.lerp(b, left / by));
        }
        left -= by;
    }
    (length, path.first().copied().unwrap_or(pos2(0.0, 0.0)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_middle_of_a_way() {
        let path = [pos2(0.0, 0.0), pos2(10.0, 0.0), pos2(10.0, 30.0)];
        assert_eq!(middle(&path), (40.0, pos2(10.0, 10.0)));
        assert_eq!(middle(&[]).0, 0.0);
    }

    #[test]
    fn corners_are_round_and_ends_stay() {
        let path = rounded(&[pos2(0.0, 0.0), pos2(50.0, 0.0), pos2(50.0, 50.0)]);
        assert_eq!(path.first(), Some(&pos2(0.0, 0.0)));
        assert_eq!(path.last(), Some(&pos2(50.0, 50.0)));
        assert!(path.iter().all(|at| at.distance(pos2(50.0, 0.0)) > 3.0));
    }
}
