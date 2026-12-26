//! Groups of boxes on the canvas: their frames, what a folded one looks like,
//! and what goes into them and out of them. All in the measure of the canvas.

use std::collections::{BTreeSet, HashMap};
use std::hash::{Hash, Hasher};

use engine::egui::{pos2, vec2, Color32, Pos2, Rect};
use story::file::StoryFile;
use story::{Group, NodeId, SlotType};

use super::boxes::{corner, Boxes};
use super::graph::{self, Wire};
use super::words::{short, Words};

/// What a group or a note can look like, and what that is called.
pub const COLOURS: [(&str, &str); 8] = [
    ("#c08040", "orange"),
    ("#a04040", "red"),
    ("#b0a040", "yellow"),
    ("#4c9a5c", "green"),
    ("#3f9aa0", "teal"),
    ("#4a78b8", "blue"),
    ("#8a62b8", "purple"),
    ("#808890", "gray"),
];

/// Between the boxes of a group and its frame.
const AROUND: f32 = 14.0;
/// The bar with the name of a group.
pub const TITLE: f32 = 26.0;
/// The place at its left that folds it.
pub const FOLD: f32 = 24.0;
const BLOCK_WIDTH: f32 = 300.0;
const BLOCK_ROW: f32 = 20.0;
/// How far a box can be dragged out of the frame of its group and still stay
/// in it.
const STAYS: f32 = 40.0;

/// "#rrggbb". An empty or unknown one is gray.
pub fn rgb(colour: &str) -> Color32 {
    let number = colour.strip_prefix('#').filter(|text| text.len() == 6);
    let number = number.and_then(|text| u32::from_str_radix(text, 16).ok());
    let [_, r, g, b] = number.unwrap_or(0x0080_8890).to_be_bytes();
    Color32::from_rgb(r, g, b)
}

/// Around all boxes of a group. None: it has none.
pub fn frame(story: &StoryFile, boxes: &Boxes, group: &Group) -> Option<Rect> {
    let inside = story.nodes.iter().filter(|n| group.nodes.contains(&n.id));
    let rects = inside.map(|node| Rect::from_min_size(corner(node.at), boxes.size(node.id)));
    Some(framed(rects.reduce(Rect::union)?))
}

/// The frame of a group whose boxes are all in here.
pub fn framed(inside: Rect) -> Rect {
    let all = inside.expand(AROUND);
    Rect::from_min_max(all.min - vec2(0.0, TITLE), all.max)
}

/// A place at the edge of a folded group where a line crosses it.
#[derive(Clone, Debug)]
pub struct Pin {
    pub at: Pos2,
    pub name: String,
    /// What a value line gives there. None: a line to a next box.
    pub type_: Option<SlotType>,
    /// Out of the group, at its right.
    pub out: bool,
}

/// A folded group: one block instead of its boxes.
#[derive(Clone, Debug)]
pub struct Block {
    pub group: u32,
    pub rect: Rect,
    pub pins: Vec<Pin>,
    pub many: usize,
}

/// All folded groups of a story.
#[derive(Clone, Debug, Default)]
pub struct Folds {
    pub blocks: Vec<Block>,
    hidden: HashMap<NodeId, usize>,
    starts: HashMap<Wire, Pos2>,
    ends: HashMap<Wire, Pos2>,
}

/// The two ends of a line that crosses the edge of a group.
struct Crossing {
    wire: Wire,
    from: NodeId,
    to: NodeId,
}

impl Folds {
    /// `open`: groups that are looked into although they are folded.
    pub fn of(words: Words, boxes: &Boxes, open: &BTreeSet<u32>) -> Self {
        let story = words.story;
        let mut folds = Self::default();
        for group in &story.canvas.groups {
            if !group.folded || open.contains(&group.id) {
                continue;
            }
            let Some(frame) = frame(story, boxes, group) else {
                continue;
            };
            let index = folds.blocks.len();
            for id in &group.nodes {
                folds.hidden.insert(*id, index);
            }
            folds.blocks.push(Block {
                group: group.id,
                rect: Rect::from_min_size(frame.min, vec2(BLOCK_WIDTH, TITLE + BLOCK_ROW)),
                pins: Vec::new(),
                many: group.nodes.len(),
            });
        }
        if folds.blocks.is_empty() {
            return folds;
        }
        for node in &story.nodes {
            let flows = graph::outputs(&node.kind).map(|(pin, to)| Crossing {
                wire: Wire::Flow(node.id, pin),
                from: node.id,
                to,
            });
            let values = graph::attached(&node.kind).map(|(slot, value)| Crossing {
                wire: Wire::Value(node.id, slot),
                from: value,
                to: node.id,
            });
            for line in flows.chain(values) {
                folds.cross(words, &line);
            }
        }
        for block in &mut folds.blocks {
            let rows = |out: bool| block.pins.iter().filter(|pin| pin.out == out).count();
            #[expect(clippy::cast_precision_loss, reason = "there are not many")]
            let rows = rows(true).max(rows(false)).max(1) as f32;
            block.rect.max.y = block.rect.min.y + TITLE + rows * BLOCK_ROW + 6.0;
        }
        folds
    }

    fn cross(&mut self, words: Words, line: &Crossing) {
        let (from, to) = (self.hidden.get(&line.from), self.hidden.get(&line.to));
        let (from, to) = (from.copied(), to.copied());
        if from == to {
            return;
        }
        let kind = |id| graph::node(words.story, id).map(|node| &node.kind);
        let type_ = match line.wire {
            Wire::Value(..) => kind(line.from).and_then(story::file::Kind::gives),
            Wire::Flow(..) => None,
        };
        let called = |id: NodeId| {
            let kind = kind(id)?;
            let brief = if kind.is_value() {
                words.plain().value_box(kind).unwrap_or_default()
            } else {
                words.brief(kind)
            };
            Some(if brief.trim().is_empty() {
                words.content(kind).title
            } else {
                brief
            })
        };
        if let Some(index) = from {
            let own = match line.wire {
                Wire::Flow(id, pin) => kind(id).and_then(|kind| {
                    let pins = words.content(kind).pins.into_iter();
                    let mut names = pins.filter(|(known, _)| *known == pin);
                    names.next().map(|(_, name)| name)
                }),
                Wire::Value(..) => None,
            };
            let name = own.filter(|name| !name.is_empty());
            // A way out that has no name of its own is called after where it
            // leads.
            let name = name.or_else(|| match line.wire {
                Wire::Flow(..) => kind(line.to).map(|to| words.content(to).title),
                Wire::Value(..) => called(line.from),
            });
            let name = name.unwrap_or_default();
            // What leaves the same place is one pin.
            let known = self
                .starts
                .iter()
                .find(|(wire, _)| match (**wire, line.wire) {
                    (Wire::Value(id, slot), Wire::Value(..)) => {
                        let fed = kind(id).and_then(|kind| graph::fed(kind, slot));
                        fed == Some(line.from)
                    }
                    (known, new) => known == new,
                });
            let at = known.map(|(_, at)| *at);
            let at = at.unwrap_or_else(|| self.blocks[index].add(name, type_, true));
            self.starts.insert(line.wire, at);
        }
        if let Some(index) = to {
            let name = match line.wire {
                Wire::Flow(..) => called(line.to).unwrap_or_default(),
                Wire::Value(..) => called(line.from).unwrap_or_default(),
            };
            let known = self
                .ends
                .iter()
                .find(|(wire, _)| match (**wire, line.wire) {
                    (Wire::Flow(id, pin), Wire::Flow(..)) => {
                        kind(id).and_then(|kind| graph::target(kind, pin)) == Some(line.to)
                    }
                    (Wire::Value(id, slot), Wire::Value(..)) => {
                        let same = self.hidden.get(&id) == Some(&index);
                        let fed = kind(id).and_then(|kind| graph::fed(kind, slot));
                        same && fed == Some(line.from)
                    }
                    _ => false,
                });
            let at = known.map(|(_, at)| *at);
            let at = at.unwrap_or_else(|| self.blocks[index].add(name, type_, false));
            self.ends.insert(line.wire, at);
        }
    }

    pub fn hides(&self, id: NodeId) -> bool {
        self.hidden.contains_key(&id)
    }

    /// The block that a box is in.
    pub fn block_of(&self, id: NodeId) -> Option<&Block> {
        self.blocks.get(*self.hidden.get(&id)?)
    }

    /// Where a line begins, and where it ends, if that is at a folded group.
    /// None: it is wholly inside of one.
    pub fn ends(&self, wire: Wire, from: NodeId, to: NodeId) -> Option<[Option<Pos2>; 2]> {
        let (a, b) = (self.hidden.get(&from), self.hidden.get(&to));
        if a.is_some() && a == b {
            return None;
        }
        Some([
            self.starts.get(&wire).copied(),
            self.ends.get(&wire).copied(),
        ])
    }

    /// What the ways of the lines depend on, besides the boxes.
    pub fn mark(&self, hasher: &mut impl Hasher) {
        for block in &self.blocks {
            block.group.hash(hasher);
            block.many.hash(hasher);
            block.rect.min.x.to_bits().hash(hasher);
            block.rect.min.y.to_bits().hash(hasher);
        }
    }
}

impl Block {
    fn add(&mut self, name: String, type_: Option<SlotType>, out: bool) -> Pos2 {
        let above = self.pins.iter().filter(|pin| pin.out == out).count();
        #[expect(clippy::cast_precision_loss, reason = "there are not many")]
        let y = self.rect.top() + TITLE + 3.0 + BLOCK_ROW * (above as f32 + 0.5);
        let x = if out {
            self.rect.right()
        } else {
            self.rect.left()
        };
        let at = pos2(x, y);
        self.pins.push(Pin {
            at,
            name: short(&name.replace('\n', " "), 60),
            type_,
            out,
        });
        at
    }
}

/// Makes a group of these boxes, which leave the ones they are in. None: there
/// are no boxes.
pub fn make(story: &mut StoryFile, ids: &BTreeSet<NodeId>) -> Option<u32> {
    let nodes = story.nodes.iter().map(|node| node.id);
    let nodes: Vec<NodeId> = nodes.filter(|id| ids.contains(id)).collect();
    if nodes.is_empty() {
        return None;
    }
    let id = story.canvas.new_group_id();
    let used = |colour: &str| {
        let groups = story.canvas.groups.iter();
        groups.filter(|group| group.colour == colour).count()
    };
    let colour = COLOURS.iter().min_by_key(|(colour, _)| used(colour));
    let colour = colour.map_or("", |(colour, _)| colour).to_owned();
    for node in &nodes {
        put(story, *node, None);
    }
    story.canvas.groups.push(Group {
        id,
        name: format!("Group {id}"),
        colour,
        nodes,
        folded: false,
    });
    Some(id)
}

/// Puts a box into a group, or into none. Groups in which nothing is left are
/// gone.
pub fn put(story: &mut StoryFile, node: NodeId, into: Option<u32>) {
    for group in &mut story.canvas.groups {
        if Some(group.id) == into {
            if !group.nodes.contains(&node) {
                group.nodes.push(node);
            }
        } else {
            group.nodes.retain(|id| *id != node);
        }
    }
    story.canvas.groups.retain(|group| !group.nodes.is_empty());
}

/// Folds all groups, or unfolds all if they are folded.
pub fn fold_all(story: &mut StoryFile) {
    let fold = story.canvas.groups.iter().any(|group| !group.folded);
    for group in &mut story.canvas.groups {
        group.folded = fold;
    }
}

/// The group that boxes are in when they are let go at this place. `frames`:
/// as they were when the drag began. `now`: the group they are in.
pub fn at(frames: &[(u32, Rect)], place: Pos2, now: Option<u32>) -> Option<u32> {
    let own = frames.iter().find(|(id, _)| Some(*id) == now);
    if own.is_some_and(|(_, frame)| frame.expand(STAYS).contains(place)) {
        return now;
    }
    let here = frames.iter().filter(|(_, frame)| frame.contains(place));
    let nearest = here.min_by(|a, b| a.1.area().total_cmp(&b.1.area()));
    nearest.map(|(id, _)| *id)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::stories::testing::example;

    fn set(ids: &[u16]) -> BTreeSet<NodeId> {
        ids.iter().map(|id| NodeId(*id)).collect()
    }

    #[test]
    fn a_box_is_in_one_group_at_most() {
        let mut story = example("flour_for_the_baker");
        let first = make(&mut story, &set(&[1, 2, 3])).unwrap();
        let second = make(&mut story, &set(&[3, 4])).unwrap();
        assert_ne!(first, second);
        let of = |story: &StoryFile, id| story.canvas.group_of(NodeId(id)).map(|group| group.id);
        assert_eq!((of(&story, 2), of(&story, 3)), (Some(first), Some(second)));
        put(&mut story, NodeId(4), Some(first));
        put(&mut story, NodeId(3), None);
        assert_eq!(story.canvas.groups.len(), 1, "an empty one is gone");
        assert_eq!(make(&mut story, &set(&[])), None);
        let colours: Vec<_> = story.canvas.groups.iter().map(|g| &g.colour).collect();
        assert_eq!(colours, [COLOURS[0].0]);
    }

    #[test]
    fn boxes_go_into_the_smallest_group_and_leave_theirs_only_far_away() {
        let rect = |x, w| Rect::from_min_size(pos2(x, 0.0), vec2(w, 100.0));
        let frames = [(1, rect(0.0, 500.0)), (2, rect(100.0, 50.0))];
        assert_eq!(at(&frames, pos2(120.0, 50.0), None), Some(2));
        assert_eq!(at(&frames, pos2(300.0, 50.0), None), Some(1));
        assert_eq!(at(&frames, pos2(530.0, 50.0), Some(1)), Some(1));
        assert_eq!(at(&frames, pos2(530.0, 50.0), None), None);
        assert_eq!(at(&frames, pos2(600.0, 50.0), Some(1)), None);
    }

    #[test]
    fn colours_are_read() {
        assert_eq!(rgb("#c08040"), Color32::from_rgb(192, 128, 64));
        assert_eq!(rgb(""), rgb("#808890"));
        assert_eq!(rgb("#zz0000"), rgb(""));
    }
}
