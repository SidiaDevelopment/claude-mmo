//! Where the active quests send the player, for the minimap. The client works it out from
//! the files of the stories and maps. About those in view the server knows better: its
//! marks show them, and they are no goals here.

use std::collections::{HashSet, VecDeque};

use gamedata::{MapDef, People, Shape, Stay};
use protocol::{ItemId, MapId, MonsterId, PersonId, QuestPhase, StoryId};
use story::{NodeId, Place, Target, Who};
use worldclock::weather::Schedule;

use super::entities::Kind;
use super::quests::objective;
use super::World;

#[derive(Debug, Clone, PartialEq)]
pub struct Goal {
    /// What there is to do, a line for each if there are several.
    pub name: String,
    pub place: Where,
}

/// On the map of the player.
#[derive(Debug, Clone, PartialEq)]
pub enum Where {
    /// [x, z]
    Point([f32; 2]),
    /// In any of them.
    Areas(Vec<Shape>),
}

impl Where {
    pub fn areas(&self) -> &[Shape] {
        match self {
            Self::Point(_) => &[],
            Self::Areas(areas) => areas,
        }
    }
}

impl World {
    /// What is still to be done for all active quests. For what is on another map it is
    /// the portal on the way there.
    pub fn goals(&self) -> Vec<Goal> {
        let mut goals: Vec<Goal> = Vec::new();
        for id in self.quests_sorted(true) {
            for (name, places) in self.goals_of(id) {
                let Some(goal) = self.reachable(name, places) else {
                    continue;
                };
                match goals.iter_mut().find(|known| known.place == goal.place) {
                    Some(known) if known.name.lines().any(|line| line == goal.name) => {}
                    Some(known) => known.name = format!("{}\n{}", known.name, goal.name),
                    None => goals.push(goal),
                }
            }
        }
        goals
    }

    /// In words, and the maps where it can be done.
    fn goals_of(&self, id: StoryId) -> Vec<(String, Vec<(MapId, Where)>)> {
        let state = self.quests.get(&id);
        let state = state.filter(|state| state.phase == QuestPhase::Active);
        let (Some(state), Some(story)) = (state, self.data.stories.get(id)) else {
            return Vec::new();
        };
        let (Some(node), Some(stage)) = (state.stage, Self::stage_of(story, state)) else {
            return Vec::new();
        };
        let mut goals = Vec::new();
        let mut people = Vec::new();
        let counts = state.counts.iter().copied().chain(std::iter::repeat(0));
        let mut ready = true;
        for (wanted, count) in stage.objectives.iter().zip(counts) {
            let view = objective(&self.data, wanted, count);
            if view.is_met() {
                continue;
            }
            ready = false;
            let places = match wanted.target {
                Target::Kill(monster) => self.hunting_grounds(|id| id == monster),
                Target::Collect(item) => {
                    people.extend(story.givers(NodeId(node), item));
                    self.hunting_grounds(|id| self.drops(id, item))
                }
                Target::Reach(place) | Target::Escort { to: place, .. } => self.place(place),
                Target::Use(object) => {
                    // The minimap shows those that the server calls useful.
                    let found = self.data.object(object);
                    let found = found.filter(|_| !self.useful.contains(&object));
                    let place = |(map, object): (&MapDef, &gamedata::ObjectDef)| {
                        (map.id, Where::Point(object.position))
                    };
                    found.map(place).into_iter().collect()
                }
                Target::Talk(who) => {
                    people.push(who);
                    continue;
                }
            };
            // Nobody drops what only a conversation gives.
            if !places.is_empty() {
                goals.push((view.label(), places));
            }
        }
        for who in story.talkers(NodeId(node), ready) {
            if !people.contains(&who) {
                people.push(who);
            }
        }
        goals.extend(people.into_iter().filter_map(|who| self.somebody(who)));
        goals
    }

    fn reachable(&self, name: String, places: Vec<(MapId, Where)>) -> Option<Goal> {
        let mut areas = Vec::new();
        let mut elsewhere = Vec::new();
        for (map, place) in places {
            match place {
                _ if map != self.map.id => elsewhere.push(map),
                Where::Areas(more) => areas.extend(more),
                place @ Where::Point(_) => return Some(Goal { name, place }),
            }
        }
        if !areas.is_empty() {
            let place = Where::Areas(areas);
            return Some(Goal { name, place });
        }
        let place = Where::Point(self.way_to(&elsewhere)?);
        Some(Goal { name, place })
    }

    /// The portal of this map that leads to the nearest of these.
    fn way_to(&self, maps: &[MapId]) -> Option<[f32; 2]> {
        let mut seen = HashSet::from([self.map.id]);
        let portals = self.map.portal.iter();
        let mut open: VecDeque<_> = portals.map(|p| (p.target_map, p.center)).collect();
        while let Some((map, first)) = open.pop_front() {
            if maps.contains(&map) {
                return Some(first);
            }
            if seen.insert(map) {
                let further = self.data.maps.get(map).into_iter();
                open.extend(
                    further
                        .flat_map(|m| &m.portal)
                        .map(|p| (p.target_map, first)),
                );
            }
        }
        None
    }

    /// The people of all maps, those of this one first: the large map has copies of the
    /// others, with the same numbers at other places.
    fn people_near_first(&self) -> impl Iterator<Item = &People> {
        let here = self.data.people.get(self.map.id);
        let others = self.data.people.iter().filter(|p| p.id != self.map.id);
        here.into_iter().chain(others)
    }

    /// Where these monsters are.
    fn hunting_grounds(&self, wanted: impl Fn(MonsterId) -> bool) -> Vec<(MapId, Where)> {
        let maps = self.data.maps.iter().map(|map| {
            let spawners = map.spawner.iter().filter(|s| wanted(s.monster));
            let areas = spawners.map(|s| Shape::Circle {
                center: s.center,
                radius: s.radius,
            });
            (map.id, areas.collect::<Vec<_>>())
        });
        let maps = maps.filter(|(_, areas)| !areas.is_empty());
        maps.map(|(map, areas)| (map, Where::Areas(areas)))
            .collect()
    }

    fn drops(&self, monster: MonsterId, item: ItemId) -> bool {
        let monster = self.data.monsters.get(monster);
        monster.is_some_and(|m| m.loot.iter().any(|loot| loot.item == item))
    }

    fn place(&self, place: Place) -> Vec<(MapId, Where)> {
        let found = match place {
            Place::Area(id) => self.data.area(id).map(|(map, area)| {
                let areas = vec![area.shape.clone()];
                (map.id, Where::Areas(areas))
            }),
            Place::Spot(id) => self.people_near_first().find_map(|people| {
                let spot = people.spots.get(id)?;
                Some((people.id, Where::Point(spot.step)))
            }),
        };
        found.into_iter().collect()
    }

    /// None if they are in view, or nowhere.
    fn somebody(&self, who: Who) -> Option<(String, Vec<(MapId, Where)>)> {
        let is_here = |kind: &Kind| match (kind, who) {
            (Kind::Npc { id, .. }, Who::Npc(npc)) => *id == npc,
            (Kind::Townsperson { person, .. }, Who::Person(id)) => *person == id,
            _ => false,
        };
        if self.entities.values().any(|e| is_here(&e.kind)) {
            return None;
        }
        let (name, map, at) = match who {
            Who::Npc(id) => {
                let name = &self.data.npcs.get(id)?.name;
                let others = self.data.maps.iter().filter(|map| map.id != self.map.id);
                let mut maps = std::iter::once(&self.map).chain(others);
                let (map, at) = maps.find_map(|map| {
                    let placed = map.npc.iter().find(|npc| npc.npc == id)?;
                    Some((map.id, placed.position))
                })?;
                (name.clone(), map, at)
            }
            Who::Person(id) => {
                let (name, map, at) = self.by_their_day(id)?;
                (format!("{name}, probably here"), map, at)
            }
        };
        let name = format!("Speak to {name}");
        Some((name, vec![(map, Where::Point(at))]))
    }

    /// Where the day has somebody at this hour, or the rain. They may still be on the way.
    fn by_their_day(&self, id: PersonId) -> Option<(&str, MapId, [f32; 2])> {
        let mut maps = self.people_near_first();
        let (people, person) = maps.find_map(|p| Some((p, p.persons.get(id)?)))?;
        let mut stay = None;
        let mut hour = 12.0;
        if self.has_world_time() {
            let time = self.server_time(self.now);
            hour = worldclock::hour(time, self.data.game.world.day_minutes);
            let weather = Schedule::of(&self.data.maps.get(people.id)?.scene.look.weather);
            if worldclock::is_night(hour) && weather.is_thunderstorm(time) {
                stay = person.storm_at_night;
            }
            if weather.is_raining(time) {
                stay = stay.or(person.rain);
            }
        }
        let at = match stay.or_else(|| person.at(hour).map(|entry| entry.spot))? {
            Stay::Home => person.home?,
            Stay::Spot(spot) => people.spots.get(spot)?.step,
        };
        Some((&person.name, people.id, at))
    }
}

#[cfg(test)]
mod tests {
    use protocol::{EntityKind, GameEvent, ObjectId};

    use super::*;
    use crate::game::testing::{shared, spawn, world_on};

    fn quest(story: &str, stage: u16, counts: &[u16]) -> GameEvent {
        GameEvent::Quest {
            story: shared().stories.by_key(story).unwrap().id,
            phase: QuestPhase::Active,
            stage: Some(stage),
            counts: counts.to_vec(),
            values: vec![],
            time_left: None,
        }
    }

    fn on_stage(map: &str, story: &str, stage: u16, counts: &[u16]) -> World {
        let mut world = world_on(map);
        world.on_event(quest(story, stage, counts), 0.0);
        world
    }

    fn names(world: &World) -> Vec<String> {
        world.goals().into_iter().map(|goal| goal.name).collect()
    }

    const WOLVES: &str = "wolves_at_the_gate";
    const MEN: &str = "the_men_behind_the_wolves";

    #[test]
    fn wolves_are_where_they_live_and_from_the_town_behind_the_portal() {
        let there = on_stage("meadow", WOLVES, 10, &[2]);
        let goals = there.goals();
        assert_eq!(goals.len(), 1, "{goals:?}");
        assert_eq!(goals[0].name, "Wolf 2 / 8");
        assert!(goals[0].place.areas().len() > 1);
        let town = on_stage("town", WOLVES, 10, &[2]);
        let portal = shared().maps["town"].portal[0].center;
        assert_eq!(town.goals()[0].place, Where::Point(portal));
    }

    #[test]
    fn an_area_and_an_object_to_use() {
        // The large map has a copy of the camp, and is the one that is played.
        let camp = on_stage("world", MEN, 59, &[0]).goals();
        assert_eq!((camp.len(), camp[0].place.areas().len()), (1, 1));
        let mut fire = on_stage("world", MEN, 61, &[0]);
        let goals = fire.goals();
        assert!(matches!(
            goals[..],
            [Goal {
                place: Where::Point(_),
                ..
            }]
        ));
        let objects: Vec<ObjectId> = vec![shared().maps["meadow"].object[0].id];
        fire.on_event(GameEvent::Useful { objects }, 0.0);
        assert!(fire.goals().is_empty(), "the server says it");
    }

    #[test]
    fn people_are_where_their_day_has_them_until_they_are_seen() {
        // Nothing but its text says whom this stage is about.
        let mut w = on_stage("town", "flour_for_the_baker", 8, &[]);
        let baker = &shared().people["town"].persons["baker"];
        assert_eq!(
            names(&w),
            [format!("Speak to {}, probably here", baker.name)]
        );
        assert!(matches!(w.goals()[0].place, Where::Point(_)));
        let doing = shared().activities["sell"].id;
        let person = baker.id;
        w.on_event(
            spawn(6, 9.0, EntityKind::Townsperson { person, doing }),
            0.0,
        );
        assert!(w.goals().is_empty(), "the mark above the head says it");
    }

    #[test]
    fn a_quest_that_is_over_has_no_goals() {
        let mut w = on_stage("meadow", WOLVES, 10, &[2]);
        let story = shared().stories.by_key(WOLVES).unwrap().id;
        w.quests.get_mut(&story).unwrap().phase = QuestPhase::Done;
        assert!(w.goals().is_empty());
    }

    #[test]
    fn every_stage_of_every_quest_leads_somewhere() {
        let mut w = world_on("world");
        for story in shared().stories.iter() {
            for (node, stage) in story.stages() {
                w.quests.clear();
                w.on_event(quest(&story.key, node.0, &[]), 0.0);
                assert!(!w.goals().is_empty(), "{} {node:?} {stage:?}", story.key);
            }
        }
    }

    #[test]
    fn whoever_gives_an_item_and_whoever_waits_for_it() {
        let miller = on_stage("town", "flour_for_the_baker", 6, &[0]);
        assert_eq!(names(&miller), ["Speak to Corwin Grist, probably here"]);
        // The woodcutter, who has another trap for those who lost it, is not meant.
        let done = on_stage("town", "the_scarred_pelt", 26, &[1]);
        assert_eq!(names(&done), ["Speak to Berta Pike, probably here"]);
    }
}
