//! What belongs together in a story: the row of its stages, and below it the
//! parts of the quest with what is said and done in them. Drawn as lanes, and
//! put in order by `layout`. It follows from what is in the boxes and from the
//! lines between them, never from where a box stands.

use std::collections::{BTreeSet, HashMap, HashSet, VecDeque};

use engine::egui::{pos2, vec2, Rect, Vec2};
use story::file::{During, Kind, StoryFile};
use story::{outline, Does, NodeId, Outcome, SlotAt, SlotType, Titles};

use super::boxes::corner;
use super::graph::{attached, during, during_mut, outputs};
use super::words::short;

/// A lane: the part of the quest in which its entries are offered.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Part {
    Before,
    Stage(NodeId),
    Done,
    Failed,
    /// At any time while the quest is active.
    Active,
    Always,
    /// They belong to a stage that is gone.
    Lost,
}

impl Part {
    pub fn of(during: During, story: &StoryFile) -> Self {
        match during {
            During::Always => Self::Always,
            During::Before => Self::Before,
            During::Active => Self::Active,
            During::Done => Self::Done,
            During::Failed => Self::Failed,
            During::Stage { stage, .. } => match story.node(stage).map(|node| &node.kind) {
                Some(Kind::Stage { .. }) => Self::Stage(stage),
                _ => Self::Lost,
            },
        }
    }

    /// None: nothing can be put there.
    pub fn during(self) -> Option<During> {
        Some(match self {
            Self::Before => During::Before,
            Self::Stage(stage) => During::Stage {
                stage,
                ready: false,
            },
            Self::Done => During::Done,
            Self::Failed => During::Failed,
            Self::Active => During::Active,
            Self::Always => During::Always,
            Self::Lost => return None,
        })
    }

    /// Whether its lane is in the row below the stages, and not below that.
    pub fn in_row(self) -> bool {
        matches!(
            self,
            Self::Before | Self::Stage(_) | Self::Done | Self::Failed
        )
    }
}

/// A box in the tree of those that were first reached from it.
#[derive(Clone, Debug)]
pub struct Placed {
    pub id: NodeId,
    pub column: usize,
    pub children: Vec<usize>,
    /// It has condition pins at its left side.
    pub answers: bool,
    /// The value boxes above it: those that no box before it has claimed.
    pub values: Vec<Value>,
}

/// A value box in the tree of what feeds it.
#[derive(Clone, Debug)]
pub struct Value {
    pub id: NodeId,
    /// The slot that it feeds. None: only a text shows it, or nothing uses it.
    pub slot: Option<SlotAt>,
    /// What it gives is yes or no.
    pub yes_no: bool,
    pub inputs: Vec<Value>,
}

impl Value {
    fn ids(&self, to: &mut Vec<NodeId>) {
        to.push(self.id);
        for input in &self.inputs {
            input.ids(to);
        }
    }
}

#[derive(Clone, Debug)]
pub struct Lane {
    pub part: Part,
    pub title: String,
    /// The places of its entries in [`Plan::tree`].
    pub entries: Vec<usize>,
    /// What comes by itself as soon as all is done in the stage.
    pub follows: Vec<usize>,
    /// Every box in it.
    pub members: Vec<NodeId>,
}

#[derive(Clone, Debug, Default)]
pub struct Plan {
    /// There is a quest, or something that needs one.
    pub quest: bool,
    /// All boxes but the value boxes. A box comes after its parent.
    pub tree: Vec<Placed>,
    pub lanes: Vec<Lane>,
    /// The row of the stages: what begins the quest, with what comes after it;
    /// the stages in their order; how it ends well.
    pub starts: Vec<usize>,
    pub stages: Vec<usize>,
    pub ends: Vec<usize>,
    /// Boxes that no run comes to.
    pub loose: Vec<usize>,
    /// Value boxes that nothing uses.
    pub unused: Vec<Value>,
    /// The boxes of the row of the stages.
    pub row: HashSet<NodeId>,
    /// Which group a box is in.
    pub groups: HashMap<NodeId, u32>,
    /// The quest line: from the start to a stage, from there to the next.
    pub line: Vec<(NodeId, NodeId)>,
}

/// Deeper than the checks allow, and not so deep that it is a danger.
const DEEPEST: usize = 64;

struct Builder<'a> {
    kinds: HashMap<NodeId, &'a Kind>,
    tree: Vec<Placed>,
    known: HashSet<NodeId>,
}

impl Builder<'_> {
    /// Adds a box without looking where it leads. None: it is there already.
    fn root(&mut self, id: NodeId) -> Option<usize> {
        self.known.insert(id).then(|| self.put(id, None))
    }

    fn put(&mut self, id: NodeId, parent: Option<usize>) -> usize {
        let index = self.tree.len();
        self.tree.push(Placed {
            id,
            column: parent.map_or(0, |parent| self.tree[parent].column + 1),
            children: Vec::new(),
            answers: matches!(self.kinds.get(&id), Some(Kind::Choice { .. })),
            values: Vec::new(),
        });
        if let Some(parent) = parent {
            self.tree[parent].children.push(index);
        }
        index
    }

    /// Claims what comes after a box and is not yet in any tree.
    fn grow(&mut self, from: usize) {
        let mut open = VecDeque::from([from]);
        while let Some(index) = open.pop_front() {
            let Some(kind) = self.kinds.get(&self.tree[index].id).copied() else {
                continue;
            };
            for (_, to) in outputs(kind) {
                let step = self.kinds.get(&to).is_some_and(|kind| !kind.is_value());
                if step && self.known.insert(to) {
                    open.push_back(self.put(to, Some(index)));
                }
            }
        }
    }

    fn value(&mut self, id: NodeId, slot: Option<SlotAt>, depth: usize) -> Option<Value> {
        let kind = self.kinds.get(&id).copied()?;
        let gives = kind.gives()?;
        if depth > DEEPEST || !self.known.insert(id) {
            return None;
        }
        let inputs = attached(kind);
        let inputs = inputs.filter_map(|(slot, id)| self.value(id, Some(slot), depth + 1));
        Some(Value {
            id,
            slot,
            yes_no: gives == SlotType::YesNo,
            inputs: inputs.collect(),
        })
    }

    /// The boxes of a tree.
    fn members(&self, root: usize, to: &mut Vec<NodeId>) {
        let mut open = vec![root];
        while let Some(index) = open.pop() {
            let placed = &self.tree[index];
            to.push(placed.id);
            for value in &placed.values {
                value.ids(to);
            }
            open.extend(&placed.children);
        }
    }
}

/// A value box with all that feeds it.
pub fn value_of(story: &StoryFile, id: NodeId) -> Option<Value> {
    let mut builder = Builder {
        kinds: story.nodes.iter().map(|n| (n.id, &n.kind)).collect(),
        tree: Vec::new(),
        known: HashSet::new(),
    };
    builder.value(id, None, 1)
}

impl Plan {
    pub fn of(story: &StoryFile, titles: &Titles) -> Self {
        let told = outline(story, titles);
        let stage_order: Vec<NodeId> = told.stages.iter().map(|stage| stage.node).collect();
        let quest = story.quest.is_some() || !stage_order.is_empty();
        let mut builder = Builder {
            kinds: story.nodes.iter().map(|n| (n.id, &n.kind)).collect(),
            tree: Vec::new(),
            known: HashSet::new(),
        };
        let groups = story.canvas.groups.iter();
        let groups = groups.flat_map(|group| group.nodes.iter().map(|id| (*id, group.id)));
        let mut plan = Self {
            quest,
            groups: groups.collect(),
            ..Self::default()
        };

        // The row first, so that nothing else claims a part of it.
        let ids = |wanted: fn(&Kind) -> bool| {
            let nodes = story.nodes.iter().filter(move |node| wanted(&node.kind));
            nodes.map(|node| node.id)
        };
        for id in ids(|kind| matches!(kind, Kind::Start { .. })) {
            plan.starts.extend(builder.root(id));
        }
        for id in stage_order {
            plan.stages.extend(builder.root(id));
        }
        // How it fails belongs to what makes it fail.
        for id in ids(|kind| {
            matches!(
                kind,
                Kind::Finish {
                    outcome: Outcome::Done
                }
            )
        }) {
            plan.ends.extend(builder.root(id));
        }
        for root in plan.starts.iter().chain(&plan.stages) {
            builder.grow(*root);
        }

        // The entries of each lane, in the order in which they stand now.
        let mut entries: Vec<_> = story
            .nodes
            .iter()
            .filter(|node| node.kind.is_entry())
            .collect();
        entries.sort_by_key(|node| (node.at[1], node.at[0], node.id));
        for (part, title) in plan.parts(story, &builder.tree) {
            let here = entries.iter().filter(|node| {
                let during = during(&node.kind).unwrap_or_default();
                // Without a quest there is only one lane.
                !quest || Part::of(during, story) == part
            });
            let here = here.filter_map(|node| {
                let root = builder.root(node.id)?;
                builder.grow(root);
                Some(root)
            });
            plan.lanes.push(Lane {
                part,
                title,
                entries: here.collect(),
                follows: Vec::new(),
                members: Vec::new(),
            });
        }
        // Then what no entry leads to: first what nothing at all leads to.
        let led_to: HashSet<NodeId> = story
            .nodes
            .iter()
            .flat_map(|node| outputs(&node.kind).map(|(_, to)| to))
            .collect();
        let steps = || story.nodes.iter().filter(|node| !node.kind.is_value());
        for first in [true, false] {
            for node in steps().filter(|node| first != led_to.contains(&node.id)) {
                if let Some(root) = builder.root(node.id) {
                    builder.grow(root);
                    plan.loose.push(root);
                }
            }
        }

        // Every value box goes to its first user, lane by lane. One in its own
        // group comes before all others.
        let mut order: Vec<usize> = Vec::new();
        let lanes = plan.lanes.iter().flat_map(|lane| &lane.entries);
        let roots = plan.starts.iter().chain(&plan.stages).chain(&plan.ends);
        for root in roots.chain(lanes).chain(&plan.loose) {
            let mut open = VecDeque::from([*root]);
            while let Some(index) = open.pop_front() {
                order.push(index);
                open.extend(&builder.tree[index].children);
            }
        }
        let mut claimed: HashMap<usize, Vec<(usize, Value)>> = HashMap::new();
        for own in [true, false] {
            for index in &order {
                let user = builder.tree[*index].id;
                let Some(kind) = builder.kinds.get(&user).copied() else {
                    continue;
                };
                let fed = attached(kind).map(|(slot, id)| (Some(slot), id));
                let shown = kind.shown().into_iter().map(|id| (None, id));
                for (place, (slot, id)) in fed.chain(shown).enumerate() {
                    if own && plan.groups.get(&id) != plan.groups.get(&user) {
                        continue;
                    }
                    if let Some(value) = builder.value(id, slot, 1) {
                        claimed.entry(*index).or_default().push((place, value));
                    }
                }
            }
        }
        for (index, mut values) in claimed {
            values.sort_by_key(|(place, _)| *place);
            let values = values.into_iter().map(|(_, value)| value);
            builder.tree[index].values = values.collect();
        }
        // What nothing uses: first those that are the end of a tree.
        let used: HashSet<NodeId> = story.nodes.iter().flat_map(|n| n.kind.uses()).collect();
        for first in [true, false] {
            let boxes = story.nodes.iter().filter(|node| node.kind.is_value());
            for node in boxes.filter(|node| first != used.contains(&node.id)) {
                let value = builder.value(node.id, None, 1);
                plan.unused.extend(value);
            }
        }

        for stage in &plan.stages {
            let part = Part::Stage(builder.tree[*stage].id);
            if let Some(lane) = plan.lanes.iter_mut().find(|lane| lane.part == part) {
                lane.follows.clone_from(&builder.tree[*stage].children);
            }
        }
        for lane in &mut plan.lanes {
            for root in lane.follows.iter().chain(&lane.entries) {
                builder.members(*root, &mut lane.members);
            }
        }
        let mut row = Vec::new();
        for root in plan.starts.iter().chain(&plan.ends) {
            builder.members(*root, &mut row);
        }
        for stage in &plan.stages {
            let placed = &builder.tree[*stage];
            row.push(placed.id);
            for value in &placed.values {
                value.ids(&mut row);
            }
        }
        plan.row = row.into_iter().collect();
        plan.line = quest_line(&told, &plan, &builder.tree);
        plan.tree = builder.tree;
        plan
    }

    /// The lanes that a story has, also those in which nothing is yet, as
    /// something can be put there.
    fn parts(&self, story: &StoryFile, tree: &[Placed]) -> Vec<(Part, String)> {
        let nodes = story.nodes.iter();
        let used: HashSet<Part> = nodes
            .filter_map(|node| during(&node.kind))
            .map(|during| Part::of(during, story))
            .collect();
        let mut parts = Vec::new();
        let mut add = |part, title: &str| parts.push((part, title.to_owned()));
        if !self.quest {
            let piece = super::facts::is_piece(story);
            add(Part::Always, if piece { "This piece" } else { "Always" });
            return parts;
        }
        add(Part::Before, "Before it begins");
        for (number, stage) in (1..).zip(&self.stages) {
            let id = tree[*stage].id;
            let text = match story.node(id).map(|node| &node.kind) {
                Some(Kind::Stage { text, .. }) if !text.trim().is_empty() => short(text, 200),
                _ => "Stage".to_owned(),
            };
            add(Part::Stage(id), &format!("{number}. {text}"));
        }
        add(Part::Done, "After it is done");
        let can_fail = story.nodes.iter().any(|node| {
            matches!(
                node.kind,
                Kind::Finish {
                    outcome: Outcome::Failed
                }
            )
        });
        if can_fail || used.contains(&Part::Failed) {
            add(Part::Failed, "After it has failed");
        }
        add(Part::Active, "At any time while it is active");
        if used.contains(&Part::Always) {
            add(Part::Always, "Always, whether there is a quest or not");
        }
        if used.contains(&Part::Lost) {
            add(Part::Lost, "The stage that these belong to is gone");
        }
        parts
    }

    /// From 1 on, as the outline counts them.
    pub fn number(&self, stage: NodeId) -> Option<usize> {
        let mut stages = self.stages.iter();
        let place = stages.position(|index| self.tree[*index].id == stage)?;
        Some(place + 1)
    }

    pub fn lane(&self, part: Part) -> Option<&Lane> {
        self.lanes.iter().find(|lane| lane.part == part)
    }

    /// An entry with what comes after it and belongs to nothing else before.
    pub fn group(&self, entry: NodeId) -> BTreeSet<NodeId> {
        let mut group = BTreeSet::new();
        let lanes = self.lanes.iter().flat_map(|lane| &lane.entries);
        let mut open: Vec<usize> = lanes
            .copied()
            .filter(|index| self.tree[*index].id == entry)
            .collect();
        while let Some(index) = open.pop() {
            let placed = &self.tree[index];
            let mut ids = vec![placed.id];
            for value in &placed.values {
                value.ids(&mut ids);
            }
            group.extend(ids);
            open.extend(&placed.children);
        }
        group
    }
}

fn quest_line(told: &story::Outline, plan: &Plan, tree: &[Placed]) -> Vec<(NodeId, NodeId)> {
    let mut line = Vec::new();
    let mut add = |from, to| {
        if from != to && !line.contains(&(from, to)) {
            line.push((from, to));
        }
    };
    for part in told.offers() {
        let starts = part.deeds.iter().filter(|deed| deed.does == Does::Start);
        let starts: Vec<NodeId> = starts.map(|deed| deed.node).collect();
        for deed in &part.deeds {
            if matches!(deed.does, Does::Stage(_)) {
                for start in &starts {
                    add(*start, deed.node);
                }
            }
        }
    }
    let ends: HashSet<NodeId> = plan.ends.iter().map(|index| tree[*index].id).collect();
    for stage in &told.stages {
        for next in &stage.next {
            let is_stage = told.stages.iter().any(|stage| stage.node == *next);
            if is_stage || ends.contains(next) {
                add(stage.node, *next);
            }
        }
    }
    line
}

// ------------------------------------------------------------ the frames ---

/// Room between the frame of a lane and what is in it.
pub const LANE_PAD: f32 = 20.0;
/// The same above, for the title.
pub const LANE_HEAD: f32 = 44.0;
/// How big a lane is in which nothing is.
const EMPTY: Vec2 = vec2(280.0, 110.0);

/// The frames of the lanes as the boxes stand now. In the order of the lanes.
pub fn frames(plan: &Plan, story: &StoryFile, size: impl Fn(NodeId) -> Vec2) -> Vec<Rect> {
    let ats: HashMap<NodeId, [i32; 2]> = story.nodes.iter().map(|n| (n.id, n.at)).collect();
    let rect = |id: &NodeId| Some(Rect::from_min_size(corner(*ats.get(id)?), size(*id)));
    let around = |ids: &mut dyn Iterator<Item = &NodeId>| ids.filter_map(rect).reduce(Rect::union);

    let mut frames: Vec<Option<Rect>> = plan
        .lanes
        .iter()
        .map(|lane| {
            let mut inside = around(&mut lane.members.iter())?;
            // A condition pin is above its box.
            inside.min.y -= 8.0;
            let mut grouped = lane
                .members
                .iter()
                .filter(|id| plan.groups.contains_key(id));
            if let Some(grouped) = around(&mut grouped) {
                inside = inside.union(super::groups::framed(grouped));
            }
            let min = inside.min - vec2(LANE_PAD, LANE_HEAD);
            let mut frame = Rect::from_min_max(min, inside.max + vec2(LANE_PAD, LANE_PAD));
            if let Part::Stage(stage) = lane.part {
                // As wide as the stage above it.
                if let Some(stage) = rect(&stage).filter(|stage| {
                    stage.bottom() < frame.top() && stage.x_range().intersects(frame.x_range())
                }) {
                    frame.min.x = frame.min.x.min(stage.left() - LANE_PAD);
                    frame.max.x = frame.max.x.max(stage.right() + LANE_PAD);
                }
            }
            Some(frame)
        })
        .collect();
    let of = |wanted: fn(Part) -> bool, frames: &[Option<Rect>]| {
        let lanes = plan.lanes.iter().zip(frames);
        let lanes = lanes.filter(|(lane, _)| wanted(lane.part));
        lanes.filter_map(|(_, frame)| *frame).reduce(Rect::union)
    };
    let row = around(&mut plan.row.iter());
    let row_bottom = row.map_or(0.0, |row| row.bottom());

    // Those in the row where nothing is.
    let top = of(Part::in_row, &frames).map_or(row_bottom + 60.0, |all| all.top());
    for index in 0..plan.lanes.len() {
        let part = plan.lanes[index].part;
        if frames[index].is_some() || !part.in_row() || part == Part::Failed {
            continue;
        }
        let end = plan.ends.first().map(|end| plan.tree[*end].id);
        let below = match plan.lanes[index].part {
            Part::Stage(stage) => rect(&stage),
            Part::Done => end.and_then(|end| rect(&end)),
            _ => None,
        };
        let all = of(Part::in_row, &frames).or(row);
        let left = match (plan.lanes[index].part, below, all) {
            (_, Some(below), _) => below.left() - LANE_PAD,
            (Part::Before, _, Some(all)) => all.left() - EMPTY.x - 40.0,
            (_, _, Some(all)) => all.right() + 40.0,
            _ => 0.0,
        };
        let size = vec2(
            below.map_or(EMPTY.x, |below| below.width() + 2.0 * LANE_PAD),
            EMPTY.y,
        );
        frames[index] = Some(Rect::from_min_size(pos2(left, top), size));
    }

    // The two that are about afterwards share a column.
    let find = |part| plan.lanes.iter().position(|lane| lane.part == part);
    let (done, failed) = (find(Part::Done), find(Part::Failed));
    let after = done.and_then(|done| frames[done]);
    if let (Some(failed), Some(done)) = (failed, after) {
        let below = pos2(done.left(), done.bottom() + 20.0);
        let size = vec2(done.width(), EMPTY.y);
        frames[failed].get_or_insert(Rect::from_min_size(below, size));
    }

    // As high as each other, if they are beside each other.
    let mut places: Vec<usize> = (0..frames.len())
        .filter(|i| plan.lanes[*i].part.in_row() && frames[*i].is_some())
        .filter(|i| Some(*i) != failed)
        .collect();
    let at = |i: usize| frames[i].unwrap_or(Rect::NOTHING);
    places.sort_by(|a, b| at(*a).left().total_cmp(&at(*b).left()));
    let beside = places
        .windows(2)
        .all(|pair| at(pair[0]).right() <= at(pair[1]).left());
    let bottom = of(|part| !part.in_row(), &frames).map_or(f32::INFINITY, |below| below.top());
    if let Some(all) = of(Part::in_row, &frames).filter(|_| beside) {
        for i in places {
            if let Some(frame) = &mut frames[i] {
                frame.min.y = all.top();
                if all.bottom() < bottom {
                    frame.max.y = all.bottom();
                }
            }
        }
    }

    if let (Some(done), Some(failed)) = (done, failed) {
        if let (Some(above), Some(mut below)) = (frames[done], frames[failed]) {
            if above.x_range().intersects(below.x_range()) && above.top() < below.top() {
                let both = above.x_range().union(below.x_range());
                let mut above = above;
                (above.min.x, above.max.x) = (both.min, both.max);
                (below.min.x, below.max.x) = (both.min, both.max);
                below.max.y = below.max.y.max(above.max.y);
                above.max.y = below.min.y - 20.0;
                (frames[done], frames[failed]) = (Some(above), Some(below));
            }
        }
    }

    // Those below reach over all that they are about.
    let all = of(Part::in_row, &frames);
    let stages = of(|part| matches!(part, Part::Stage(_)), &frames);
    for (lane, frame) in plan.lanes.iter().zip(&mut frames) {
        let over = match lane.part {
            Part::Active => stages.or(all),
            Part::Always => all,
            _ => continue,
        };
        let Some(over) = over else {
            // A story that is only talk, and has nothing in it yet.
            continue;
        };
        *frame = Some(match *frame {
            Some(frame) if frame.top() < over.bottom() => frame,
            Some(frame) => {
                Rect::from_x_y_ranges(frame.x_range().union(over.x_range()), frame.y_range())
            }
            None => Rect::from_min_size(
                pos2(over.left(), over.bottom() + 40.0),
                vec2(over.width(), 110.0),
            ),
        });
    }
    let frames = frames.into_iter();
    frames
        .map(|frame| frame.unwrap_or(Rect::from_min_size(pos2(-20.0, -44.0), EMPTY)))
        .collect()
}

/// Puts an entry into another lane, or leaves it in its own as it is: an entry
/// that waits for the objectives of its stage goes on doing so. False if
/// nothing changes.
pub fn put_into(story: &mut StoryFile, entry: NodeId, part: Part) -> bool {
    let now = story.node(entry).and_then(|node| during(&node.kind));
    if now.is_none_or(|now| Part::of(now, story) == part) {
        return false;
    }
    let Some(new) = part.during() else {
        return false;
    };
    let node = story.nodes.iter_mut().find(|node| node.id == entry);
    match node.and_then(|node| during_mut(&mut node.kind)) {
        Some(during) => *during = new,
        None => return false,
    }
    true
}
