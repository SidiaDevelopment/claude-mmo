//! The slots of the boxes, all in the same way: what each takes, what is in it
//! and which boxes can feed it. For the checks and for whoever draws them.

use std::fmt;

use serde::{Deserialize, Serialize, Serializer};
use serde_json::{json, Value};

use crate::file::{
    Key, Kind, Number, ObjectiveKind, PieceSlot, Question, Slot, StoryFile, Variable,
};
use crate::{text, NodeId, VarId, MAX_PARTS};

/// What a slot takes, and what a value box gives.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SlotType {
    Number,
    Item,
    Monster,
    /// Townsfolk and NPCs.
    Person,
    // Of these only an input of a piece can give one. Otherwise they are
    // written.
    /// A spot or an area.
    Place,
    Area,
    Object,
    /// A variable itself, not its value.
    Variable,
    Story,
    YesNo,
}

impl fmt::Display for SlotType {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Number => "a number",
            Self::Item => "an item",
            Self::Monster => "a monster",
            Self::Person => "a person",
            Self::Place => "a spot or an area",
            Self::Area => "an area",
            Self::Object => "an object",
            Self::Variable => "a variable",
            Self::Story => "a story",
            Self::YesNo => "yes or no",
        })
    }
}

/// Which slot of a box. The first of several is 0.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum SlotAt {
    /// The condition of the box itself.
    When,
    /// The condition of an answer.
    Answer(usize),
    /// Of an `and` or `or`; that of a `not` is 0.
    Input(usize),
    Who,
    Monster,
    Item,
    Area,
    Object,
    Speaker,
    /// The variable that a `set` changes or a `var` gives.
    Variable,
    /// Of a `change_regard`.
    By,
    Seconds,
    Value,
    TakeItem(usize),
    TakeCount(usize),
    TakeGold,
    GiveItem(usize),
    GiveCount(usize),
    GiveGold,
    GiveXp,
    /// Of an objective.
    Target(usize),
    Count(usize),
    /// Where an escort leads to, of an objective.
    Goal(usize),
    TimeLimit,
    A,
    B,
    From,
    To,
    Percent,
    /// The other story that an `is` asks about.
    Story,
    /// Of a `piece`: which of its `slots`.
    Piece(usize),
}

/// For problems: "`give_gold`", "the count of `take` 2".
impl fmt::Display for SlotAt {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let field = match self {
            Self::When => "the condition",
            Self::Who => "`who`",
            Self::Monster => "`monster`",
            Self::Item => "`item`",
            Self::Area => "`area`",
            Self::Object => "`object`",
            Self::Variable => "`var`",
            Self::By => "`by`",
            Self::Seconds => "`seconds`",
            Self::TimeLimit => "`time_limit`",
            Self::Speaker => "`speaker`",
            Self::Value => "`value`",
            Self::TakeGold => "`take_gold`",
            Self::GiveGold => "`give_gold`",
            Self::GiveXp => "`give_xp`",
            Self::A => "`a`",
            Self::B => "`b`",
            Self::From => "`from`",
            Self::To => "`to`",
            Self::Percent => "`percent`",
            Self::Story => "`story`",
            Self::Answer(i) => return write!(f, "the condition of answer {}", i + 1),
            Self::Input(i) => return write!(f, "input {}", i + 1),
            Self::TakeItem(i) => return write!(f, "the item of `take` {}", i + 1),
            Self::TakeCount(i) => return write!(f, "the count of `take` {}", i + 1),
            Self::GiveItem(i) => return write!(f, "the item of `give` {}", i + 1),
            Self::GiveCount(i) => return write!(f, "the count of `give` {}", i + 1),
            Self::Target(i) => return write!(f, "the target of objective {}", i + 1),
            Self::Count(i) => return write!(f, "the count of objective {}", i + 1),
            Self::Goal(i) => return write!(f, "`to` of objective {}", i + 1),
            Self::Piece(i) => return write!(f, "input {} of the piece", i + 1),
        };
        f.write_str(field)
    }
}

/// What is in a slot.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Held {
    /// Nothing is attached to a condition; the story of an `is` is its own.
    Empty,
    Number(i64),
    /// The key of a thing. "" is nothing chosen, or the one spoken to for a
    /// speaker, who can also be `player` or `narrator`.
    Key(String),
    /// A variable itself, not its value. 0 is nothing chosen.
    Var(VarId),
    /// The line from a value box.
    Box(NodeId),
}

impl Held {
    /// What is in a slot of this type that nobody has put anything into.
    pub fn nothing(takes: SlotType) -> Self {
        match takes {
            SlotType::Number => Self::Number(0),
            SlotType::YesNo => Self::Empty,
            SlotType::Variable => Self::Var(VarId(0)),
            _ => Self::Key(String::new()),
        }
    }

    /// From a file, where it is a number, a text, null or `{ "from": id }`.
    pub(crate) fn read(value: Value, takes: SlotType) -> Result<Self, String> {
        let wrong = format!("{value} is not {takes} and no {{ \"from\": id }}");
        let slot = match (value, takes) {
            (Value::Null, _) => Some(Self::nothing(takes)),
            (value @ Value::Object(_), _) => {
                let slot = serde_json::from_value::<Number>(value).ok();
                slot.and_then(|slot| slot.plugged()).map(Self::Box)
            }
            (Value::Number(number), SlotType::Number) => number.as_i64().map(Self::Number),
            (Value::Number(number), SlotType::Variable) => {
                let id = number.as_u64().and_then(|id| u16::try_from(id).ok());
                id.map(|id| Self::Var(VarId(id)))
            }
            (_, SlotType::Number | SlotType::Variable | SlotType::YesNo) => None,
            (Value::String(key), _) => Some(Self::Key(key)),
            _ => None,
        };
        slot.ok_or(wrong)
    }

    /// Whether it can be in a slot of this type, as far as it shows by itself.
    pub(crate) fn fits(&self, takes: SlotType) -> bool {
        match self {
            Self::Box(_) => true,
            Self::Empty => takes == SlotType::YesNo,
            Self::Number(_) => takes == SlotType::Number,
            Self::Var(_) => takes == SlotType::Variable,
            Self::Key(_) => !matches!(
                takes,
                SlotType::Number | SlotType::YesNo | SlotType::Variable
            ),
        }
    }
}

impl Serialize for Held {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        match self {
            Self::Empty => serializer.serialize_none(),
            Self::Number(number) => number.serialize(serializer),
            Self::Key(key) => key.serialize(serializer),
            Self::Var(var) => var.serialize(serializer),
            Self::Box(id) => json!({ "from": id }).serialize(serializer),
        }
    }
}

impl From<&Variable> for Held {
    fn from(slot: &Variable) -> Self {
        match slot {
            Slot::Written(var) => Self::Var(*var),
            Slot::From(id) => Self::Box(*id),
        }
    }
}

impl From<&Number> for Held {
    fn from(slot: &Number) -> Self {
        match slot {
            Slot::Written(number) => Self::Number(*number),
            Slot::From(id) => Self::Box(*id),
        }
    }
}

impl From<&Key> for Held {
    fn from(slot: &Key) -> Self {
        match slot {
            Slot::Written(key) => Self::Key(key.clone()),
            Slot::From(id) => Self::Box(*id),
        }
    }
}

impl From<Option<NodeId>> for Held {
    fn from(when: Option<NodeId>) -> Self {
        when.map_or(Self::Empty, Self::Box)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SlotInfo {
    pub at: SlotAt,
    pub takes: SlotType,
    /// It has to be known when the story is loaded: only a written value or a
    /// box that [is constant](Kind::is_constant).
    pub constant: bool,
    pub holds: Held,
}

impl SlotInfo {
    /// Whether a line from such a box may end here.
    pub fn accepts(&self, kind: &Kind) -> bool {
        kind.gives() == Some(self.takes) && (kind.is_constant() || !self.constant)
    }

    /// The kinds of boxes that can feed it: what to offer for a line that is
    /// drawn from here into empty space.
    pub fn fed_by(&self) -> impl Iterator<Item = &'static str> {
        let (takes, constant) = (self.takes, self.constant);
        let fits = Kind::VALUES.iter().filter(move |(name, gives)| {
            *gives == takes && (Kind::CONSTANTS.contains(name) || !constant)
        });
        fits.map(|(name, _)| *name)
    }
}

impl Kind {
    /// The names of all value boxes and what they give. A `piece_input` is
    /// one as well, but what it gives depends on the input.
    pub const VALUES: &'static [(&'static str, SlotType)] = &[
        ("item", SlotType::Item),
        ("monster", SlotType::Monster),
        ("person", SlotType::Person),
        ("number", SlotType::Number),
        ("var", SlotType::Number),
        ("carried", SlotType::Number),
        ("gold", SlotType::Number),
        ("level", SlotType::Number),
        ("hour", SlotType::Number),
        ("regard", SlotType::Number),
        ("objective", SlotType::Number),
        ("roll", SlotType::Number),
        ("math", SlotType::Number),
        ("compare", SlotType::YesNo),
        ("is", SlotType::YesNo),
        ("chance", SlotType::YesNo),
        ("and", SlotType::YesNo),
        ("or", SlotType::YesNo),
        ("not", SlotType::YesNo),
    ];

    /// Those that [are constant](Self::is_constant).
    pub const CONSTANTS: &'static [&'static str] = &["item", "monster", "person", "number"];

    /// What it gives to the slots that it feeds. None: it is no value box but
    /// an entry or a step.
    pub fn gives(&self) -> Option<SlotType> {
        if let Self::PieceInput { gives, .. } = self {
            return Some(*gives);
        }
        let name = self.name();
        let known = Self::VALUES.iter().find(|(value, _)| *value == name);
        known.map(|(_, gives)| *gives)
    }

    /// Gives something and is no step of a run.
    pub fn is_value(&self) -> bool {
        self.gives().is_some()
    }

    /// Gives what is written into it, always and to everybody, so that it is
    /// known when the story is loaded.
    pub fn is_constant(&self) -> bool {
        Self::CONSTANTS.contains(&self.name())
            // Whether it is shows only where the piece is used.
            || matches!(self, Self::PieceInput { .. })
    }

    /// All slots, in the order of the fields. `and` and `or` have an empty one
    /// more at the end while there is room.
    pub fn slots(&self) -> Vec<SlotInfo> {
        let mut slots = Vec::new();
        let mut put = |at, takes, constant, holds| {
            slots.push(SlotInfo {
                at,
                takes,
                constant,
                holds,
            });
        };
        use SlotType::{Area, Item, Monster, Object, Person, Place, Story, Variable, YesNo};
        // It has the name of a slot, too.
        const NUMBER: SlotType = SlotType::Number;
        match self {
            Self::Talk { who, when, .. } => {
                put(SlotAt::Who, Person, true, who.into());
                put(SlotAt::When, YesNo, false, (*when).into());
            }
            Self::OnKill { monster, when, .. } => {
                put(SlotAt::Monster, Monster, true, monster.into());
                put(SlotAt::When, YesNo, false, (*when).into());
            }
            Self::OnPickup { item, when, .. } => {
                put(SlotAt::Item, Item, true, item.into());
                put(SlotAt::When, YesNo, false, (*when).into());
            }
            Self::OnEnter { area, when, .. } => {
                put(SlotAt::Area, Area, true, area.into());
                put(SlotAt::When, YesNo, false, (*when).into());
            }
            Self::OnUse { object, when, .. } => {
                put(SlotAt::Object, Object, true, object.into());
                put(SlotAt::When, YesNo, false, (*when).into());
            }
            Self::Say { speaker, .. } => put(SlotAt::Speaker, Person, false, speaker.into()),
            Self::Choice { options } => {
                for (i, option) in options.iter().enumerate() {
                    put(SlotAt::Answer(i), YesNo, false, option.when.into());
                }
            }
            Self::Branch { when, .. } => put(SlotAt::When, YesNo, false, (*when).into()),
            Self::Set { var, value, .. } => {
                put(SlotAt::Variable, Variable, true, var.into());
                put(SlotAt::Value, NUMBER, false, value.into());
            }
            Self::ChangeRegard { who, by, .. } => {
                put(SlotAt::Who, Person, false, who.into());
                put(SlotAt::By, NUMBER, false, by.into());
            }
            Self::Wait { seconds, .. } => put(SlotAt::Seconds, NUMBER, false, seconds.into()),
            Self::Exchange {
                take,
                take_gold,
                give,
                give_gold,
                give_xp,
                ..
            } => {
                for (i, stack) in take.iter().enumerate() {
                    put(SlotAt::TakeItem(i), Item, false, (&stack.item).into());
                    put(SlotAt::TakeCount(i), NUMBER, false, (&stack.count).into());
                }
                put(SlotAt::TakeGold, NUMBER, false, take_gold.into());
                for (i, stack) in give.iter().enumerate() {
                    put(SlotAt::GiveItem(i), Item, false, (&stack.item).into());
                    put(SlotAt::GiveCount(i), NUMBER, false, (&stack.count).into());
                }
                put(SlotAt::GiveGold, NUMBER, false, give_gold.into());
                put(SlotAt::GiveXp, NUMBER, false, give_xp.into());
            }
            Self::Stage {
                objectives,
                time_limit,
                ..
            } => {
                for (i, objective) in objectives.iter().enumerate() {
                    let takes = match objective.kind {
                        ObjectiveKind::Kill => Monster,
                        ObjectiveKind::Collect => Item,
                        ObjectiveKind::Talk | ObjectiveKind::Escort => Person,
                        ObjectiveKind::Reach => Place,
                        ObjectiveKind::Use => Object,
                    };
                    put(SlotAt::Target(i), takes, true, (&objective.target).into());
                    put(SlotAt::Count(i), NUMBER, true, (&objective.count).into());
                    if objective.kind == ObjectiveKind::Escort {
                        put(SlotAt::Goal(i), Place, true, (&objective.to).into());
                    }
                }
                put(SlotAt::TimeLimit, NUMBER, true, time_limit.into());
            }
            Self::Piece { slots, .. } => {
                for (i, slot) in slots.iter().enumerate() {
                    put(SlotAt::Piece(i), slot.takes, false, slot.value.clone());
                }
            }
            Self::Var { var } => put(SlotAt::Variable, Variable, true, var.into()),
            Self::Regard { who } => put(SlotAt::Who, Person, false, who.into()),
            Self::Carried { item } => put(SlotAt::Item, Item, false, item.into()),
            Self::Roll { from, to } => {
                put(SlotAt::From, NUMBER, false, from.into());
                put(SlotAt::To, NUMBER, false, to.into());
            }
            Self::Math { a, b, .. } | Self::Compare { a, b, .. } => {
                put(SlotAt::A, NUMBER, false, a.into());
                put(SlotAt::B, NUMBER, false, b.into());
            }
            Self::Chance { percent } => put(SlotAt::Percent, NUMBER, false, percent.into()),
            Self::And { inputs } | Self::Or { inputs } => {
                for (i, input) in inputs.iter().enumerate() {
                    put(SlotAt::Input(i), YesNo, false, Held::Box(*input));
                }
                if inputs.len() < MAX_PARTS {
                    put(SlotAt::Input(inputs.len()), YesNo, false, Held::Empty);
                }
            }
            Self::Not { input } => put(SlotAt::Input(0), YesNo, false, (*input).into()),
            Self::Is { question } => {
                if let Some(story) = question.story_slot() {
                    let holds = story.clone().map_or(Held::Empty, Held::Key);
                    put(SlotAt::Story, Story, true, holds);
                }
            }
            Self::Random { .. }
            | Self::Shop {}
            | Self::Start { .. }
            | Self::Finish { .. }
            | Self::Notify { .. }
            | Self::Item { .. }
            | Self::Monster { .. }
            | Self::Person { .. }
            | Self::Number { .. }
            | Self::PieceIn { .. }
            | Self::PieceOut { .. }
            | Self::PieceInput { .. }
            | Self::Gold {}
            | Self::Level {}
            | Self::Hour {}
            | Self::Objective { .. } => {}
        }
        slots
    }

    pub fn slot(&self, at: SlotAt) -> Option<SlotInfo> {
        self.slots().into_iter().find(|slot| slot.at == at)
    }

    /// Puts something into a slot in place of what is there: a value or a
    /// line. False, and nothing changes, if there is no such slot or it cannot
    /// hold that at all; whether a line is allowed says
    /// [`StoryFile::can_plug`]. [`Held::Empty`] makes it as in a new box, and
    /// removes an input of an `and` or `or`.
    pub fn put(&mut self, at: SlotAt, held: Held) -> bool {
        let Some(slot) = self.slot_mut(at) else {
            return false;
        };
        match (slot, held) {
            (SlotMut::Number(slot, _), Held::Number(number)) => *slot = Slot::Written(number),
            (SlotMut::Number(slot, _), Held::Box(id)) => *slot = Slot::From(id),
            (SlotMut::Number(slot, new), Held::Empty) => *slot = Slot::Written(new),
            (SlotMut::Key(slot), Held::Key(key)) => *slot = Slot::Written(key),
            (SlotMut::Key(slot), Held::Box(id)) => *slot = Slot::From(id),
            (SlotMut::Key(slot), Held::Empty) => *slot = Slot::default(),
            (SlotMut::When(slot), Held::Box(id)) => *slot = Some(id),
            (SlotMut::When(slot), Held::Empty) => *slot = None,
            (SlotMut::Input(inputs, i), Held::Box(id)) => match inputs.get_mut(i) {
                Some(input) => *input = id,
                None => inputs.push(id),
            },
            (SlotMut::Input(inputs, i), Held::Empty) => {
                if i < inputs.len() {
                    inputs.remove(i);
                }
            }
            (SlotMut::Story(slot), Held::Key(key)) => *slot = Some(key),
            (SlotMut::Story(slot), Held::Empty) => *slot = None,
            (SlotMut::Var(slot), Held::Var(var)) => *slot = Slot::Written(var),
            (SlotMut::Var(slot), Held::Box(id)) => *slot = Slot::From(id),
            (SlotMut::Var(slot), Held::Empty) => *slot = Slot::default(),
            (SlotMut::Piece(slot), Held::Empty) => slot.value = Held::nothing(slot.takes),
            (SlotMut::Piece(slot), held) if held.fits(slot.takes) => slot.value = held,
            _ => return false,
        }
        true
    }

    fn slot_mut(&mut self, at: SlotAt) -> Option<SlotMut<'_>> {
        Some(match (self, at) {
            (
                Self::Talk { when, .. }
                | Self::OnKill { when, .. }
                | Self::OnPickup { when, .. }
                | Self::OnEnter { when, .. }
                | Self::OnUse { when, .. }
                | Self::Branch { when, .. },
                SlotAt::When,
            )
            | (Self::Not { input: when }, SlotAt::Input(0)) => SlotMut::When(when),
            (Self::Choice { options }, SlotAt::Answer(i)) => {
                SlotMut::When(&mut options.get_mut(i)?.when)
            }
            (Self::And { inputs } | Self::Or { inputs }, SlotAt::Input(i)) => {
                if i > inputs.len() || i >= MAX_PARTS {
                    return None;
                }
                SlotMut::Input(inputs, i)
            }
            (Self::Piece { slots, .. }, SlotAt::Piece(i)) => SlotMut::Piece(slots.get_mut(i)?),
            (Self::Set { var, .. } | Self::Var { var }, SlotAt::Variable) => SlotMut::Var(var),
            (
                Self::Talk { who: key, .. }
                | Self::ChangeRegard { who: key, .. }
                | Self::Regard { who: key },
                SlotAt::Who,
            )
            | (Self::OnEnter { area: key, .. }, SlotAt::Area)
            | (Self::OnUse { object: key, .. }, SlotAt::Object)
            | (Self::OnKill { monster: key, .. }, SlotAt::Monster)
            | (Self::OnPickup { item: key, .. } | Self::Carried { item: key }, SlotAt::Item)
            | (Self::Say { speaker: key, .. }, SlotAt::Speaker) => SlotMut::Key(key),
            (Self::Exchange { take, .. }, SlotAt::TakeItem(i)) => {
                SlotMut::Key(&mut take.get_mut(i)?.item)
            }
            (Self::Exchange { take, .. }, SlotAt::TakeCount(i)) => {
                SlotMut::Number(&mut take.get_mut(i)?.count, 1)
            }
            (Self::Exchange { give, .. }, SlotAt::GiveItem(i)) => {
                SlotMut::Key(&mut give.get_mut(i)?.item)
            }
            (Self::Exchange { give, .. }, SlotAt::GiveCount(i)) => {
                SlotMut::Number(&mut give.get_mut(i)?.count, 1)
            }
            (Self::Stage { objectives, .. }, SlotAt::Target(i)) => {
                SlotMut::Key(&mut objectives.get_mut(i)?.target)
            }
            (Self::Stage { objectives, .. }, SlotAt::Goal(i)) => {
                let objective = objectives.get_mut(i)?;
                if objective.kind != ObjectiveKind::Escort {
                    return None;
                }
                SlotMut::Key(&mut objective.to)
            }
            (Self::Stage { objectives, .. }, SlotAt::Count(i)) => {
                SlotMut::Number(&mut objectives.get_mut(i)?.count, 1)
            }
            (
                Self::Exchange {
                    take_gold: number, ..
                },
                SlotAt::TakeGold,
            )
            | (
                Self::Exchange {
                    give_gold: number, ..
                },
                SlotAt::GiveGold,
            )
            | (
                Self::Exchange {
                    give_xp: number, ..
                },
                SlotAt::GiveXp,
            )
            | (Self::Set { value: number, .. }, SlotAt::Value)
            | (Self::ChangeRegard { by: number, .. }, SlotAt::By)
            | (
                Self::Wait {
                    seconds: number, ..
                },
                SlotAt::Seconds,
            )
            | (
                Self::Stage {
                    time_limit: number, ..
                },
                SlotAt::TimeLimit,
            )
            | (Self::Roll { from: number, .. }, SlotAt::From)
            | (Self::Roll { to: number, .. }, SlotAt::To)
            | (Self::Math { a: number, .. } | Self::Compare { a: number, .. }, SlotAt::A)
            | (Self::Math { b: number, .. } | Self::Compare { b: number, .. }, SlotAt::B)
            | (Self::Chance { percent: number }, SlotAt::Percent) => SlotMut::Number(number, 0),
            (Self::Is { question }, SlotAt::Story) => SlotMut::Story(question.story_slot_mut()?),
            _ => return None,
        })
    }

    /// The texts that players read, in which [boxes can be
    /// shown](Self::shown).
    pub fn texts(&self) -> Vec<&str> {
        match self {
            Self::Talk { topic: text, .. } | Self::Say { text, .. } | Self::Notify { text, .. } => {
                vec![text]
            }
            Self::Stage { text, busy, .. } => vec![text, busy],
            Self::Choice { options } => options.iter().map(|o| o.text.as_str()).collect(),
            _ => Vec::new(),
        }
    }

    pub fn texts_mut(&mut self) -> Vec<&mut String> {
        match self {
            Self::Talk { topic: text, .. } | Self::Say { text, .. } | Self::Notify { text, .. } => {
                vec![text]
            }
            Self::Stage { text, busy, .. } => vec![text, busy],
            Self::Choice { options } => options.iter_mut().map(|o| &mut o.text).collect(),
            _ => Vec::new(),
        }
    }

    /// The boxes whose values its texts show, `{box:<id>}`.
    pub fn shown(&self) -> Vec<NodeId> {
        self.texts().into_iter().flat_map(text::boxes).collect()
    }

    /// The value boxes that feed its slots.
    pub fn plugged(&self) -> Vec<NodeId> {
        let slots = self.slots().into_iter();
        let boxes = slots.filter_map(|slot| match slot.holds {
            Held::Box(id) => Some(id),
            _ => None,
        });
        boxes.collect()
    }

    /// The value boxes that it uses: in slots and in texts.
    pub fn uses(&self) -> Vec<NodeId> {
        let mut boxes = self.plugged();
        boxes.extend(self.shown());
        boxes
    }

    /// Uses another value box wherever it uses one, or none: for boxes that are
    /// deleted or copied. Without its box a slot is as in a new box. A text
    /// that shows a box that is gone stays, for the checks to find it.
    pub fn change_used(&mut self, mut to: impl FnMut(NodeId) -> Option<NodeId>) {
        // From the last on: an input that is removed moves those after it.
        for slot in self.slots().into_iter().rev() {
            if let Held::Box(id) = slot.holds {
                self.put(slot.at, to(id).into());
            }
        }
        for text in self.texts_mut() {
            *text = text::replace_boxes(text, |id| to(id).map(|id| format!("{{box:{id}}}")));
        }
    }

    /// The variables that it reads, changes or hands to a piece. Texts can
    /// show others.
    pub fn vars(&self) -> Vec<VarId> {
        let slots = self.slots().into_iter();
        let vars = slots.filter_map(|slot| match slot.holds {
            Held::Var(var) if var.0 != 0 => Some(var),
            _ => None,
        });
        vars.collect()
    }
}

/// A slot to be changed; a number with what a new box has there.
enum SlotMut<'a> {
    Number(&'a mut Number, i64),
    Key(&'a mut Key),
    When(&'a mut Option<NodeId>),
    Input(&'a mut Vec<NodeId>, usize),
    Story(&'a mut Option<String>),
    Var(&'a mut Variable),
    Piece(&'a mut PieceSlot),
}

impl Question {
    fn story_slot(&self) -> Option<&Option<String>> {
        match self {
            Self::Quest { story, .. }
            | Self::Stage { story, .. }
            | Self::StageReady { story, .. } => Some(story),
            Self::Weather { .. } => None,
        }
    }

    pub(crate) fn story_slot_mut(&mut self) -> Option<&mut Option<String>> {
        match self {
            Self::Quest { story, .. }
            | Self::Stage { story, .. }
            | Self::StageReady { story, .. } => Some(story),
            Self::Weather { .. } => None,
        }
    }

    /// The key of the other story that it asks about.
    pub fn story(&self) -> Option<&str> {
        self.story_slot()?.as_deref()
    }
}

impl StoryFile {
    /// The number that a slot has at any time. None: it is worked out while
    /// the story runs, or the box is not there.
    pub fn number_in(&self, slot: &Number) -> Option<i64> {
        match slot {
            Slot::Written(number) => Some(*number),
            Slot::From(id) => match self.node(*id)?.kind {
                Kind::Number { value } => Some(value),
                _ => None,
            },
        }
    }

    /// The key of the thing in a slot. None: the box that feeds it is not
    /// there, or gives something else.
    pub fn key_in<'a>(&'a self, slot: &'a Key) -> Option<&'a str> {
        match slot {
            Slot::Written(key) => Some(key),
            Slot::From(id) => self.node(*id)?.kind.key(),
        }
    }
}

impl Kind {
    /// What is chosen in an `item`, `monster` or `person` box.
    pub fn key(&self) -> Option<&str> {
        match self {
            Self::Item { item: key }
            | Self::Monster { monster: key }
            | Self::Person { person: key } => Some(key),
            _ => None,
        }
    }
}
