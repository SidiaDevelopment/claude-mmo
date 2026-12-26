//! Puts the boxes of a story in order. In a quest the stages are one row, from
//! the start to the end, and below each of them is its lane. In a lane every
//! entry has what comes after it to its right, with branches below each other,
//! and the value boxes above the box that needs them.

use std::collections::{BTreeSet, HashMap};

use engine::egui::Vec2;
use story::file::StoryFile;
use story::{NodeId, SlotAt};

use super::boxes::DONE;
use super::graph::{outputs, GRID};
use super::plan::{frames, put_into, value_of, Part, Plan, Value, LANE_HEAD, LANE_PAD};

/// Between a box and the next one to the right: room for lines that go up or
/// down there.
const BESIDE: i32 = 60;
/// Between a value box and the box to its right that it feeds.
const VALUES: i32 = 40;
/// From the left edge of a box with answers to the lines that lead to their
/// conditions.
const ANSWERS: i32 = 80;
/// Between a box and the next one below, or a condition and what is above it.
const BELOW: i32 = 40;
/// Between what is in one lane and what is in the next.
const LANES: i32 = 60;
/// More room where the frame of a group is, with its name.
const FRAME: i32 = 40;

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
        for (i, (at, size)) in at.into_iter().zip(size).enumerate() {
            self.min[i] = self.min[i].min(at);
            self.max[i] = self.max[i].max(at + size);
        }
    }

    /// Puts another one into it, with its first box at `at`.
    fn join(&mut self, other: &Self, at: [i32; 2], sizes: &Sizes) {
        for (id, place) in &other.places {
            self.put(*id, [place[0] + at[0], place[1] + at[1]], sizes.of(*id));
        }
        for (i, at) in at.into_iter().enumerate() {
            self.min[i] = self.min[i].min(other.min[i] + at);
            self.max[i] = self.max[i].max(other.max[i] + at);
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

type Rect4 = ([i32; 2], [i32; 2]);

/// Whether two boxes are nearer to each other than this.
fn near(a: &Rect4, b: &Rect4, gap: i32) -> bool {
    (0..2).all(|i| a.0[i] < b.0[i] + b.1[i] + gap && b.0[i] < a.0[i] + a.1[i] + gap)
}

fn down_to_grid(length: i32) -> i32 {
    length.div_euclid(GRID) * GRID
}

/// Below each other at the left edge of a value box: which slot it is.
fn row_of(slot: Option<SlotAt>) -> i32 {
    match slot {
        Some(SlotAt::B | SlotAt::To) => 1,
        _ => 0,
    }
}

/// A value box with all that feeds it: numbers and things to its left, at the
/// height of their slots, and conditions above it, beside each other. The box
/// itself is at 0, 0.
fn fed(value: &Value, sizes: &Sizes) -> Block {
    let size = sizes.of(value.id);
    let mut block = Block::new();
    block.put(value.id, [0, 0], size);
    let mut free = 0;
    for input in value.inputs.iter().filter(|input| !input.yes_no) {
        let other = fed(input, sizes);
        let y = up_to_grid((row_of(input.slot) * GRID).max(free) - other.min[1]);
        let x = -VALUES - sizes.of(input.id)[0];
        block.join(&other, [down_to_grid(x), y], sizes);
        free = y + other.max[1] + GRID / 2;
    }
    let above = value.inputs.iter().filter(|input| input.yes_no);
    let above: Vec<(Block, i32)> = above
        .map(|input| (fed(input, sizes), sizes.of(input.id)[0]))
        .collect();
    let mut places: Vec<i32> = Vec::new();
    let mut right: Option<i32> = None;
    for (other, _) in &above {
        let x = right.map_or(0, |right| up_to_grid(right + BELOW - other.min[0]));
        places.push(x);
        right = Some(x + other.max[0]);
    }
    // Their own middles over the middle of this one, not those of what feeds
    // them.
    let middle = |i: usize| places[i] + above[i].1 / 2;
    let all = if above.is_empty() {
        0
    } else {
        (middle(0) + middle(above.len() - 1)) / 2
    };
    for ((other, _), x) in above.iter().zip(&places) {
        let at = [
            down_to_grid(x + size[0] / 2 - all),
            down_to_grid(-BELOW - other.max[1]),
        ];
        block.join(other, at, sizes);
    }
    block
}

/// Puts the boxes that feed a value box beside it, as tidying up would.
pub fn gather(story: &mut StoryFile, id: NodeId, size: impl Fn(NodeId) -> Vec2) {
    let at = story.node(id).map(|node| node.at);
    let value = value_of(story, id);
    let Some((at, value)) = at.zip(value) else {
        return;
    };
    let mut places = HashMap::new();
    fed(&value, &Sizes(&size)).write(at, &mut places);
    for node in &mut story.nodes {
        node.at = places.get(&node.id).copied().unwrap_or(node.at);
    }
}

/// The nearest place above this one, or this one, where a box of this size
/// covers no other.
pub fn free(
    story: &StoryFile,
    size_of: impl Fn(NodeId) -> Vec2,
    at: [i32; 2],
    size: Vec2,
) -> [i32; 2] {
    let sizes = Sizes(&size_of);
    let taken = story.nodes.iter().map(|node| (node.at, sizes.of(node.id)));
    let taken: Vec<Rect4> = taken.collect();
    let size = [whole(size.x), whole(size.y)];
    let start = [down_to_grid(at[0]), down_to_grid(at[1])];
    // Boxes far up are no reason to look any further.
    let places = (0..100).map(|up| [start[0], start[1].saturating_sub(up * GRID)]);
    let mut free = places.filter(|at| !taken.iter().any(|other| near(&(*at, size), other, 8)));
    free.next().unwrap_or(start)
}

/// Boxes that follow each other in one row, with the value boxes above them.
/// The first is at 0, 0. `x`: where each column begins.
fn row(plan: &Plan, boxes: &[usize], x: &[i32], first: usize, sizes: &Sizes) -> Block {
    let mut block = Block::new();
    // What is above the row already.
    let mut taken: Vec<Rect4> = Vec::new();
    let mut raise = |block: &mut Block, other: &Block, at: [i32; 2]| {
        let mut at = [down_to_grid(at[0]), down_to_grid(at[1])];
        let rects: Vec<Rect4> = other
            .places
            .iter()
            .map(|(id, place)| (*place, sizes.of(*id)))
            .collect();
        let moved = |rect: &Rect4, at: [i32; 2]| ([rect.0[0] + at[0], rect.0[1] + at[1]], rect.1);
        while rects
            .iter()
            .any(|rect| taken.iter().any(|other| near(&moved(rect, at), other, 19)))
        {
            at[1] -= GRID;
        }
        taken.extend(rects.iter().map(|rect| moved(rect, at)));
        block.join(other, at, sizes);
    };
    for index in boxes {
        let placed = &plan.tree[*index];
        let size = sizes.of(placed.id);
        let left = x[placed.column - first];
        block.put(placed.id, [left, 0], size);
        // The one for the last slot is the nearest: so no line crosses another.
        let slots = placed.values.iter().filter(|value| !value.yes_no);
        for value in slots.rev() {
            let other = fed(value, sizes);
            let at = [left - VALUES - sizes.of(value.id)[0], -GRID - other.max[1]];
            raise(&mut block, &other, at);
        }
        // Those of answers hang down at the left, the first answer nearest.
        let mut middle = left - ANSWERS;
        for value in placed.values.iter().filter(|value| value.yes_no) {
            let other = fed(value, sizes);
            let half = sizes.of(value.id)[0] / 2;
            let y = -BELOW - other.max[1];
            if let Some(SlotAt::Answer(_)) = value.slot {
                raise(&mut block, &other, [middle - half, y]);
                middle += other.min[0] - BELOW - 2 * half;
            } else {
                raise(&mut block, &other, [left + size[0] / 2 - half, y]);
            }
        }
    }
    block
}

/// A box, what comes after it to the right, and what feeds them above.
fn tree(plan: &Plan, root: usize, sizes: &Sizes) -> Block {
    // A box is always later in this list than its parent.
    let mut order = vec![root];
    let mut next = 0;
    while let Some(index) = order.get(next).copied() {
        order.extend(&plan.tree[index].children);
        next += 1;
    }
    let first = plan.tree[root].column;
    let many = order.iter().map(|i| plan.tree[*i].column - first + 1).max();
    let mut wide = vec![[0, 0]; many.unwrap_or(1)];
    for index in &order {
        let placed = &plan.tree[*index];
        let wide = &mut wide[placed.column - first];
        // Room for the pins at its left, and for the word beside them.
        wide[0] = wide[0].max(if placed.answers { ANSWERS - GRID } else { 0 });
        wide[1] = wide[1].max(sizes.of(placed.id)[0]);
    }
    let mut x = vec![0; wide.len()];
    // Room for the frame of a group that begins or ends between two columns.
    let group = |index: usize| plan.groups.get(&plan.tree[index].id);
    let mut edges = BTreeSet::new();
    for index in &order {
        for child in &plan.tree[*index].children {
            if group(*index) != group(*child) {
                edges.insert(plan.tree[*child].column - first);
            }
        }
    }
    for i in 1..x.len() {
        let edge = if edges.contains(&i) { FRAME } else { 0 };
        x[i] = up_to_grid(x[i - 1] + wide[i - 1][1] + BESIDE + edge + wide[i][0]);
    }

    // Row by row: the first that comes next goes straight on, and all others
    // are below what is there already, those of the last box first.
    let mut block = Block::new();
    block.min[0] = -wide[0][0];
    let mut open = vec![root];
    let mut bottom: Option<i32> = None;
    let mut before = BTreeSet::new();
    while let Some(start) = open.pop() {
        let mut boxes = vec![start];
        while let Some(next) = plan.tree[boxes[boxes.len() - 1]].children.first() {
            boxes.push(*next);
        }
        let row = row(plan, &boxes, &x, first, sizes);
        let groups: BTreeSet<_> = boxes.iter().map(|index| group(*index)).collect();
        let edge = if groups == before { 0 } else { FRAME };
        before = groups;
        let y = bottom.map_or(0, |bottom| up_to_grid(bottom + BELOW + edge - row.min[1]));
        block.join(&row, [0, y], sizes);
        bottom = Some(y + row.max[1]);
        for index in &boxes {
            let others = plan.tree[*index].children.iter().skip(1);
            open.extend(others.rev());
        }
    }
    block
}

/// The group of the first box of a block.
fn group_of(plan: &Plan, block: &Block) -> Option<u32> {
    let (id, _) = block.places.first()?;
    plan.groups.get(id).copied()
}

/// Those of one group after each other, where the first of them was.
fn together(plan: &Plan, blocks: Vec<Block>) -> Vec<Block> {
    let mut sorted: Vec<Block> = Vec::with_capacity(blocks.len());
    for block in blocks {
        let group = group_of(plan, &block);
        let last = sorted
            .iter()
            .rposition(|other| group.is_some() && group_of(plan, other) == group);
        match last {
            Some(last) => sorted.insert(last + 1, block),
            None => sorted.push(block),
        }
    }
    sorted
}

/// Blocks below each other, their first boxes at the same height.
fn stack(
    plan: &Plan,
    blocks: &[Block],
    x: i32,
    top: i32,
    all: &mut HashMap<NodeId, [i32; 2]>,
) -> i32 {
    let mut bottom = top;
    for (i, block) in blocks.iter().enumerate() {
        let edge = i > 0 && group_of(plan, &blocks[i - 1]) != group_of(plan, block);
        let gap = if i == 0 { 0 } else { BELOW } + if edge { FRAME } else { 0 };
        let y = up_to_grid(bottom + gap - block.min[1]);
        block.write([x, y], all);
        bottom = y + block.max[1];
    }
    bottom
}

/// Blocks beside each other, as many as fit up to `right`, and then below.
fn pack(
    plan: &Plan,
    blocks: &[Block],
    [left, right]: [i32; 2],
    top: i32,
    all: &mut HashMap<NodeId, [i32; 2]>,
) -> i32 {
    let mut rows: Vec<Vec<(&Block, i32)>> = vec![Vec::new()];
    let mut x = left;
    for (i, block) in blocks.iter().enumerate() {
        if i > 0 && group_of(plan, &blocks[i - 1]) != group_of(plan, block) {
            x += FRAME;
        }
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
        let grouped = row.iter().any(|(b, _)| group_of(plan, b).is_some());
        let gap = if i == 0 { 0 } else { BELOW } + if grouped { FRAME } else { 0 };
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
    let sizes = Sizes(&size);
    let places = places(story, plan, &sizes);
    let near_to = story
        .canvas
        .notes
        .iter()
        .map(|note| nearest(story, note, &sizes));
    let near_to: Vec<Option<(NodeId, [i32; 2])>> = near_to.collect();
    for node in &mut story.nodes {
        if let Some(at) = places.get(&node.id) {
            node.at = *at;
        }
    }
    // Every note goes with the box that it is nearest to, and then up until it
    // covers none.
    let boxes = story.nodes.iter().map(|node| (node.at, sizes.of(node.id)));
    let boxes: Vec<Rect4> = boxes.collect();
    for (note, near_to) in story.canvas.notes.iter_mut().zip(near_to) {
        let Some((id, before)) = near_to else {
            continue;
        };
        let after = places.get(&id).copied().unwrap_or(before);
        for i in 0..2 {
            note.at[i] = note.at[i].saturating_add(after[i].saturating_sub(before[i]));
        }
        let covers = |at: [i32; 2]| boxes.iter().any(|other| near(&(at, note.size), other, 8));
        let mut up = (0..400).map(|up| [note.at[0], note.at[1].saturating_sub(up * GRID)]);
        note.at = up.find(|at| !covers(*at)).unwrap_or(note.at);
    }
}

/// The box that a note is nearest to, and where that is.
fn nearest(story: &StoryFile, note: &story::Note, sizes: &Sizes) -> Option<(NodeId, [i32; 2])> {
    let far = |node: &story::file::Node| {
        let size = sizes.of(node.id);
        let gap = |i: usize| {
            let (a, b) = (i64::from(note.at[i]), i64::from(node.at[i]));
            let after = b - (a + i64::from(note.size[i]));
            let before = a - (b + i64::from(size[i]));
            after.max(before).max(0)
        };
        gap(0)
            .saturating_pow(2)
            .saturating_add(gap(1).saturating_pow(2))
    };
    let node = story.nodes.iter().min_by_key(|node| (far(node), node.id))?;
    Some((node.id, node.at))
}

fn places(story: &StoryFile, plan: &Plan, sizes: &Sizes) -> HashMap<NodeId, [i32; 2]> {
    let mut all = HashMap::new();
    let trees = |roots: &[usize]| -> Vec<Block> {
        let blocks = roots.iter().map(|root| tree(plan, *root, sizes));
        together(plan, blocks.collect())
    };
    let frame = if plan.groups.is_empty() { 0 } else { FRAME };
    let of = |part: Part| -> Vec<usize> {
        let lane = plan.lane(part);
        lane.map_or_else(Vec::new, |lane| {
            lane.follows.iter().chain(&lane.entries).copied().collect()
        })
    };

    // The row of the stages: where each begins, and the blocks below.
    let mut row_down = 0;
    let mut x = 0;
    let mut above: Vec<Rect4> = Vec::new();
    let mut lanes: Vec<(i32, Vec<Block>)> = Vec::new();
    let mut section = |blocks_of_row: Vec<Block>, after: Option<i32>, part: Option<Part>| {
        let row = blocks_of_row;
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
        // What feeds a stage is above the one before it, if there is room.
        let mut left = up_to_grid(x - min);
        let crowded = row.first().is_some_and(|block| {
            block.places.iter().any(|(id, at)| {
                let rect = ([at[0] + left, at[1]], sizes.of(*id));
                above.iter().any(|other| near(&rect, other, GRID))
            })
        });
        if crowded {
            left = up_to_grid(x - min.min(row.first().map_or(0, |block| block.min[0])));
        }
        let mut right = left + max;
        let mut at = left + after.unwrap_or(0);
        for block in &row {
            at = up_to_grid(at);
            block.write([at, 0], &mut all);
            let places = block.places.iter();
            above.extend(places.map(|(id, place)| ([place[0] + at, place[1]], sizes.of(*id))));
            row_down = row_down.max(block.max[1]);
            right = right.max(at + block.max[0]);
            at += block.max[0] + BESIDE;
        }
        lanes.push((left, blocks));
        x = right.max(left + 280) + LANES + frame;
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
            let alone = row(plan, &[*stage], &[0], plan.tree[*stage].column, sizes);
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
        top = up_to_grid(row_down) + BESIDE + up_to_grid(head) + frame;
    }
    let mut bottom = top;
    for (left, blocks) in &lanes {
        bottom = bottom.max(stack(plan, blocks, *left, top, &mut all));
    }
    // The last lane was that of the quest when it is done. Below it is the one
    // when it has failed.
    if let (Some((left, blocks)), Some(_)) = (lanes.last(), plan.lane(Part::Failed)) {
        let mut none = HashMap::new();
        let done = stack(plan, blocks, *left, top, &mut none).max(top + 40);
        let failed = trees(&of(Part::Failed));
        let gap = up_to_grid(whole(LANE_PAD) + 20 + head) + frame;
        let end = stack(plan, &failed, *left, up_to_grid(done) + gap, &mut all);
        bottom = bottom.max(end.max(up_to_grid(done) + gap + 40));
    }
    if plan.quest {
        bottom = bottom.max(top + 60);
    }

    // The wide lanes below, and at last what belongs nowhere.
    let next =
        |bottom: i32| up_to_grid(bottom) + whole(LANE_PAD) + BELOW + up_to_grid(head) + frame;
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
                pack(plan, &blocks, over, top, &mut all)
            } else {
                stack(plan, &blocks, 0, top, &mut all)
            };
        }
    }
    let right = whole_row[1].max(1600);
    let loose = trees(&plan.loose);
    if !loose.is_empty() {
        bottom = pack(plan, &loose, [0, right], next(bottom), &mut all);
    }
    let unused: Vec<Block> = plan.unused.iter().map(|value| fed(value, sizes)).collect();
    if !unused.is_empty() {
        pack(plan, &unused, [0, right], next(bottom), &mut all);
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
    use crate::stories::boxes::{corner, small_size};
    use crate::stories::graph;
    use crate::stories::testing::{empty, example, facts, EXAMPLES};

    fn size_of(story: &StoryFile) -> impl Fn(NodeId) -> Vec2 {
        let kinds: HashMap<NodeId, Vec2> = story
            .nodes
            .iter()
            .map(|node| {
                let size = match &node.kind {
                    Kind::Stage { .. } => vec2(280.0, 130.0),
                    kind if small_size(kind).is_some() => small_size(kind).unwrap(),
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
    fn what_comes_next_is_to_the_right_and_what_feeds_it_above() {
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
                let mut open: Vec<(&Value, [i32; 2])> =
                    placed.values.iter().map(|value| (value, own)).collect();
                while let Some((value, user)) = open.pop() {
                    let at = at(value.id);
                    let left = at[0] < user[0];
                    assert!(
                        at[1] < user[1] || left && !value.yes_no,
                        "{key} {}",
                        value.id
                    );
                    assert!(left || value.yes_no, "{key} {}", value.id);
                    open.extend(value.inputs.iter().map(|input| (input, at)));
                }
            }
        }
        // One that is used twice is with its first user.
        let mut story = example("wolves_at_the_gate");
        let plan = arranged(&mut story);
        let user = |id| plan.tree.iter().position(|placed| placed.id == NodeId(id));
        assert_eq!(plan.tree[user(22).unwrap()].values[0].inputs.len(), 2);
        assert!(plan.tree[user(44).unwrap()].values.is_empty());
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
        assert_eq!(story.nodes[100].at[0], 100 * 260);
    }
}
