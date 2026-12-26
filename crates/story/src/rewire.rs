//! What an editor does with slots and value boxes: which line may be drawn, a
//! written value made into a box and back, and boxes that are often needed
//! together.
//!
//! Nothing here touches the story: what changes something returns a
//! [`StoryEdit`], to be applied as one step of the history.

use std::collections::{BTreeMap, BTreeSet};

use crate::file::{Kind, Node, Op, QuestInfo, Slot, StoryFile};
use crate::values::MAX_DEPTH;
use crate::{text, Held, NodeId, SlotAt, SlotInfo, SlotType, VarId};

/// A change of one story.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct StoryEdit {
    /// New boxes. The last one gives what was asked for.
    pub added: Vec<Node>,
    /// Boxes that were there before, as they are afterwards.
    pub changed: Vec<Node>,
    pub removed: Vec<NodeId>,
    /// The new summary of the quest, if it changes.
    pub summary: Option<String>,
    /// All about the quest, if more of it changes.
    pub quest: Option<QuestInfo>,
}

impl StoryEdit {
    /// The box that gives what was asked for.
    pub fn result(&self) -> Option<NodeId> {
        self.added.last().map(|node| node.id)
    }

    pub fn apply(self, story: &mut StoryFile) {
        story.nodes.retain(|node| !self.removed.contains(&node.id));
        story.canvas.forget(&self.removed);
        for new in self.changed {
            if let Some(node) = story.nodes.iter_mut().find(|node| node.id == new.id) {
                *node = new;
            }
        }
        if self.quest.is_some() {
            story.quest = self.quest;
        }
        if let (Some(summary), Some(quest)) = (self.summary, &mut story.quest) {
            quest.summary = summary;
        }
        let highest = self.added.iter().map(|node| node.id).max();
        story.last_node = story.last_node.max(highest.unwrap_or_default());
        story.nodes.extend(self.added);
    }
}

/// Why something is not possible, in words for whoever asked for it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum Unfit {
    #[error("That box or slot is not there.")]
    Missing,
    #[error("This slot takes {takes}, and that box gives {gives}.")]
    Type { takes: SlotType, gives: SlotType },
    #[error("That box gives nothing: it is a step of the story.")]
    GivesNothing,
    #[error("This has to be known when the story is loaded, and that box works it out later.")]
    NotConstant,
    #[error("These boxes would feed each other in a circle.")]
    Circle,
    #[error("More than {MAX_DEPTH} boxes would feed each other in a row.")]
    TooDeep,
    #[error("Nothing is written there that could be a box.")]
    NothingWritten,
    #[error("These slots do not all hold the same.")]
    Different,
    #[error("Only a value that is chosen or written can be put into a slot, not one that is worked out.")]
    WorkedOut,
    #[error("That box does not feed this slot.")]
    NotFed,
    #[error("The story has no numbers for new boxes any more.")]
    Full,
}

type Lines = BTreeMap<NodeId, Vec<NodeId>>;

/// How the value boxes of a story feed each other.
struct Web<'a> {
    kinds: BTreeMap<NodeId, &'a Kind>,
    /// From each to those that feed it, and to those that it feeds.
    behind: Lines,
    before: Lines,
}

impl<'a> Web<'a> {
    fn of(story: &'a StoryFile) -> Self {
        let kinds = story.nodes.iter().map(|node| (node.id, &node.kind));
        let (mut behind, mut before) = (Lines::new(), Lines::new());
        for node in story.nodes.iter().filter(|node| node.kind.is_value()) {
            let boxes = node.kind.plugged();
            for id in &boxes {
                before.entry(*id).or_default().push(node.id);
            }
            behind.insert(node.id, boxes);
        }
        Self {
            kinds: kinds.collect(),
            behind,
            before,
        }
    }

    /// Whether a line may lead from a box to a slot.
    fn fits(&self, to: NodeId, slot: &SlotInfo, from: NodeId) -> Result<(), Unfit> {
        let kind = self.kinds.get(&from).ok_or(Unfit::Missing)?;
        let gives = kind.gives().ok_or(Unfit::GivesNothing)?;
        if gives != slot.takes {
            let takes = slot.takes;
            return Err(Unfit::Type { takes, gives });
        }
        if slot.constant && !kind.is_constant() {
            return Err(Unfit::NotConstant);
        }
        if !self.kinds.get(&to).is_some_and(|kind| kind.is_value()) {
            return Ok(());
        }
        if self.reaches(from, to) {
            return Err(Unfit::Circle);
        }
        let row = |lines, id| longest(lines, id, &mut BTreeMap::new(), 0);
        if row(&self.behind, from) + row(&self.before, to) > MAX_DEPTH {
            return Err(Unfit::TooDeep);
        }
        Ok(())
    }

    /// Whether `other` is `id` or somewhere behind it.
    fn reaches(&self, id: NodeId, other: NodeId) -> bool {
        let (mut open, mut seen) = (vec![id], BTreeSet::new());
        while let Some(id) = open.pop() {
            if id == other {
                return true;
            }
            if seen.insert(id) {
                open.extend(self.behind.get(&id).into_iter().flatten());
            }
        }
        false
    }
}

/// How many boxes are in the longest row from here on, itself included. More
/// than allowed is not counted exactly, which also ends a circle.
fn longest(lines: &Lines, id: NodeId, known: &mut BTreeMap<NodeId, usize>, depth: usize) -> usize {
    if let Some(row) = known.get(&id) {
        return *row;
    }
    if depth > MAX_DEPTH {
        return 1;
    }
    let next = lines.get(&id).into_iter().flatten();
    let rows = next.map(|next| longest(lines, *next, known, depth + 1));
    let row = 1 + rows.max().unwrap_or(0);
    known.insert(id, row);
    row
}

/// Boxes that are often needed together. Each is joined and gives yes or no.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Ready {
    /// `carried` into `compare`.
    CarriesAtLeast { item: String, count: i64 },
    /// `var` into `compare`.
    VarAtLeast { var: VarId, least: i64 },
    /// `level` into `compare`.
    LevelAtLeast(i64),
    /// From the beginning of one hour to the beginning of another. One `hour`
    /// into two `compare`, those into an `and`; or into an `or` for hours over
    /// midnight, such as 21 to 5.
    BetweenHours { from: i64, to: i64 },
}

/// How far the boxes of a [`Ready`] are from each other.
const ACROSS: i32 = 200;
const DOWN: i32 = 80;

impl StoryFile {
    /// Whether a line may be drawn from a value box to a slot, in place of what
    /// is there now.
    pub fn can_plug(&self, to: NodeId, at: SlotAt, from: NodeId) -> Result<(), Unfit> {
        let node = self.node(to).ok_or(Unfit::Missing)?;
        let slot = node.kind.slot(at).ok_or(Unfit::Missing)?;
        Web::of(self).fits(to, &slot, from)
    }

    /// The slots in which a line from this value box may end.
    pub fn slots_for(&self, from: NodeId) -> Vec<(NodeId, SlotAt)> {
        let web = Web::of(self);
        let mut found = Vec::new();
        for node in &self.nodes {
            let slots = node.kind.slots().into_iter();
            let fits = slots.filter(|slot| web.fits(node.id, slot, from).is_ok());
            found.extend(fits.map(|slot| (node.id, slot.at)));
        }
        found
    }

    /// The value boxes from which a line may lead to this slot.
    pub fn boxes_for(&self, to: NodeId, at: SlotAt) -> Vec<NodeId> {
        let slot = self.node(to).and_then(|node| node.kind.slot(at));
        let Some(slot) = slot else {
            return Vec::new();
        };
        let web = Web::of(self);
        let ids = self.nodes.iter().map(|node| node.id);
        ids.filter(|id| web.fits(to, &slot, *id).is_ok()).collect()
    }

    /// The slots that a value box feeds. Texts can show it, too:
    /// [`Kind::shown`].
    pub fn fed_from(&self, id: NodeId) -> Vec<(NodeId, SlotAt)> {
        let mut fed = Vec::new();
        for node in &self.nodes {
            let slots = node.kind.slots().into_iter();
            let here = slots.filter(|slot| slot.holds == Held::Box(id));
            fed.extend(here.map(|slot| (node.id, slot.at)));
        }
        fed
    }

    /// The slots in which the same is written as in this one, it included: what
    /// one box could feed. Empty if nothing is written there.
    pub fn same_written(&self, node: NodeId, at: SlotAt) -> Vec<(NodeId, SlotAt)> {
        let slot = self.node(node).and_then(|node| node.kind.slot(at));
        let Some(slot) = slot.filter(|slot| boxed(slot).is_some()) else {
            return Vec::new();
        };
        let mut same = Vec::new();
        for node in &self.nodes {
            let slots = node.kind.slots().into_iter();
            let here = slots.filter(|s| (s.takes, &s.holds) == (slot.takes, &slot.holds));
            same.extend(here.map(|slot| (node.id, slot.at)));
        }
        same
    }

    /// Turns a written value into a box at `place` that feeds the slot it was
    /// written in, or all of several slots that hold the same.
    pub fn turn_into_box(
        &self,
        slots: &[(NodeId, SlotAt)],
        place: [i32; 2],
    ) -> Result<StoryEdit, Unfit> {
        let id = Numbers::of(self).next()?;
        let mut edit = StoryEdit::default();
        let mut made: Option<Kind> = None;
        for (node, at) in slots {
            let node = edit.node(self, *node).ok_or(Unfit::Missing)?;
            let slot = node.kind.slot(*at).ok_or(Unfit::Missing)?;
            let kind = boxed(&slot).ok_or(Unfit::NothingWritten)?;
            if made.as_ref().is_some_and(|made| *made != kind) {
                return Err(Unfit::Different);
            }
            node.kind.put(*at, Held::Box(id));
            made = Some(kind);
        }
        let kind = made.ok_or(Unfit::NothingWritten)?;
        let at = place;
        edit.added.push(Node { id, at, kind });
        Ok(edit)
    }

    /// Writes what a box gives into the slots that it feeds, or into one of
    /// them only. The box goes when nothing uses it any more. Only for boxes
    /// that [are constant](Kind::is_constant). In all: texts that show it, too.
    pub fn write_into_slots(
        &self,
        id: NodeId,
        only: Option<(NodeId, SlotAt)>,
    ) -> Result<StoryEdit, Unfit> {
        let kind = &self.node(id).ok_or(Unfit::Missing)?.kind;
        let value = match kind {
            Kind::Number { value } => Held::Number(*value),
            kind => {
                kind.gives().ok_or(Unfit::GivesNothing)?;
                Held::Key(kind.key().ok_or(Unfit::WorkedOut)?.to_owned())
            }
        };
        let fed = self.fed_from(id);
        let slots = match only {
            Some(only) if !fed.contains(&only) => return Err(Unfit::NotFed),
            Some(only) => vec![only],
            None => fed.clone(),
        };
        let shown = self.nodes.iter().filter(|n| n.kind.shown().contains(&id));
        let shown: Vec<NodeId> = shown.map(|node| node.id).collect();
        let summary = self.quest.as_ref().map(|quest| &quest.summary);
        let summary = summary.filter(|text| text::boxes(text).contains(&id));
        let is_shown = !shown.is_empty() || summary.is_some();
        let stays = only.is_some() && (fed.len() > 1 || is_shown);

        let mut edit = StoryEdit::default();
        for (node, at) in slots {
            let node = edit.node(self, node).ok_or(Unfit::Missing)?;
            node.kind.put(at, value.clone());
        }
        // Also a text that shows a box which is no number: that is a mistake,
        // and stays one.
        if let (None, Held::Number(number)) = (only, &value) {
            let written = |text: &str| {
                text::replace_boxes(text, |other| (other == id).then(|| number.to_string()))
            };
            for node in shown {
                let node = edit.node(self, node).ok_or(Unfit::Missing)?;
                for text in node.kind.texts_mut() {
                    *text = written(text);
                }
            }
            edit.summary = summary.map(|text| written(text));
        }
        if !stays {
            edit.removed.push(id);
        }
        Ok(edit)
    }

    /// Adds boxes that are often needed together, the last of them at `place`
    /// and the others to the left of it.
    pub fn add_ready(&self, ready: &Ready, place: [i32; 2]) -> Result<StoryEdit, Unfit> {
        let mut numbers = Numbers::of(self);
        let mut edit = StoryEdit::default();
        let [x, y] = place;
        let at = |left: i32, down: i32| {
            [
                x.saturating_sub(left * ACROSS),
                y.saturating_add(down * DOWN / 2),
            ]
        };
        let mut add = |at, kind| {
            let id = numbers.next()?;
            edit.added.push(Node { id, at, kind });
            Ok(id)
        };
        let compare = |a, op, b: i64| Kind::Compare {
            a: Slot::From(a),
            op,
            b: b.into(),
        };
        let (kind, least) = match ready {
            Ready::CarriesAtLeast { item, count } => {
                let item = Slot::Written(item.clone());
                (Kind::Carried { item }, *count)
            }
            Ready::VarAtLeast { var, least } => (Kind::Var { var: (*var).into() }, *least),
            Ready::LevelAtLeast(least) => (Kind::Level {}, *least),
            Ready::BetweenHours { from, to } => {
                let hour = add(at(2, 0), Kind::Hour {})?;
                let since = add(at(1, -1), compare(hour, Op::AtLeast, *from))?;
                let until = add(at(1, 1), compare(hour, Op::Below, *to))?;
                let inputs = vec![since, until];
                let both = if from < to {
                    Kind::And { inputs }
                } else {
                    Kind::Or { inputs }
                };
                add(place, both)?;
                return Ok(edit);
            }
        };
        let value = add(at(1, 0), kind)?;
        add(place, compare(value, Op::AtLeast, least))?;
        Ok(edit)
    }
}

impl StoryEdit {
    /// The box as it is after the changes so far, to be changed.
    pub(crate) fn node(&mut self, story: &StoryFile, id: NodeId) -> Option<&mut Node> {
        let place = self.changed.iter().position(|node| node.id == id);
        let place = match place {
            Some(place) => place,
            None => {
                self.changed.push(story.node(id)?.clone());
                self.changed.len() - 1
            }
        };
        self.changed.get_mut(place)
    }
}

/// The box that holds what is written in a slot.
fn boxed(slot: &SlotInfo) -> Option<Kind> {
    Some(match (&slot.holds, slot.takes) {
        (Held::Number(value), _) => Kind::Number { value: *value },
        (Held::Key(key), _) if key.is_empty() => return None,
        (Held::Key(key), SlotType::Item) => Kind::Item { item: key.clone() },
        (Held::Key(key), SlotType::Monster) => Kind::Monster {
            monster: key.clone(),
        },
        // These are no persons.
        (Held::Key(key), SlotType::Person)
            if slot.at == SlotAt::Speaker && (key == "player" || key == "narrator") =>
        {
            return None
        }
        (Held::Key(key), SlotType::Person) => Kind::Person {
            person: key.clone(),
        },
        _ => return None,
    })
}

/// Numbers for new boxes, which are never given twice.
pub(crate) struct Numbers(NodeId);

impl Numbers {
    pub fn of(story: &StoryFile) -> Self {
        let highest = story.nodes.iter().map(|node| node.id).max();
        Self(highest.unwrap_or_default().max(story.last_node))
    }

    pub fn next(&mut self) -> Result<NodeId, Unfit> {
        self.0 = NodeId(self.0 .0.checked_add(1).ok_or(Unfit::Full)?);
        Ok(self.0)
    }
}
