//! Value boxes as they are run: worked out when a slot or a text asks.

use std::collections::BTreeMap;

use ids::{ItemId, MonsterId, StoryId};

use crate::file::{During, MathOp, Op};
use crate::stories::Step;
use crate::text::Shown;
use crate::{Dice, Exchange, NodeId, Phase, QuestStatus, Story, Text, VarId, View, Weather, Who};

/// Most value boxes behind each other on the way to a slot. The checks refuse
/// more, so that asking can be recursive.
pub const MAX_DEPTH: usize = 32;

/// Why an entry is not offered now, see [`Story::why_not`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WhyNot {
    /// It belongs before the quest, which is active already.
    Active,
    /// The quest is done and cannot be done again.
    Over,
    /// This quest has to be done first.
    Requires(StoryId),
    NotActive,
    OtherStage,
    /// Not all objectives of the stage are met.
    NotReady,
    NotDone,
    NotFailed,
    /// Its condition says no.
    Condition,
}

/// What a value box gives at one moment, see [`Story::values`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Value {
    Number(i64),
    Yes(bool),
    Item(ItemId),
    Monster(MonsterId),
    Person(Who),
    /// Nothing that can be shown: only in a piece that is checked by itself.
    Unknown,
}

/// What is attached to a condition pin: the place of a value box in
/// `Story::nodes`. None: always yes.
pub(crate) type When = Option<u16>;

/// What is in a slot for a number.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Num {
    /// Also from a `number` box.
    Written(i64),
    /// The place of a value box in `Story::nodes`.
    Box(u16),
}

/// What a value box does. Things are ids, slots for them are filled in.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Rule {
    /// The same always.
    Gives(Value),
    Var(VarId),
    /// None only while a story with a mistake is checked.
    Regard(Option<Who>),
    Carried(ItemId),
    Gold,
    Level,
    Hour,
    /// Its place in the stage, from 0.
    Objective(usize),
    Roll(Num, Num),
    Math(Num, MathOp, Num),
    Compare(Num, Op, Num),
    Quest {
        story: StoryId,
        phase: Phase,
    },
    Stage {
        story: StoryId,
        node: NodeId,
    },
    StageReady {
        story: StoryId,
        ready: bool,
    },
    Weather(Weather),
    Chance(Num),
    And(Vec<u16>),
    Or(Vec<u16>),
    /// None only while a story with a mistake is checked.
    Not(Option<u16>),
}

/// What the `roll` boxes have given in a run.
pub(crate) type Rolls = BTreeMap<NodeId, i64>;

/// What a run sees: the view, and on top of it what the run itself has changed
/// since the view was made.
pub(crate) struct Sight<'a> {
    pub view: &'a dyn View,
    pub story: &'a Story,
    pub vars: Vec<(VarId, i32)>,
    pub regards: Vec<(Who, i32)>,
    pub started: bool,
    pub rolls: Rolls,
    /// An exchange that is not done yet: for what is done together with it.
    pub traded: Option<Exchange>,
}

/// What the boxes that one question has reached give, by their places.
pub(crate) type Known = BTreeMap<u16, Value>;

impl<'a> Sight<'a> {
    pub fn new(view: &'a dyn View, story: &'a Story) -> Self {
        Self {
            view,
            story,
            vars: Vec::new(),
            regards: Vec::new(),
            started: false,
            rolls: Rolls::new(),
            traded: None,
        }
    }

    pub fn var(&self, id: VarId) -> i32 {
        let changed = self.vars.iter().rev().find(|(var, _)| *var == id);
        changed.map_or_else(|| self.view.var(self.story.id, id), |(_, value)| *value)
    }

    pub fn regard(&self, who: Who) -> i32 {
        let changed = self.regards.iter().rev().find(|(other, _)| *other == who);
        changed.map_or_else(|| self.view.regard(who), |(_, value)| *value)
    }

    pub fn quest(&self, story: StoryId) -> QuestStatus {
        if self.started && story == self.story.id {
            return QuestStatus {
                phase: Phase::Active,
                ..QuestStatus::default()
            };
        }
        self.view.quest(story)
    }

    fn objective(&self, objective: usize) -> u32 {
        if self.started {
            return 0;
        }
        self.view.objective(self.story.id, objective)
    }

    fn gold(&self) -> i64 {
        let gold = i64::try_from(self.view.gold()).unwrap_or(i64::MAX);
        let Some(traded) = &self.traded else {
            return gold;
        };
        gold.saturating_sub(traded.take_gold.into())
            .saturating_add(traded.give_gold.into())
            .max(0)
    }

    fn carried(&self, item: ItemId) -> i64 {
        let mut carried = i64::from(self.view.carried(item));
        if let Some(Exchange { take, give, .. }) = &self.traded {
            let of = |stacks: &[(ItemId, u16)]| -> i64 {
                let these = stacks.iter().filter(|(other, _)| *other == item);
                these.map(|(_, count)| i64::from(*count)).sum()
            };
            carried = (carried - of(take) + of(give)).max(0);
        }
        carried
    }

    /// Whether the quest is in the part that an entry belongs to.
    pub fn is_during(&self, during: During) -> bool {
        self.not_during(during).is_none()
    }

    /// Why the quest is not in the part that an entry belongs to.
    pub fn not_during(&self, during: During) -> Option<WhyNot> {
        let quest = self.quest(self.story.id);
        let unless = |is: bool, why| (!is).then_some(why);
        match during {
            During::Always => None,
            During::Before => {
                let info = self.story.quest.as_ref();
                let repeatable = info.is_some_and(|q| q.repeatable);
                match quest.phase {
                    Phase::Active => Some(WhyNot::Active),
                    Phase::Done if !repeatable => Some(WhyNot::Over),
                    _ => self.missing().map(WhyNot::Requires),
                }
            }
            During::Active => unless(quest.phase == Phase::Active, WhyNot::NotActive),
            During::Stage { .. } if quest.phase != Phase::Active => Some(WhyNot::NotActive),
            During::Stage { stage, .. } if quest.stage != Some(stage) => Some(WhyNot::OtherStage),
            During::Stage { ready, .. } => unless(quest.ready || !ready, WhyNot::NotReady),
            During::Done => unless(quest.phase == Phase::Done, WhyNot::NotDone),
            During::Failed => unless(quest.phase == Phase::Failed, WhyNot::NotFailed),
        }
    }

    /// The first quest that has to be done before this one and is not.
    fn missing(&self) -> Option<StoryId> {
        let quest = self.story.quest.as_ref();
        let mut required = quest.into_iter().flat_map(|q| &q.requires).copied();
        required.find(|story| self.quest(*story).phase != Phase::Done)
    }

    /// Asks a condition pin. Each box is asked at most once, and only if the
    /// answer depends on it, so a `chance` behind two others is one roll.
    pub fn holds(&mut self, when: When, dice: &mut Dice) -> bool {
        when.is_none_or(|place| self.yes(place, 1, &mut Known::new(), dice))
    }

    /// What is in a slot for a number. Slots that are asked together share
    /// `known`.
    pub fn number(&mut self, slot: Num, known: &mut Known, dice: &mut Dice) -> i64 {
        self.num(slot, 1, known, dice)
    }

    /// What all value boxes of the story give.
    pub fn values(&mut self, dice: &mut Dice) -> BTreeMap<NodeId, Value> {
        let (mut known, mut values) = (Known::new(), BTreeMap::new());
        let story = self.story;
        for (place, node) in (0..=u16::MAX).zip(&story.nodes) {
            if matches!(node.step, Step::Value(_)) {
                values.insert(node.id, self.ask(place, 1, &mut known, dice));
            }
        }
        values
    }

    pub fn fill(&mut self, text: &Text, dice: &mut Dice) -> String {
        let numbers = self.numbers(text, dice);
        text.fill_in(self.view.player(), &numbers)
    }

    /// What a text shows, in order.
    pub fn numbers(&mut self, text: &Text, dice: &mut Dice) -> Vec<i64> {
        let mut known = Known::new();
        let numbers = text.shows().map(|shown| match shown {
            Shown::Var(id) => self.var(id).into(),
            Shown::Box(id) => {
                let place = self.story.place(id);
                let number = place.map(|place| self.num(Num::Box(place), 1, &mut known, dice));
                number.unwrap_or(0)
            }
        });
        numbers.collect()
    }

    // That a line joins equal types is checked: the other cases cannot be.

    fn yes(&mut self, place: u16, depth: usize, known: &mut Known, dice: &mut Dice) -> bool {
        self.ask(place, depth, known, dice) == Value::Yes(true)
    }

    fn num(&mut self, slot: Num, depth: usize, known: &mut Known, dice: &mut Dice) -> i64 {
        match slot {
            Num::Written(number) => number,
            Num::Box(place) => match self.ask(place, depth, known, dice) {
                Value::Number(number) => number,
                _ => 0,
            },
        }
    }

    fn ask(&mut self, place: u16, depth: usize, known: &mut Known, dice: &mut Dice) -> Value {
        if let Some(value) = known.get(&place) {
            return *value;
        }
        let story = self.story;
        let node = story.nodes.get(usize::from(place));
        let Some((id, Step::Value(rule))) = node.map(|node| (node.id, &node.step)) else {
            return Value::Yes(false);
        };
        if depth > MAX_DEPTH {
            return Value::Yes(false);
        }
        let value = self.give(id, rule, depth + 1, known, dice);
        known.insert(place, value);
        value
    }

    /// `depth`: of what is behind it.
    fn give(
        &mut self,
        id: NodeId,
        rule: &Rule,
        depth: usize,
        known: &mut Known,
        dice: &mut Dice,
    ) -> Value {
        let number = match rule {
            Rule::Gives(value) => return *value,
            Rule::Var(var) => self.var(*var).into(),
            Rule::Regard(who) => who.map_or(0, |who| self.regard(who)).into(),
            Rule::Carried(item) => self.carried(*item),
            Rule::Gold => self.gold(),
            Rule::Level => self.view.level().into(),
            Rule::Hour => self.view.hour().into(),
            Rule::Objective(objective) => self.objective(*objective).into(),
            Rule::Roll(from, to) => {
                if let Some(rolled) = self.rolls.get(&id) {
                    return Value::Number(*rolled);
                }
                let from = self.num(*from, depth, known, dice);
                let to = self.num(*to, depth, known, dice);
                let rolled = roll(from, to, dice);
                self.rolls.insert(id, rolled);
                rolled
            }
            Rule::Math(a, op, b) => {
                let a = self.num(*a, depth, known, dice);
                let b = self.num(*b, depth, known, dice);
                match op {
                    MathOp::Plus => a.saturating_add(b),
                    MathOp::Minus => a.saturating_sub(b),
                    MathOp::Times => a.saturating_mul(b),
                    MathOp::Lower => a.min(b),
                    MathOp::Higher => a.max(b),
                }
            }
            rule => return Value::Yes(self.answer(rule, depth, known, dice)),
        };
        Value::Number(number)
    }

    fn answer(&mut self, rule: &Rule, depth: usize, known: &mut Known, dice: &mut Dice) -> bool {
        match rule {
            Rule::Compare(a, op, b) => {
                let a = self.num(*a, depth, known, dice);
                compare(a, *op, self.num(*b, depth, known, dice))
            }
            Rule::Quest { story, phase } => self.quest(*story).phase == *phase,
            Rule::Stage { story, node } => self.quest(*story).stage == Some(*node),
            Rule::StageReady { story, ready } => self.quest(*story).ready == *ready,
            Rule::Weather(weather) => self.view.weather() == *weather,
            Rule::Chance(percent) => {
                let percent = self.num(*percent, depth, known, dice);
                i64::from(dice(100)) < percent
            }
            Rule::And(inputs) => inputs.iter().all(|i| self.yes(*i, depth, known, dice)),
            Rule::Or(inputs) => inputs.iter().any(|i| self.yes(*i, depth, known, dice)),
            Rule::Not(Some(input)) => !self.yes(*input, depth, known, dice),
            // The numbers and things are not asked here.
            _ => false,
        }
    }
}

/// One of the numbers between these two, in whichever order they are.
fn roll(from: i64, to: i64, dice: &mut Dice) -> i64 {
    let (low, high) = (from.min(to), from.max(to));
    let more = u32::try_from(high.saturating_sub(low)).unwrap_or(u32::MAX);
    low.saturating_add(dice(more.saturating_add(1)).into())
}

fn compare(a: i64, op: Op, b: i64) -> bool {
    match op {
        Op::Equal => a == b,
        Op::NotEqual => a != b,
        Op::Below => a < b,
        Op::AtMost => a <= b,
        Op::Above => a > b,
        Op::AtLeast => a >= b,
    }
}
