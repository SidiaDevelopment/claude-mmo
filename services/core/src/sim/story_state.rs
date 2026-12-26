//! What stories know about a character: its quests and variables, and the runs
//! that are not finished. How it changes is in [`super::stories`].

use std::collections::{BTreeMap, VecDeque};
use std::sync::Arc;

use protocol::{ItemId, StoryId};
use story::{Change, Entry, Exchange, Quest, QuestBook, Reason, Run, Stories, Target, VarId};

use crate::store::StoredStories;

/// Runs that may wait for an exchange to be written. Only a story that makes
/// itself begin over and over comes near it.
const MAX_WAITING: usize = 256;

#[derive(Debug, Clone, Default, PartialEq)]
pub(super) struct Memory {
    pub quests: QuestBook,
    pub vars: BTreeMap<(StoryId, VarId), i32>,
}

/// An exchange that a story asks for, with what belongs to it.
#[derive(Debug, PartialEq)]
pub(super) struct Order {
    pub story: StoryId,
    pub exchange: Exchange,
    pub with: Vec<Change>,
}

/// A run that waits for its exchange. Nothing else begins or goes on for the
/// character until the outcome is known.
#[derive(Debug)]
pub(super) struct Pending {
    pub run: Run,
    pub order: Arc<Order>,
    /// Set if the exchange could not be written: when to try again. It is
    /// tried until it works or proves impossible, since the run cannot tell
    /// the player anything sensible about it.
    pub retry_at: Option<u32>,
    /// Where the run began, if it has saved nothing yet.
    origin: Option<Entry>,
    /// The state before what led here, which is to be saved if the character
    /// leaves meanwhile: half of what a story does together is worse than
    /// nothing of it.
    before: Memory,
}

#[derive(Debug, Default)]
pub(super) struct StoryState {
    pub now: Memory,
    /// Stages whose objectives are met, and entries that apply. A run has to
    /// begin at each.
    pub waiting: VecDeque<Entry>,
    pub pending: Option<Pending>,
    /// Quests that were stored in a stage that no longer exists, until the
    /// player is told.
    pub given_up: Vec<StoryId>,
    /// [`crate::store::Progress::rev`] given out last.
    rev: i64,
    /// Whether there are rows in the database, or were.
    has_rows: bool,
    /// The number of an exchange that is still being written while the
    /// character leaves.
    pub uncertain: Option<i64>,
}

impl Memory {
    /// Performs changes to a story, all of one exchange. What a stage counts
    /// when it is entered is `carried`. Returns stages that are complete at once.
    pub fn apply(
        &mut self,
        stories: &Stories,
        story: StoryId,
        changes: &[Change],
        carried: impl Fn(ItemId) -> u32,
    ) -> Result<Vec<Entry>, Reason> {
        let mut ready = Vec::new();
        for change in changes {
            match change {
                Change::SetVar { var, value } => {
                    self.vars.insert((story, *var), *value);
                }
                Change::Quest(step) => {
                    // TODO, revision 4: server agent. Without the time of day
                    // here, and nobody who asks `QuestBook::time_over`, a stage
                    // has no limit. The same for `QuestBook::escorts`.
                    let now = 0;
                    let entry = self.quests.change(stories, story, *step, now, &carried)?;
                    ready.extend(entry);
                }
                // TODO, revision 4: server agent. See `Effect::SetRegard` and
                // `Effect::Share` in `stories.rs`.
                Change::SetRegard { .. } | Change::Share(_) => {}
            }
        }
        Ok(ready)
    }

    /// As it is to be stored, with `unfinished` stages not quite complete:
    /// what follows from them has not happened, and does when they are
    /// completed again.
    fn to_store(&self, stories: &Stories, unfinished: &[Entry]) -> StoredStories {
        let quests = self.quests.iter().map(|(id, quest)| {
            let mut quest = quest.clone();
            let here = |e: &&Entry| e.story == id && Some(e.node) == quest.stage;
            if let Some(entry) = unfinished.iter().find(here) {
                reopen(stories, *entry, &mut quest);
            }
            (id, quest)
        });
        StoredStories {
            quests: quests.collect(),
            vars: self
                .vars
                .iter()
                .map(|((story, var), value)| (*story, *var, *value))
                .collect(),
        }
    }
}

/// Takes back the last step of a complete stage: of something to collect if
/// possible, because that is counted again when the character enters.
fn reopen(stories: &Stories, entry: Entry, quest: &mut Quest) {
    let Some(stage) = stories.get(entry.story).and_then(|s| s.stage(entry.node)) else {
        return;
    };
    let collects = |o: &story::Objective| matches!(o.target, Target::Collect(_));
    let objective = stage.objectives.iter().position(collects);
    let objective = objective.or(stage.objectives.len().checked_sub(1));
    if let Some(count) = objective.and_then(|i| quest.counts.get_mut(i)) {
        *count = count.saturating_sub(1);
    }
}

impl StoryState {
    pub fn restore(stories: &Stories, stored: StoredStories, rev: i64) -> Self {
        let has_rows = !stored.quests.is_empty() || !stored.vars.is_empty();
        let mut given_up = Vec::new();
        let mut complete = VecDeque::new();
        let quests = stored.quests.into_iter().filter_map(|(id, mut quest)| {
            // Rows of a story that is not here stay as they are.
            if let (Some(story), Some(node)) = (stories.get(id), quest.stage) {
                let Some(stage) = story.stage(node) else {
                    tracing::warn!(story = %story.key, %node, "a stored stage no longer exists: the quest is given up");
                    given_up.push(id);
                    return None;
                };
                // The stage may have had other objectives.
                quest.counts.resize(stage.objectives.len(), 0);
                let mut fewer = false;
                for (count, objective) in quest.counts.iter_mut().zip(&stage.objectives) {
                    if *count > objective.count {
                        *count = objective.count;
                        fewer = true;
                    }
                }
                // It asks for less than before, and may be complete by that.
                if fewer {
                    complete.push_back(Entry::new(id, node));
                }
            }
            Some((id, quest))
        });
        let vars = stored.vars.into_iter();
        Self {
            now: Memory {
                quests: quests.collect(),
                vars: vars
                    .map(|(story, var, value)| ((story, var), value))
                    .collect(),
            },
            rev,
            has_rows,
            given_up,
            waiting: complete,
            ..Self::default()
        }
    }

    /// The number of the next state to be written.
    pub fn next_rev(&mut self) -> i64 {
        self.rev = self.rev.saturating_add(1);
        self.rev
    }

    /// What a save writes. None: there is nothing, and never was.
    pub fn take_for_save(&mut self, stories: &Stories) -> Option<StoredStories> {
        let waiting = self.waiting.iter().copied();
        let origin = self.pending.as_ref().and_then(|p| p.origin);
        let unfinished: Vec<Entry> = waiting.chain(origin).collect();
        let memory = self.pending.as_ref().map_or(&self.now, |p| &p.before);
        let stored = memory.to_store(stories, &unfinished);
        self.keep(stored)
    }

    /// What the exchange that is pending writes: `after` it, when the stages
    /// in `ready` are complete.
    pub fn take_for_write(
        &mut self,
        stories: &Stories,
        after: &Memory,
        ready: Vec<Entry>,
    ) -> Option<StoredStories> {
        let unfinished: Vec<Entry> = self.waiting.iter().copied().chain(ready).collect();
        let stored = after.to_store(stories, &unfinished);
        self.keep(stored)
    }

    fn keep(&mut self, stored: StoredStories) -> Option<StoredStories> {
        self.has_rows |= !stored.quests.is_empty() || !stored.vars.is_empty();
        self.has_rows.then_some(stored)
    }

    /// The run waits for an exchange now. `before`: the state before the turn
    /// that asked for it.
    pub fn suspend(&mut self, run: Run, order: Arc<Order>, origin: Option<Entry>, before: Memory) {
        self.pending = Some(Pending {
            run,
            order,
            retry_at: None,
            origin,
            before,
        });
    }

    /// Lets a run begin at an entry as soon as possible.
    pub fn begin_later(&mut self, entry: Entry) {
        if self.waiting.len() < MAX_WAITING {
            self.waiting.push_back(entry);
        } else {
            tracing::error!(story = %entry.story, node = %entry.node, "too many runs of stories wait");
        }
    }

    /// The same for a stage that is complete. Once is enough, however often it
    /// was completed meanwhile.
    pub fn complete(&mut self, stages: impl IntoIterator<Item = Entry>) {
        for stage in stages {
            if !self.waiting.contains(&stage) {
                self.begin_later(stage);
            }
        }
    }
}
