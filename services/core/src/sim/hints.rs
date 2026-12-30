//! What a player is told of what it could do: marks above heads, objects that
//! can be used, and the numbers in the texts of its quests.
//!
//! They depend on the character (quests and their counts, variables, regard,
//! what it carries, gold, level), on who is in view, and on the hour and the
//! weather. Whatever changes one of these sets [`Hints::stale`]; then all are
//! worked out again, at most once in [`INTERVAL`] for each player, and what is
//! different is sent.

use std::collections::{BTreeMap, HashMap};

use protocol::{
    EntityId, GameEvent, Mark, ObjectId, QuestPhase, StoryId, MAX_TALK_OPTIONS, MAX_TALK_TEXT,
    TICK_HZ,
};
use serde::{Deserialize, Serialize};
use story::{NodeId, Phase, Weather, Who};

use super::map::MapState;

const INTERVAL: u32 = TICK_HZ;

/// What the client of a player knows.
#[derive(Debug, Serialize, Deserialize)]
pub(super) struct Hints {
    pub stale: bool,
    /// Not to be worked out again before this tick.
    next: u32,
    /// Of those in view who have something.
    marks: HashMap<EntityId, Mark>,
    useful: Vec<ObjectId>,
    /// The numbers in the text of the stage of each quest.
    values: BTreeMap<StoryId, Vec<i64>>,
}

impl Default for Hints {
    fn default() -> Self {
        Self {
            stale: true,
            next: 0,
            marks: HashMap::new(),
            useful: Vec::new(),
            values: BTreeMap::new(),
        }
    }
}

impl Hints {
    /// The client forgets the marks of those who are gone.
    pub fn view_changed(&mut self, gone: &[EntityId]) {
        self.stale = true;
        for id in gone {
            self.marks.remove(id);
        }
    }
}

fn mark(mark: story::Mark) -> Mark {
    match mark {
        story::Mark::Nothing => Mark::Nothing,
        story::Mark::Talk => Mark::Talk,
        story::Mark::Step => Mark::Step,
        story::Mark::New => Mark::New,
        story::Mark::HandIn => Mark::HandIn,
    }
}

impl MapState {
    /// Tells a player about one of its quests: nothing if it was never begun or
    /// its story is not here.
    pub(super) fn show_quest(&mut self, id: EntityId, story: StoryId) {
        let values = self.stage_values(id, story);
        let now = self.story_time();
        let Some(player) = self.players.get_mut(&id) else {
            return;
        };
        let quest = player.character.stories.now.quests.get(story);
        let Some(quest) = quest.filter(|_| self.data.stories.get(story).is_some()) else {
            return;
        };
        let phase = match quest.phase {
            Phase::None => return,
            Phase::Active => QuestPhase::Active,
            Phase::Done => QuestPhase::Done,
            Phase::Failed => QuestPhase::Failed,
        };
        let left = |deadline: u64| {
            let left = deadline.saturating_sub(now);
            u32::try_from(left).unwrap_or(u32::MAX)
        };
        let event = GameEvent::Quest {
            story,
            phase,
            stage: quest.stage.map(|NodeId(node)| node),
            counts: quest
                .counts
                .iter()
                .copied()
                .take(MAX_TALK_OPTIONS)
                .collect(),
            values: values.clone(),
            time_left: quest.deadline.map(left),
        };
        player.hints.values.insert(story, values);
        self.send(id, event);
    }

    /// The numbers in the text of the stage that a quest is in.
    fn stage_values(&self, id: EntityId, story: StoryId) -> Vec<i64> {
        let quest = self
            .player(id)
            .and_then(|p| p.character.stories.now.quests.get(story));
        let Some(stage) = quest.and_then(|quest| quest.stage) else {
            return Vec::new();
        };
        let values = self.ask_stories(id, |stories, view, _| {
            let story = stories.get(story)?;
            // Nothing is rolled for a text that only stands there.
            story.stage_values(stage, view, &mut |_| 0)
        });
        let mut values = values.flatten().unwrap_or_default();
        values.truncate(MAX_TALK_OPTIONS);
        values
    }

    /// Tells the players what is different for them now.
    pub(super) fn update_hints(&mut self) {
        if self.tick.is_multiple_of(INTERVAL) {
            let sky: (u8, Weather) = self.hour_and_weather();
            if self.sky != Some(sky) {
                self.sky = Some(sky);
                for player in self.players.values_mut() {
                    player.hints.stale = true;
                }
            }
        }
        let tick = self.tick;
        let mut stale = Vec::new();
        for (id, player) in &mut self.players {
            let hints = &mut player.hints;
            if hints.stale && tick >= hints.next && player.session.is_some() {
                hints.stale = false;
                hints.next = tick.saturating_add(INTERVAL);
                stale.push(*id);
            }
        }
        for id in stale {
            self.tell_marks(id);
            self.tell_useful(id);
            self.tell_values(id);
        }
    }

    fn tell_marks(&mut self, id: EntityId) {
        let Some(player) = self.player(id) else {
            return;
        };
        let somebody = |id: &EntityId| self.somebody(*id).map(|(who, _)| (*id, who));
        let in_view: Vec<(EntityId, Who)> = player.view.iter().filter_map(somebody).collect();
        let now: Vec<(EntityId, Mark)> = self
            .ask_stories(id, |stories, view, _| {
                let marks = in_view.iter();
                marks
                    .map(|(id, who)| (*id, mark(stories.mark(*who, view))))
                    .collect()
            })
            .unwrap_or_default();
        let Some(player) = self.players.get_mut(&id) else {
            return;
        };
        let known = &mut player.hints.marks;
        let mut changed = Vec::new();
        for (id, new) in now {
            let old = match new {
                Mark::Nothing => known.remove(&id),
                new => known.insert(id, new),
            };
            if old.unwrap_or(Mark::Nothing) != new {
                changed.push((id, new));
            }
        }
        if !changed.is_empty() {
            self.send(id, GameEvent::Marks { marks: changed });
        }
    }

    fn tell_useful(&mut self, id: EntityId) {
        if self.def.object.is_empty() {
            return;
        }
        let objects = self.def.object.iter().map(|object| object.id);
        let useful: Vec<ObjectId> = self
            .ask_stories(id, |stories, view, _| {
                // What happens by chance may happen.
                let is_useful = |id: &ObjectId| stories.is_useful(*id, view, &mut |_| 0);
                objects.filter(is_useful).collect()
            })
            .unwrap_or_default();
        let Some(player) = self.players.get_mut(&id) else {
            return;
        };
        if player.hints.useful != useful {
            player.hints.useful.clone_from(&useful);
            self.send(id, GameEvent::Useful { objects: useful });
        }
    }

    /// Of the quests whose text shows other numbers than it did.
    fn tell_values(&mut self, id: EntityId) {
        let Some(player) = self.player(id) else {
            return;
        };
        let quests = player.character.stories.now.quests.iter();
        let active = quests.filter(|(_, quest)| quest.stage.is_some());
        let active: Vec<StoryId> = active.map(|(story, _)| story).collect();
        for story in active {
            let values = self.stage_values(id, story);
            let known = self.player(id).and_then(|p| p.hints.values.get(&story));
            if known.is_some_and(|known| *known != values) {
                self.show_quest(id, story);
            }
        }
    }

    pub(super) fn notice(&self, id: EntityId, text: &str) {
        let text = text.chars().take(MAX_TALK_TEXT).collect();
        self.send(id, GameEvent::Notice { text });
    }
}
