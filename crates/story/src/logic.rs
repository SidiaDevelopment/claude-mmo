//! Conditions as they are run: logic boxes, asked when a condition pin is.

use std::collections::BTreeMap;

use ids::{ItemId, StoryId};

use crate::file::{Amount, During, Op};
use crate::stories::Step;
use crate::{Dice, NodeId, Phase, QuestStatus, Story, VarId, View, Weather};

/// Most logic boxes behind each other on the way to a condition pin, the last
/// `check` included. The checks refuse more, so that asking can be recursive.
pub const MAX_LOGIC_DEPTH: usize = 32;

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

/// What is attached to a condition pin: the place of a logic box in
/// `Story::nodes`. None: always yes.
pub(crate) type When = Option<u16>;

/// A logic box. The numbers are places in `Story::nodes`.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Logic {
    Check(Test),
    And(Vec<u16>),
    Or(Vec<u16>),
    /// None only while a story with a mistake is checked.
    Not(Option<u16>),
}

impl Logic {
    pub fn inputs(&self) -> &[u16] {
        match self {
            Self::Check(_) => &[],
            Self::And(inputs) | Self::Or(inputs) => inputs,
            Self::Not(input) => input.as_slice(),
        }
    }
}

/// A check with ids. `is`: false for "is not".
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Test {
    Hour(Op, Amount),
    Weather {
        is: bool,
        weather: Weather,
    },
    Level(Op, Amount),
    Gold(Op, Amount),
    Item(ItemId, Op, Amount),
    Var(VarId, Op, Amount),
    Quest {
        story: StoryId,
        is: bool,
        phase: Phase,
    },
    Stage {
        story: StoryId,
        is: bool,
        node: NodeId,
    },
    StageReady {
        story: StoryId,
        ready: bool,
    },
    Objective {
        story: StoryId,
        /// Its place in the stage, from 0.
        objective: usize,
        op: Op,
        value: Amount,
    },
    Chance(Amount),
}

/// What a run sees: the view, and on top of it what the run itself has changed
/// since the view was made.
pub(crate) struct Sight<'a> {
    pub view: &'a dyn View,
    pub story: &'a Story,
    pub vars: Vec<(VarId, i32)>,
    pub started: bool,
}

/// The answers of the boxes that one question has reached, by their places.
type Known = BTreeMap<u16, bool>;

impl<'a> Sight<'a> {
    pub fn new(view: &'a dyn View, story: &'a Story) -> Self {
        Self {
            view,
            story,
            vars: Vec::new(),
            started: false,
        }
    }

    pub fn var(&self, id: VarId) -> i32 {
        let changed = self.vars.iter().rev().find(|(var, _)| *var == id);
        changed.map_or_else(|| self.view.var(self.story.id, id), |(_, value)| *value)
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

    fn objective(&self, story: StoryId, objective: usize) -> u32 {
        if self.started && story == self.story.id {
            return 0;
        }
        self.view.objective(story, objective)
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
    pub fn holds(&self, when: When, dice: &mut Dice) -> bool {
        when.is_none_or(|place| self.ask(place, 1, &mut Known::new(), dice))
    }

    /// The answers of all logic boxes of the story.
    pub fn answers(&self, dice: &mut Dice) -> BTreeMap<NodeId, bool> {
        let (mut known, mut answers) = (Known::new(), BTreeMap::new());
        for (place, node) in (0..=u16::MAX).zip(&self.story.nodes) {
            if matches!(node.step, Step::Logic(_)) {
                answers.insert(node.id, self.ask(place, 1, &mut known, dice));
            }
        }
        answers
    }

    fn ask(&self, place: u16, depth: usize, known: &mut Known, dice: &mut Dice) -> bool {
        if let Some(answer) = known.get(&place) {
            return *answer;
        }
        let node = self.story.nodes.get(usize::from(place));
        let Some(Step::Logic(logic)) = node.map(|node| &node.step) else {
            return false;
        };
        if depth > MAX_LOGIC_DEPTH {
            return false;
        }
        let mut ask = |input: &u16| self.ask(*input, depth + 1, known, dice);
        let answer = match logic {
            Logic::And(inputs) => inputs.iter().all(ask),
            Logic::Or(inputs) => inputs.iter().any(ask),
            Logic::Not(input) => !input.as_ref().is_none_or(&mut ask),
            Logic::Check(test) => self.test(test, dice),
        };
        known.insert(place, answer);
        answer
    }

    fn amount(&self, amount: Amount) -> i64 {
        match amount {
            Amount::Number(number) => number,
            Amount::Var { var } => self.var(var).into(),
        }
    }

    fn test(&self, test: &Test, dice: &mut Dice) -> bool {
        let is = |a: i64, op, b| compare(a, op, self.amount(b));
        match *test {
            Test::Hour(op, value) => is(self.view.hour().into(), op, value),
            Test::Weather { is, weather } => (self.view.weather() == weather) == is,
            Test::Level(op, value) => is(self.view.level().into(), op, value),
            Test::Gold(op, value) => {
                let gold = i64::try_from(self.view.gold()).unwrap_or(i64::MAX);
                is(gold, op, value)
            }
            Test::Item(item, op, value) => is(self.view.carried(item).into(), op, value),
            Test::Var(var, op, value) => is(self.var(var).into(), op, value),
            Test::Quest { story, is, phase } => (self.quest(story).phase == phase) == is,
            Test::Stage { story, is, node } => (self.quest(story).stage == Some(node)) == is,
            Test::StageReady { story, ready } => self.quest(story).ready == ready,
            Test::Objective {
                story,
                objective,
                op,
                value,
            } => is(self.objective(story, objective).into(), op, value),
            Test::Chance(percent) => i64::from(dice(100)) < self.amount(percent),
        }
    }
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
