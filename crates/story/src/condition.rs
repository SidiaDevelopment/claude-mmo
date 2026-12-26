use ids::{ItemId, StoryId};

use crate::file::Op;
use crate::{Dice, NodeId, Phase, QuestStatus, VarId, View, Weather};

/// All of them must hold.
pub(crate) type Condition = Vec<Term>;

/// A term with ids. `is`: false for "is not".
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Term {
    Hour(Op, i64),
    Weather {
        is: bool,
        weather: Weather,
    },
    Level(Op, i64),
    Gold(Op, i64),
    Item(ItemId, Op, i64),
    Var(VarId, Op, i64),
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
    Chance(u32),
}

/// What a run sees: the view, and on top of it what the run itself has changed
/// since the view was made.
pub(crate) struct Sight<'a> {
    pub view: &'a dyn View,
    pub story: StoryId,
    pub vars: Vec<(VarId, i32)>,
    pub started: bool,
}

impl<'a> Sight<'a> {
    pub fn new(view: &'a dyn View, story: StoryId) -> Self {
        Self {
            view,
            story,
            vars: Vec::new(),
            started: false,
        }
    }

    pub fn var(&self, id: VarId) -> i32 {
        let changed = self.vars.iter().rev().find(|(var, _)| *var == id);
        changed.map_or_else(|| self.view.var(self.story, id), |(_, value)| *value)
    }

    pub fn quest(&self, story: StoryId) -> QuestStatus {
        if self.started && story == self.story {
            return QuestStatus {
                phase: Phase::Active,
                ..QuestStatus::default()
            };
        }
        self.view.quest(story)
    }

    pub fn holds(&self, condition: &[Term], dice: &mut Dice) -> bool {
        condition.iter().all(|term| self.term(term, dice))
    }

    fn term(&self, term: &Term, dice: &mut Dice) -> bool {
        match *term {
            Term::Hour(op, value) => compare(self.view.hour().into(), op, value),
            Term::Weather { is, weather } => (self.view.weather() == weather) == is,
            Term::Level(op, value) => compare(self.view.level().into(), op, value),
            Term::Gold(op, value) => {
                let gold = i64::try_from(self.view.gold()).unwrap_or(i64::MAX);
                compare(gold, op, value)
            }
            Term::Item(item, op, value) => compare(self.view.carried(item).into(), op, value),
            Term::Var(var, op, value) => compare(self.var(var).into(), op, value),
            Term::Quest { story, is, phase } => (self.quest(story).phase == phase) == is,
            Term::Stage { story, is, node } => (self.quest(story).stage == Some(node)) == is,
            Term::StageReady { story, ready } => self.quest(story).ready == ready,
            Term::Chance(percent) => dice(100) < percent,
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
