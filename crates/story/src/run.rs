//! The interpreter.

use std::collections::BTreeMap;

use ids::{ItemId, NpcId, StoryId};
use serde::{Deserialize, Serialize};

use crate::file::SetOp;
use crate::file::MAX_WAIT;
use crate::quest::may_start;
use crate::stories::{once_bit, once_var, Deal, Next, Node, Step};
use crate::values::{Known, Num, Rolls, Sight};
use crate::{
    By, Dice, Entry, Exchange, NodeId, Phase, QuestStep, Speaker, Stories, Story, Text, VarId,
    View, Who, MAX_REGARD,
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
    /// [`Entry::by`]
    #[serde(default)]
    pub by: By,
    pub waits: Waits,
    /// What its `roll` boxes have given so far: the same to all that ask.
    #[serde(default)]
    pub rolls: BTreeMap<NodeId, i64>,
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
    /// [`Happened::Waited`]: see [`Effect::Wait`].
    Time,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Happened {
    Begun,
    /// The player has read the line.
    Continued,
    /// [`ShownOption::index`]
    Chosen(u8),
    ExchangeOk,
    ExchangeFailed,
    /// The seconds have passed.
    Waited,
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
    /// Store what somebody thinks of the character from now on.
    SetRegard {
        who: Who,
        value: i32,
    },
    /// Advance the run after so many seconds, at least 1. Unlike an exchange
    /// it keeps nothing else from happening, and any number of runs of a
    /// character can wait. Not stored: it is lost when the character leaves.
    Wait {
        seconds: u32,
    },
    /// The quest that the character has just begun is for the whole party:
    /// ask everybody near for whom [`Stories::is_due`] holds of this entry. For
    /// those who say yes, and for whom it still holds, a run begins there.
    Share(Entry),
    /// Try this and advance the run with the outcome. If it works, all of
    /// `with` is done in the same transaction, in this order; it is not handed
    /// out again afterwards. All amounts are worked out now, once: whoever has
    /// to try it again uses these.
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
    /// Something for the log. The run goes on.
    Report(Fault),
    /// Always the last one, and there exactly if [`Turn::run`] is None. A
    /// fault is for the log.
    Ended(Option<Fault>),
}

/// Something that belongs to an exchange, from the nodes directly after it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Change {
    /// As [`Effect::SetVar`].
    SetVar { var: VarId, value: i32 },
    /// As [`Effect::SetRegard`].
    SetRegard { who: Who, value: i32 },
    /// As [`Effect::Quest`].
    Quest(QuestStep),
    /// As [`Effect::Share`]: nothing to be stored, but to be done afterwards.
    Share(Entry),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ShownOption {
    /// Its place among all options of the node, hidden ones included.
    pub index: u8,
    pub text: String,
}

/// Why a run ended where it should not have, or what went wrong on its way.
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
    /// The run goes on with the nearest number that is possible.
    #[error("an amount of {was} is not possible, so it was {used}")]
    Amount { was: i64, used: i64 },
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

    /// Without a conversation: from all entries but `talk`, a stage, or a
    /// `start` that somebody joins.
    pub fn silent(entry: Entry) -> Self {
        Self::new(entry, None)
    }

    fn new(entry: Entry, who: Option<Who>) -> Self {
        Self {
            story: entry.story,
            node: entry.node,
            who,
            by: entry.by,
            waits: Waits::Begin,
            rolls: Rolls::new(),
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
        | (Waits::Time, Happened::Waited)
        | (Waits::Exchange, Happened::ExchangeOk | Happened::ExchangeFailed) => true,
        (Waits::Choice(shown), Happened::Chosen(index)) => shown.contains(&index),
        _ => false,
    };
    if !expected {
        return Err(Unexpected(happened));
    }
    let mut effects = Vec::new();
    let mut visited = Vec::new();
    // Whoever joins goes through the `start` itself.
    if happened == Happened::Begun && run.by != By::Joined {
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
                by: run.by,
                sight: Sight {
                    rolls: run.rolls.clone(),
                    ..Sight::new(view, story)
                },
                dice,
                effects: &mut effects,
                visited: &mut visited,
            };
            if let Happened::Chosen(answer) = happened {
                walk.once(run.node, answer);
            }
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
            Step::Stage {
                done,
                timeout,
                lost,
                ..
            },
        ) => match run.by {
            By::Itself => *done,
            By::Timeout => *timeout,
            By::Lost => *lost,
            By::Joined => return None,
        },
        (Happened::Begun, Step::Start(_)) if run.by == By::Joined => story.place(run.node),
        (Happened::Begun, Step::Talk { next, .. } | Step::On { next, .. })
        | (Happened::Waited, Step::Wait { next, .. }) => *next,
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
            Step::Set { next, .. }
            | Step::ChangeRegard { next, .. }
            | Step::Start(next)
            | Step::Pass(next) => *next,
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
    by: By,
    sight: Sight<'a>,
    dice: &'a mut Dice<'d>,
    effects: &'a mut Vec<Effect>,
    visited: &'a mut Vec<NodeId>,
}

impl Walk<'_, '_> {
    fn go(&mut self, mut next: Next) -> Result<Option<Run>, Fault> {
        let story = self.story;
        let mut steps = 0;
        let (who, by) = (self.who, self.by);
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
            let wait = |waits, sight: &mut Sight| {
                Ok(Some(Run {
                    story: story.id,
                    node: node.id,
                    who,
                    by,
                    waits,
                    rolls: std::mem::take(&mut sight.rolls),
                }))
            };
            next = match &node.step {
                Step::Talk { .. } | Step::On { .. } | Step::In(_) | Step::Value(_) => {
                    return Err(fault(Reason::Missing));
                }
                Step::Pass(next) => *next,
                Step::Say { speaker, text, .. } => {
                    let spoken_to = self.who.map_or(Speaker::Narrator, Speaker::Who);
                    let speaker = speaker.unwrap_or(spoken_to);
                    let text = self.fill(text);
                    self.effects.push(Effect::Line { speaker, text });
                    return wait(Waits::Continue, &mut self.sight);
                }
                Step::Choice(answers) => {
                    let mut options = Vec::new();
                    let gone = self.sight.var(once_var(node.id));
                    for (index, answer) in (0..=u8::MAX).zip(answers) {
                        if answer.once && gone & once_bit(index.into()) != 0 {
                            continue;
                        }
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
                    return wait(Waits::Choice(shown), &mut self.sight);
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
                Step::ChangeRegard { who, by, next } => {
                    if let Some((who, value)) = self.regard(*who, *by) {
                        self.effects.push(Effect::SetRegard { who, value });
                    }
                    *next
                }
                Step::Wait { seconds, next } => {
                    let most = u32::try_from(MAX_WAIT).unwrap_or(0);
                    let seconds = self.amount(node.id, *seconds, most, &mut Known::new());
                    if seconds > 0 {
                        self.effects.push(Effect::Wait { seconds });
                        return wait(Waits::Time, &mut self.sight);
                    }
                    *next
                }
                Step::Exchange { exchange, ok, .. } => {
                    // All of it is decided now. Or a finished quest would
                    // give its reward again.
                    let exchange = self.deal(node.id, exchange);
                    self.sight.traded = Some(exchange.clone());
                    let with = self.with_exchange(node.id, *ok)?;
                    self.effects.push(Effect::Exchange {
                        story: story.id,
                        exchange,
                        with,
                    });
                    return wait(Waits::Exchange, &mut self.sight);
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
                        self.effects.extend(self.shared(node.id).map(Effect::Share));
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
                    let text = self.fill(text);
                    self.effects.push(Effect::Notify(text));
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
                    with.extend(self.shared(node.id).map(Change::Share));
                    self.sight.started = true;
                }
                Step::Pass(_) => {}
                Step::ChangeRegard { who, by, .. } => {
                    let regard = self.regard(*who, *by);
                    with.extend(regard.map(|(who, value)| Change::SetRegard { who, value }));
                }
                _ if !active => return Err(fault(Reason::NotActive)),
                Step::Finish(outcome) => with.push(Change::Quest(QuestStep::Finish(*outcome))),
                _ => with.push(Change::Quest(QuestStep::Stage(node.id))),
            }
        }
        Ok(with)
    }

    /// Works out the amounts of an exchange. None of an item is no part of it.
    fn deal(&mut self, node: NodeId, deal: &Deal) -> Exchange {
        // One `known` for all: they are asked at the same moment.
        let mut known = Known::new();
        let mut stacks = |walk: &mut Self, stacks: &[(ItemId, Num)]| {
            let mut all = Vec::new();
            for (item, count) in stacks {
                let count = walk.amount(node, *count, u16::MAX.into(), &mut known);
                if let Some(count) = u16::try_from(count).ok().filter(|count| *count > 0) {
                    all.push((*item, count));
                }
            }
            all
        };
        let (take, give) = (stacks(self, &deal.take), stacks(self, &deal.give));
        let mut amount = |slot| self.amount(node, slot, u32::MAX, &mut known);
        Exchange {
            take,
            take_gold: amount(deal.take_gold),
            give,
            give_gold: amount(deal.give_gold),
            give_xp: amount(deal.give_xp),
        }
    }

    /// From 0 to `most`; what is not is reported.
    fn amount(&mut self, node: NodeId, slot: Num, most: u32, known: &mut Known) -> u32 {
        let was = self.sight.number(slot, known, self.dice);
        let used = u32::try_from(was.clamp(0, most.into())).unwrap_or(most);
        if i64::from(used) != was {
            let used = used.into();
            self.effects.push(Effect::Report(Fault {
                story: self.story.id,
                node,
                reason: Reason::Amount { was, used },
            }));
        }
        used
    }

    /// The new value of a variable, from here on. It stops at the ends of what
    /// can be stored.
    fn set(&mut self, var: VarId, op: SetOp, value: Num) -> i32 {
        let value = self.sight.number(value, &mut Known::new(), self.dice);
        let old = i64::from(self.sight.var(var));
        let value = match op {
            SetOp::To => value,
            SetOp::Add => old.saturating_add(value),
            SetOp::Subtract => old.saturating_sub(value),
        };
        let nearest = if value < 0 { i32::MIN } else { i32::MAX };
        let value = i32::try_from(value).unwrap_or(nearest);
        self.sight.vars.push((var, value));
        value
    }

    /// What somebody thinks from here on.
    fn regard(&mut self, who: Option<Who>, by: Num) -> Option<(Who, i32)> {
        let who = who?;
        let by = self.sight.number(by, &mut Known::new(), self.dice);
        let new = i64::from(self.sight.regard(who)).saturating_add(by);
        let most = i64::from(MAX_REGARD);
        let new = i32::try_from(new.clamp(-most, most)).unwrap_or(0);
        self.sight.regards.push((who, new));
        Some((who, new))
    }

    /// An answer that can be given only once was given.
    fn once(&mut self, choice: NodeId, answer: u8) {
        let Some(Step::Choice(answers)) = self.story.node(choice).map(|node| &node.step) else {
            return;
        };
        let answer = usize::from(answer);
        if answers.get(answer).is_some_and(|answer| answer.once) {
            let var = once_var(choice);
            let value = self.sight.var(var) | once_bit(answer);
            self.sight.vars.push((var, value));
            let story = self.story.id;
            self.effects.push(Effect::SetVar { story, var, value });
        }
    }

    /// Where others can join who are asked when this `start` begins the quest.
    /// Not again by those who have joined it.
    fn shared(&self, start: NodeId) -> Option<Entry> {
        let quest = self.story.quest.as_ref()?;
        let entry = Entry::new(self.story.id, start).by(By::Joined);
        (quest.share && self.by != By::Joined).then_some(entry)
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

    fn fill(&mut self, text: &Text) -> String {
        self.sight.fill(text, self.dice)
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
