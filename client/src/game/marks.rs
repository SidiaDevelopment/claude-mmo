//! What there is to do for the player in the world, as the server tells it:
//! marks above heads, objects that are of use, and quests of the party.

use protocol::{EntityId, GameRequest, Mark, ObjectId, StoryId, TALK_RANGE, USE_RANGE};

use super::entities::Entity;
use super::log::Tone;
use super::World;
use engine::Vec3;
use gamedata::ObjectDef;

/// A quest that somebody of the party has begun, and that the player can join.
#[derive(Debug, Clone, PartialEq)]
pub struct QuestOffer {
    pub story: StoryId,
    /// The name of the quest.
    pub name: String,
    pub from: String,
    pub until: f64,
}

/// What the E key would begin, besides picking something up.
pub enum Business<'a> {
    Talk(EntityId, &'a Entity),
    Use(&'a ObjectDef),
}

impl World {
    pub fn mark(&self, id: EntityId) -> Mark {
        self.marks.get(&id).copied().unwrap_or_default()
    }

    /// The objects of the map that are of use now.
    pub fn useful_objects(&self) -> impl Iterator<Item = &ObjectDef> {
        let useful = |object: &&ObjectDef| self.useful.contains(&object.id);
        self.map.object.iter().filter(useful)
    }

    pub fn place_of(&self, object: &ObjectDef) -> Vec3 {
        let [x, z] = object.position;
        self.on_ground(Vec3::new(x, 0.0, z))
    }

    fn distance_to_object(&self, object: &ObjectDef) -> f32 {
        super::ground_distance(self.me.position(), self.place_of(object))
    }

    /// Whoever is close enough to talk to, first those who have something for
    /// the player; or something to use, if it is nearer.
    pub fn business(&self) -> Option<Business<'_>> {
        let marked = self.entities.iter().filter(|(id, entity)| {
            self.mark(**id) != Mark::Nothing && self.distance_to(entity) <= TALK_RANGE
        });
        let marked = marked.map(|(id, entity)| (*id, entity));
        let marked = marked.min_by(|a, b| self.distance_to(a.1).total_cmp(&self.distance_to(b.1)));
        let talker = marked.or_else(|| self.talker_in_reach());
        let distance = |object: &ObjectDef| self.distance_to_object(object);
        let object = self
            .useful_objects()
            .filter(|object| distance(object) <= USE_RANGE)
            .min_by(|a, b| distance(a).total_cmp(&distance(b)));
        match (talker, object) {
            (Some((_, somebody)), Some(object))
                if distance(object) <= self.distance_to(somebody) =>
            {
                Some(Business::Use(object))
            }
            (Some((id, somebody)), _) => Some(Business::Talk(id, somebody)),
            (None, object) => object.map(Business::Use),
        }
    }

    pub fn use_object(&mut self, object: ObjectId) {
        self.requests.push(GameRequest::Use { object });
    }

    pub fn answer_quest(&mut self, story: StoryId, accept: bool) {
        if self.offers.iter().any(|offer| offer.story == story) {
            self.offers.retain(|offer| offer.story != story);
            let answer = GameRequest::AnswerQuest { story, accept };
            self.requests.push(answer);
        }
    }

    pub(super) fn on_marks(&mut self, marks: Vec<(EntityId, Mark)>) {
        for (id, mark) in marks {
            match mark {
                Mark::Nothing => self.marks.remove(&id),
                mark => self.marks.insert(id, mark),
            };
        }
    }

    pub(super) fn on_offer(&mut self, (story, from, seconds): (StoryId, String, u8), now: f64) {
        let name = self.quest_name(story);
        let text = format!("{from} has begun \"{name}\" and asks you to join.");
        self.log.add(Tone::Info, text, now);
        self.offers.retain(|offer| offer.story != story);
        self.offers.push(QuestOffer {
            story,
            name,
            from,
            until: now + f64::from(seconds),
        });
    }

    /// The server has other stories now, and tells everything again.
    pub(super) fn on_reload(&mut self) {
        self.quests_before.append(&mut self.quests);
        self.marks.clear();
        self.useful.clear();
        self.offers.clear();
        self.talk = None;
        self.talk_asked = None;
        self.read_stories = true;
    }

    /// Whether the files of the stories have to be read again.
    pub fn take_reload(&mut self) -> bool {
        std::mem::take(&mut self.read_stories)
    }
}

#[cfg(test)]
mod tests {
    use protocol::{EntityKind, GameEvent, QuestPhase};

    use super::*;
    use crate::game::testing::{merchant, shared, spawn, world_on};

    #[test]
    fn whoever_has_something_comes_first_and_objects_are_used() {
        let mut w = world_on("town");
        w.on_event(merchant(5, 1.0), 0.0);
        let person = shared().people["town"].persons["baker"].id;
        let doing = shared().activities["sell"].id;
        let baker = EntityId(6);
        w.on_event(
            spawn(6, 2.0, EntityKind::Townsperson { person, doing }),
            0.0,
        );
        let talks_to = |w: &World| match w.business() {
            Some(Business::Talk(id, _)) => Some(id),
            _ => None,
        };
        assert_eq!(talks_to(&w), Some(EntityId(5)), "the nearest");
        let marks = vec![(baker, Mark::New), (EntityId(99), Mark::Talk)];
        w.on_event(GameEvent::Marks { marks }, 0.0);
        assert_eq!(talks_to(&w), Some(baker));
        assert_eq!(w.mark(baker), Mark::New);
        let marks = vec![(baker, Mark::Nothing)];
        w.on_event(GameEvent::Marks { marks }, 0.0);
        assert_eq!(talks_to(&w), Some(EntityId(5)));

        // The board stands somewhere else, and is of no use yet.
        let board = shared().maps["town"].object[0].clone();
        let [x, z] = board.position;
        w.me.teleport(Vec3::new(x + 1.0, 0.0, z));
        assert!(w.business().is_none());
        let objects = vec![board.id, ObjectId(999)];
        w.on_event(GameEvent::Useful { objects }, 0.0);
        assert!(matches!(w.business(), Some(Business::Use(o)) if o.id == board.id));
        w.interact(0.0);
        let object = board.id;
        assert_eq!(w.take_requests(), [GameRequest::Use { object }]);
        w.me.teleport(Vec3::new(x + 4.0, 0.0, z));
        assert!(w.business().is_none(), "too far");
    }

    #[test]
    fn a_quest_of_the_party_is_answered_once_or_expires() {
        let mut w = world_on("town");
        let story = shared().stories.by_key("flour_for_the_baker").unwrap().id;
        let offer = |story| GameEvent::QuestOffered {
            story,
            from: "Brenna".into(),
            seconds: 30,
        };
        w.on_event(offer(story), 1.0);
        w.on_event(offer(story), 2.0);
        w.on_event(offer(StoryId(60_000)), 2.0);
        assert_eq!(w.offers.len(), 2);
        assert_eq!(w.offers[0].name, "Flour for the baker");
        w.answer_quest(story, true);
        w.answer_quest(story, true);
        let accept = true;
        let answer = GameRequest::AnswerQuest { story, accept };
        assert_eq!(w.take_requests(), [answer]);
        w.expire(33.0);
        assert!(w.offers.is_empty());
    }

    #[test]
    fn stories_that_are_read_again_are_no_news() {
        let mut w = world_on("town");
        let story = shared().stories.by_key("wolves_at_the_gate").unwrap().id;
        let quest = |count| GameEvent::Quest {
            story,
            phase: QuestPhase::Active,
            stage: Some(10),
            counts: vec![count],
            values: vec![],
            time_left: Some(90),
        };
        w.on_event(quest(3), 10.0);
        w.expire(30.0);
        assert_eq!(w.quest(story).unwrap().time_left, Some(70));
        w.on_event(GameEvent::StoriesReloaded, 30.0);
        assert!(w.take_reload() && !w.take_reload());
        assert!(w.quest(story).is_none(), "until the server tells of it");
        w.news.clear();
        w.on_event(quest(3), 30.0);
        assert!(w.news.is_empty());
        assert_eq!(w.quest(story).unwrap().time_left, Some(90));
        w.expire(500.0);
        assert_eq!(w.quest(story).unwrap().time_left, Some(0));
    }
}
