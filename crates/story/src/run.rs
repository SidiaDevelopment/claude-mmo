//! The interpreter.

use ids::{NpcId, StoryId};
use serde::{Deserialize, Serialize};

use crate::file::SetOp;
use crate::logic::Sight;
use crate::quest::may_start;
use crate::stories::{Next, Node, Step};
use crate::{
    Dice, Entry, Exchange, NodeId, Phase, QuestStep, Speaker, Stories, Story, Text, VarId, View,
    Who,
};

/// So many nodes can follow each other before the run has to wait or end.
pub const MAX_STEPS: usize = 256;

/// A walk through a story, between two calls of [`advance`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Run {
    pub story: StoryId,
    /// Where it waits.
    pub node: NodeId,
    /// The one spoken to. None: a run without a conversation.
    pub who: Option<Who>,
    pub waits: Waits,
}

/// What a run waits for.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Waits {
    /// [`Happened::Begun`]
    Begin,
    /// [`Happened::Continued`]
    Continue,
    /// [`Happened::Chosen`] with one of these.
    Choice(Vec<u8>),
    /// [`Happened::ExchangeOk`] or [`Happened::ExchangeFailed`]
    Exchange,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Happened {
    Begun,
    /// The player has read the line.
    Continued,
    /// [`ShownOption::index`]
    Chosen(u8),
    ExchangeOk,
    ExchangeFailed,
}

/// What the caller has to do, in the order of the list, before it advances any
/// run of the character again.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Effect {
    /// Show a line. The run waits for the player to continue.
    Line {
        speaker: Speaker,
        text: String,
    },
    /// Show answers. The run waits for one to be chosen.
    Options(Vec<ShownOption>),
    OpenShop(NpcId),
    /// Store this value.
    SetVar {
        story: StoryId,
        var: VarId,
        value: i32,
    },
    /// Try this and advance the run with the outcome. If it works, all of
    /// `with` is done in the same transaction, in this order; it is not handed
    /// out again afterwards.
    Exchange {
        story: StoryId,
        exchange: Exchange,
        with: Vec<Change>,
    },
    /// See [`crate::QuestBook::change`].
    Quest {
        story: StoryId,
        step: QuestStep,
    },
    Notify(String),
    /// Always the last one, and there exactly if [`Turn::run`] is None. A
    /// fault is for the log.
    Ended(Option<Fault>),
}

/// Something that belongs to an exchange, from the nodes directly after it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Change {
    /// As [`Effect::SetVar`].
    SetVar { var: VarId, value: i32 },
    /// As [`Effect::Quest`].
    Quest(QuestStep),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ShownOption {
    /// Its place among all options of the node, hidden ones included.
    pub index: u8,
    pub text: String,
}

/// Why a run ended where it should not have.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error("story {story}, node {node}: {reason}")]
pub struct Fault {
    pub story: StoryId,
    pub node: NodeId,
    pub reason: Reason,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum Reason {
    #[error("{MAX_STEPS} nodes without waiting for the player")]
    TooLong,
    #[error("the story or the node does not exist, or nothing can go on there")]
    Missing,
    #[error("the quest is not active")]
    NotActive,
    #[error("the quest is done and cannot be repeated")]
    AlreadyDone,
    #[error("a quest that has to be done before is not done")]
    Requires,
}

/// The run does not wait for this. It is as before.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error("the run does not wait for {0:?}")]
pub struct Unexpected(pub Happened);

/// What came of [`advance`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Turn {
    pub story: StoryId,
    /// None: it has ended.
    pub run: Option<Run>,
    pub effects: Vec<Effect>,
    /// The nodes it went through, an entry where it began included: for the
    /// editor and for tests.
    pub visited: Vec<NodeId>,
}

impl Run {
    /// A conversation, from a `talk` entry.
    pub fn talk(entry: Entry, who: Who) -> Self {
        Self::new(entry, Some(who))
    }

    /// Without a conversation: from `on_kill`, `on_pickup` or a stage whose
    /// objectives are met.
    pub fn silent(entry: Entry) -> Self {
        Self::new(entry, None)
    }

    fn new(entry: Entry, who: Option<Who>) -> Self {
        Self {
            story: entry.story,
            node: entry.node,
            who,
            waits: Waits::Begin,
        }
    }
}

/// Takes a run to the next place where it waits, or to its end. Does nothing
/// by itself: what is to be done is in the effects.
pub fn advance(
    stories: &Stories,
    run: &Run,
    happened: Happened,
    view: &dyn View,
    dice: &mut Dice,
) -> Result<Turn, Unexpected> {
    let expected = match (&run.waits, happened) {
        (Waits::Begin, Happened::Begun)
        | (Waits::Continue, Happened::Continued)
        | (Waits::Exchange, Happened::ExchangeOk | Happened::ExchangeFailed) => true,
        (Waits::Choice(shown), Happened::Chosen(index)) => shown.contains(&index),
        _ => false,
    };
    if !expected {
        return Err(Unexpected(happened));
    }
    let mut effects = Vec::new();
    let mut visited = Vec::new();
    if happened == Happened::Begun {
        visited.push(run.node);
    }
    let story = stories.get(run.story);
    let next = story.and_then(|story| Some((story, leave(story, run, happened, &mut visited)?)));
    let result = match next {
        // Such a thing can happen to a run that was stored and is loaded with
        // other stories.
        None => Err(Fault {
            story: run.story,
            node: run.node,
            reason: Reason::Missing,
        }),
        Some((story, next)) => {
            let mut walk = Walk {
                story,
                who: run.who,
                sight: Sight::new(view, story),
                dice,
                effects: &mut effects,
                visited: &mut visited,
            };
            walk.go(next)
        }
    };
    let story = run.story;
    let run = match result {
        Ok(run) => run,
        Err(fault) => {
            effects.push(Effect::Ended(Some(fault)));
            None
        }
    };
    if run.is_none() && !matches!(effects.last(), Some(Effect::Ended(_))) {
        effects.push(Effect::Ended(None));
    }
    Ok(Turn {
        story,
        run,
        effects,
        visited,
    })
}

/// The output by which a run leaves the node where it waited.
fn leave(story: &Story, run: &Run, happened: Happened, visited: &mut Vec<NodeId>) -> Option<Next> {
    let step = &story.node(run.node)?.step;
    let next = match (happened, step) {
        (
            Happened::Begun,
            Step::Talk { next, .. }
            | Step::OnKill { next, .. }
            | Step::OnPickup { next, .. }
            | Step::Stage { done: next, .. },
        ) => *next,
        (Happened::Continued, Step::Say { next, .. }) => *next,
        (Happened::Chosen(index), Step::Choice(answers)) => answers.get(usize::from(index))?.to,
        // What belongs to the exchange was done together with it.
        (Happened::ExchangeOk, Step::Exchange { ok, .. }) => {
            let (bundle, next) = bundle(story, *ok);
            visited.extend(bundle.iter().map(|node| node.id));
            next
        }
        (Happened::ExchangeFailed, Step::Exchange { failed, .. }) => *failed,
        _ => return None,
    };
    Some(next)
}

/// The nodes that are part of an exchange with this `ok` output, and where the
/// run goes on after them.
fn bundle(story: &Story, mut next: Next) -> (Vec<&Node>, Next) {
    let mut bundle = Vec::new();
    // One longer than allowed at most: it ends the run before the exchange.
    while bundle.len() <= MAX_STEPS {
        let Some(node) = next.and_then(|n| story.nodes.get(usize::from(n))) else {
            break;
        };
        next = match &node.step {
            Step::Set { next, .. } | Step::Start(next) => *next,
            Step::Stage { .. } | Step::Finish(_) => None,
            _ => break,
        };
        bundle.push(node);
    }
    (bundle, next)
}

struct Walk<'a, 'd> {
    story: &'a Story,
    who: Option<Who>,
    sight: Sight<'a>,
    dice: &'a mut Dice<'d>,
    effects: &'a mut Vec<Effect>,
    visited: &'a mut Vec<NodeId>,
}

impl Walk<'_, '_> {
    fn go(&mut self, mut next: Next) -> Result<Option<Run>, Fault> {
        let story = self.story;
        let mut steps = 0;
        while let Some(node) = next.and_then(|n| story.nodes.get(usize::from(n))) {
            let fault = |reason| Fault {
                story: story.id,
                node: node.id,
                reason,
            };
            steps += 1;
            if steps > MAX_STEPS {
                return Err(fault(Reason::TooLong));
            }
            self.visited.push(node.id);
            let who = self.who;
            let wait = |waits| {
                Ok(Some(Run {
                    story: story.id,
                    node: node.id,
                    who,
                    waits,
                }))
            };
            next = match &node.step {
                Step::Talk { .. }
                | Step::OnKill { .. }
                | Step::OnPickup { .. }
                | Step::Logic(_) => return Err(fault(Reason::Missing)),
                Step::Say { speaker, text, .. } => {
                    let spoken_to = self.who.map_or(Speaker::Narrator, Speaker::Who);
                    self.effects.push(Effect::Line {
                        speaker: speaker.unwrap_or(spoken_to),
                        text: self.fill(text),
                    });
                    return wait(Waits::Continue);
                }
                Step::Choice(answers) => {
                    let mut options = Vec::new();
                    for (index, answer) in (0..=u8::MAX).zip(answers) {
                        if self.sight.holds(answer.when, self.dice) {
                            let text = self.fill(&answer.text);
                            options.push(ShownOption { index, text });
                        }
                    }
                    if options.is_empty() {
                        return Ok(None);
                    }
                    let shown = options.iter().map(|o| o.index).collect();
                    self.effects.push(Effect::Options(options));
                    return wait(Waits::Choice(shown));
                }
                Step::Branch { when, yes, no } => {
                    if self.sight.holds(*when, self.dice) {
                        *yes
                    } else {
                        *no
                    }
                }
                Step::Random(outs) => self.random(outs),
                Step::Set {
                    var,
                    op,
                    value,
                    next,
                } => {
                    let value = self.set(*var, *op, *value);
                    self.effects.push(Effect::SetVar {
                        story: story.id,
                        var: *var,
                        value,
                    });
                    *next
                }
                Step::Exchange { exchange, ok, .. } => {
                    // All of it is decided now. Or a finished quest would
                    // give its reward again.
                    let with = self.with_exchange(node.id, *ok)?;
                    self.effects.push(Effect::Exchange {
                        story: story.id,
                        exchange: exchange.clone(),
                        with,
                    });
                    return wait(Waits::Exchange);
                }
                Step::Shop => {
                    let Some(Who::Npc(npc)) = self.who else {
                        return Err(fault(Reason::Missing));
                    };
                    self.effects.push(Effect::OpenShop(npc));
                    return Ok(None);
                }
                Step::Start(next) => {
                    if self.phase() != Phase::Active {
                        self.may_start().map_err(fault)?;
                        self.quest(QuestStep::Start);
                        self.sight.started = true;
                    }
                    *next
                }
                Step::Stage { .. } | Step::Finish(_) if self.phase() != Phase::Active => {
                    return Err(fault(Reason::NotActive));
                }
                Step::Stage { .. } => {
                    self.quest(QuestStep::Stage(node.id));
                    return Ok(None);
                }
                Step::Finish(outcome) => {
                    self.quest(QuestStep::Finish(*outcome));
                    return Ok(None);
                }
                Step::Notify { text, next } => {
                    self.effects.push(Effect::Notify(self.fill(text)));
                    *next
                }
            };
        }
        Ok(None)
    }

    /// What is done together with an exchange, or why the run would end there.
    fn with_exchange(&mut self, exchange: NodeId, ok: Next) -> Result<Vec<Change>, Fault> {
        let story = self.story;
        let mut with = Vec::new();
        let fault = |reason| Fault {
            story: story.id,
            node: exchange,
            reason,
        };
        for (step, node) in bundle(story, ok).0.into_iter().enumerate() {
            if step >= MAX_STEPS {
                return Err(fault(Reason::TooLong));
            }
            let active = self.phase() == Phase::Active;
            match &node.step {
                Step::Set { var, op, value, .. } => with.push(Change::SetVar {
                    var: *var,
                    value: self.set(*var, *op, *value),
                }),
                Step::Start(_) if active => {}
                Step::Start(_) => {
                    self.may_start().map_err(fault)?;
                    with.push(Change::Quest(QuestStep::Start));
                    self.sight.started = true;
                }
                _ if !active => return Err(fault(Reason::NotActive)),
                Step::Finish(outcome) => with.push(Change::Quest(QuestStep::Finish(*outcome))),
                _ => with.push(Change::Quest(QuestStep::Stage(node.id))),
            }
        }
        Ok(with)
    }

    /// The new value of a variable, from here on.
    fn set(&mut self, var: VarId, op: SetOp, value: i32) -> i32 {
        let old = self.sight.var(var);
        let value = match op {
            SetOp::To => value,
            SetOp::Add => old.saturating_add(value),
            SetOp::Subtract => old.saturating_sub(value),
        };
        self.sight.vars.push((var, value));
        value
    }

    fn phase(&self) -> Phase {
        self.sight.quest(self.story.id).phase
    }

    fn may_start(&self) -> Result<(), Reason> {
        may_start(self.story, self.phase(), |id| self.sight.quest(id).phase)
    }

    fn quest(&mut self, step: QuestStep) {
        let story = self.story.id;
        self.effects.push(Effect::Quest { story, step });
    }

    fn fill(&self, text: &Text) -> String {
        text.fill(self.sight.view.player(), |v| self.sight.var(v))
    }

    fn random(&mut self, outs: &[(u16, Next)]) -> Next {
        let sum = outs.iter().map(|(weight, _)| u32::from(*weight)).sum();
        let mut roll = if sum == 0 { 0 } else { (self.dice)(sum) };
        for (weight, to) in outs {
            let weight = u32::from(*weight);
            if roll < weight {
                return *to;
            }
            roll -= weight;
        }
        None
    }
}
