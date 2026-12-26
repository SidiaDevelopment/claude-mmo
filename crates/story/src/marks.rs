//! What somebody has for a player, to be shown above their head.

use std::collections::BTreeSet;

use crate::file::During;
use crate::stories::{Node, Step};
use crate::{Outcome, Phase, Stories, Story, Target, View, Who};

/// The most important of what there is, the last of these being the most.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Default)]
pub enum Mark {
    #[default]
    Nothing,
    /// Something to say that moves no quest.
    Talk,
    /// A step of an active quest.
    Step,
    /// A quest that can begin.
    New,
    /// A quest that can be done here.
    HandIn,
}

/// What a `talk` entry is there for, by all that it can lead to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Aim {
    Talk,
    Step,
    Start,
    Finish,
}

impl Aim {
    pub fn of(story: &Story, entry: &Node) -> Self {
        let Step::Talk { during, .. } = &entry.step else {
            return Self::Talk;
        };
        let (mut starts, mut finishes, mut moves) = (false, false, false);
        let (mut open, mut seen) = (entry.step.outputs(), BTreeSet::new());
        while let Some(place) = open.pop() {
            let Some(node) = story.nodes.get(usize::from(place)) else {
                continue;
            };
            if !seen.insert(place) {
                continue;
            }
            match &node.step {
                Step::Start(_) => starts = true,
                Step::Finish(Outcome::Done) => finishes = true,
                Step::Stage { .. } => {
                    // What comes after it is another matter.
                    moves = true;
                    continue;
                }
                Step::Exchange { .. } | Step::Set { .. } => moves = true,
                _ => {}
            }
            open.extend(node.step.outputs());
        }
        let is_on = matches!(during, During::Active | During::Stage { .. });
        match () {
            () if is_on && finishes => Self::Finish,
            () if starts && !is_on => Self::Start,
            () if is_on && moves => Self::Step,
            () => Self::Talk,
        }
    }
}

impl Stories {
    /// What somebody has for the character now.
    ///
    /// It looks only at the `talk` entries of this one person and at what the
    /// current stages want of them, so it can be asked for everybody in sight.
    /// It changes only with what a [`View`] gives: the state of any quest with
    /// its counts, a variable, regard, items carried, gold, level, and, if a
    /// condition asks for them, the hour and the weather. A condition with a
    /// `chance` counts as true, whatever the roll will be.
    pub fn mark(&self, who: Who, view: &dyn View) -> Mark {
        let mut mark = Mark::Nothing;
        self.offered(who, view, &mut |_| 0, &mut |entry, aim, _, _, _| {
            let is_active = || view.quest(entry.story).phase == Phase::Active;
            mark = mark.max(match aim {
                Aim::Finish => Mark::HandIn,
                Aim::Start if !is_active() => Mark::New,
                Aim::Step => Mark::Step,
                Aim::Start | Aim::Talk => Mark::Talk,
            });
        });
        if mark < Mark::Step {
            let wanted = self.is_wanted(Target::Talk(who), view)
                || self
                    .escorts_of(who)
                    .iter()
                    .any(|t| self.is_wanted(*t, view));
            if wanted {
                mark = Mark::Step;
            }
        }
        mark
    }
}
