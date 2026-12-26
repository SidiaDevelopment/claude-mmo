//! Puts the boxes of a story in order. In a quest the stages are one row, from
//! the start to the end, and below each of them is its lane. In a lane every
//! entry has what comes after it to its right, with branches below each other,
//! and the conditions above the box that asks them.

use std::collections::{BTreeSet, HashMap};

use engine::egui::Vec2;
use story::file::StoryFile;
use story::NodeId;

use super::boxes::{DONE, PIN_OUT};
use super::graph::{outputs, Slot, GRID};
use super::plan::{frames, put_into, Logic, Part, Plan, LANE_HEAD, LANE_PAD};

/// Between a box and the next one to the right.
const BESIDE: i32 = 40;
/// Between a box and the next one below, or a condition and what is above it.
const BELOW: i32 = 40;
/// Between what is in one lane and what is in the next.
const LANES: i32 = 60;

type Places = Vec<(NodeId, [i32; 2])>;

/// The next step of the grid, not less than this.
fn up_to_grid(length: i32) -> i32 {
    (length + GRID - 1).div_euclid(GRID) * GRID
}

fn whole(length: f32) -> i32 {
    #[expect(clippy::cast_possible_truncation, reason = "a cast stops at the ends")]
    let length = length.clamp(0.0, 100_000.0).ceil() as i32;
    length
}

/// The size of each box in whole steps of the canvas.
struct Sizes<'a>(&'a dyn Fn(NodeId) -> Vec2);

impl Sizes<'_> {
    fn of(&self, id: NodeId) -> [i32; 2] {
        let size = (self.0)(id);
        [whole(size.x), whole(size.y)]
    }
}

/// Boxes that keep their places among each other. The first one is at 0, 0,
/// and the rest reaches from `min` to `max`.
struct Block {
    places: Places,
    min: [i32; 2],
    max: [i32; 2],
}

impl Block {
    fn new() -> Self {
        Self {
            places: Vec::new(),
            min: [0, 0],
            max: [0, 0],
        }
    }

    fn put(&mut self, id: NodeId, at: [i32; 2], size: [i32; 2]) {
        self.places.push((id, at));
        for i in 0..2 {
            self.min[i] = self.min[i].min(at[i]);
            self.max[i] = self.max[i].max(at[i] + size[i]);
        }
    }

    /// Its first box further to the right.
    fn indent(&mut self, by: i32) {
        for (_, at) in &mut self.places {
            at[0] += by;
        }
        self.min[0] = self.min[0].saturating_add(by).min(0);
        self.max[0] += by;
    }

    /// Moved to where its first box is at `to`.
    fn write(&self, to: [i32; 2], all: &mut HashMap<NodeId, [i32; 2]>) {
        for (id, at) in &self.places {
            all.insert(*id, [at[0] + to[0], at[1] + to[1]]);
        }
    }
}

/// How wide a logic box is with all that is attached to it.
fn span(logic: &Logic, sizes: &Sizes) -> i32 {
    let above: i32 = logic.inputs.iter().map(|l| span(l, sizes) + BELOW).sum();
    sizes.of(logic.id)[0].max(above - BELOW)
}

/// Puts a logic box with its middle at `x` and its lower edge above `bottom`,
/// and what is attached to it above that.
fn put_logic(block: &mut Block, logic: &Logic, x: i32, bottom: i32, sizes: &Sizes) {
    let size = sizes.of(logic.id);
    let corner = [
        (x - size[0] / 2).div_euclid(GRID) * GRID,
        (bottom - size[1]).div_euclid(GRID) * GRID,
    ];
    block.put(logic.id, corner, size);
    let spans: Vec<i32> = logic.inputs.iter().map(|l| span(l, sizes)).collect();
    let all: i32 = spans.iter().map(|span| span + BELOW).sum::<i32>() - BELOW;
    let mut left = x - all / 2;
    for (input, span) in logic.inputs.iter().zip(spans) {
        put_logic(block, input, left + span / 2, corner[1] - BELOW, sizes);
        left += span + BELOW;
    }
}

/// A box with the conditions above it.
fn cell(plan: &Plan, index: usize, sizes: &Sizes) -> Block {
    let placed = &plan.tree[index];
    let size = sizes.of(placed.id);
    let mut block = Block::new();
    if placed.answers {
        // Room for the pins at its left, and for the word beside them.
        block.min[0] = -40;
    }
    block.put(placed.id, [0, 0], size);
    let bottom = -BELOW + whole(PIN_OUT) - GRID / 2;
    // Those of answers hang down at the left, the first answer nearest: so no
    // line has to cross another.
    let mut left = -GRID;
    for logic in &placed.logic {
        if let Slot::Answer(_) = logic.slot {
            let half = span(logic, sizes) / 2;
            put_logic(&mut block, logic, left, bottom, sizes);
            left -= up_to_grid(half) + BELOW + up_to_grid(half);
        } else {
            put_logic(&mut block, logic, size[0] / 2, bottom, sizes);
        }
    }
    block
}

/// A box, what comes after it to the right, and the conditions above.
fn tree(plan: &Plan, root: usize, sizes: &Sizes) -> Block {
    // A box is always later in this list than its parent.
    let mut order = vec![root];
    let mut next = 0;
    while let Some(index) = order.get(next).copied() {
        order.extend(&plan.tree[index].children);
        next += 1;
    }
    let cells: HashMap<usize, Block> = order.iter().map(|i| (*i, cell(plan, *i, sizes))).collect();

    let column = |index: usize| plan.tree[index].column - plan.tree[root].column;
    let many = order.iter().map(|i| column(*i) + 1).max().unwrap_or(1);
    let mut wide = vec![[0, 0]; many];
    for index in &order {
        let wide = &mut wide[column(*index)];
        wide[0] = wide[0].max(-cells[index].min[0]);
        wide[1] = wide[1].max(cells[index].max[0]);
    }
    let mut x = vec![0; many];
    for i in 1..many {
        x[i] = up_to_grid(x[i - 1] + wide[i - 1][1] + BESIDE + wide[i][0]);
    }

    // How far each box reaches above and below its upper edge, with all that
    // comes after it. The first that comes next is on the same height.
    let mut above: HashMap<usize, i32> = HashMap::new();
    let mut below: HashMap<usize, i32> = HashMap::new();
    for index in order.iter().rev() {
        let mut up = -cells[index].min[1];
        let mut down = 0;
        for (i, child) in plan.tree[*index].children.iter().enumerate() {
            if i == 0 {
                up = up.max(above[child]);
                down = below[child];
            } else {
                down = up_to_grid(down + BELOW + above[child]) + below[child];
            }
        }
        above.insert(*index, up);
        below.insert(*index, down.max(cells[index].max[1]));
    }
    let mut y = HashMap::from([(root, 0)]);
    let mut block = Block::new();
    for index in &order {
        let at = [x[column(*index)], y[index]];
        for (id, place) in &cells[index].places {
            let place = [place[0] + at[0], place[1] + at[1]];
            block.put(*id, place, sizes.of(*id));
        }
        let mut next = at[1];
        for (i, child) in plan.tree[*index].children.iter().enumerate() {
            if i > 0 {
                next = at[1] + up_to_grid(next - at[1] + BELOW + above[child]);
            }
            y.insert(*child, next);
            next += below[child];
        }
    }
    block
}

/// Blocks below each other, their first boxes at the same height.
fn stack(blocks: &[Block], x: i32, top: i32, all: &mut HashMap<NodeId, [i32; 2]>) -> i32 {
    let mut bottom = top;
    for (i, block) in blocks.iter().enumerate() {
        let gap = if i == 0 { 0 } else { BELOW };
        let y = up_to_grid(bottom + gap - block.min[1]);
        block.write([x, y], all);
        bottom = y + block.max[1];
    }
    bottom
}

/// Blocks beside each other, as many as fit up to `right`, and then below.
fn pack(
    blocks: &[Block],
    [left, right]: [i32; 2],
    top: i32,
    all: &mut HashMap<NodeId, [i32; 2]>,
) -> i32 {
    let mut rows: Vec<Vec<(&Block, i32)>> = vec![Vec::new()];
    let mut x = left;
    for block in blocks {
        let mut at = up_to_grid(x - block.min[0]);
        if at + block.max[0] > right && x > left {
            at = up_to_grid(left - block.min[0]);
            rows.push(Vec::new());
        }
        if let Some(row) = rows.last_mut() {
            row.push((block, at));
        }
        x = at + block.max[0] + LANES;
    }
    let mut bottom = top;
    for (i, row) in rows.iter().enumerate() {
        let gap = if i == 0 { 0 } else { BELOW };
        let up = row.iter().map(|(block, _)| -block.min[1]).max();
        let y = up_to_grid(bottom + gap + up.unwrap_or(0));
        for (block, x) in row {
            block.write([*x, y], all);
        }
        let down = row.iter().map(|(block, _)| block.max[1]).max();
        bottom = y + down.unwrap_or(0);
    }
    bottom
}

/// From `min` to `max` over all of them.
fn widest(blocks: &[Block]) -> [i32; 2] {
    let min = blocks.iter().map(|block| block.min[0]).min();
    let max = blocks.iter().map(|block| block.max[0]).max();
    [min.unwrap_or(0), max.unwrap_or(0)]
}

/// Moves all boxes. `size`: how big a box is drawn.
pub fn arrange(story: &mut StoryFile, plan: &Plan, size: impl Fn(NodeId) -> Vec2) {
    let places = places(story, plan, &Sizes(&size));
    for node in &mut story.nodes {
        if let Some(at) = places.get(&node.id) {
            node.at = *at;
        }
    }
}

fn places(story: &StoryFile, plan: &Plan, sizes: &Sizes) -> HashMap<NodeId, [i32; 2]> {
    let mut all = HashMap::new();
    let trees = |roots: &[usize]| -> Vec<Block> {
        roots.iter().map(|root| tree(plan, *root, sizes)).collect()
    };
    let of = |part: Part| -> Vec<usize> {
        let lane = plan.lane(part);
        lane.map_or_else(Vec::new, |lane| {
            lane.follows.iter().chain(&lane.entries).copied().collect()
        })
    };

    // The row of the stages: where each begins, and the blocks below.
    let mut row_down = 0;
    let mut x = 0;
    let mut lanes: Vec<(i32, Vec<Block>)> = Vec::new();
    let mut section = |row: Vec<Block>, after: Option<i32>, part: Option<Part>| {
        let mut blocks = part.map_or_else(Vec::new, |part| trees(&of(part)));
        if let Some(Part::Stage(_)) = part {
            // To the right of the output that leads down to it.
            let follows = part
                .and_then(|part| plan.lane(part))
                .map_or(0, |l| l.follows.len());
            for block in blocks.iter_mut().take(follows) {
                block.indent(up_to_grid(whole(DONE) + 20));
            }
        }
        let [min, max] = widest(&blocks);
        let min = min.min(row.first().map_or(0, |block| block.min[0]));
        let left = up_to_grid(x - min);
        let mut right = left + max;
        let mut at = left + after.unwrap_or(0);
        for block in &row {
            at = up_to_grid(at);
            block.write([at, 0], &mut all);
            row_down = row_down.max(block.max[1]);
            right = right.max(at + block.max[0]);
            at += block.max[0] + BESIDE;
        }
        lanes.push((left, blocks));
        x = right.max(left + 280) + LANES;
        [left, right]
    };
    let mut over_stages: Option<[i32; 2]> = None;
    let mut whole_row = [0, 0];
    if plan.quest {
        // The start stands to the right of what leads to it.
        let starts = trees(&plan.starts);
        let start: BTreeSet<NodeId> = plan.starts.iter().map(|i| plan.tree[*i].id).collect();
        let mut after = 0;
        for block in trees(&of(Part::Before)) {
            for (id, at) in &block.places {
                let node = story.node(*id);
                if node.is_some_and(|n| outputs(&n.kind).any(|(_, to)| start.contains(&to))) {
                    after = after.max(at[0] + sizes.of(*id)[0] + BESIDE);
                }
            }
        }
        section(starts, Some(after), Some(Part::Before));
        for stage in &plan.stages {
            let part = Part::Stage(plan.tree[*stage].id);
            let mut alone = Block::new();
            let id = plan.tree[*stage].id;
            alone.put(id, [0, 0], sizes.of(id));
            let [left, right] = section(vec![alone], None, Some(part));
            let before = over_stages.map_or(left, |[left, _]| left);
            over_stages = Some([before, right]);
        }
        let [_, right] = section(trees(&plan.ends), None, Some(Part::Done));
        whole_row[1] = right;
    }

    // What is in the lanes begins at the same height in all of them.
    let head = whole(LANE_HEAD);
    let mut top = 0;
    if plan.quest {
        top = up_to_grid(row_down) + BESIDE + up_to_grid(head);
    }
    let mut bottom = top;
    for (left, blocks) in &lanes {
        bottom = bottom.max(stack(blocks, *left, top, &mut all));
    }
    // The last lane was that of the quest when it is done. Below it is the one
    // when it has failed.
    if let (Some((left, blocks)), Some(_)) = (lanes.last(), plan.lane(Part::Failed)) {
        let mut none = HashMap::new();
        let done = stack(blocks, *left, top, &mut none).max(top + 40);
        let failed = trees(&of(Part::Failed));
        let gap = up_to_grid(whole(LANE_PAD) + 20 + head);
        let end = stack(&failed, *left, up_to_grid(done) + gap, &mut all);
        bottom = bottom.max(end.max(up_to_grid(done) + gap + 40));
    }
    if plan.quest {
        bottom = bottom.max(top + 60);
    }

    // The wide lanes below, and at last what belongs nowhere.
    let next = |bottom: i32| up_to_grid(bottom) + whole(LANE_PAD) + BELOW + up_to_grid(head);
    let stages = over_stages.unwrap_or(whole_row);
    for (part, over) in [
        (Part::Active, stages),
        (Part::Always, whole_row),
        (Part::Lost, whole_row),
    ] {
        let blocks = trees(&of(part));
        if !blocks.is_empty() {
            let top = if plan.quest { next(bottom) } else { 0 };
            bottom = if plan.quest {
                pack(&blocks, over, top, &mut all)
            } else {
                stack(&blocks, 0, top, &mut all)
            };
        }
    }
    let right = whole_row[1].max(1600);
    let loose = trees(&plan.loose);
    if !loose.is_empty() {
        bottom = pack(&loose, [0, right], next(bottom), &mut all);
    }
    let unused = plan.unused.iter().map(|logic| {
        let mut block = Block::new();
        put_logic(&mut block, logic, 0, 0, sizes);
        block
    });
    let unused: Vec<Block> = unused.collect();
    if !unused.is_empty() {
        pack(&unused, [0, right], next(bottom), &mut all);
    }
    all
}

/// Puts entries into another lane: they are offered in that part of the quest
/// then. What comes after them goes with them, below what is there already,
/// and what is to the right or below makes room. Returns those that moved.
pub fn move_into(
    story: &mut StoryFile,
    plan: &Plan,
    entries: &[NodeId],
    part: Part,
    size: impl Fn(NodeId) -> Vec2,
) -> Vec<NodeId> {
    let mut moved = Vec::new();
    for entry in entries {
        if put_into(story, *entry, part) {
            moved.push(*entry);
        }
    }
    for entry in &moved {
        let group = plan.group(*entry);
        // The other lanes as they are without it. It is not there any more,
        // and those moved before it are.
        let mut rest = plan.clone();
        for lane in &mut rest.lanes {
            lane.members
                .retain(|id| !moved.contains(id) && !group.contains(id));
        }
        let before = moved.iter().take_while(|other| *other != entry);
        let already: Vec<NodeId> = before.flat_map(|other| plan.group(*other)).collect();
        for other in &moved {
            let others = plan.group(*other);
            for lane in &mut rest.lanes {
                lane.members.retain(|id| !others.contains(id));
            }
        }
        if let Some(lane) = rest.lanes.iter_mut().find(|lane| lane.part == part) {
            lane.members.extend(already);
        }
        let Some(place) = rest.lanes.iter().position(|lane| lane.part == part) else {
            continue;
        };
        let bounds = frames(&rest, story, &size);
        let (frame, full) = (bounds[place], !rest.lanes[place].members.is_empty());
        let sizes = Sizes(&size);
        let mut block = Block::new();
        let Some(from) = story.node(*entry).map(|node| node.at) else {
            continue;
        };
        for node in story.nodes.iter().filter(|node| group.contains(&node.id)) {
            let at = [node.at[0] - from[0], node.at[1] - from[1]];
            block.put(node.id, at, sizes.of(node.id));
        }
        let inside = rest.lanes[place].members.iter();
        let inside = inside.filter_map(|id| Some(story.node(*id)?.at[1] + sizes.of(*id)[1]));
        #[expect(clippy::cast_possible_truncation, reason = "a cast stops at the ends")]
        let [left, top] = [frame.left() as i32, frame.top() as i32];
        let top = match inside.max() {
            Some(bottom) if full => bottom + BELOW,
            _ => top + whole(LANE_HEAD),
        };
        let to = [
            up_to_grid(left + whole(LANE_PAD) - block.min[0]),
            up_to_grid(top - block.min[1]),
        ];
        let mut places = HashMap::new();
        block.write(to, &mut places);

        // Room for it.
        let pad = whole(LANE_PAD);
        #[expect(clippy::cast_possible_truncation, reason = "a cast stops at the ends")]
        let [right, bottom] = [frame.right() as i32, frame.bottom() as i32];
        let more = [
            up_to_grid((to[0] + block.max[0] + pad - right).max(0)),
            up_to_grid((to[1] + block.max[1] + pad - bottom).max(0)),
        ];
        let in_row = part.in_row();
        for node in &mut story.nodes {
            if let Some(at) = places.get(&node.id) {
                node.at = *at;
                continue;
            }
            if in_row && node.at[0] >= right {
                node.at[0] = node.at[0].saturating_add(more[0]);
            }
            if node.at[1] >= bottom {
                node.at[1] = node.at[1].saturating_add(more[1]);
            }
        }
    }
    moved
}

#[cfg(test)]
mod tests {
    use engine::egui::{vec2, Rect};
    use story::file::{During, Kind};

    use super::*;
    use crate::stories::boxes::corner;
    use crate::stories::graph;
    use crate::stories::testing::{empty, example, facts, EXAMPLES};

    fn size_of(story: &StoryFile) -> impl Fn(NodeId) -> Vec2 {
        let kinds: HashMap<NodeId, Vec2> = story
            .nodes
            .iter()
            .map(|node| {
                let size = match &node.kind {
                    Kind::Stage { .. } => vec2(280.0, 130.0),
                    Kind::And { .. } | Kind::Or { .. } => vec2(120.0, 47.0),
                    kind if kind.is_value() => vec2(160.0, 44.0),
                    Kind::Choice { options } => vec2(200.0, 40.0 + 30.0 * options.len() as f32),
                    _ => vec2(200.0, 93.0),
                };
                (node.id, size)
            })
            .collect();
        move |id| kinds.get(&id).copied().unwrap_or(vec2(200.0, 100.0))
    }

    fn arranged(story: &mut StoryFile) -> Plan {
        let plan = Plan::of(story, &facts().titles);
        arrange(story, &plan, size_of(story));
        plan
    }

    fn rects(story: &StoryFile) -> Vec<(NodeId, Rect)> {
        let size = size_of(story);
        let rect = |node: &story::file::Node| Rect::from_min_size(corner(node.at), size(node.id));
        story.nodes.iter().map(|n| (n.id, rect(n))).collect()
    }

    fn overlap(story: &StoryFile) -> Option<(NodeId, NodeId)> {
        let rects = rects(story);
        rects.iter().enumerate().find_map(|(i, (a, rect))| {
            let mut others = rects[i + 1..].iter();
            let other = others.find(|(_, other)| other.expand(4.0).intersects(*rect))?;
            Some((*a, other.0))
        })
    }

    fn lanes(story: &StoryFile, plan: &Plan) -> Vec<(Part, Rect)> {
        let frames = frames(plan, story, size_of(story));
        plan.lanes
            .iter()
            .map(|lane| lane.part)
            .zip(frames)
            .collect()
    }

    /// Every box is in the frame of its lane, and in no other.
    fn lanes_hold_what_is_theirs(story: &StoryFile, plan: &Plan, key: &str) {
        let frames = lanes(story, plan);
        for (i, (part, frame)) in frames.iter().enumerate() {
            for (other, rect) in &frames[i + 1..] {
                assert!(!frame.intersects(*rect), "{key}: {part:?} {other:?}");
            }
            let members = &plan.lane(*part).unwrap().members;
            for (id, rect) in rects(story) {
                let inside = members.contains(&id);
                assert_eq!(frame.contains_rect(rect), inside, "{key}: {part:?} {id}");
                assert!(inside || !frame.intersects(rect), "{key}: {part:?} {id}");
            }
        }
    }

    #[test]
    #[ignore = "revision 3: editor agent"]
    fn the_examples_are_put_into_lanes() {
        for key in EXAMPLES {
            let mut story = example(key);
            for node in &mut story.nodes {
                node.at = [7, 7];
            }
            let plan = arranged(&mut story);
            assert_eq!(overlap(&story), None, "{key}");
            lanes_hold_what_is_theirs(&story, &plan, key);
            for node in &story.nodes {
                assert_eq!(node.at.map(|part| part % GRID), [0, 0], "{key} {}", node.id);
            }
            assert!(plan.loose.is_empty() && plan.unused.is_empty(), "{key}");
            let again = story.clone();
            arranged(&mut story);
            assert_eq!(story, again, "{key} stays as it is");
        }
    }

    #[test]
    fn stages_are_one_row_from_the_start_to_the_end() {
        for key in EXAMPLES {
            let mut story = example(key);
            let plan = arranged(&mut story);
            let mut last = i32::MIN;
            for index in plan.starts.iter().chain(&plan.stages).chain(&plan.ends) {
                let [x, y] = story.node(plan.tree[*index].id).unwrap().at;
                assert!(y == 0 && x > last, "{key}");
                last = x;
            }
            assert_eq!(plan.quest, !plan.stages.is_empty(), "{key}");
        }
        let story = example("wolves_at_the_gate");
        let plan = Plan::of(&story, &facts().titles);
        let line: Vec<_> = plan.line.iter().map(|(a, b)| (a.0, b.0)).collect();
        assert_eq!(line, [(6, 8), (8, 10), (10, 12), (12, 25)]);
        assert_eq!(plan.number(NodeId(12)), Some(3));
        assert_eq!(
            plan.lanes[2].title,
            "2. Kill eight wolves in the Meadow. Berta pays more for each one killed by night, if it is three at least and you bring a pelt to prove it."
        );
    }

    #[test]
    fn what_comes_next_is_to_the_right_and_conditions_are_above() {
        for key in EXAMPLES {
            let mut story = example(key);
            let plan = arranged(&mut story);
            let at = |id: NodeId| story.node(id).unwrap().at;
            for placed in &plan.tree {
                let own = at(placed.id);
                let stage = plan.number(placed.id).is_some();
                for (i, child) in placed.children.iter().enumerate() {
                    let child = at(plan.tree[*child].id);
                    if stage {
                        // In its lane.
                        assert!(child[1] > own[1] && child[0] > own[0]);
                        continue;
                    }
                    assert!(child[0] > own[0], "{key} {}", placed.id);
                    // The first goes straight on, the others below it.
                    assert_eq!(child[1] == own[1], i == 0, "{key} {}", placed.id);
                }
                let mut open: Vec<(&Logic, i32)> =
                    placed.logic.iter().map(|logic| (logic, own[1])).collect();
                while let Some((logic, below)) = open.pop() {
                    let y = at(logic.id)[1];
                    assert!(y < below, "{key} {}", logic.id);
                    open.extend(logic.inputs.iter().map(|input| (input, y)));
                }
            }
        }
        // One that is asked twice is with its first user.
        let mut story = example("wolves_at_the_gate");
        let plan = arranged(&mut story);
        let user = |id| plan.tree.iter().position(|placed| placed.id == NodeId(id));
        assert_eq!(plan.tree[user(22).unwrap()].logic[0].inputs.len(), 2);
        assert!(plan.tree[user(44).unwrap()].logic.is_empty());
    }

    #[test]
    fn an_entry_goes_into_another_lane_with_all_that_follows() {
        let mut story = example("wolves_at_the_gate");
        let plan = arranged(&mut story);
        let before = story.clone();
        // What the watchman says while they hunt: into the first stage, where
        // nothing is yet.
        let part = Part::Stage(NodeId(8));
        let moved = move_into(&mut story, &plan, &[NodeId(14)], part, size_of(&before));
        assert_eq!(moved, [NodeId(14)]);
        let during = |story: &StoryFile| graph::during(&story.node(NodeId(14)).unwrap().kind);
        let stage = NodeId(8);
        let ready = false;
        assert_eq!(during(&story), Some(During::Stage { stage, ready }));
        let plan = Plan::of(&story, &facts().titles);
        assert_eq!(plan.group(NodeId(14)).len(), 3);
        assert_eq!(overlap(&story), None);
        lanes_hold_what_is_theirs(&story, &plan, "moved");
        // And on to where there is something, wider than that lane.
        for part in [
            Part::Before,
            Part::Active,
            Part::Stage(NodeId(12)),
            Part::Done,
        ] {
            let plan = Plan::of(&story, &facts().titles);
            move_into(&mut story, &plan, &[NodeId(14)], part, size_of(&before));
            let plan = Plan::of(&story, &facts().titles);
            assert_eq!(overlap(&story), None, "{part:?}");
            lanes_hold_what_is_theirs(&story, &plan, &format!("{part:?}"));
        }
        // Its own lane is no change.
        let same = story.clone();
        let plan = Plan::of(&story, &facts().titles);
        assert!(move_into(
            &mut story,
            &plan,
            &[NodeId(14)],
            Part::Done,
            size_of(&before)
        )
        .is_empty());
        assert_eq!(story, same);
        // One that waits for the objectives still does in its own stage.
        assert!(!put_into(&mut story, NodeId(21), Part::Stage(NodeId(12))));
    }

    #[test]
    fn a_story_with_nothing_in_it_has_lanes_all_the_same() {
        let mut story = empty();
        let plan = arranged(&mut story);
        assert_eq!(lanes(&story, &plan).len(), 1);
        story.quest = Some(story::file::QuestInfo::default());
        let plan = arranged(&mut story);
        let parts: Vec<Part> = lanes(&story, &plan).iter().map(|(part, _)| *part).collect();
        assert_eq!(parts, [Part::Before, Part::Done, Part::Active]);
        // What belongs nowhere is below, and nothing is lost.
        for name in ["say", "is", "stage", "and"] {
            let kind = graph::new_kind(name, &story, &graph::Defaults::default()).unwrap();
            graph::add(&mut story, kind, [0, 0], None).unwrap();
        }
        let plan = arranged(&mut story);
        assert_eq!((plan.loose.len(), plan.unused.len()), (1, 2));
        assert_eq!(overlap(&story), None);
        lanes_hold_what_is_theirs(&story, &plan, "loose");
    }

    #[test]
    fn loops_and_long_ways_are_no_problem() {
        let mut story = empty();
        let next = |next| Kind::Notify {
            text: String::new(),
            next,
        };
        for id in 1..=20_000 {
            let at = [0, 0];
            let to = if id < 20_000 { id + 1 } else { 1 };
            let kind = next(Some(NodeId(to)));
            let id = NodeId(id);
            story.nodes.push(story::file::Node { id, at, kind });
        }
        arranged(&mut story);
        assert_eq!(story.nodes[0].at[1], story.nodes[100].at[1]);
        assert_eq!(story.nodes[100].at[0], 100 * 240);
    }
}
