//! What stories have to do with the pretend world: areas, objects, time, people
//! who follow the hero, marks, and quests of a party. All much simpler than on
//! the real server.
//!
//! Cues:
//!
//! - `story_go MAP X Z`: the hero is there;
//! - `story_done STORY`, `story_stage STORY STAGE`: a quest is done, or in a stage;
//! - `story_offer STORY START`: the partner has begun a quest at this `start`;
//! - `stories_reloaded`: as if the files of the stories had changed.

use std::collections::{HashMap, VecDeque};

use protocol::{
    EntityId, EntityMove, GameEvent, Mark, ObjectId, PersonId, StoryId, Vec3, TICK_DT, TICK_HZ,
    USE_RANGE,
};
use story::{By, Entry, NodeId, Phase, Place, Quest, Who};

use super::{FakeServer, PARTNER};

const OFFER_SECONDS: u8 = 30;
/// Followers stay this far behind, go so much faster for each metre more, and at
/// most as fast as this.
const BEHIND: f32 = 2.0;
const HASTE: f32 = 1.6;

/// What the client knows, and what goes on.
#[derive(Default)]
pub struct Around {
    marks: HashMap<EntityId, story::Mark>,
    useful: Vec<ObjectId>,
    /// The hero is in them.
    areas: Vec<gamedata::ids::AreaId>,
    followers: Vec<Follower>,
    offer: Option<Entry>,
}

struct Follower {
    person: PersonId,
    /// Where the hero went, ahead of them.
    trail: VecDeque<[f32; 2]>,
    walks: bool,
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

impl FakeServer {
    /// Every tick: time goes on, and the hero is somewhere.
    pub(super) fn watch_story(&mut self) {
        // It waits for the end of a conversation.
        if self.tale.is_talking() {
            return;
        }
        if self.tick.is_multiple_of(TICK_HZ) {
            self.story(|mind, stories| mind.pass_time(stories, 1));
            self.send_hints();
        }
        let at = self.position;
        let here = self.map.area.iter().filter(|a| a.contains([at.x, at.z]));
        let here: Vec<_> = here.map(|area| area.id).collect();
        let before = std::mem::replace(&mut self.around.areas, here.clone());
        for area in here.into_iter().filter(|area| !before.contains(area)) {
            self.story(|mind, stories| mind.enter(stories, area));
        }
        for escort in self.tale.escorts() {
            let person = self.folk.entity(escort.who);
            let person = person.and_then(|id| self.mobs.get(&id));
            let is_near = person.is_some_and(|p| collision::distance(p.position, at) <= 6.0);
            if is_near && self.is_at(at, escort.to) {
                self.story(|mind, stories| mind.arrive(stories, escort.who));
            }
        }
    }

    fn is_at(&self, at: Vec3, place: Place) -> bool {
        match place {
            Place::Area(id) => {
                let area = self.map.area.iter().find(|area| area.id == id);
                area.is_some_and(|area| area.contains([at.x, at.z]))
            }
            Place::Spot(id) => {
                let people = self.data.people.get(self.map.id);
                let spot = people.and_then(|people| people.spots.get(id));
                spot.is_some_and(|spot| {
                    let [x, z] = spot.step;
                    collision::distance(at, Vec3::new(x, 0.0, z)) <= 3.0
                })
            }
        }
    }

    pub(super) fn story_use(&mut self, object: ObjectId) {
        let found = self.map.object.iter().find(|o| o.id == object);
        let is_near = found.is_some_and(|object| {
            let [x, z] = object.position;
            collision::distance(self.position, Vec3::new(x, 0.0, z)) <= USE_RANGE
        });
        if is_near && self.around.useful.contains(&object) {
            self.story(|mind, stories| mind.use_object(stories, object));
        }
    }

    pub(super) fn story_join(&mut self, story: StoryId, accept: bool) {
        let offer = self.around.offer.take_if(|entry| entry.story == story);
        if let Some(entry) = offer.filter(|_| accept) {
            self.story(|mind, stories| mind.join(stories, entry).unwrap_or_default());
        }
    }

    /// Sends what is different now.
    pub(super) fn send_hints(&mut self) {
        let data = self.data.clone();
        let mind = self.tale.mind();
        let view = mind.view(&data.stories);
        let mut marks = Vec::new();
        for id in self.mobs.keys() {
            let new = self.who(*id).map(|who| data.stories.mark(who, &view));
            let new = new.unwrap_or_default();
            if self.around.marks.get(id).copied().unwrap_or_default() != new {
                marks.push((*id, new));
            }
        }
        let objects = self.map.object.iter().map(|object| object.id);
        let is_useful = |id: &ObjectId| data.stories.is_useful(*id, &view, &mut |_| 0);
        let useful: Vec<ObjectId> = objects.filter(is_useful).collect();
        drop(view);
        self.around.marks.extend(marks.iter().copied());
        if !marks.is_empty() {
            let marks = marks.into_iter().map(|(id, new)| (id, mark(new)));
            let marks = marks.collect();
            self.event(GameEvent::Marks { marks });
        }
        if useful != self.around.useful {
            self.around.useful.clone_from(&useful);
            self.event(GameEvent::Useful { objects: useful });
        }
        self.gather_followers();
    }

    /// Those whom the hero brings somewhere go along, and the others stay.
    fn gather_followers(&mut self) {
        let wanted: Vec<PersonId> = self.tale.escorts().iter().map(|e| e.who).collect();
        let (stay, gone): (Vec<_>, Vec<_>) = std::mem::take(&mut self.around.followers)
            .into_iter()
            .partition(|f| wanted.contains(&f.person));
        self.around.followers = stay;
        for follower in gone {
            self.folk_does(follower.person, "stand");
        }
        for person in wanted {
            let follows = |f: &Follower| f.person == person;
            if !self.around.followers.iter().any(follows) {
                self.around.followers.push(Follower {
                    person,
                    trail: VecDeque::new(),
                    walks: false,
                });
            }
        }
    }

    pub(super) fn move_followers(&mut self) -> Vec<EntityMove> {
        let mut moved = Vec::new();
        let hero = [self.position.x, self.position.z];
        let fastest = self.data.game.townsfolk.follow_speed;
        let mut followers = std::mem::take(&mut self.around.followers);
        for follower in &mut followers {
            let Some(id) = self.folk.entity(follower.person) else {
                continue;
            };
            let far = |a: [f32; 2], b: [f32; 2]| (a[0] - b[0]).hypot(a[1] - b[1]);
            if follower
                .trail
                .back()
                .is_none_or(|last| far(*last, hero) > 0.6)
            {
                follower.trail.push_back(hero);
            }
            let Some(mob) = self.mobs.get_mut(&id) else {
                continue;
            };
            let too_far = far([mob.position.x, mob.position.z], hero) - BEHIND;
            let walks = too_far > if follower.walks { 0.0 } else { 0.8 };
            let mut left = (too_far * HASTE).clamp(0.6, fastest) * TICK_DT;
            while let Some(next) = follower.trail.front().copied().filter(|_| walks) {
                let (x, z) = (next[0] - mob.position.x, next[1] - mob.position.z);
                let way = x.hypot(z);
                if way > 1e-3 {
                    mob.yaw = x.atan2(z);
                }
                let part = (left / way.max(1e-3)).min(1.0);
                let at = [mob.position.x + x * part, mob.position.z + z * part];
                mob.position = self.collision.ground_at(at);
                if part < 1.0 {
                    break;
                }
                left -= way;
                follower.trail.pop_front();
            }
            moved.extend(self.move_of(id));
            if walks != follower.walks {
                follower.walks = walks;
                self.folk_does(follower.person, if walks { "walk" } else { "stand" });
            }
        }
        self.around.followers = followers;
        moved
    }

    fn folk_does(&mut self, person: PersonId, doing: &str) {
        let doing = self.data.activities.id_of(doing);
        if let (Some(id), Some(doing)) = (self.folk.entity(person), doing) {
            self.event(GameEvent::Doing { id, doing });
        }
    }

    pub(super) fn around_cue(&mut self, cue: &str) -> bool {
        let data = self.data.clone();
        let story = |key: &str| data.stories.by_key(key).map(|story| story.id);
        match cue.split_whitespace().collect::<Vec<_>>()[..] {
            ["story_go", map, x, z] => {
                let (Some(map), Ok(x), Ok(z)) = (data.maps.id_of(map), x.parse(), z.parse()) else {
                    return false;
                };
                self.change_map(map, [x, z]);
            }
            ["story_done", key] => {
                let Some(story) = story(key) else {
                    return false;
                };
                let done = Quest {
                    phase: Phase::Done,
                    ..Quest::default()
                };
                self.tale.set_quest(story, done);
                self.send_quests();
            }
            ["story_stage", key, stage] => {
                let (Some(story), Ok(stage)) = (story(key), stage.parse()) else {
                    return false;
                };
                if !self.tale.set_stage(&data.stories, story, NodeId(stage)) {
                    return false;
                }
                self.send_quests();
            }
            ["story_offer", key, start] => {
                let (Some(story), Ok(start)) = (story(key), start.parse()) else {
                    return false;
                };
                let entry = Entry::new(story, NodeId(start)).by(By::Joined);
                self.around.offer = Some(entry);
                self.event(GameEvent::QuestOffered {
                    story,
                    from: PARTNER.into(),
                    seconds: OFFER_SECONDS,
                });
            }
            ["stories_reloaded"] => {
                self.event(GameEvent::StoriesReloaded);
                self.send_quests();
            }
            _ => return false,
        }
        true
    }

    /// Only for those on this map.
    pub(super) fn forget_hints(&mut self) {
        self.around = Around {
            offer: self.around.offer.take(),
            ..Around::default()
        };
    }

    pub(super) fn who(&self, target: EntityId) -> Option<Who> {
        let npc = self.merchants.iter().find(|(id, _)| *id == target);
        let npc = npc.map(|(_, npc)| Who::Npc(*npc));
        npc.or_else(|| self.folk.person(target).map(Who::Person))
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use netclient::Event;
    use protocol::{ClientMsg, GameRequest, QuestPhase, ServerMsg};
    use uuid::Uuid;

    use super::*;
    use crate::game::testing::{data, shared};

    fn events(server: &mut FakeServer) -> Vec<GameEvent> {
        let all = std::iter::from_fn(|| server.poll());
        all.filter_map(|e| match e {
            Event::Msg(ServerMsg::Game(event)) => Some(event),
            _ => None,
        })
        .collect()
    }

    fn seconds(server: &mut FakeServer, seconds: u32) -> Vec<GameEvent> {
        for _ in 0..seconds * TICK_HZ {
            server.step();
        }
        events(server)
    }

    #[test]
    fn the_fire_the_clock_the_clerk_and_the_party() {
        let mut s = FakeServer::new(Arc::new(data())).unwrap();
        s.send(&ClientMsg::EnterWorld {
            character_id: Uuid::from_u128(1),
        });
        let men = "the_men_behind_the_wolves";
        let story = shared().stories.by_key(men).unwrap().id;
        let stage = |events: &[GameEvent]| {
            let mut stages = events.iter().filter_map(|e| match e {
                GameEvent::Quest {
                    story: s,
                    stage,
                    time_left,
                    ..
                } if *s == story => Some((*stage, *time_left)),
                _ => None,
            });
            stages.next_back()
        };
        assert!(s.cue(&format!("story_offer {men} 5")));
        let join = GameRequest::AnswerQuest {
            story,
            accept: true,
        };
        s.request(&join);
        assert_eq!(stage(&events(&mut s)), None, "it needs another first");
        assert!(s.cue("story_done the_scarred_pelt"));
        assert!(s.cue(&format!("story_offer {men} 5")));
        s.request(&join);
        assert_eq!(stage(&events(&mut s)), Some((Some(59), None)));

        assert!(s.cue("story_go meadow 7.5 -43"));
        let told = seconds(&mut s, 2);
        assert!(matches!(stage(&told), Some((Some(61), Some(89..=90)))));
        let object = shared().maps["meadow"].object[0].id;
        let objects = vec![object];
        assert!(told.contains(&GameEvent::Useful { objects }), "{told:?}");
        s.request(&GameRequest::Use { object });
        assert_eq!(stage(&events(&mut s)), Some((Some(8), None)));

        assert!(s.cue("story_go town 0 24"));
        assert!(s.cue("townsfolk_put clerk hall_door"));
        assert!(s.cue(&format!("story_stage {men} 67")));
        seconds(&mut s, 2);
        let clerk = shared().people["town"].persons["clerk"].id;
        let id = s.folk.entity(clerk).unwrap();
        let start = s.mobs[&id].position;
        seconds(&mut s, 20);
        assert!(collision::distance(s.mobs[&id].position, start) > 20.0);
        s.position = s.collision.ground_at([0.0, 30.0]);
        let told = seconds(&mut s, 5);
        assert_eq!(stage(&told), Some((Some(21), None)));
        let done = |e: &GameEvent| matches!(e, GameEvent::Quest { phase, .. } if *phase == QuestPhase::Failed);
        assert!(!told.iter().any(done));
    }
}
