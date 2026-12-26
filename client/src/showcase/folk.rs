//! Townsfolk of the pretend server. They come only when a script asks for them:
//!
//! - `townsfolk HOUR`: everybody is where their day has them at that hour;
//! - `townsfolk_walk PERSON FROM TO [METRES]`: goes from one spot (or `home`) to another,
//!   and does there what is done there; at `home` they are gone. With metres they have
//!   already gone so far;
//! - `townsfolk_put PERSON SPOT [PLACE]`: is there at once, at the first place of the spot
//!   or another (from 0);
//! - `townsfolk_crowd DOING`: all of them in rows before the player, doing that;
//! - `townsfolk_gone [PERSON]`: nobody is there any more, or not this one.

use gamedata::ids::SpotId;
use std::collections::{HashMap, VecDeque};

use gamedata::{People, Stay};
use protocol::{ActivityId, EntityId, EntityKind, EntityMove, GameEvent, PersonId, TICK_DT};

use super::FakeServer;

/// Metres per second.
const PACE: f32 = 1.3;

#[derive(Default)]
pub struct Folk {
    ids: HashMap<PersonId, EntityId>,
    /// On their way.
    walks: Vec<Walk>,
}

struct Walk {
    person: PersonId,
    line: VecDeque<[f32; 2]>,
    to: Stay,
}

impl Folk {
    pub fn person(&self, entity: EntityId) -> Option<PersonId> {
        let mut all = self.ids.iter();
        all.find(|(_, id)| **id == entity)
            .map(|(person, _)| *person)
    }

    pub fn entity(&self, person: PersonId) -> Option<EntityId> {
        self.ids.get(&person).copied()
    }
}

impl FakeServer {
    pub(super) fn folk_cue(&mut self, cue: &str) -> bool {
        let words: Vec<&str> = cue.split_whitespace().collect();
        match words[..] {
            ["townsfolk", hour] => {
                let hour = hour.parse().ok();
                hour.is_some_and(|hour: f64| self.folk_at(hour))
            }
            ["townsfolk_walk", person, from, to] => self.folk_walk(person, from, to, 0.0),
            ["townsfolk_walk", person, from, to, metres] => metres
                .parse()
                .is_ok_and(|metres| self.folk_walk(person, from, to, metres)),
            ["townsfolk_put", person, spot] => self.folk_put(person, spot, 0),
            ["townsfolk_put", person, spot, place] => place
                .parse()
                .is_ok_and(|place| self.folk_put(person, spot, place)),
            ["townsfolk_gone", person] => self
                .folk_id(person)
                .is_some_and(|person| self.folk_leave(person)),
            ["townsfolk_crowd", doing] => self.folk_crowd(doing),
            ["townsfolk_gone"] => {
                self.folk_gone();
                true
            }
            _ => false,
        }
    }

    fn folk_gone(&mut self) {
        let folk = std::mem::take(&mut self.folk);
        for id in folk.ids.into_values() {
            self.remove(id);
        }
    }

    fn folk_at(&mut self, hour: f64) -> bool {
        self.folk_gone();
        let data = self.data.clone();
        let Some(people) = data.people.get(self.map.id) else {
            return false;
        };
        let mut taken: HashMap<SpotId, usize> = HashMap::new();
        for person in &people.persons {
            let Some(entry) = person.at(hour) else {
                continue;
            };
            let Some(spot) = entry.spot.spot().and_then(|spot| people.spots.get(spot)) else {
                continue;
            };
            let place = taken.entry(spot.id).or_default();
            let at = spot.places[*place % spot.places.len()];
            *place += 1;
            let yaw = spot.yaw_degrees.to_radians();
            self.folk_spawn(person.id, entry.doing, at, yaw);
        }
        true
    }

    fn folk_spawn(&mut self, person: PersonId, doing: ActivityId, at: [f32; 2], yaw: f32) {
        let kind = EntityKind::Townsperson { person, doing };
        let id = self.spawn(kind, at, yaw);
        self.folk.ids.insert(person, id);
    }

    /// The number of somebody whom a script names.
    fn folk_id(&self, person: &str) -> Option<PersonId> {
        self.data.people.get(self.map.id)?.persons.id_of(person)
    }

    fn folk_leave(&mut self, person: PersonId) -> bool {
        self.folk.walks.retain(|walk| walk.person != person);
        let id = self.folk.ids.remove(&person);
        if let Some(id) = id {
            self.remove(id);
        }
        id.is_some()
    }

    fn folk_put(&mut self, person: &str, spot: &str, place: usize) -> bool {
        let data = self.data.clone();
        let Some(people) = data.people.get(self.map.id) else {
            return false;
        };
        let (Some(person), Some(spot)) = (people.persons.id_of(person), people.spots.by_key(spot))
        else {
            return false;
        };
        let Some(at) = spot.places.get(place) else {
            return false;
        };
        self.folk_leave(person);
        self.folk_spawn(person, spot.doing, *at, spot.yaw_degrees.to_radians());
        true
    }

    fn folk_walk(&mut self, person: &str, from: &str, to: &str, metres: f32) -> bool {
        let data = self.data.clone();
        let people = data.people.get(self.map.id);
        let found = people.and_then(|p| {
            let (from, to) = (stay_named(p, from)?, stay_named(p, to)?);
            let person = p.persons.by_key(person)?;
            Some((person.id, to, person.way(from, to)?))
        });
        let Some((person, to, line)) = found else {
            return false;
        };
        let line = rest_of(&line, metres);
        if metres > 0.0 {
            // Not from where they were before.
            self.folk_leave(person);
        }
        let Some(start) = line.first() else {
            return false;
        };
        self.folk.walks.retain(|walk| walk.person != person);
        let doing = data.game.townsfolk.walking;
        match self.folk.ids.get(&person).copied() {
            Some(id) => self.event(GameEvent::Doing { id, doing }),
            None => self.folk_spawn(person, doing, *start, 0.0),
        }
        self.folk.walks.push(Walk {
            person,
            line: line.into(),
            to,
        });
        true
    }

    fn folk_crowd(&mut self, doing: &str) -> bool {
        self.folk_gone();
        let data = self.data.clone();
        let (Some(people), Some(doing)) =
            (data.people.get(self.map.id), data.activities.id_of(doing))
        else {
            return false;
        };
        for (i, person) in people.persons.iter().enumerate() {
            let (column, row) = ((i % 7) as f32, (i / 7) as f32);
            let at = [
                self.position.x + (column - 3.0) * 1.3,
                self.position.z - 3.0 - row * 1.5,
            ];
            self.folk_spawn(person.id, doing, at, 0.0);
        }
        true
    }

    /// One tick of those who are on their way.
    pub(super) fn move_folk(&mut self) -> Vec<EntityMove> {
        let mut moved = Vec::new();
        let mut arrived = Vec::new();
        let mut walks = std::mem::take(&mut self.folk.walks);
        walks.retain_mut(|walk| {
            let Some(id) = self.folk.ids.get(&walk.person).copied() else {
                return false;
            };
            let Some(mob) = self.mobs.get_mut(&id) else {
                return false;
            };
            let mut left = PACE * TICK_DT;
            while let Some(next) = walk.line.front().copied() {
                let (x, z) = (next[0] - mob.position.x, next[1] - mob.position.z);
                let far = x.hypot(z);
                if far > 1e-3 {
                    mob.yaw = x.atan2(z);
                }
                if far > left {
                    let part = left / far;
                    let at = [mob.position.x + x * part, mob.position.z + z * part];
                    mob.position = self.collision.ground_at(at);
                    break;
                }
                mob.position = self.collision.ground_at(next);
                left -= far;
                walk.line.pop_front();
            }
            moved.push(id);
            if walk.line.is_empty() {
                arrived.push((id, walk.person, walk.to));
                return false;
            }
            true
        });
        self.folk.walks = walks;
        for (id, person, to) in arrived {
            let Some(to) = to.spot() else {
                self.folk.ids.remove(&person);
                self.remove(id);
                continue;
            };
            let data = self.data.clone();
            let people = data.people.get(self.map.id);
            let spot = people.and_then(|p| p.spots.get(to));
            if let (Some(spot), Some(mob)) = (spot, self.mobs.get_mut(&id)) {
                mob.position = self.collision.ground_at(spot.places[0]);
                mob.yaw = spot.yaw_degrees.to_radians();
                let doing = spot.doing;
                self.event(GameEvent::Doing { id, doing });
            }
        }
        moved
            .into_iter()
            .filter_map(|id| self.move_of(id))
            .collect()
    }
}

/// `home`, or the key of a spot.
fn stay_named(people: &People, name: &str) -> Option<Stay> {
    if name == "home" {
        return Some(Stay::Home);
    }
    people.spots.id_of(name).map(Stay::Spot)
}

/// What is left of a way after so many metres: always its last point.
fn rest_of(line: &[[f32; 2]], metres: f32) -> Vec<[f32; 2]> {
    let mut left = metres.max(0.0);
    for (i, pair) in line.windows(2).enumerate() {
        let (x, z) = (pair[1][0] - pair[0][0], pair[1][1] - pair[0][1]);
        let far = x.hypot(z);
        if left < far {
            let part = left / far;
            let start = [pair[0][0] + x * part, pair[0][1] + z * part];
            return [&[start], &line[i + 1..]].concat();
        }
        left -= far;
    }
    line.last().copied().into_iter().collect()
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use netclient::Event;
    use protocol::{ClientMsg, ServerMsg};
    use uuid::Uuid;

    use super::*;
    use crate::game::testing::{data, shared};

    #[test]
    fn they_stand_where_their_day_has_them_and_walk_when_told() {
        let mut server = FakeServer::new(Arc::new(data())).unwrap();
        server.send(&ClientMsg::EnterWorld {
            character_id: Uuid::from_u128(1),
        });
        assert!(server.folk.ids.is_empty(), "only when asked for");
        assert!(server.cue("townsfolk 10"));
        let person = |key: &str| shared().people["town"].persons[key].id;
        assert!(server.folk.ids.contains_key(&person("smith")));
        assert!(!server.folk.ids.contains_key(&person("watchman")), "asleep");
        assert!(!server.cue("townsfolk noon"));
        assert!(!server.cue("townsfolk_walk smith anvil nowhere"));

        assert!(server.cue("townsfolk_walk smith anvil home"));
        while server.poll().is_some() {}
        let id = server.folk.ids[&person("smith")];
        let mut gone = false;
        for _ in 0..600 {
            server.step();
            gone |= std::iter::from_fn(|| server.poll()).any(|event| {
                let despawn = GameEvent::Despawn { id };
                matches!(event, Event::Msg(ServerMsg::Game(e)) if e == despawn)
            });
        }
        assert!(gone && server.folk.walks.is_empty());
    }

    #[test]
    fn single_people_are_put_somewhere_and_begin_on_their_way() {
        let mut server = FakeServer::new(Arc::new(data())).unwrap();
        server.send(&ClientMsg::EnterWorld {
            character_id: Uuid::from_u128(1),
        });
        assert!(server.cue("townsfolk_put smith seat_1 1"));
        assert!(!server.cue("townsfolk_put smith seat_1 9"));
        assert!(!server.cue("townsfolk_put smith nowhere"));
        assert!(server.cue("townsfolk_walk porter crane_quay warehouse_door 3"));
        assert_eq!(server.folk.ids.len(), 2);
        assert!(server.cue("townsfolk_gone smith"));
        assert!(!server.cue("townsfolk_gone smith"));
        assert_eq!(server.folk.ids.len(), 1);

        let line = [[0.0, 0.0], [0.0, 4.0], [3.0, 4.0]];
        assert_eq!(rest_of(&line, 0.0), line);
        assert_eq!(rest_of(&line, 5.0), [[1.0, 4.0], [3.0, 4.0]]);
        assert_eq!(rest_of(&line, 99.0), [[3.0, 4.0]]);
    }
}
