//! The quests of one character: what is stored of them, and how it changes.

use std::collections::BTreeMap;

use ids::{ItemId, MonsterId, SpotId, StoryId};
use serde::{Deserialize, Serialize};

use crate::{Entry, NodeId, Outcome, Phase, Reason, Stage, Stories, Story, Target, Who};

/// One quest of one character, as it is to be stored.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct Quest {
    pub phase: Phase,
    /// None if it is not active, or has not entered its first stage yet.
    pub stage: Option<NodeId>,
    /// For each objective of the stage, in its order, how much is done.
    pub counts: Vec<u16>,
}

/// What conditions can ask about a quest.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct QuestStatus {
    pub phase: Phase,
    pub stage: Option<NodeId>,
    /// The stage has objectives and all are met.
    pub ready: bool,
}

/// What a run does to the quest of its story.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum QuestStep {
    Start,
    /// Enter this stage.
    Stage(NodeId),
    Finish(Outcome),
}

/// Something a character did that objectives count.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Event {
    /// Also by the party, as experience is shared.
    Killed(MonsterId),
    /// The character now has this many: after every change, more or less.
    Carries {
        item: ItemId,
        now: u32,
    },
    /// Began to speak to somebody.
    Talked(Who),
    Reached(SpotId),
}

/// An objective whose count has changed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Progress {
    pub story: StoryId,
    pub stage: NodeId,
    /// Its place in [`Stage::objectives`].
    pub objective: usize,
    pub count: u16,
    pub needed: u16,
}

/// What an [`Event`] did.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Happening {
    pub progress: Vec<Progress>,
    /// Stages whose objectives have all been met by this. A run has to begin
    /// at each: it goes on with the `done` of the stage.
    pub ready: Vec<Entry>,
}

/// All quests of one character that were ever started.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct QuestBook {
    quests: BTreeMap<StoryId, Quest>,
}

impl Quest {
    fn is_ready(&self, stage: &Stage) -> bool {
        let count = |i: usize| self.counts.get(i).copied().unwrap_or(0);
        let mut objectives = stage.objectives.iter().enumerate();
        !stage.objectives.is_empty() && objectives.all(|(i, o)| count(i) >= o.count)
    }
}

impl FromIterator<(StoryId, Quest)> for QuestBook {
    /// From the database.
    fn from_iter<I: IntoIterator<Item = (StoryId, Quest)>>(quests: I) -> Self {
        Self {
            quests: quests.into_iter().collect(),
        }
    }
}

impl QuestBook {
    /// None: never started.
    pub fn get(&self, story: StoryId) -> Option<&Quest> {
        self.quests.get(&story)
    }

    /// Ascending by story.
    pub fn iter(&self) -> impl Iterator<Item = (StoryId, &Quest)> {
        self.quests.iter().map(|(id, quest)| (*id, quest))
    }

    /// For [`crate::View::quest`].
    pub fn status(&self, stories: &Stories, story: StoryId) -> QuestStatus {
        let Some(quest) = self.get(story) else {
            return QuestStatus::default();
        };
        let stage = quest.stage.and_then(|s| stories.get(story)?.stage(s));
        QuestStatus {
            phase: quest.phase,
            stage: quest.stage,
            ready: stage.is_some_and(|s| quest.is_ready(s)),
        }
    }

    /// How much is done of an objective of the stage that the quest is in, 0
    /// being the first. 0 if there is no such stage or objective. For
    /// [`crate::View::objective`].
    pub fn objective(&self, story: StoryId, objective: usize) -> u32 {
        let quest = self.get(story).filter(|q| q.phase == Phase::Active);
        let count = quest.and_then(|quest| quest.counts.get(objective));
        count.copied().unwrap_or(0).into()
    }

    fn phase(&self, story: StoryId) -> Phase {
        self.get(story).map_or(Phase::None, |quest| quest.phase)
    }

    /// Performs [`crate::Effect::Quest`]. `carried`: how many of an item the
    /// character has, for objectives to collect what is already there.
    ///
    /// Some: the objectives of the stage entered are all met already, so that
    /// a run has to begin there.
    pub fn change(
        &mut self,
        stories: &Stories,
        story: StoryId,
        step: QuestStep,
        carried: impl Fn(ItemId) -> u32,
    ) -> Result<Option<Entry>, Reason> {
        let definition = stories.get(story).ok_or(Reason::Missing)?;
        let phase = self.phase(story);
        if step != QuestStep::Start && phase != Phase::Active {
            return Err(Reason::NotActive);
        }
        let mut quest = Quest {
            phase: Phase::Active,
            ..Quest::default()
        };
        let mut ready = None;
        match step {
            QuestStep::Start if phase == Phase::Active => return Ok(None),
            QuestStep::Start => may_start(definition, phase, |other| self.phase(other))?,
            QuestStep::Stage(node) => {
                let stage = definition.stage(node).ok_or(Reason::Missing)?;
                let counts = stage.objectives.iter().map(|o| match o.target {
                    Target::Collect(item) => limited(carried(item), o.count),
                    _ => 0,
                });
                quest.counts = counts.collect();
                quest.stage = Some(node);
                ready = quest.is_ready(stage).then_some(Entry { story, node });
            }
            QuestStep::Finish(Outcome::Done) => quest.phase = Phase::Done,
            QuestStep::Finish(Outcome::Failed) => quest.phase = Phase::Failed,
        }
        self.quests.insert(story, quest);
        Ok(ready)
    }

    /// Counts something the character did for all active quests.
    pub fn happened(&mut self, stories: &Stories, event: Event) -> Happening {
        let target = match event {
            Event::Killed(monster) => Target::Kill(monster),
            Event::Carries { item, .. } => Target::Collect(item),
            Event::Talked(who) => Target::Talk(who),
            Event::Reached(spot) => Target::Reach(spot),
        };
        let mut happening = Happening::default();
        for &entry in stories.stages_for(target) {
            let Some(quest) = self.quests.get_mut(&entry.story) else {
                continue;
            };
            if quest.phase != Phase::Active || quest.stage != Some(entry.node) {
                continue;
            }
            let story = stories.get(entry.story);
            let Some(stage) = story.and_then(|s| s.stage(entry.node)) else {
                continue;
            };
            let was_ready = quest.is_ready(stage);
            // The stage may have had other objectives when this was stored.
            quest.counts.resize(stage.objectives.len(), 0);
            let objectives = stage.objectives.iter().zip(&mut quest.counts).enumerate();
            for (i, (objective, count)) in objectives {
                if objective.target != target {
                    continue;
                }
                let new = match event {
                    Event::Carries { now, .. } => limited(now, objective.count),
                    _ => limited(u32::from(*count) + 1, objective.count),
                };
                if new != *count {
                    *count = new;
                    happening.progress.push(Progress {
                        story: entry.story,
                        stage: entry.node,
                        objective: i,
                        count: new,
                        needed: objective.count,
                    });
                }
            }
            if !was_ready && quest.is_ready(stage) {
                happening.ready.push(entry);
            }
        }
        happening
    }
}

/// If the quest is not active already.
pub(crate) fn may_start(
    story: &Story,
    phase: Phase,
    other: impl Fn(StoryId) -> Phase,
) -> Result<(), Reason> {
    let quest = story.quest.as_ref();
    let mut required = quest.into_iter().flat_map(|q| &q.requires);
    if !required.all(|story| other(*story) == Phase::Done) {
        return Err(Reason::Requires);
    }
    let repeatable = quest.is_some_and(|q| q.repeatable);
    if phase == Phase::Done && !repeatable {
        return Err(Reason::AlreadyDone);
    }
    Ok(())
}

fn limited(count: u32, needed: u16) -> u16 {
    u16::try_from(count).unwrap_or(u16::MAX).min(needed)
}
