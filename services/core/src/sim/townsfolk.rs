//! The people who live on a map and go about their day (docs/architecture.md, section
//! 22; what happens to those who are late or interrupted is in docs/core-behaviour.md).
//!
//! ```text
//!  Indoors ─▶ Walking ─▶ Settling ─▶ Standing ─▶ Rising ─▶ Walking ─▶ Indoors
//!             the ways   step to     does what   back to
//!             of the     a place     the day     the step
//!             file       of the spot says
//! ```
//!
//! Whoever does "inside" at a spot (school, tavern) is gone there like at home: Indoors.
//!
//! Nothing about them is saved. They only ever walk along the ways of the people file,
//! which were checked when it was written, so there is no collision and no path search.

use collision::CollisionWorld;
use gamedata::{People, Person, TownsfolkConfig, HOME};
use protocol::{EntityId, EntityKind, GameEvent, Vec3, TICK_DT, TICK_HZ};
use worldclock::weather::Schedule;

use super::grid::GridEntry;
use super::map::MapState;
use super::view::Audience;

/// The activity of everybody who is on the way.
const WALK: &str = "walk";
/// The activity of those who are in a building and so not in the world.
const INSIDE: &str = "inside";
/// Everybody looks at the clock and the sky once in this many ticks, not all in the same.
const LOOK_INTERVAL: u32 = TICK_HZ;
/// Nobody takes a place that is closer than this to where somebody else stands.
const ELBOW_ROOM: f32 = 0.4;
/// Who finds all places taken looks around the step in rings of these radii.
const RINGS: [f32; 4] = [0.8, 1.4, 2.0, 2.6];
const RING_PLACES: u8 = 8;
/// Free space around those who stand there.
const BODY_RADIUS: f32 = 0.3;

#[derive(Debug, Clone, Copy, PartialEq)]
enum State {
    /// Not in the world: at home, or inside at a spot. Their position is its step.
    Indoors,
    /// Towards point `next` of `line`, from the step of `spot` to that of `to`.
    Walking,
    /// From the step to the own place.
    Settling,
    Standing,
    /// From the own place back to the step.
    Rising,
}

pub(super) struct Townsperson {
    /// None while indoors.
    entity: Option<EntityId>,
    /// Key in the people file.
    key: String,
    position: [f32; 2],
    yaw: f32,
    doing: String,
    /// `doing` has changed since clients were told.
    doing_changed: bool,

    state: State,
    /// Where they are; while walking, where they come from.
    spot: String,
    to: String,
    line: Vec<[f32; 2]>,
    next: usize,
    /// Where they stand or are about to; nobody else does.
    place: Option<[f32; 2]>,

    /// Where they want to be, and what they do there.
    target: String,
    target_doing: String,
    /// Index of the spot of their round, while they are on one.
    round: Option<usize>,
    /// When to go on to the next.
    pause_until: u32,
}

pub(super) struct Townsfolk {
    /// In the order of the people file.
    persons: Vec<Townsperson>,
    weather: Schedule,
}

/// What decides where people want to be.
struct Moment {
    tick: u32,
    hour: f64,
    raining: bool,
    storm_at_night: bool,
}

/// What does not change, for one person.
struct Ways<'a> {
    people: &'a People,
    person: &'a Person,
    config: &'a TownsfolkConfig,
    collision: &'a CollisionWorld,
}

impl Townsfolk {
    pub fn of(map: &str) -> Self {
        Self {
            persons: Vec::new(),
            weather: Schedule::of(map),
        }
    }

    pub fn person(&self, id: EntityId) -> Option<&Townsperson> {
        self.persons.iter().find(|p| p.entity == Some(id))
    }

    fn moment(&self, tick: u32, world_time: f64, day_minutes: u32) -> Moment {
        let hour = worldclock::hour(world_time, day_minutes);
        Moment {
            tick,
            hour,
            raining: self.weather.is_raining(world_time),
            storm_at_night: worldclock::is_night(hour) && self.weather.is_thunderstorm(world_time),
        }
    }

    /// Where everybody but one person stands or is about to.
    fn taken(&self, except: usize) -> Vec<[f32; 2]> {
        let others = self
            .persons
            .iter()
            .enumerate()
            .filter(|(i, _)| *i != except);
        others.filter_map(|(_, p)| p.place).collect()
    }
}

impl MapState {
    fn moment(&self) -> Moment {
        let time = self.world_time_at_tick_zero + f64::from(self.tick) * f64::from(TICK_DT);
        self.townsfolk
            .moment(self.tick, time, self.data.game.world.day_minutes)
    }

    /// Puts everybody where the hour and the weather say.
    pub(super) fn settle_townsfolk(&mut self) {
        let data = self.data.clone();
        let Some(people) = data.people.get(&self.def.key) else {
            return;
        };
        let moment = self.moment();
        for (index, person) in people.persons.iter().enumerate() {
            let ways = Ways {
                people,
                person,
                config: &data.game.townsfolk,
                collision: &self.collision,
            };
            let taken = self.townsfolk.taken(index);
            let settled = Townsperson::settled(&ways, &moment, &taken);
            self.townsfolk.persons.push(settled);
            self.show_or_hide(index, [0.0; 2]);
        }
    }

    pub(super) fn move_townsfolk(&mut self) {
        if self.townsfolk.persons.is_empty() {
            return;
        }
        let data = self.data.clone();
        let Some(people) = data.people.get(&self.def.key) else {
            return;
        };
        let moment = self.moment();
        for (index, person) in people.persons.iter().enumerate() {
            let ways = Ways {
                people,
                person,
                config: &data.game.townsfolk,
                collision: &self.collision,
            };
            let due = self.tick.wrapping_add(index as u32);
            let looks = due.is_multiple_of(LOOK_INTERVAL);
            let Some(one) = self.townsfolk.persons.get(index) else {
                return;
            };
            if !looks && matches!(one.state, State::Indoors | State::Standing) {
                continue;
            }
            let taken = self.townsfolk.taken(index);
            let Some(one) = self.townsfolk.persons.get_mut(index) else {
                return;
            };
            let (from, from_yaw) = (one.position, one.yaw);
            if looks {
                one.look(&ways, &moment, &taken);
            }
            one.walk(&ways, &moment, &taken);

            let (at, yaw) = (one.position, one.yaw);
            if self.show_or_hide(index, from) && (at != from || yaw != from_yaw) {
                self.move_shown(index, from);
            }
        }
    }

    /// Lets a person appear or disappear at a door, and tells what they do now.
    /// `from` is where they were shown last. Whether they were in the world and still are.
    fn show_or_hide(&mut self, index: usize, from: [f32; 2]) -> bool {
        let Some(one) = self.townsfolk.persons.get_mut(index) else {
            return false;
        };
        let changed = std::mem::take(&mut one.doing_changed);
        let (at, yaw) = (one.position, one.yaw);
        match (one.entity, one.state == State::Indoors) {
            (None, true) => false,
            (Some(id), true) => {
                one.entity = None;
                self.grid.remove(id, self.collision.ground_at(from));
                false
            }
            (None, false) => {
                let id = self.new_entity_id();
                self.show(id, self.collision.ground_at(at), yaw, false);
                if let Some(one) = self.townsfolk.persons.get_mut(index) {
                    one.entity = Some(id);
                }
                false
            }
            (Some(id), false) => {
                if changed {
                    let doing = one.doing.clone();
                    self.tell(Audience::near(id), GameEvent::Doing { id, doing });
                }
                true
            }
        }
    }

    fn move_shown(&mut self, index: usize, from: [f32; 2]) {
        let Some(one) = self.townsfolk.persons.get(index) else {
            return;
        };
        let Some(id) = one.entity else {
            return;
        };
        let entry = GridEntry {
            id,
            is_player: false,
            position: self.collision.ground_at(one.position),
            yaw: one.yaw,
            moved_tick: self.tick,
        };
        self.grid.update(self.collision.ground_at(from), entry);
    }
}

impl Townsperson {
    fn settled(ways: &Ways, moment: &Moment, taken: &[[f32; 2]]) -> Self {
        let mut one = Self {
            entity: None,
            key: ways.person.key.clone(),
            position: [0.0; 2],
            yaw: 0.0,
            doing: String::new(),
            doing_changed: false,
            state: State::Indoors,
            spot: HOME.into(),
            to: HOME.into(),
            line: Vec::new(),
            next: 0,
            place: None,
            target: HOME.into(),
            target_doing: String::new(),
            round: None,
            pause_until: 0,
        };
        // In the middle of a round they are where the day has them.
        if let Some(round) = ways.person.round_at(moment.hour) {
            let now = ways.person.at(moment.hour);
            let at = now.and_then(|e| round.iter().position(|s| *s == e.spot));
            one.round = Some(at.unwrap_or(0));
        }
        (one.target, one.target_doing) = one.wanted(ways, moment);
        one.spot.clone_from(&one.target);
        one.position = ways.step(&one.spot).unwrap_or_default();
        if one.is_going_inside() {
            one.go_inside(ways, moment);
        } else {
            one.settle(ways, taken);
            one.position = one.place.unwrap_or(one.position);
            one.arrive(ways, moment);
        }
        one
    }

    pub fn describe(&self) -> EntityKind {
        EntityKind::Townsperson {
            person: self.key.clone(),
            doing: self.doing.clone(),
        }
    }

    fn set_doing(&mut self, doing: &str) {
        if self.doing != doing {
            self.doing = doing.into();
            self.doing_changed = true;
        }
    }

    /// The spot where they should be, and what they do there.
    fn wanted(&mut self, ways: &Ways, moment: &Moment) -> (String, String) {
        let person = ways.person;
        let night_storm = person
            .storm_at_night
            .as_ref()
            .filter(|_| moment.storm_at_night);
        let rain = person.rain.as_ref().filter(|_| moment.raining);
        let shelter = night_storm.or(rain);
        let (spot, doing) = self.planned(ways, moment, shelter.is_none());
        match shelter {
            // Whoever is indoors or under a roof anyway has no reason to go out.
            Some(shelter) if doing != INSIDE && !ways.is_dry(&spot) => {
                (shelter.clone(), ways.usual(shelter))
            }
            _ => (spot, doing),
        }
    }

    /// The same whatever the weather. `goes_round`: may go on to the next spot of the
    /// round after the pause.
    fn planned(&mut self, ways: &Ways, moment: &Moment, goes_round: bool) -> (String, String) {
        let person = ways.person;
        let round = person.round_at(moment.hour);
        self.round = round.map(|_| self.round.unwrap_or(0));
        if let (Some(round), Some(at)) = (round, &mut self.round) {
            let arrived = matches!(self.state, State::Standing | State::Indoors);
            let here = arrived && round.get(*at) == Some(&self.spot);
            if goes_round && here && moment.tick >= self.pause_until {
                *at += 1;
            }
            *at %= round.len().max(1);
            if let Some(spot) = round.get(*at) {
                let entry = person.day.iter().find(|e| e.spot == *spot);
                let doing = entry.map_or_else(|| ways.usual(spot), |e| e.doing.clone());
                return (spot.clone(), doing);
            }
        }
        match person.at(moment.hour) {
            Some(entry) => (entry.spot.clone(), entry.doing.clone()),
            None => (self.target.clone(), self.target_doing.clone()),
        }
    }

    /// Looks at the clock and the sky, and changes plans if need be.
    fn look(&mut self, ways: &Ways, moment: &Moment, taken: &[[f32; 2]]) {
        let (target, doing) = self.wanted(ways, moment);
        self.target_doing = doing;
        let changed = self.target != target;
        self.target = target;
        let there = self.spot == self.target;
        let inside = self.is_going_inside();
        match self.state {
            State::Standing if there && !inside => {
                let doing = self.target_doing.clone();
                self.set_doing(&doing);
            }
            State::Standing | State::Settling if !there || inside => {
                self.place = None;
                self.state = State::Rising;
                self.set_doing(WALK);
            }
            State::Rising if there && !inside => self.settle(ways, taken),
            State::Indoors if !there || !inside => {
                self.set_doing(WALK);
                self.go_on(ways, moment, taken);
            }
            State::Walking if changed => self.reconsider(ways),
            _ => {}
        }
    }

    /// Between two spots with a new target: on or back, whichever is shorter from here.
    fn reconsider(&mut self, ways: &Ways) {
        let Some(ahead) = self.line.get(self.next) else {
            return;
        };
        let along =
            |line: &[[f32; 2]]| -> f32 { line.windows(2).map(|w| distance(w[0], w[1])).sum() };
        let passed = self.line.get(..self.next).unwrap_or_default();
        let on =
            distance(self.position, *ahead) + along(self.line.get(self.next..).unwrap_or_default());
        let back = passed
            .last()
            .map_or(0.0, |behind| distance(self.position, *behind))
            + along(passed);
        let distances = ways.person.distances_to(&self.target);
        let rest = |spot: &str| distances.get(spot).copied().unwrap_or(f32::INFINITY);
        if !passed.is_empty() && back + rest(&self.spot) < on + rest(&self.to) {
            self.line.reverse();
            self.next = self.line.len() - self.next;
            std::mem::swap(&mut self.spot, &mut self.to);
        }
    }

    /// At the step of `spot`: to a place there if this is the target, else along the
    /// next way towards it.
    fn go_on(&mut self, ways: &Ways, moment: &Moment, taken: &[[f32; 2]]) {
        if self.spot == self.target {
            if self.is_going_inside() {
                self.go_inside(ways, moment);
            } else {
                self.settle(ways, taken);
            }
        } else if let Some((to, line)) = ways.person.first_way(&self.spot, &self.target) {
            self.to = to.into();
            self.line = line;
            // The first point is where they are.
            self.next = 1.min(self.line.len().saturating_sub(1));
            self.state = State::Walking;
        } else if self.spot != HOME {
            // Cannot happen with a file that `gamedata` accepts. They stay.
            self.settle(ways, taken);
        }
    }

    /// Whether they will not be seen at the target.
    fn is_going_inside(&self) -> bool {
        self.target == HOME || self.target_doing == INSIDE
    }

    /// Through the door, at the step of `spot`. Takes no place from anybody.
    fn go_inside(&mut self, ways: &Ways, moment: &Moment) {
        self.state = State::Indoors;
        self.line.clear();
        self.place = None;
        self.pause(ways, moment);
    }

    /// Those on a round stay at a spot for a while.
    fn pause(&mut self, ways: &Ways, moment: &Moment) {
        let [min, max] = ways.config.pause_secs(ways.person.kind);
        let pause = fastrand::u32(min..=max.max(min)).saturating_mul(TICK_HZ);
        self.pause_until = moment.tick.saturating_add(pause);
    }

    fn settle(&mut self, ways: &Ways, taken: &[[f32; 2]]) {
        self.place = ways.free_place(&self.spot, taken);
        self.state = State::Settling;
    }

    /// Now at the own place.
    fn arrive(&mut self, ways: &Ways, moment: &Moment) {
        self.state = State::Standing;
        if let Some(spot) = ways.people.spots.get(&self.spot) {
            self.yaw = spot.yaw_degrees.to_radians();
        }
        self.pause(ways, moment);
        let doing = self.target_doing.clone();
        self.set_doing(&doing);
    }

    /// Moves for one tick.
    fn walk(&mut self, ways: &Ways, moment: &Moment, taken: &[[f32; 2]]) {
        let mut left = ways.config.speed(ways.person.kind) * TICK_DT;
        // More turns than anybody can pass in one tick; the rest waits for the next.
        for _ in 0..32 {
            let goal = match self.state {
                State::Indoors | State::Standing => return,
                State::Walking => self.line.get(self.next).copied(),
                State::Settling => self.place,
                State::Rising => ways.step(&self.spot),
            };
            if !self.approach(goal.unwrap_or(self.position), &mut left) {
                return;
            }
            match self.state {
                State::Walking if self.next + 1 < self.line.len() => self.next += 1,
                State::Walking => {
                    self.spot = std::mem::take(&mut self.to);
                    self.go_on(ways, moment, taken);
                }
                State::Rising => self.go_on(ways, moment, taken),
                State::Settling => self.arrive(ways, moment),
                State::Indoors | State::Standing => {}
            }
        }
    }

    /// Straight towards a point, by at most `left`. Whether it is reached.
    fn approach(&mut self, goal: [f32; 2], left: &mut f32) -> bool {
        let way = distance(self.position, goal);
        let [x, z] = [goal[0] - self.position[0], goal[1] - self.position[1]];
        if way > 1e-4 {
            self.yaw = x.atan2(z);
        }
        if way <= *left {
            self.position = goal;
            *left -= way;
            return true;
        }
        let share = *left / way;
        self.position = [self.position[0] + x * share, self.position[1] + z * share];
        *left = 0.0;
        false
    }
}

impl Ways<'_> {
    fn step(&self, spot: &str) -> Option<[f32; 2]> {
        self.people.step(self.person, spot)
    }

    fn is_dry(&self, spot: &str) -> bool {
        spot == HOME || self.people.spots.get(spot).is_some_and(|s| s.roof)
    }

    /// What one does at a spot when the day does not say it.
    fn usual(&self, spot: &str) -> String {
        let spot = self.people.spots.get(spot);
        spot.map(|s| s.doing.clone()).unwrap_or_default()
    }

    /// One of the places of a spot, or somewhere around its step if all are taken.
    fn free_place(&self, spot: &str, taken: &[[f32; 2]]) -> Option<[f32; 2]> {
        let spot = self.people.spots.get(spot)?;
        let free = |p: &[f32; 2]| taken.iter().all(|t| distance(*p, *t) >= ELBOW_ROOM);
        let step = self.collision.ground_at(spot.step);
        let around = RINGS.into_iter().flat_map(|radius| {
            (0..RING_PLACES).map(move |n| {
                let angle = f32::from(n) / f32::from(RING_PLACES) * std::f32::consts::TAU;
                [step.x + angle.sin() * radius, step.z + angle.cos() * radius]
            })
        });
        let reachable = |p: &[f32; 2]| {
            let place: Vec3 = self.collision.ground_at(*p);
            self.collision.is_path_free(step, place, BODY_RADIUS)
        };
        let mut places = spot.places.iter().copied().chain([spot.step]);
        places
            .find(free)
            .or_else(|| around.clone().find(|p| free(p) && reachable(p)))
            // In a corner without room: rather in a wall than in somebody else.
            .or_else(|| around.clone().find(free))
            .or(Some(spot.step))
    }
}

fn distance(a: [f32; 2], b: [f32; 2]) -> f32 {
    (b[0] - a[0]).hypot(b[1] - a[1])
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use super::*;
    use gamedata::GameData;

    struct Town {
        data: GameData,
        collision: CollisionWorld,
    }

    impl Town {
        fn new() -> Self {
            let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/../../data");
            let data = GameData::load(dir).unwrap();
            let collision = CollisionWorld::new(&data.maps["town"]);
            Self { data, collision }
        }

        fn ways(&self, person: &str) -> Ways<'_> {
            let people = &self.data.people["town"];
            Ways {
                people,
                person: people.person(person).unwrap(),
                config: &self.data.game.townsfolk,
                collision: &self.collision,
            }
        }
    }

    fn at(hour: f64, raining: bool) -> Moment {
        Moment {
            tick: 0,
            hour,
            raining,
            storm_at_night: false,
        }
    }

    /// Seconds until a person stands at the spot (or is at home).
    fn arrive_at(one: &mut Townsperson, ways: &Ways, moment: &Moment, spot: &str) -> f32 {
        one.look(ways, moment, &[]);
        for tick in 0..10_000u16 {
            if one.spot == spot && matches!(one.state, State::Standing | State::Indoors) {
                return f32::from(tick) * TICK_DT;
            }
            one.walk(ways, moment, &[]);
        }
        panic!("{} never came to {spot}", one.key);
    }

    #[test]
    fn who_is_interrupted_goes_on_or_back_whichever_is_shorter() {
        let town = Town::new();
        let ways = town.ways("weaver");
        // From the loom to the market, 83 m.
        let start = || {
            let mut one = Townsperson::settled(&ways, &at(9.0, false), &[]);
            assert_eq!((one.spot.as_str(), one.state), ("loom", State::Standing));
            one.look(&ways, &at(10.0, false), &[]);
            one
        };
        let walk = |one: &mut Townsperson, seconds: u32| {
            for _ in 0..seconds * TICK_HZ {
                one.walk(&ways, &at(10.0, false), &[]);
            }
        };
        let mut early = start();
        walk(&mut early, 10);
        let back = arrive_at(&mut early, &ways, &at(16.0, false), "loom");
        assert!((9.0..12.0).contains(&back), "{back} s");
        // Home is 5 m from the loom and 79 m from the market.
        let mut late = start();
        walk(&mut late, 55);
        late.look(&ways, &at(19.0, false), &[]);
        assert_eq!(
            (late.spot.as_str(), late.to.as_str()),
            ("sell_cloth", "loom")
        );
        // The market again, before having turned round completely.
        let on = arrive_at(&mut late, &ways, &at(10.0, true), "sell_cloth");
        assert!((5.0..12.0).contains(&on), "{on} s");
    }

    #[test]
    fn from_everywhere_there_is_a_way_to_everywhere() {
        let town = Town::new();
        for person in &town.data.people["town"].persons {
            let mut spots: Vec<&String> = person.day.iter().map(|e| &e.spot).collect();
            spots.extend(
                person
                    .round
                    .iter()
                    .chain(&person.rain)
                    .chain(&person.storm_at_night),
            );
            for from in &spots {
                for to in &spots {
                    let mut at = from.to_string();
                    let mut hops = 0;
                    while at != **to {
                        let (next, line) = person.first_way(&at, to).unwrap();
                        assert!(!line.is_empty());
                        at = next.to_owned();
                        hops += 1;
                        assert!(hops < 20, "{}: {from} to {to}", person.key);
                    }
                }
            }
        }
    }

    #[test]
    fn there_is_room_for_everybody_at_every_spot() {
        let town = Town::new();
        let ways = town.ways("smith");
        for (key, spot) in &ways.people.spots {
            let mut taken: Vec<[f32; 2]> = Vec::new();
            for _ in 0..6 {
                let place = ways.free_place(key, &taken).unwrap();
                assert!(
                    taken.iter().all(|t| distance(*t, place) >= ELBOW_ROOM),
                    "{key}: {place:?} beside {taken:?}"
                );
                assert!(distance(place, spot.step) < 4.0);
                taken.push(place);
            }
            let first = spot.places.len();
            assert_eq!(taken[..first], spot.places[..], "{key}");
        }
    }

    #[test]
    fn a_round_goes_on_after_the_pause_and_after_the_rain() {
        let town = Town::new();
        let ways = town.ways("porter");
        let mut one = Townsperson::settled(&ways, &at(13.0, false), &[]);
        assert_eq!(one.spot, "crane_quay");
        let later = Moment {
            tick: one.pause_until,
            ..at(13.0, false)
        };
        one.look(
            &ways,
            &Moment {
                tick: one.pause_until - 1,
                ..at(13.0, false)
            },
            &[],
        );
        assert_eq!(one.state, State::Standing);
        arrive_at(&mut one, &ways, &later, "warehouse_door");
        arrive_at(&mut one, &ways, &at(13.5, true), "hall_east");
        assert_eq!(one.doing, "chat");
        arrive_at(&mut one, &ways, &at(13.6, false), "warehouse_door");
        assert_eq!(one.doing, "carry");
        // The day ends the round wherever it is.
        arrive_at(&mut one, &ways, &at(18.0, false), "seat_2");
        assert_eq!(one.round, None);
    }

    #[test]
    fn shelters_depend_on_the_weather_and_the_night() {
        let town = Town::new();
        let spot = |who: &str, hour: f64, raining: bool, storm_at_night: bool| {
            let moment = Moment {
                storm_at_night,
                ..at(hour, raining)
            };
            Townsperson::settled(&town.ways(who), &moment, &[]).spot
        };
        assert_eq!(spot("fisher", 17.0, false, false), "pier_end");
        assert_eq!(spot("fisher", 17.0, true, false), "boathouse");
        assert_eq!(spot("fisher", 20.0, true, true), HOME);
        assert_eq!(spot("watchman", 20.0, true, true), "gate_arch");
        assert_eq!(spot("mouser", 20.0, true, true), "mouser_rain");
        // Asleep, or the watchman by day: at home they stay there.
        assert_eq!(spot("smith", 3.0, true, false), HOME);
        assert_eq!(spot("watchman", 10.0, true, false), HOME);
        // Under a roof already: at the stall on the quay, in the church at night.
        assert_eq!(spot("fishwife", 15.0, true, false), "quay_fish");
        assert_eq!(spot("priest", 18.5, true, true), "altar");
        assert_eq!(spot("priest", 16.0, true, false), "altar");
        assert_eq!(spot("farmer", 9.0, true, false), "barn_inside");
        assert_eq!(spot("miller", 11.0, true, false), "mill_gallery");
    }

    #[test]
    fn whoever_is_inside_is_gone_like_at_home() {
        let town = Town::new();
        let ways = town.ways("innkeeper");
        let step = ways.step("tavern_inside").unwrap();
        // At the start of the core, and in the rain as well.
        for raining in [false, true] {
            let one = Townsperson::settled(&ways, &at(15.0, raining), &[]);
            assert_eq!(one.state, State::Indoors);
            assert_eq!((one.spot.as_str(), one.position), ("tavern_inside", step));
            assert_eq!(one.place, None);
        }
        // Another activity at the same spot brings them out, and "inside" in again.
        let mut people = town.data.people["town"].clone();
        let index = people.persons.iter().position(|p| p.key == "innkeeper");
        let person = &mut people.persons[index.unwrap()];
        person.day[3].spot = "tavern_inside".into();
        let person = person.clone();
        let ways = Ways {
            people: &people,
            person: &person,
            ..ways
        };
        let mut one = Townsperson::settled(&ways, &at(15.0, false), &[]);
        one.look(&ways, &at(18.0, false), &[]);
        assert_eq!((one.state, one.doing.as_str()), (State::Settling, WALK));
        while one.state != State::Standing {
            one.walk(&ways, &at(18.0, false), &[]);
        }
        assert_eq!(one.doing, "serve");
        one.look(&ways, &at(15.0, false), &[]);
        assert_eq!((one.state, one.place), (State::Rising, None));
        while one.state == State::Rising {
            one.walk(&ways, &at(15.0, false), &[]);
        }
        assert_eq!((one.state, one.position), (State::Indoors, step));
    }

    #[test]
    fn distances_are_those_of_the_ways() {
        let town = Town::new();
        let smith = town.ways("smith").person;
        let distances: HashMap<&str, f32> = smith.distances_to("anvil");
        assert_eq!(distances["anvil"], 0.0);
        let way = smith.way(HOME, "anvil").unwrap();
        let length: f32 = way.windows(2).map(|w| distance(w[0], w[1])).sum();
        assert!(length > 5.0 && (distances[HOME] - length).abs() < 0.1);
        assert_eq!(distances.len(), 6);
    }
}
