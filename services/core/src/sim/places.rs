//! Places and things of a map that stories care about: spots that are reached,
//! areas that are entered, objects that are used.

use collision::distance;
use gamedata::ids::{AreaId, ObjectId};
use protocol::{EntityId, Vec3, USE_RANGE};
use story::{Event, NodeId, Place, StoryId, Target};

use super::map::{ticks, MapState};

/// Within this distance of a spot's step, in metres, it has been reached.
const REACH_RANGE: f32 = 3.0;
/// Players look at where they are once in this many ticks, not all in the same.
const REACH_INTERVAL: u32 = 5;
/// Between two objects that a player uses.
const USE_PAUSE_MS: u32 = 500;

impl MapState {
    /// Whether somebody at a position is at a place of this map.
    pub(super) fn is_at(&self, position: Vec3, place: Place) -> bool {
        match place {
            Place::Spot(id) => {
                let people = self.data.people.get(self.id);
                let spot = people.and_then(|people| people.spots.get(id));
                spot.is_some_and(|spot| {
                    let [x, z] = spot.step;
                    distance(position, Vec3::new(x, 0.0, z)) <= REACH_RANGE
                })
            }
            Place::Area(id) => {
                let area = self.def.area.iter().find(|area| area.id == id);
                area.is_some_and(|area| area.contains([position.x, position.z]))
            }
        }
    }

    /// Finds the players who have come into an area, or to a place that they
    /// look for.
    pub(super) fn check_places(&mut self) {
        let turn = self.tick % REACH_INTERVAL;
        let players: Vec<EntityId> = self
            .players
            .iter()
            .filter(|(id, p)| id.0 % REACH_INTERVAL == turn && p.is_active())
            .map(|(id, _)| *id)
            .collect();
        for id in players {
            let entered = self.enter_areas(id);
            self.reach_places(id, &entered);
        }
    }

    /// The areas that a player has just come into.
    fn enter_areas(&mut self, id: EntityId) -> Vec<AreaId> {
        let Some(player) = self.players.get_mut(&id) else {
            return Vec::new();
        };
        let at = player.character.position;
        let here = self.def.area.iter().filter(|a| a.contains([at.x, at.z]));
        let here: Vec<AreaId> = here.map(|area| area.id).collect();
        let before = std::mem::replace(&mut player.areas, here.clone());
        let entered: Vec<AreaId> = here.into_iter().filter(|a| !before.contains(a)).collect();
        for area in &entered {
            // First what begins, then what is counted, as with a kill.
            let begin = self.ask_stories(id, |s, view, dice| s.on_enter(*area, view, dice));
            self.begin_all(id, begin.unwrap_or_default());
            self.go_on(id);
            self.happened(id, Event::Entered(*area));
            self.go_on(id);
        }
        entered
    }

    /// Counts the places where a player is and that a stage looks for. Whoever
    /// stays there comes only once, and whoever is there when the stage begins
    /// has come.
    fn reach_places(&mut self, id: EntityId, entered: &[AreaId]) {
        let Some(at) = self.player(id).map(|p| p.character.position) else {
            return;
        };
        let here: Vec<(StoryId, NodeId, Place)> = self
            .objectives(id)
            .into_iter()
            .filter(|wanted| !wanted.is_met)
            .filter_map(|wanted| match wanted.target {
                Target::Reach(place) if self.is_at(at, place) => {
                    Some((wanted.story, wanted.node, place))
                }
                _ => None,
            })
            .collect();
        let Some(player) = self.players.get_mut(&id) else {
            return;
        };
        let known = std::mem::replace(&mut player.places, here.clone());
        let new = here.into_iter().filter(|here| !known.contains(here));
        let mut new: Vec<Place> = new.map(|(.., place)| place).collect();
        new.sort_unstable();
        new.dedup();
        for place in new {
            let event = match place {
                Place::Spot(spot) => Event::Reached(spot),
                Place::Area(area) if entered.contains(&area) => continue,
                Place::Area(area) => Event::Entered(area),
            };
            self.happened(id, event);
        }
        self.go_on(id);
    }

    /// `Use`. Without effect if it is not possible.
    pub(super) fn use_object(&mut self, id: EntityId, object: ObjectId) {
        let tick = self.tick;
        let Some(def) = self.def.object.iter().find(|def| def.id == object) else {
            return;
        };
        let [x, z] = def.position;
        let Some(player) = self.player(id).filter(|p| p.is_active()) else {
            return;
        };
        if distance(player.character.position, Vec3::new(x, 0.0, z)) > USE_RANGE
            || tick < player.use_ready
            || player.logout.is_some()
            || self.is_trading(id)
        {
            return;
        }
        let useful = self.ask_stories(id, |s, view, _| s.is_useful(object, view, &mut |_| 0));
        if useful != Some(true) {
            return;
        }
        if let Some(player) = self.players.get_mut(&id) {
            player.use_ready = tick.saturating_add(ticks(USE_PAUSE_MS));
        }
        let begin = self.ask_stories(id, |s, view, dice| s.on_use(object, view, dice));
        self.begin_all(id, begin.unwrap_or_default());
        self.go_on(id);
        self.happened(id, Event::Used(object));
        self.go_on(id);
    }
}
