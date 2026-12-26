//! Puts the boxes of a story in order: left to right by how far they are from
//! where a run begins, with branches below each other.

use std::collections::{HashMap, HashSet, VecDeque};

use story::file::StoryFile;
use story::NodeId;

use super::graph::{is_entry, outputs, GRID};

/// From the left side of a box to that of the next.
pub const COLUMN: i32 = 240;
/// Free room below a box.
const GAP: i32 = 40;

/// Moves all boxes. `height`: how high a box is drawn.
pub fn arrange(story: &mut StoryFile, height: impl Fn(NodeId) -> f32) {
    let places = places(story, height);
    for node in &mut story.nodes {
        if let Some(at) = places.get(&node.id) {
            node.at = *at;
        }
    }
}

/// A box in the tree of those that were first reached from it.
struct Placed {
    id: NodeId,
    parent: Option<usize>,
    column: i32,
    children: Vec<usize>,
}

fn places(story: &StoryFile, height: impl Fn(NodeId) -> f32) -> HashMap<NodeId, [i32; 2]> {
    let kinds: HashMap<_, _> = story.nodes.iter().map(|n| (n.id, &n.kind)).collect();
    // The entries stay in the order in which they stand now.
    let mut entries: Vec<_> = story.nodes.iter().filter(|n| is_entry(&n.kind)).collect();
    entries.sort_by_key(|node| (node.at[1], node.at[0], node.id));
    let roots = entries.iter().map(|node| node.id);
    // Then what no entry leads to: first what nothing at all leads to.
    let led_to: HashSet<NodeId> = story
        .nodes
        .iter()
        .flat_map(|node| outputs(&node.kind).map(|(_, to)| to))
        .collect();
    let (mut others, led): (Vec<NodeId>, Vec<NodeId>) = story
        .nodes
        .iter()
        .map(|node| node.id)
        .partition(|id| !led_to.contains(id));
    others.extend(led);

    let mut tree: Vec<Placed> = Vec::new();
    let mut known: HashSet<NodeId> = HashSet::new();
    let mut open: VecDeque<usize> = VecDeque::new();
    let mut tops: Vec<usize> = Vec::new();
    let place = |tree: &mut Vec<Placed>, id, parent: Option<usize>| {
        let index = tree.len();
        let column = parent.map_or(0, |parent| tree[parent].column + 1);
        tree.push(Placed {
            id,
            parent,
            column,
            children: Vec::new(),
        });
        if let Some(parent) = parent {
            tree[parent].children.push(index);
        }
        index
    };
    for id in roots {
        if known.insert(id) {
            let index = place(&mut tree, id, None);
            tops.push(index);
            open.push_back(index);
        }
    }
    let mut others = others.into_iter();
    loop {
        while let Some(index) = open.pop_front() {
            let Some(kind) = kinds.get(&tree[index].id) else {
                continue;
            };
            for (_, to) in outputs(kind) {
                if kinds.contains_key(&to) && known.insert(to) {
                    let child = place(&mut tree, to, Some(index));
                    open.push_back(child);
                }
            }
        }
        let Some(id) = others.next() else {
            break;
        };
        if known.insert(id) {
            let index = place(&mut tree, id, None);
            tops.push(index);
            open.push_back(index);
        }
    }

    // How high each box is together with all that comes after it. A box is
    // always later in the list than its parent.
    let own: Vec<i32> = tree
        .iter()
        .map(|placed| {
            let height = height(placed.id).clamp(0.0, 100_000.0).ceil() as i32 + GAP;
            // Whole steps of the grid, so that all stand on it.
            (height + GRID - 1).div_euclid(GRID) * GRID
        })
        .collect();
    let mut below = vec![0; tree.len()];
    let mut total = own.clone();
    for index in (0..tree.len()).rev() {
        total[index] = own[index].max(below[index]);
        if let Some(parent) = tree[index].parent {
            below[parent] += total[index];
        }
    }
    let mut y = vec![0; tree.len()];
    let mut next = 0;
    for top in tops {
        y[top] = next;
        next += total[top];
    }
    for index in 0..tree.len() {
        let mut at = y[index];
        for &child in &tree[index].children {
            y[child] = at;
            at += total[child];
        }
    }
    let places = tree.iter().zip(y);
    places
        .map(|(placed, y)| (placed.id, [placed.column * COLUMN, y]))
        .collect()
}

#[cfg(test)]
mod tests {
    use story::file::Kind;

    use super::*;
    use crate::stories::graph;
    use crate::stories::testing::{empty, example, EXAMPLES};

    const HEIGHT: f32 = 110.0;

    fn overlap(story: &StoryFile) -> Option<(NodeId, NodeId)> {
        let boxes = &story.nodes;
        boxes.iter().enumerate().find_map(|(i, a)| {
            let other = boxes[i + 1..].iter().find(|b| {
                a.at[0] == b.at[0] && (a.at[1] - b.at[1]).abs() < HEIGHT as i32 + GAP / 2
            })?;
            Some((a.id, other.id))
        })
    }

    #[test]
    fn nothing_overlaps_and_lines_go_to_the_right() {
        for key in EXAMPLES {
            let mut story = example(key);
            for node in &mut story.nodes {
                node.at = [7, 7];
            }
            arrange(&mut story, |_| HEIGHT);
            assert_eq!(overlap(&story), None, "{key}");
            for node in &story.nodes {
                assert_eq!(node.at.map(|part| part % GRID), [0, 0]);
                assert_eq!(node.at[0] == 0, is_entry(&node.kind), "{key} {}", node.id);
            }
            let again = story.clone();
            arrange(&mut story, |_| HEIGHT);
            assert_eq!(story, again, "it stays as it is");
        }
    }

    #[test]
    #[ignore = "revision 2: editor agent"]
    fn the_first_branch_goes_straight_on_and_the_others_below() {
        let mut story = example("baker_greetings");
        arrange(&mut story, |_| HEIGHT);
        let at = |id| graph::node(&story, NodeId(id)).unwrap().at;
        assert_eq!(at(1), [0, 0]);
        assert_eq!(at(2), [240, 0]);
        assert_eq!(at(3), [480, 0]);
        assert_eq!(at(4), [720, 0]);
        assert_eq!(at(5)[0], 480);
        assert!(at(5)[1] > at(3)[1] && at(6)[1] > at(5)[1]);
    }

    #[test]
    fn loops_and_long_ways_are_no_problem() {
        let mut story = empty();
        let mut last = None;
        for _ in 0..20_000 {
            let from = last.map(|id| (id, graph::Pin::Next));
            last = graph::add(&mut story, Kind::Start { next: None }, [0, 0], None);
            // Without looking for the box in the list: that would take long.
            if let Some((id, _)) = from {
                let before = story.nodes.len() - 2;
                assert_eq!(story.nodes[before].id, id);
                story.nodes[before].kind = Kind::Start { next: last };
            }
        }
        story.nodes.last_mut().unwrap().kind = Kind::Start {
            next: Some(NodeId(1)),
        };
        arrange(&mut story, |_| HEIGHT);
        assert_eq!(story.nodes[100].at, [100 * COLUMN, 0]);
    }
}
