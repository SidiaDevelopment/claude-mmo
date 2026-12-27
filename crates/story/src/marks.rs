//! What somebody has for a player, to be shown above their head.

use std::collections::BTreeSet;

use ids::ItemId;

use crate::file::During;
use crate::stories::{Node, Step};
use crate::{NodeId, Outcome, Phase, Stories, Story, Target, View, Who};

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
        for step in follows(story, entry) {
            match step {
                Step::Start(_) => starts = true,
                Step::Finish(Outcome::Done) => finishes = true,
                Step::Stage { .. } | Step::Exchange { .. } | Step::Set { .. } => moves = true,
                _ => {}
            }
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

/// All that an entry can lead to, up to the next stages: what comes after them is
/// another matter.
fn follows<'a>(story: &'a Story, entry: &Node) -> Vec<&'a Step> {
    let (mut open, mut seen) = (entry.step.outputs(), BTreeSet::new());
    let mut steps = Vec::new();
    while let Some(place) = open.pop() {
        let Some(node) = story.nodes.get(usize::from(place)) else {
            continue;
        };
        if !seen.insert(place) {
            continue;
        }
        steps.push(&node.step);
        if !matches!(node.step, Step::Stage { .. }) {
            open.extend(node.step.outputs());
        }
    }
    steps
}

impl Story {
    /// Who gives the character such an item when one speaks to them in this stage. As in
    /// [`Self::talkers`], conditions are not asked.
    pub fn givers(&self, stage: NodeId, item: ItemId) -> Vec<Who> {
        let mut givers = Vec::new();
        for node in &self.nodes {
            let Step::Talk {
                who: Some(who),
                during,
                ..
            } = &node.step
            else {
                continue;
            };
            let is_offered = match during {
                During::Active => true,
                During::Stage { stage: of, ready } => *of == stage && !ready,
                _ => false,
            };
            let gives = |step: &&Step| match step {
                Step::Exchange { exchange, .. } => exchange.give.iter().any(|(i, _)| *i == item),
                _ => false,
            };
            if is_offered && !givers.contains(who) && follows(self, node).iter().any(gives) {
                givers.push(*who);
            }
        }
        givers
    }

    /// Who can move the quest on or end it when one speaks to them in this stage.
    /// `ready`: all its objectives are met. Conditions of the entries are not asked,
    /// for whoever knows only the stage; the server knows better, see [`Stories::mark`].
    /// If somebody waits for just that, the others are left out.
    pub fn talkers(&self, stage: NodeId, ready: bool) -> Vec<Who> {
        let among = |wanted: bool| {
            let mut talkers = Vec::new();
            for node in &self.nodes {
                let Step::Talk {
                    who: Some(who),
                    during: During::Stage { stage: of, ready },
                    ..
                } = &node.step
                else {
                    continue;
                };
                if (*of, *ready) == (stage, wanted)
                    && matches!(Aim::of(self, node), Aim::Step | Aim::Finish)
                    && !talkers.contains(who)
                {
                    talkers.push(*who);
                }
            }
            talkers
        };
        let waiting = if ready { among(true) } else { Vec::new() };
        if waiting.is_empty() {
            among(false)
        } else {
            waiting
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
