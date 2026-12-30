//! What stories know about a character: its quests and variables, and the runs
//! that are not finished. How it changes is in [`super::stories`].

use std::collections::{BTreeMap, VecDeque};
use std::sync::Arc;

use protocol::{ItemId, StoryId};
use serde::{Deserialize, Serialize};
use story::{
    By, Change, Entry, Exchange, Quest, QuestBook, Reason, Run, Stories, Target, VarId, Who,
};

use super::wire;
use crate::store::StoredStories;

/// Runs that may wait for an exchange to be written. Only a story that makes
/// itself begin over and over comes near it.
const MAX_WAITING: usize = 256;
/// Runs that may let time pass at once. Only a story that is made to begin again
/// and again comes near it.
const MAX_LATER: usize = 64;

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub(super) struct Memory {
    pub quests: QuestBook,
    pub vars: BTreeMap<(StoryId, VarId), i32>,
    /// What people think of the character. Not here: 0.
    pub regards: BTreeMap<Who, i32>,
}

/// An exchange that a story asks for, with what belongs to it.
#[derive(Debug, PartialEq)]
pub(super) struct Order {
    pub story: StoryId,
    pub exchange: Exchange,
    pub with: Vec<Change>,
}

/// Where a run without a conversation began, until it has moved its quest: the
/// quest is still in the stage that was completed.
#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
pub(super) struct Origin {
    #[serde(with = "wire::entry")]
    pub entry: Entry,
    /// The run has changed something that is stored. It must not begin again.
    pub saved: bool,
}

impl Origin {
    pub fn at(entry: Entry) -> Self {
        let saved = false;
        Self { entry, saved }
    }

    pub fn saved(self) -> Self {
        let saved = true;
        Self { saved, ..self }
    }

    /// Some: if the run is forgotten, it has to begin again.
    fn fresh(self) -> Option<Entry> {
        (!self.saved).then_some(self.entry)
    }
}

/// A run that waits for its exchange. Nothing else begins or goes on for the
/// character until the outcome is known.
#[derive(Debug, Serialize, Deserialize)]
pub(super) struct Pending {
    pub run: Run,
    #[serde(with = "wire::order")]
    pub order: Arc<Order>,
    /// Set if the exchange could not be written: when to try again. It is
    /// tried until it works or proves impossible, since the run cannot tell
    /// the player anything sensible about it.
    pub retry_at: Option<u32>,
    /// As it was before the turn that asked for the exchange, and after it.
    origin: Option<Origin>,
    pub left: Option<Origin>,
    /// The state before what led here, which is to be saved if the character
    /// leaves meanwhile: half of what a story does together is worse than
    /// nothing of it.
    before: Memory,
}

/// A run that lets time pass. It keeps nothing from happening, is not stored,
/// and is forgotten when the character leaves the map.
#[derive(Debug, Serialize, Deserialize)]
struct Later {
    /// The tick at which it goes on.
    at: u32,
    run: Run,
    origin: Option<Origin>,
}

#[derive(Debug, Default, Serialize, Deserialize)]
pub(super) struct StoryState {
    pub now: Memory,
    /// Stages whose objectives are met, and entries that apply. A run has to
    /// begin at each.
    #[serde(with = "wire::entries")]
    pub waiting: VecDeque<Entry>,
    pub pending: Option<Pending>,
    later: Vec<Later>,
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
    /// when it is entered is `carried`, `now` the world time in seconds. Returns
    /// stages that are complete at once.
    pub fn apply(
        &mut self,
        stories: &Stories,
        story: StoryId,
        changes: &[Change],
        now: u64,
        carried: impl Fn(ItemId) -> u32,
    ) -> Result<Vec<Entry>, Reason> {
        let mut ready = Vec::new();
        for change in changes {
            match change {
                Change::SetVar { var, value } => {
                    self.vars.insert((story, *var), *value);
                }
                Change::Quest(step) => {
                    let entry = self.quests.change(stories, story, *step, now, &carried)?;
                    ready.extend(entry);
                }
                Change::SetRegard { who, value } => {
                    self.regards.insert(*who, *value);
                }
                // Nothing to remember: done once the rest is.
                Change::Share(_) => {}
            }
        }
        Ok(ready)
    }

    /// As it is to be stored, with `unfinished` stages not quite complete:
    /// what follows from them has not happened, and does when they are
    /// completed again. The same for the time of a stage that is over.
    fn to_store(&self, stories: &Stories, unfinished: &[Entry]) -> StoredStories {
        let quests = self.quests.iter().map(|(id, quest)| {
            let mut quest = quest.clone();
            let stage = quest.stage;
            let here = |e: &&Entry| e.story == id && Some(e.node) == stage;
            for entry in unfinished.iter().filter(here) {
                match entry.by {
                    By::Itself => reopen(stories, *entry, &mut quest),
                    // Over long ago.
                    By::Timeout => quest.deadline = Some(0),
                    // Who was lost is asked again; what is offered to the party
                    // is gone.
                    By::Lost | By::Joined => {}
                }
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
            regards: self
                .regards
                .iter()
                .map(|(who, value)| (*who, *value))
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
        let has_rows = !stored.is_empty();
        let vars = stored.vars.into_iter();
        let mut state = Self {
            now: Memory {
                quests: stored.quests.into_iter().collect(),
                vars: vars
                    .map(|(story, var, value)| ((story, var), value))
                    .collect(),
                regards: stored.regards.into_iter().collect(),
            },
            rev,
            has_rows,
            ..Self::default()
        };
        state.fit(stories);
        state
    }

    /// Makes the quests fit the stories, which may be others than when they were
    /// changed last. Not while an exchange is pending.
    fn fit(&mut self, stories: &Stories) {
        let quests = std::mem::take(&mut self.now.quests);
        let mut complete = Vec::new();
        let fitting = quests.iter().filter_map(|(id, quest)| {
            let mut quest = quest.clone();
            // Rows of a story that is not here stay as they are.
            if let (Some(story), Some(node)) = (stories.get(id), quest.stage) {
                let Some(stage) = story.stage(node) else {
                    tracing::warn!(story = %story.key, %node, "a stored stage no longer exists: the quest is given up");
                    self.given_up.push(id);
                    return None;
                };
                // The stage may have had other objectives, or a limit.
                quest.counts.resize(stage.objectives.len(), 0);
                quest.deadline = quest.deadline.filter(|_| stage.time_limit.is_some());
                let mut fewer = false;
                for (count, objective) in quest.counts.iter_mut().zip(&stage.objectives) {
                    if *count > objective.count {
                        *count = objective.count;
                        fewer = true;
                    }
                }
                // It asks for less than before, and may be complete by that.
                if fewer {
                    complete.push(Entry::new(id, node));
                }
            }
            Some((id, quest))
        });
        self.now.quests = fitting.collect();
        self.complete(complete);
    }

    /// The stories are others now. Runs that let time pass are forgotten; what
    /// follows from a stage that is complete begins again.
    pub fn reload(&mut self, stories: &Stories) {
        let origins = std::mem::take(&mut self.later).into_iter();
        self.complete(origins.filter_map(|later| later.origin?.fresh()));
        self.fit(stories);
    }

    /// The number of the next state to be written.
    pub fn next_rev(&mut self) -> i64 {
        self.rev = self.rev.saturating_add(1);
        self.rev
    }

    /// What a save writes. None: there is nothing, and never was.
    pub fn take_for_save(&mut self, stories: &Stories) -> Option<StoredStories> {
        let waiting = self.waiting.iter().copied();
        let origin = self.pending.as_ref().and_then(|p| p.origin?.fresh());
        let later = self.later.iter().filter_map(|later| later.origin?.fresh());
        let unfinished: Vec<Entry> = waiting.chain(origin).chain(later).collect();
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
        let later = self.later.iter().filter_map(|later| later.origin?.fresh());
        let waiting = self.waiting.iter().copied();
        let unfinished: Vec<Entry> = waiting.chain(later).chain(ready).collect();
        let stored = after.to_store(stories, &unfinished);
        self.keep(stored)
    }

    fn keep(&mut self, stored: StoredStories) -> Option<StoredStories> {
        self.has_rows |= !stored.is_empty();
        self.has_rows.then_some(stored)
    }

    /// The run waits for an exchange now. `origins`: before and after the turn
    /// that asked for it, `before`: the state before that turn.
    pub fn suspend(
        &mut self,
        run: Run,
        order: Arc<Order>,
        [origin, left]: [Option<Origin>; 2],
        before: Memory,
    ) {
        self.pending = Some(Pending {
            run,
            order,
            retry_at: None,
            origin,
            left,
            before,
        });
    }

    /// Lets a run go on at a tick.
    pub fn go_on_at(&mut self, at: u32, run: Run, origin: Option<Origin>) {
        if self.later.len() < MAX_LATER {
            self.later.push(Later { at, run, origin });
        } else {
            tracing::error!(story = %run.story, node = %run.node, "too many runs of stories let time pass");
        }
    }

    /// A run whose time has come, and its origin.
    pub fn take_due(&mut self, tick: u32) -> Option<(Run, Option<Origin>)> {
        let due = self.later.iter().position(|later| later.at <= tick)?;
        let later = self.later.remove(due);
        Some((later.run, later.origin))
    }

    pub fn has_due(&self, tick: u32) -> bool {
        self.later.iter().any(|later| later.at <= tick)
    }

    /// The next entry where a run has to begin. Not at a stage whose run lets
    /// time pass: it would do everything twice.
    pub fn next_entry(&mut self) -> Option<Entry> {
        while let Some(entry) = self.waiting.pop_front() {
            let mut later = self.later.iter().filter_map(|later| later.origin);
            if !later.any(|origin| origin.entry == entry) {
                return Some(entry);
            }
        }
        None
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
