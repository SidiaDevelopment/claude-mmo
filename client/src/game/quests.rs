//! The quests of the character: what the server says of them, in words. The
//! names and texts are in `World::data.stories`; what is not there gets a
//! placeholder, because the server may be newer than this client.
//!
//! What changes is told as [`News`]: short lines that fade.

use std::cmp::Reverse;

use gamedata::GameData;
use protocol::{QuestPhase, StoryId};
use story::{NodeId, Objective, Place, Stage, Story, Target, Who};

use super::log::Tone;
use super::World;

/// How long a line of news stays.
pub const NEWS_SECONDS: f64 = 6.0;
/// More at a time would cover the view. The oldest goes first.
const MAX_NEWS: usize = 4;
/// The quests a character already has come right after it enters the world. So
/// many seconds after that, one is new.
const ENTERING: f64 = 2.0;

/// How far a quest is. Its name and the text of its stages are in
/// `World::data.stories`.
#[derive(Debug, Clone, PartialEq)]
pub struct QuestState {
    pub phase: QuestPhase,
    pub stage: Option<u16>,
    /// One for each objective of the stage.
    pub counts: Vec<u16>,
    /// The numbers in the text of the stage.
    pub values: Vec<i64>,
    /// When the time for the stage is over.
    pub until: Option<f64>,
    /// The higher, the later it changed.
    pub changed: u32,
}

impl QuestState {
    /// Whether the player has not done anything between the two.
    fn is_as_far(&self, other: &Self) -> bool {
        (self.phase, self.stage, &self.counts) == (other.phase, other.stage, &other.counts)
    }
}

/// "1:05"
pub fn clock(seconds: u32) -> String {
    format!("{}:{:02}", seconds / 60, seconds % 60)
}

/// A short message over the world.
#[derive(Debug, Clone, PartialEq)]
pub struct News {
    pub text: String,
    pub start: f64,
    /// The objective whose count it tells: the next count takes its place.
    about: Option<(StoryId, usize)>,
}

/// A quest in words.
#[derive(Debug, Clone, PartialEq)]
pub struct QuestView {
    pub name: String,
    /// The storyline that it belongs to and the level it is meant for, as far
    /// as there are any: "Trouble at the gate, level 2".
    pub line: String,
    pub summary: String,
    pub phase: QuestPhase,
    /// What to do now. Empty if the quest is over or has no stage yet.
    pub text: String,
    pub objectives: Vec<ObjectiveView>,
    /// Seconds for what is to be done now, if they are limited.
    pub time_left: Option<u32>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ObjectiveView {
    what: String,
    have: u16,
    need: u16,
    /// To be somewhere or to speak to somebody once needs no number.
    counted: bool,
}

impl ObjectiveView {
    pub fn is_met(&self) -> bool {
        self.have >= self.need
    }

    /// "Wolf 3 / 8"
    pub fn label(&self) -> String {
        if self.counted {
            format!("{} {} / {}", self.what, self.have, self.need)
        } else {
            self.what.clone()
        }
    }
}

/// "the gate post"
fn named(data: &GameData, place: Place) -> &str {
    let name = match place {
        Place::Spot(id) => {
            let mut maps = data.people.iter();
            maps.find_map(|p| p.spots.get(id)).map(|spot| &spot.name)
        }
        Place::Area(id) => data.area(id).map(|(_, area)| &area.name),
    };
    name.map_or("the place", String::as_str)
}

pub(super) fn objective(data: &GameData, objective: &Objective, count: u16) -> ObjectiveView {
    let name = |name: Option<&String>| name.cloned().unwrap_or_else(|| "something unknown".into());
    let (what, counted) = match objective.target {
        Target::Kill(id) => (name(data.monsters.get(id).map(|m| &m.name)), true),
        Target::Collect(id) => (name(data.items.get(id).map(|i| &i.name)), true),
        Target::Talk(who) => {
            let name = match who {
                Who::Npc(id) => data.npcs.get(id).map(|n| &n.name),
                Who::Person(id) => {
                    let mut maps = data.people.iter();
                    maps.find_map(|p| p.persons.get(id)).map(|p| &p.name)
                }
            };
            let name = name.map_or("somebody", String::as_str);
            (format!("Speak to {name}"), objective.count > 1)
        }
        Target::Reach(place) => (format!("Go to {}", named(data, place)), objective.count > 1),
        Target::Use(id) => {
            let name = data.object(id).map_or("something", |(_, o)| &o.name);
            (format!("Use {name}"), objective.count > 1)
        }
        Target::Escort { who, to } => {
            let person = data.people.iter().find_map(|p| p.persons.get(who));
            let name = person.map_or("somebody", |p| &p.name);
            (format!("Bring {name} to {}", named(data, to)), false)
        }
    };
    ObjectiveView {
        what,
        have: count.min(objective.count),
        need: objective.count,
        counted,
    }
}

fn line(info: &story::QuestInfo) -> String {
    let level = match info.level {
        0 => String::new(),
        level if info.line.is_empty() => format!("Level {level}"),
        level => format!(", level {level}"),
    };
    format!("{}{level}", info.line)
}

impl World {
    /// A number that the server has not told is a "?".
    fn words(&self, text: &story::Text, numbers: &[i64]) -> String {
        text.fill_in(&self.name, numbers)
    }

    pub(super) fn quest_name(&self, id: StoryId) -> String {
        let story = self.data.stories.get(id);
        story.map_or_else(|| "Unknown quest".into(), |s| s.name.clone())
    }

    pub(super) fn stage_of(story: &Story, state: &QuestState) -> Option<Stage> {
        story.stage(NodeId(state.stage?)).cloned()
    }

    fn stage_text(&self, id: StoryId, state: &QuestState) -> String {
        if state.phase != QuestPhase::Active || state.stage.is_none() {
            return String::new();
        }
        let story = self.data.stories.get(id);
        match story.and_then(|story| Self::stage_of(story, state)) {
            Some(stage) => self.words(&stage.text, &state.values),
            None => "What to do next is not known here. The files of the game may be \
                     out of date."
                .into(),
        }
    }

    fn objectives(&self, id: StoryId, state: &QuestState) -> Vec<ObjectiveView> {
        if state.phase != QuestPhase::Active {
            return Vec::new();
        }
        let story = self.data.stories.get(id);
        let stage = story.and_then(|story| Self::stage_of(story, state));
        let objectives = stage.map(|stage| stage.objectives).unwrap_or_default();
        let counts = state.counts.iter().copied().chain(std::iter::repeat(0));
        let both = objectives.iter().zip(counts);
        both.map(|(o, count)| objective(&self.data, o, count))
            .collect()
    }

    /// None: the character never began it.
    pub fn quest(&self, id: StoryId) -> Option<QuestView> {
        let state = self.quests.get(&id)?;
        let story = self.data.stories.get(id);
        let info = story.and_then(|story| story.quest.as_ref());
        Some(QuestView {
            name: self.quest_name(id),
            line: info.map_or_else(String::new, line),
            summary: info.map_or_else(String::new, |info| self.words(&info.summary, &[])),
            phase: state.phase,
            text: self.stage_text(id, state),
            objectives: self.objectives(id, state),
            time_left: state.until.map(|until| {
                // Zero is shown when it is over, not a second before.
                (until - self.now).max(0.0).ceil() as u32
            }),
        })
    }

    /// The quests that are active, or those that are over; the one that changed
    /// last comes first.
    pub fn quests_sorted(&self, active: bool) -> Vec<StoryId> {
        let quests = self.quests.iter();
        let wanted = quests.filter(|(_, q)| (q.phase == QuestPhase::Active) == active);
        let mut ids: Vec<_> = wanted.map(|(id, q)| (Reverse(q.changed), *id)).collect();
        ids.sort_unstable();
        ids.into_iter().map(|(_, id)| id).collect()
    }

    /// On the way to the next map: the server sends all of them again.
    pub(super) fn follow_quests(&mut self, before: &mut World) {
        self.quests_before = std::mem::take(&mut before.quests_before);
        self.quests_before.append(&mut before.quests);
        self.quest_changes = before.quest_changes;
        self.news = std::mem::take(&mut before.news);
        self.announced = std::mem::take(&mut before.announced);
    }

    pub(super) fn on_quest(&mut self, id: StoryId, mut state: QuestState, now: f64) {
        let before = self.quests.get(&id).cloned();
        let before = before.or_else(|| self.quests_before.remove(&id));
        let entering = self.entered.is_some_and(|at| now - at < ENTERING);
        if let Some(before) = &before {
            state.changed = before.changed;
            if before.is_as_far(&state) {
                self.quests.insert(id, state);
                return;
            }
        }
        self.quest_changes += 1;
        state.changed = self.quest_changes;
        self.quests.insert(id, state.clone());
        if before.is_some() || !entering {
            self.tell_quest(id, before.as_ref(), &state, now);
        }
    }

    fn tell_quest(
        &mut self,
        id: StoryId,
        before: Option<&QuestState>,
        state: &QuestState,
        now: f64,
    ) {
        let name = self.quest_name(id);
        if before.is_none_or(|before| before.phase != state.phase) {
            let (title, tone) = match state.phase {
                QuestPhase::Active => ("New quest", Tone::Gain),
                QuestPhase::Done => ("Quest completed", Tone::Gain),
                QuestPhase::Failed => ("Quest failed", Tone::Problem),
            };
            self.log.add(tone, format!("{title}: {name}"), now);
            self.announce(title, name.clone(), now);
        }
        if state.phase != QuestPhase::Active {
            return;
        }
        let before = before.filter(|before| before.phase == QuestPhase::Active);
        if before.map(|before| before.stage) != Some(state.stage) {
            let text = self.stage_text(id, state);
            if !text.is_empty() {
                self.log.add(Tone::Info, format!("{name}: {text}"), now);
                self.add_news(text, None, now);
            }
            return;
        }
        let told = before.map(|before| before.counts.as_slice());
        let told = told.unwrap_or_default();
        for (i, objective) in self.objectives(id, state).into_iter().enumerate() {
            if told.get(i) != state.counts.get(i) {
                let text = objective.label();
                self.log.add(Tone::Gain, format!("{name}: {text}"), now);
                self.add_news(text, Some((id, i)), now);
            }
        }
    }

    pub(super) fn on_notice(&mut self, text: String, now: f64) {
        self.log.add(Tone::Gain, text.clone(), now);
        self.add_news(text, None, now);
    }

    fn add_news(&mut self, text: String, about: Option<(StoryId, usize)>, now: f64) {
        self.news
            .retain(|news| about.is_none() || news.about != about);
        let start = now;
        self.news.push_back(News { text, start, about });
        while self.news.len() > MAX_NEWS {
            self.news.pop_front();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::game::testing::{data, entered, shared, world_on};
    use protocol::GameEvent;
    use std::sync::Arc;

    fn quest(key: &str, phase: QuestPhase, stage: Option<u16>, counts: &[u16]) -> GameEvent {
        GameEvent::Quest {
            story: shared().stories.by_key(key).unwrap().id,
            phase,
            stage,
            counts: counts.to_vec(),
            values: vec![],
            time_left: None,
        }
    }

    fn told(w: &World) -> Vec<&str> {
        w.news.iter().map(|n| n.text.as_str()).collect()
    }

    const WOLVES: &str = "wolves_at_the_gate";
    const FLOUR: &str = "flour_for_the_baker";

    #[test]
    fn a_quest_from_its_beginning_to_its_end() {
        let mut w = world_on("town");
        w.announce_map(0.0);
        w.expire(10.0);
        // The server tells the beginning and the first stage one after the other.
        w.on_event(quest(WOLVES, QuestPhase::Active, None, &[]), 10.0);
        w.on_event(quest(WOLVES, QuestPhase::Active, Some(10), &[0]), 10.0);
        assert_eq!(w.banner.as_ref().unwrap().title, "New quest");
        let id = shared().stories.by_key(WOLVES).unwrap().id;
        let view = w.quest(id).unwrap();
        assert_eq!(view.name, "Wolves at the gate");
        assert_eq!(view.objectives[0].label(), "Wolf 0 / 8");
        assert_eq!(view.line, "Trouble at the gate, level 2");
        assert!(view.text.starts_with("Kill eight wolves"), "{}", view.text);
        assert_eq!(told(&w).len(), 1);

        for n in [1, 2] {
            w.on_event(quest(WOLVES, QuestPhase::Active, Some(10), &[n]), 11.0);
        }
        assert_eq!(told(&w)[1..], ["Wolf 2 / 8"], "one line for one objective");
        w.on_event(quest(WOLVES, QuestPhase::Done, None, &[]), 12.0);
        assert_eq!(w.banner.as_ref().unwrap().title, "New quest", "still");
        w.expire(15.0);
        assert_eq!(w.banner.as_ref().unwrap().title, "Quest completed");
        assert!(w.quest(id).unwrap().objectives.is_empty());
        assert!(w.quests_sorted(true).is_empty() && w.quests_sorted(false) == [id]);
        w.expire(30.0);
        assert!(w.news.is_empty() && w.banner.is_none());
    }

    #[test]
    fn what_was_known_before_is_no_news() {
        let mut w = world_on("town");
        w.announce_map(5.0);
        w.expire(5.1);
        w.on_event(quest(WOLVES, QuestPhase::Active, Some(10), &[3]), 5.2);
        w.on_event(quest(FLOUR, QuestPhase::Active, Some(6), &[0]), 5.2);
        assert!(w.news.is_empty());
        w.on_event(quest(WOLVES, QuestPhase::Active, Some(10), &[4]), 9.0);
        w.news.clear();
        let order = w.quests_sorted(true);
        assert_eq!(order[0], shared().stories.by_key(WOLVES).unwrap().id);

        // The next map: the same again, however late, and one that has changed.
        let mut next = World::new(Arc::new(data()), "Hero".into(), entered("meadow")).unwrap();
        next.follow(w, 20.0);
        next.on_event(quest(WOLVES, QuestPhase::Active, Some(10), &[4]), 29.0);
        assert!(next.news.is_empty());
        next.on_event(quest(FLOUR, QuestPhase::Active, Some(6), &[1]), 29.0);
        assert_eq!(told(&next), ["Sack of Flour 1 / 2"]);
    }

    #[test]
    fn unknown_quests_and_stages_have_placeholders() {
        let mut w = world_on("town");
        let unknown = StoryId(60_000);
        let event = |story, stage, counts| GameEvent::Quest {
            story,
            phase: QuestPhase::Active,
            stage,
            counts,
            values: vec![],
            time_left: None,
        };
        w.on_event(event(unknown, Some(3), vec![1, 2]), 1.0);
        let view = w.quest(unknown).unwrap();
        assert_eq!(view.name, "Unknown quest");
        assert!(view.text.contains("not known") && view.objectives.is_empty());
        let wolves = shared().stories.by_key(WOLVES).unwrap().id;
        w.on_event(event(wolves, Some(999), vec![1]), 1.0);
        assert!(w.quest(wolves).unwrap().text.contains("not known"));
        // Fewer and higher counts than there should be.
        w.on_event(event(wolves, Some(10), vec![]), 1.0);
        assert_eq!(w.quest(wolves).unwrap().objectives[0].label(), "Wolf 0 / 8");
        w.on_event(event(wolves, Some(10), vec![99, 5]), 1.0);
        assert!(w.quest(wolves).unwrap().objectives[0].is_met());
        assert!(w.quest(StoryId(1)).is_none(), "never begun");
    }
}
