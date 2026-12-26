//! Conversations and quests of the pretend server. They are the stories of the
//! game, run by the same interpreter as on the real one ([`Sandbox`]), so what is
//! shown here is what the data files say. It is always noon and fair weather.
//! [`super::around`] has what they do with the world.
//!
//! Cues:
//!
//! - `story_kill MONSTER N`: the hero has killed so many, wherever they are;
//! - `story_reach SPOT`: the hero is at this spot;
//! - `story_notice TEXT`: a notice;
//! - `story_long`: somebody says more than fits into the window;
//! - `story_many`: there are more answers than fit, and than there are keys.

use protocol::{EntityId, GameEvent, ItemId, MonsterId, QuestPhase, StoryId, TalkSpeaker, Vec3};
use rules::Operation;
use story::{
    Effect, Escort, Happened, NodeId, Phase, Quest, QuestStep, Sandbox, Speaker, Stories, Talked,
    Topic, Unexpected, Waits, Who,
};

use super::fight::turn;
use super::{FakeServer, HERO, ME};

/// As on the real server: farther away than this the conversation is over.
const TALK_ENDS: f32 = 6.0;

pub struct Tale {
    mind: Sandbox,
    /// Who is spoken to.
    with: Option<(EntityId, Who)>,
    /// What can be talked about, while that is to be chosen.
    topics: Vec<Topic>,
}

impl Default for Tale {
    fn default() -> Self {
        let player = HERO.into();
        Self {
            mind: Sandbox {
                player,
                ..Sandbox::default()
            },
            with: None,
            topics: Vec::new(),
        }
    }
}

impl Tale {
    pub fn mind(&self) -> &Sandbox {
        &self.mind
    }

    pub fn escorts(&self) -> Vec<Escort> {
        self.mind.escorts.clone()
    }

    pub fn is_talking(&self) -> bool {
        self.with.is_some()
    }

    pub fn set_quest(&mut self, story: StoryId, quest: Quest) {
        let others = self.mind.quests.iter().filter(|(id, _)| *id != story);
        let others = others.map(|(id, quest)| (id, quest.clone()));
        self.mind.quests = others.chain([(story, quest)]).collect();
    }

    /// False if the story has no such stage. As if it had been entered just now.
    pub fn set_stage(&mut self, stories: &Stories, story: StoryId, node: NodeId) -> bool {
        let active = Quest {
            phase: Phase::Active,
            ..Quest::default()
        };
        self.set_quest(story, active);
        let mind = &mut self.mind;
        let (items, now) = (&mind.items, mind.now);
        let carried = |item| items.get(&item).copied().unwrap_or(0);
        let step = QuestStep::Stage(node);
        let changed = mind.quests.change(stories, story, step, now, carried);
        mind.waiting.extend(changed.iter().flatten().copied());
        mind.escorts = mind.quests.escorts(stories);
        changed.is_ok()
    }

    fn quest_event(&self, stories: &Stories, id: StoryId, quest: &Quest) -> Option<GameEvent> {
        let phase = match quest.phase {
            Phase::None => return None,
            Phase::Active => QuestPhase::Active,
            Phase::Done => QuestPhase::Done,
            Phase::Failed => QuestPhase::Failed,
        };
        let values = quest.stage.and_then(|stage| {
            let view = self.mind.view(stories);
            stories.get(id)?.stage_values(stage, &view, &mut |_| 0)
        });
        let left = |deadline: u64| deadline.saturating_sub(self.mind.now);
        Some(GameEvent::Quest {
            story: id,
            phase,
            stage: quest.stage.map(|node| node.0),
            counts: quest.counts.clone(),
            values: values.unwrap_or_default(),
            time_left: quest.deadline.map(|at| left(at) as u32),
        })
    }
}

impl FakeServer {
    /// After entering a map.
    pub(super) fn send_quests(&mut self) {
        self.tale.with = None;
        let data = self.data.clone();
        let tale = &self.tale;
        let quests = tale.mind.quests.iter();
        let quests = quests.filter_map(|(id, q)| tale.quest_event(&data.stories, id, q));
        for event in quests.collect::<Vec<_>>() {
            self.event(event);
        }
        self.send_hints();
    }

    pub(super) fn talk_to(&mut self, target: EntityId) {
        let Some(who) = self.who(target) else {
            return self.event(GameEvent::TalkEnded { shop: None });
        };
        self.tale.with = Some((target, who));
        let position = self.position;
        if let Some(mob) = self.mobs.get_mut(&target) {
            turn(mob, position);
            self.turned(target);
        }
        self.story(|mind, stories| mind.talk(stories, who));
    }

    pub(super) fn talk_answer(&mut self, answer: Happened) {
        let topics = std::mem::take(&mut self.tale.topics);
        if let (Happened::Chosen(option), Some((_, who))) = (answer, self.tale.with) {
            if let Some(topic) = topics.get(usize::from(option)) {
                let entry = topic.entry;
                return self.story(|mind, stories| mind.begin(stories, entry, who));
            }
        }
        // The options sent leave out those that cannot be chosen.
        let waits = self.tale.mind.talk.as_ref().map(|run| run.waits.clone());
        let answer = match (answer, waits) {
            (Happened::Chosen(option), Some(Waits::Choice(shown))) => {
                shown.get(usize::from(option)).map(|i| Happened::Chosen(*i))
            }
            (_, None) => None,
            (answer, _) => Some(answer),
        };
        let Some(answer) = answer else {
            // The end of something that a cue began.
            self.tale.with = None;
            return self.event(GameEvent::TalkEnded { shop: None });
        };
        self.story(|mind, stories| {
            let talked: Result<_, Unexpected> = mind.answer(stories, answer);
            talked.unwrap_or_default()
        });
    }

    pub(super) fn talk_leave(&mut self) {
        self.tale.mind.leave();
        self.tale.topics.clear();
        self.tale.with = None;
        self.event(GameEvent::TalkEnded { shop: None });
    }

    /// Whoever walks away ends it.
    pub(super) fn watch_talk(&mut self) {
        let Some((id, _)) = self.tale.with else {
            return;
        };
        let near = |at: Vec3| collision::distance(at, self.position) <= TALK_ENDS;
        if !self.mobs.get(&id).is_some_and(|mob| near(mob.position)) {
            self.talk_leave();
        }
    }

    pub(super) fn story_kill(&mut self, monster: MonsterId) {
        self.story(|mind, stories| mind.kill(stories, monster));
    }

    /// One of these is in the bag now.
    pub(super) fn story_item(&mut self, item: ItemId) {
        self.story(|mind, stories| {
            mind.items
                .entry(item)
                .and_modify(|n| *n = n.saturating_sub(1));
            mind.pick_up(stories, item, 1)
        });
    }

    fn carried(&self) -> std::collections::HashMap<ItemId, u32> {
        let mut carried = std::collections::HashMap::new();
        for item in self.bag.0.items() {
            *carried.entry(item.template).or_default() += u32::from(item.quantity);
        }
        carried
    }

    /// Lets the stories do something, and tells the player what came of it.
    pub(super) fn story(&mut self, act: impl FnOnce(&mut Sandbox, &Stories) -> Talked) {
        let data = self.data.clone();
        let before = self.carried();
        let talking = self.tale.mind.talk.is_some() || !self.tale.topics.is_empty();
        let mind = &mut self.tale.mind;
        mind.items = before.clone();
        (mind.gold, mind.xp) = (self.gold, 0);
        mind.level = u32::from(data.game.progression.level_for(self.total_xp).0);
        let quests = mind.quests.clone();
        let talked = act(mind, &data.stories);
        let (gold, xp, items) = (mind.gold, mind.xp, mind.items.clone());
        let changed = mind.quests.iter();
        let changed = changed.filter(|(id, quest)| quests.get(*id) != Some(*quest));
        let changed: Vec<_> = changed.map(|(id, quest)| (id, quest.clone())).collect();
        let tale = &self.tale;
        let changed = changed.iter();
        let changed = changed.filter_map(|(id, q)| tale.quest_event(&data.stories, *id, q));
        let changed: Vec<_> = changed.collect();

        let mut shop = None;
        for effect in talked.effects() {
            match effect {
                Effect::Line { speaker, text } => {
                    let speaker = match speaker {
                        Speaker::Player => TalkSpeaker::Player,
                        Speaker::Narrator => TalkSpeaker::Narrator,
                        Speaker::Who(who) => TalkSpeaker::Entity(self.entity_of(*who)),
                    };
                    let text = text.clone();
                    self.event(GameEvent::TalkLine { speaker, text });
                }
                Effect::Options(options) => {
                    let options = options.iter().map(|o| o.text.clone()).collect();
                    self.event(GameEvent::TalkOptions { options });
                }
                Effect::OpenShop(_) => shop = self.tale.with.map(|(id, _)| id),
                Effect::Notify(text) => self.event(GameEvent::Notice { text: text.clone() }),
                Effect::SetVar { .. }
                | Effect::Exchange { .. }
                | Effect::Quest { .. }
                | Effect::SetRegard { .. }
                | Effect::Wait { .. }
                | Effect::Share(_)
                | Effect::Report(_)
                | Effect::Ended(_) => {}
            }
        }
        if !talked.topics.is_empty() {
            let options = talked.topics.iter().map(|t| t.text.clone()).collect();
            self.event(GameEvent::TalkOptions { options });
        }
        for event in changed {
            self.event(event);
        }
        self.hand_out(&before, &items);
        if gold != self.gold {
            self.gold = gold;
            self.send_stats();
        }
        if xp > 0 {
            self.gain_xp(u32::try_from(xp).unwrap_or(u32::MAX));
            self.send_stats();
        }
        let goes_on = self.tale.mind.talk.is_some() || !talked.topics.is_empty();
        self.tale.topics = talked.topics;
        // Also if they had nothing to say; not for what happens elsewhere.
        if !goes_on && (talking || self.tale.with.is_some()) {
            self.tale.with = None;
            self.event(GameEvent::TalkEnded { shop });
        }
        self.send_hints();
    }

    fn entity_of(&self, who: Who) -> EntityId {
        let found = match who {
            Who::Npc(npc) => {
                let mut merchants = self.merchants.iter();
                merchants.find(|(_, id)| *id == npc).map(|(id, _)| *id)
            }
            Who::Person(person) => self.folk.entity(person),
        };
        found.unwrap_or(ME)
    }

    /// Puts into the bag and takes out of it what a story gave and took.
    fn hand_out(
        &mut self,
        before: &std::collections::HashMap<ItemId, u32>,
        after: &std::collections::HashMap<ItemId, u32>,
    ) {
        for (&item, &now) in after {
            let had = before.get(&item).copied().unwrap_or(0);
            if now > had {
                self.gain(item, u16::try_from(now - had).unwrap_or(u16::MAX));
            }
            let mut left = had.saturating_sub(now);
            while left > 0 {
                let stack = self.bag.0.items().find_map(|i| {
                    let fits = i.template == item && matches!(i.place, rules::Place::Bag(_));
                    fits.then_some((i.id, i.quantity))
                });
                let Some((stack, quantity)) = stack else {
                    break;
                };
                let units = quantity.min(u16::try_from(left).unwrap_or(u16::MAX));
                let item = stack;
                let Ok(plan) = self.plan(Operation::Sell { item, units }) else {
                    break;
                };
                self.apply(&plan);
                left -= u32::from(units);
            }
        }
    }

    pub(super) fn story_cue(&mut self, cue: &str) -> bool {
        let data = self.data.clone();
        if let Some(text) = cue.strip_prefix("story_notice ") {
            let text = text.trim().to_owned();
            self.event(GameEvent::Notice { text });
            return true;
        }
        match cue.split_whitespace().collect::<Vec<_>>()[..] {
            ["story_kill", monster, count] => {
                let monster = data.monsters.id_of(monster);
                let (Some(monster), Ok(count)) = (monster, count.parse::<u16>()) else {
                    return false;
                };
                for _ in 0..count {
                    self.story_kill(monster);
                }
            }
            ["story_reach", spot] => {
                let people = data.people.get(self.map.id);
                let Some(spot) = people.and_then(|p| p.spots.id_of(spot)) else {
                    return false;
                };
                self.story(|mind, stories| mind.reach(stories, spot));
            }
            ["story_long"] => {
                let speaker = TalkSpeaker::Narrator;
                let text = "The old book is hard to read. It tells of the year in which the \
                     stream left its bed, of the bridge that was built three times, and of a \
                     miller who would not leave his mill. "
                    .repeat(6);
                self.event(GameEvent::TalkLine { speaker, text });
            }
            ["story_many"] => {
                let mut options: Vec<String> = (1..=14)
                    .map(|n| format!("Read page {n} of the book."))
                    .collect();
                options[2] = "Turn the page over carefully, hold it against the light of the \
                     window, and look for the name of whoever wrote it, which somebody has \
                     scratched out."
                    .into();
                self.event(GameEvent::TalkOptions { options });
            }
            _ => return false,
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use netclient::Event;
    use protocol::{ClientMsg, GameRequest, ServerMsg};
    use uuid::Uuid;

    use super::*;
    use crate::game::testing::{data, item_id, shared};

    fn events(server: &mut FakeServer) -> Vec<GameEvent> {
        let all = std::iter::from_fn(|| server.poll());
        all.filter_map(|e| match e {
            Event::Msg(ServerMsg::Game(event)) => Some(event),
            _ => None,
        })
        .collect()
    }

    fn options(events: &[GameEvent]) -> Vec<String> {
        let mut lists = events.iter().filter_map(|e| match e {
            GameEvent::TalkOptions { options } => Some(options.clone()),
            _ => None,
        });
        lists.next_back().unwrap_or_default()
    }

    #[test]
    fn the_flour_is_fetched_and_the_merchant_opens_her_shop() {
        let mut s = FakeServer::new(Arc::new(data())).unwrap();
        s.send(&ClientMsg::EnterWorld {
            character_id: Uuid::from_u128(1),
        });
        assert!(s.cue("townsfolk 10"));
        events(&mut s);
        let person = |s: &FakeServer, key: &str| {
            let person = shared().people["town"].persons[key].id;
            s.folk.entity(person).unwrap()
        };
        let (baker, miller) = (person(&s, "baker"), person(&s, "miller"));
        // Talks to somebody and takes the option with these words where there
        // is one, else goes on, until it is over. All that was told.
        let talk = |s: &mut FakeServer, target, words: &[&str]| {
            s.request(&GameRequest::Talk { target });
            let mut told = Vec::new();
            for _ in 0..20 {
                let new = events(s);
                let shown = options(&new);
                let over = new.iter().any(|e| matches!(e, GameEvent::TalkEnded { .. }));
                told.extend(new);
                if over {
                    return told;
                }
                let option = shown
                    .iter()
                    .position(|o| words.iter().any(|w| o.contains(w)));
                s.request(&match option {
                    Some(option) => GameRequest::TalkChoose {
                        option: option as u8,
                    },
                    None => GameRequest::TalkContinue,
                });
            }
            panic!("it does not end: {told:?}");
        };
        let active = |told: &[GameEvent], wanted| {
            told.iter()
                .any(|e| matches!(e, GameEvent::Quest { phase, .. } if *phase == wanted))
        };
        let told = talk(&mut s, baker, &["need a hand", "I will fetch"]);
        assert!(active(&told, QuestPhase::Active), "{told:?}");
        let told = talk(&mut s, miller, &["Osric sends me"]);
        assert!(told.iter().any(|e| matches!(e, GameEvent::Notice { .. })));
        assert_eq!(s.carried()[&item_id("flour_sack")], 2);
        let gold = s.gold;
        let told = talk(&mut s, baker, &["I have your flour"]);
        assert!(active(&told, QuestPhase::Done), "{told:?}");
        assert_eq!(s.gold, gold + 40);
        assert!(!s.carried().contains_key(&item_id("flour_sack")));

        let merchant = s.merchants[0].0;
        let told = talk(&mut s, merchant, &[]);
        let shop = Some(merchant);
        assert_eq!(told.last(), Some(&GameEvent::TalkEnded { shop }));
        let smith = person(&s, "smith");
        let told = talk(&mut s, smith, &[]);
        assert_eq!(told, [GameEvent::TalkEnded { shop: None }]);
        assert!(s.cue("story_long") && s.cue("story_many"));
        assert!(!s.cue("story_kill dragon 1"));
    }
}
