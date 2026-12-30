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
//! Whoever does "inside" ([`TownsfolkConfig::indoors`]) at a spot (school, tavern) is gone
//! there like at home: Indoors.
//!
//! Whoever follows a player for a quest leaves their day for that time: [`escort`].
//!
//! Nothing about them is saved. They walk along the ways of the people file, which were
//! checked when it was written, so there is no path search. Beside a way they go only to
//! let others pass ([`manners`]), and only where there is ground.

pub(super) mod abroad;
mod escort;
mod manners;
mod track;

use collision::CollisionWorld;
use gamedata::{GameData, MapDef, People, Person, Spot, Stay, TownsfolkConfig};
use protocol::{ActivityId, EntityId, EntityKind, GameEvent, PersonId, Vec3, TICK_DT, TICK_HZ};
use worldclock::weather::{Schedule, State as Sky};

use super::border::Area;
use super::grid::GridEntry;
use super::map::MapState;
use super::view::Audience;
use escort::{Follow, Streets};
use manners::{Mood, Plan, Walker};
use track::{distance, Track};

/// Everybody looks at the clock and the sky once in this many ticks, not all in the same.
const LOOK_INTERVAL: u32 = TICK_HZ;
/// Nobody takes a place that is closer than this to where somebody else stands.
const ELBOW_ROOM: f32 = 0.4;
/// Who finds all places taken looks around the step in rings of these radii.
const RINGS: [f32; 4] = [0.8, 1.4, 2.0, 2.6];
const RING_PLACES: u8 = 8;
/// Free space around those who stand there, or who walk beside their way.
const BODY_RADIUS: f32 = 0.3;
/// They look out for others once in this many ticks.
const DECIDE_INTERVAL: u32 = 4;
/// Who cannot get to the end of a way because somebody is there goes on from this near.
const NEAR_ENOUGH: f32 = 0.8;
/// Then they are back on their next way after one of these many metres.
const REJOIN: [f32; 4] = [1.2, 2.0, 3.0, 0.6];
/// How far from somebody who stands there they walk past them to a place.
const PASSING: f32 = 0.6;
/// How fast they slow down and get going again: shares of their speed per second.
const EASE: f32 = 3.0;
/// Conversations keep them this long at most when they have somewhere to go.
const OVERSTAY: u32 = 60 * TICK_HZ;
/// Below this share of it they are held up.
const HELD_UP: f32 = 0.3;

#[derive(Debug, Clone, Copy, PartialEq)]
enum State {
    /// Not in the world: at home, or inside at a spot. Their position is its step.
    Indoors,
    /// Along `line`, from the step of `spot` to that of `to`.
    Walking,
    /// From the step to the own place.
    Settling,
    Standing,
    /// From the own place back to the step.
    Rising,
    /// Behind a player, along `line`.
    Following,
    /// From there along `line` to the step of `to`, whatever the day says meanwhile.
    Returning,
}

pub(super) struct Townsperson {
    /// None while indoors.
    entity: Option<EntityId>,
    /// The core of another area takes care of them.
    elsewhere: bool,
    /// If they live here nevertheless: when they are taken for lost without a sign of them.
    away_until: u32,
    /// How often they were handed to another core.
    hop: u32,
    id: PersonId,
    position: [f32; 2],
    yaw: f32,
    doing: ActivityId,
    /// `doing` has changed since clients were told.
    doing_changed: bool,

    state: State,
    /// Where they are; while walking, where they come from.
    spot: Stay,
    to: Stay,
    /// What they walk along, while on the way or at a spot.
    line: Vec<[f32; 2]>,
    track: Track,
    /// How they mean to go on because of others.
    plan: Plan,
    /// Share of their speed now.
    pace: f32,
    /// Ticks that others have held them up; less again with every tick that they walk.
    held_up: u32,
    mood: Mood,
    /// Where they stand or are about to; nobody else does.
    place: Option<[f32; 2]>,

    /// Where they want to be, and what they do there.
    target: Stay,
    target_doing: ActivityId,
    /// [`TownsfolkConfig::indoors`].
    indoors: ActivityId,
    /// Index of the spot of their round, while they are on one.
    round: Option<usize>,
    /// When to go on to the next.
    pause_until: u32,

    /// While they are [`State::Following`].
    follows: Option<Follow>,

    /// Somebody speaks to them: they stand still and face them.
    attends: bool,
    /// Ticks that conversations have kept them since they had somewhere to go.
    overstayed: u32,
}

pub(super) struct Townsfolk {
    /// In the order of [`People::persons`].
    persons: Vec<Townsperson>,
    weather: Schedule,
    streets: Streets,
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
    pub fn of(
        map: &MapDef,
        data: &GameData,
        collision: &CollisionWorld,
        area: Option<&Area>,
    ) -> Self {
        let people = data.people.get(map.id);
        // An area without anybody needs no streets.
        let people = people.filter(|people| {
            let mut persons = people.persons.iter();
            area.is_none_or(|area| persons.any(|p| area.is_home(residence(people, p))))
        });
        let window = area.map_or((map.min, map.max), Area::window);
        Self {
            persons: Vec::new(),
            weather: Schedule::of(&map.scene.look.weather),
            streets: Streets::of(map, people, collision, window),
        }
    }

    pub fn person(&self, id: EntityId) -> Option<&Townsperson> {
        self.persons.iter().find(|p| p.entity == Some(id))
    }

    /// Who and where somebody in the world is.
    pub fn whereabouts(&self, id: EntityId) -> Option<(PersonId, [f32; 2])> {
        self.person(id).map(|p| (p.id, p.position))
    }

    /// Everybody in the world: who, where, which way and what they do.
    pub fn shown(&self) -> impl Iterator<Item = (EntityId, [f32; 2], f32, ActivityId)> + '_ {
        let persons = self.persons.iter();
        persons.filter_map(|p| Some((p.entity?, p.position, p.yaw, p.doing)))
    }

    pub fn entity_of(&self, person: PersonId) -> Option<EntityId> {
        self.persons.iter().find(|p| p.id == person)?.entity
    }

    /// Whether they were kept so long that they do not listen to anybody until
    /// they are where they have to go.
    pub fn is_in_a_hurry(&self, id: EntityId) -> bool {
        self.person(id).is_some_and(|p| p.overstayed >= OVERSTAY)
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

    /// Where everybody in the world is but one person, and whether they stand.
    fn bodies(&self, except: usize) -> Vec<([f32; 2], bool)> {
        let others = self.persons.iter().enumerate();
        others
            .filter(|(i, p)| *i != except && p.state != State::Indoors)
            .map(|(_, p)| (p.position, p.stands()))
            .collect()
    }

    /// Lets all who walk look out for each other.
    fn look_out(&mut self, people: &People, config: &TownsfolkConfig, collision: &CollisionWorld) {
        let walks = |p: &Townsperson| !matches!(p.state, State::Indoors | State::Standing);
        if !self.persons.iter().any(walks) {
            return;
        }
        let persons = self.persons.iter().zip(&people.persons);
        let mut walkers: Vec<Option<Walker>> = persons
            .enumerate()
            .map(|(index, (one, person))| {
                let speed = one.speed(config, person.kind);
                one.as_walker(speed, one.stops_short(&self.bodies(index)))
            })
            .collect();
        manners::decide(&mut walkers, |p| is_dry_ground(people, collision, p));
        let plans: Vec<Option<Plan>> = walkers.iter().map(|w| w.as_ref().map(|w| w.plan)).collect();
        for (one, plan) in self.persons.iter_mut().zip(plans) {
            one.plan = plan.unwrap_or_default();
        }
    }

    /// One tick of one person. Where they were before; None if they have nothing to do.
    /// `listens_to`: where the one is who speaks to them, `leader`: whom they follow.
    fn move_one(
        &mut self,
        index: usize,
        ways: &Ways,
        moment: &Moment,
        listens_to: Option<[f32; 2]>,
        leader: Option<[f32; 2]>,
    ) -> Option<([f32; 2], f32)> {
        let looks = moment
            .tick
            .wrapping_add(index as u32)
            .is_multiple_of(LOOK_INTERVAL);
        let one = self.persons.get_mut(index)?;
        if let Some(speaker) = listens_to.filter(|_| one.state != State::Indoors) {
            let before = (one.position, one.yaw);
            one.attend(ways, moment, speaker);
            return Some(before);
        }
        if one.attends {
            let before = (one.position, one.yaw);
            one.stop_attending(ways);
            return Some(before);
        }
        if !looks && matches!(one.state, State::Indoors | State::Standing) {
            return None;
        }
        let (taken, bodies) = (self.taken(index), self.bodies(index));
        let one = self.persons.get_mut(index)?;
        let before = (one.position, one.yaw);
        if looks {
            one.look(ways, moment, &taken, &bodies);
        }
        if let Some(leader) = leader {
            one.lead(ways, moment, leader);
        }
        one.walk(ways, moment, &taken, &bodies);
        Some(before)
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
    pub(super) fn world_time(&self) -> f64 {
        self.world_time_at_tick_zero + f64::from(self.tick) * f64::from(TICK_DT)
    }

    fn moment(&self) -> Moment {
        let day_minutes = self.data.game.world.day_minutes;
        self.townsfolk
            .moment(self.tick, self.world_time(), day_minutes)
    }

    /// The hour that clocks show and what the sky does, for the stories.
    pub(super) fn hour_and_weather(&self) -> (u8, story::Weather) {
        use story::Weather;
        let time = self.world_time();
        let hour = worldclock::hour(time, self.data.game.world.day_minutes);
        let weather = match self.townsfolk.weather.overhead(time) {
            Sky::Clear => Weather::Clear,
            Sky::Fair => Weather::Fair,
            Sky::Overcast => Weather::Overcast,
            Sky::Mist => Weather::Mist,
            Sky::Rain => Weather::Rain,
            Sky::HeavyRain => Weather::HeavyRain,
            Sky::Thunderstorm => Weather::Storm,
        };
        // 0 to 23: there is no `TryFrom` for floating point numbers.
        (hour.clamp(0.0, 23.0) as u8, weather)
    }

    /// Puts everybody where the hour and the weather say.
    pub(super) fn settle_townsfolk(&mut self) {
        let data = self.data.clone();
        let Some(people) = data.people.get(self.def.id) else {
            return;
        };
        let moment = self.moment();
        for (index, person) in people.persons.iter().enumerate() {
            let mut settled = self.settled(index, people, person, &moment);
            let area = self.area.as_ref();
            if area.is_some_and(|area| !area.is_home(residence(people, person))) {
                settled.elsewhere = true;
                (settled.state, settled.place) = (State::Indoors, None);
            }
            self.townsfolk.persons.push(settled);
            self.show_or_hide(index, [0.0; 2]);
        }
    }

    /// Somebody where the hour and the weather say.
    fn settled(
        &self,
        index: usize,
        people: &People,
        person: &Person,
        moment: &Moment,
    ) -> Townsperson {
        let ways = Ways {
            people,
            person,
            config: &self.data.game.townsfolk,
            collision: &self.collision,
        };
        Townsperson::settled(&ways, moment, &self.townsfolk.taken(index))
    }

    pub(super) fn move_townsfolk(&mut self) {
        if self.townsfolk.persons.is_empty() {
            return;
        }
        let data = self.data.clone();
        let Some(people) = data.people.get(self.def.id) else {
            return;
        };
        let moment = self.moment();
        if self.tick.is_multiple_of(DECIDE_INTERVAL) {
            let config = &data.game.townsfolk;
            self.townsfolk.look_out(people, config, &self.collision);
        }
        let listeners = self.listeners();
        for (index, person) in people.persons.iter().enumerate() {
            if self
                .townsfolk
                .persons
                .get(index)
                .is_none_or(|p| p.elsewhere)
            {
                if self.is_missing(index) {
                    let back = self.settled(index, people, person, &moment);
                    if let Some(one) = self.townsfolk.persons.get_mut(index) {
                        *one = back;
                    }
                    self.show_or_hide(index, [0.0; 2]);
                }
                continue;
            }
            let ways = Ways {
                people,
                person,
                config: &data.game.townsfolk,
                collision: &self.collision,
            };
            let entity = self.townsfolk.persons.get(index).and_then(|p| p.entity);
            let speaker = entity.and_then(|id| listeners.get(&id).copied());
            let follows = self.townsfolk.persons.get(index).and_then(|p| p.follows);
            let leader = follows.and_then(|follow| self.players.get(&follow.leader));
            let leader = leader.map(|player| player.character.position);
            let leader = leader.map(|at| [at.x, at.z]);
            let moved = self
                .townsfolk
                .move_one(index, &ways, &moment, speaker, leader);
            let Some((from, from_yaw)) = moved else {
                continue;
            };
            let Some(one) = self.townsfolk.persons.get(index) else {
                return;
            };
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
                    let doing = one.doing;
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
            elsewhere: false,
            away_until: u32::MAX,
            hop: 0,
            id: ways.person.id,
            position: [0.0; 2],
            yaw: 0.0,
            doing: ways.config.indoors,
            doing_changed: false,
            state: State::Indoors,
            spot: Stay::Home,
            to: Stay::Home,
            line: Vec::new(),
            track: Track::default(),
            plan: Plan::default(),
            pace: 1.0,
            held_up: 0,
            mood: Mood::Patient,
            place: None,
            target: Stay::Home,
            target_doing: ways.config.indoors,
            indoors: ways.config.indoors,
            round: None,
            pause_until: 0,
            follows: None,
            attends: false,
            overstayed: 0,
        };
        // In the middle of a round they are where the day has them.
        if let Some(round) = ways.person.round_at(moment.hour) {
            let now = ways.person.at(moment.hour);
            let at = now.and_then(|e| round.iter().position(|s| *s == e.spot));
            one.round = Some(at.unwrap_or(0));
        }
        (one.target, one.target_doing) = one.wanted(ways, moment);
        one.spot = one.target;
        one.position = ways.step(one.spot).unwrap_or_default();
        if one.is_going_inside() {
            one.go_inside(ways, moment);
        } else {
            one.settle(ways, taken);
            one.position = one.place.unwrap_or(one.position);
            one.arrive(ways, moment);
        }
        one
    }

    fn as_walker(&self, speed: f32, stops_short: bool) -> Option<Walker<'_>> {
        if self.state == State::Indoors {
            return None;
        }
        Some(Walker {
            position: self.position,
            line: &self.line,
            track: self.track,
            speed: if self.stands() { 0.0 } else { speed },
            leaves: self.goes_to_a_door(),
            stops_at: if stops_short { NEAR_ENOUGH } else { 0.0 },
            mood: self.mood,
            plan: self.plan,
        })
    }

    fn stands(&self) -> bool {
        self.attends || self.state == State::Standing || self.follows.is_some_and(|f| f.waits)
    }

    /// Stands still and faces whoever speaks to them, for one tick.
    fn attend(&mut self, ways: &Ways, moment: &Moment, speaker: [f32; 2]) {
        self.attends = true;
        self.set_doing(ways.config.talking);
        // They get going again slowly.
        (self.pace, self.plan) = (0.0, Plan::default());
        let [x, z] = [speaker[0] - self.position[0], speaker[1] - self.position[1]];
        if x * x + z * z > 1e-4 {
            self.yaw = x.atan2(z);
        }
        // Whoever follows somebody has all the time that these want.
        if self.follows.is_none() && self.has_to_go(ways, moment) {
            self.overstayed = self.overstayed.saturating_add(1);
        }
    }

    /// Whether they would be on the way now.
    fn has_to_go(&mut self, ways: &Ways, moment: &Moment) -> bool {
        // Only asks: their round goes on when they do.
        let round = self.round;
        let (spot, doing) = self.wanted(ways, moment);
        self.round = round;
        let inside = spot == Stay::Home || doing == self.indoors;
        self.state != State::Standing || spot != self.spot || inside
    }

    /// Nobody speaks to them any more: back to what they did.
    fn stop_attending(&mut self, ways: &Ways) {
        self.attends = false;
        if self.state != State::Standing {
            self.set_doing(ways.config.walking);
            return;
        }
        if let Some(spot) = ways.spot(self.spot) {
            self.yaw = spot.yaw_degrees.to_radians();
        }
        self.set_doing(self.target_doing);
    }

    /// Sets out along a line that begins where they are.
    fn set_out(&mut self, line: Vec<[f32; 2]>) {
        self.track = Track::start(&line);
        self.line = line;
    }

    pub fn describe(&self) -> EntityKind {
        EntityKind::Townsperson {
            person: self.id,
            doing: self.doing,
        }
    }

    fn set_doing(&mut self, doing: ActivityId) {
        if self.doing != doing {
            self.doing = doing;
            self.doing_changed = true;
        }
    }

    /// The spot where they should be, and what they do there.
    fn wanted(&mut self, ways: &Ways, moment: &Moment) -> (Stay, ActivityId) {
        let person = ways.person;
        let night_storm = person.storm_at_night.filter(|_| moment.storm_at_night);
        let rain = person.rain.filter(|_| moment.raining);
        let shelter = night_storm.or(rain);
        let (spot, doing) = self.planned(ways, moment, shelter.is_none());
        match shelter {
            // Whoever is indoors or under a roof anyway has no reason to go out.
            Some(shelter) if doing != self.indoors && !ways.is_dry(spot) => {
                (shelter, ways.usual(shelter))
            }
            _ => (spot, doing),
        }
    }

    /// The same whatever the weather. `goes_round`: may go on to the next spot of the
    /// round after the pause.
    fn planned(&mut self, ways: &Ways, moment: &Moment, goes_round: bool) -> (Stay, ActivityId) {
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
            if let Some(spot) = round.get(*at).copied() {
                let entry = person.day.iter().find(|e| e.spot == spot);
                let doing = entry.map_or_else(|| ways.usual(spot), |e| e.doing);
                return (spot, doing);
            }
        }
        match person.at(moment.hour) {
            Some(entry) => (entry.spot, entry.doing),
            None => (self.target, self.target_doing),
        }
    }

    /// Looks at the clock and the sky, and changes plans if need be.
    fn look(
        &mut self,
        ways: &Ways,
        moment: &Moment,
        taken: &[[f32; 2]],
        bodies: &[([f32; 2], bool)],
    ) {
        let (target, doing) = self.wanted(ways, moment);
        self.target_doing = doing;
        let changed = self.target != target;
        self.target = target;
        let there = self.spot == self.target;
        let inside = self.is_going_inside();
        match self.state {
            State::Standing if there && !inside => {
                self.overstayed = 0;
                self.set_doing(self.target_doing);
            }
            State::Standing | State::Settling if !there || inside => {
                self.place = None;
                self.state = State::Rising;
                self.set_doing(ways.config.walking);
                let step = ways.step(self.spot).unwrap_or(self.position);
                self.set_out(ways.past(self.position, step, there, taken));
            }
            State::Rising if there && !inside => self.settle(ways, taken),
            State::Indoors if !there || !inside => {
                // Out of the door only once nobody passes it.
                let blocked = |(at, stands): &([f32; 2], bool)| {
                    !stands && distance(*at, self.position) < manners::GAP
                };
                if bodies.iter().any(blocked) {
                    return;
                }
                self.set_doing(ways.config.walking);
                self.go_on(ways, moment, taken);
            }
            State::Walking if changed => self.reconsider(ways),
            _ => {}
        }
    }

    /// Between two spots with a new target: on or back, whichever is shorter from here.
    fn reconsider(&mut self, ways: &Ways) {
        let whole: f32 = self
            .line
            .windows(2)
            .map(|w| distance(w[0], w[1]))
            .sum::<f32>();
        let on = self.track.rest(&self.line, whole);
        let back = whole - on;
        let distances = ways.person.distances_to(self.target);
        let rest = |spot: Stay| distances.get(&spot).copied().unwrap_or(f32::INFINITY);
        if back + rest(self.spot) < on + rest(self.to) {
            self.track = self.track.reversed(self.line.len());
            self.line.reverse();
            std::mem::swap(&mut self.spot, &mut self.to);
            self.plan.aside = -self.plan.aside;
            // They may have set out from beside the step.
            let step = ways.step(self.to);
            self.line
                .extend(step.filter(|step| self.line.last() != Some(step)));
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
        } else if let Some((to, line)) = ways.person.first_way(self.spot, self.target) {
            self.to = to;
            let line = self.rejoining(ways, line, taken);
            self.set_out(line);
            self.state = State::Walking;
        } else if self.spot != Stay::Home {
            // Cannot happen with a file that `gamedata` accepts. They stay.
            self.settle(ways, taken);
        }
    }

    /// The way along a line for whoever stands near its first point.
    fn rejoining(&self, ways: &Ways, mut line: Vec<[f32; 2]>, taken: &[[f32; 2]]) -> Vec<[f32; 2]> {
        let Some(first) = line.first().copied() else {
            return line;
        };
        if distance(self.position, first) < 1e-4 {
            return line;
        }
        // Not back to where somebody else is, if there is room to go on.
        let ground = |p: [f32; 2]| ways.collision.ground_at(p);
        let joins = REJOIN.into_iter().filter_map(|metres| {
            let mut track = Track::start(&line);
            track.go(&line, metres, 0.0, 0.0);
            let (from, to) = (self.position, track.on_line);
            let clear = taken.iter().all(|them| {
                let least = manners::GAP.min(distance(from, *them) - 0.01);
                track::from_leg(*them, from, to) >= least
            });
            let free = ways
                .collision
                .is_path_free(ground(from), ground(to), BODY_RADIUS);
            free.then_some((clear, track))
        });
        // The first that is clear of others, or else the first.
        let joins: Vec<(bool, Track)> = joins.collect();
        let clear = joins.iter().find(|(clear, _)| *clear);
        if let Some((_, track)) = clear.or(joins.first()) {
            line.drain(..track.next);
            line.insert(0, track.on_line);
        }
        line.insert(0, self.position);
        line
    }

    /// Whether they will not be seen at the target.
    fn is_going_inside(&self) -> bool {
        self.target == Stay::Home || self.target_doing == self.indoors
    }

    /// Through the door, at the step of `spot`. Takes no place from anybody.
    fn go_inside(&mut self, ways: &Ways, moment: &Moment) {
        self.state = State::Indoors;
        self.overstayed = 0;
        self.line.clear();
        self.place = None;
        self.pause(ways, moment);
    }

    /// Those on a round stay at a spot for a while.
    fn pause(&mut self, ways: &Ways, moment: &Moment) {
        let [min, max] = ways.config.pause_secs(ways.person.kind);
        // By chance, but the same whenever the same happens.
        // The letters of the keys are only a seed here: the days stay as they were tested.
        let spot = ways.people.stay_label(self.spot);
        let letters = ways.person.key.bytes().chain(spot.bytes());
        let seed = letters.fold(moment.tick, |all, byte| {
            (all ^ u32::from(byte)).wrapping_mul(0x0100_0193)
        });
        let mut chance = fastrand::Rng::with_seed(u64::from(seed));
        let pause = chance.u32(min..=max.max(min)).saturating_mul(TICK_HZ);
        self.pause_until = moment.tick.saturating_add(pause);
    }

    fn settle(&mut self, ways: &Ways, taken: &[[f32; 2]]) {
        self.place = ways.free_place(self.spot, taken);
        self.state = State::Settling;
        let place = self.place.unwrap_or(self.position);
        self.set_out(ways.past(self.position, place, true, taken));
    }

    /// Now at the own place.
    fn arrive(&mut self, ways: &Ways, moment: &Moment) {
        self.state = State::Standing;
        self.overstayed = 0;
        if let Some(spot) = ways.spot(self.spot) {
            self.yaw = spot.yaw_degrees.to_radians();
        }
        self.pause(ways, moment);
        self.set_doing(self.target_doing);
    }

    /// Moves for one tick.
    fn walk(
        &mut self,
        ways: &Ways,
        moment: &Moment,
        taken: &[[f32; 2]],
        bodies: &[([f32; 2], bool)],
    ) {
        if matches!(self.state, State::Indoors | State::Standing) {
            return;
        }
        let ease = EASE * TICK_DT;
        self.pace += (self.plan.pace - self.pace).clamp(-ease, ease);
        let from = self.position;
        let whole = self.speed(ways.config, ways.person.kind) * TICK_DT;
        let mut left = whole * self.pace;
        // More ends of lines than anybody can pass in one tick; the rest waits for the next.
        for _ in 0..8 {
            if matches!(self.state, State::Indoors | State::Standing) {
                break;
            }
            let went = self.go(ways, left, bodies);
            left -= went.unwrap_or(left);
            if self.state == State::Following || !self.is_at_end(bodies) {
                break;
            }
            match self.state {
                State::Walking | State::Returning => {
                    self.spot = self.to;
                    self.go_on(ways, moment, taken);
                }
                State::Rising => self.go_on(ways, moment, taken),
                State::Settling => self.arrive(ways, moment),
                State::Following | State::Indoors | State::Standing => {}
            }
        }
        if matches!(self.state, State::Indoors | State::Standing) {
            (self.pace, self.held_up, self.plan) = (1.0, 0, Plan::default());
        } else if distance(from, self.position) < whole * HELD_UP {
            self.held_up += 1;
        } else {
            self.held_up = self.held_up.saturating_sub(1);
        }
        self.mood = self.mood.after(self.held_up as f32 * TICK_DT);
    }

    /// Whether they are at the end of their line, or as near as others let them.
    fn is_at_end(&self, bodies: &[([f32; 2], bool)]) -> bool {
        let end = self.line.last().copied().unwrap_or(self.position);
        self.track.is_at_end(&self.line)
            || distance(self.position, end) < NEAR_ENOUGH && self.stops_short(bodies)
    }

    /// Whether their line ends in a door where they vanish.
    fn goes_to_a_door(&self) -> bool {
        let last = match self.state {
            State::Walking | State::Returning => self.to == self.target,
            State::Rising => self.spot == self.target,
            _ => false,
        };
        last && self.is_going_inside()
    }

    /// Whether somebody is at the end of their line and near it will do: to their own place
    /// and to a door they go all the way.
    fn stops_short(&self, bodies: &[([f32; 2], bool)]) -> bool {
        let passes = matches!(
            self.state,
            State::Walking | State::Rising | State::Returning
        );
        let Some(end) = self
            .line
            .last()
            .filter(|_| passes && !self.goes_to_a_door())
        else {
            return false;
        };
        bodies
            .iter()
            .any(|(at, _)| distance(*at, *end) < manners::GAP)
    }

    /// Along the line and to the side as planned, by at most `most` metres and only where
    /// others and the ground let them. How far they went; None if not at all.
    fn go(&mut self, ways: &Ways, most: f32, bodies: &[([f32; 2], bool)]) -> Option<f32> {
        let end = self.line.last().copied().unwrap_or(self.position);
        // As planned; only on; only to the side.
        for (on, side) in [(1.0, 1.0), (1.0, 0.0), (0.0, 1.0)] {
            let mut share = 1.0;
            for _ in 0..4 {
                let mut track = self.track;
                let metres = most * on * share;
                track.go(&self.line, metres, self.plan.aside, TICK_DT * side * share);
                let body = track.body(&self.line);
                let far = distance(self.position, body);
                if far > most + 1e-5 {
                    // Round the outside of a curve, or to the side as well.
                    share *= most / far * 0.99;
                    continue;
                }
                let on_ground = track.aside.abs() < 0.05
                    || track.aside.abs() < self.track.aside.abs()
                    || is_dry_ground(ways.people, ways.collision, body);
                let others = bodies.iter().copied();
                if !on_ground || !manners::may_go(self.position, body, self.mood, end, others) {
                    break;
                }
                if far > 1e-3 {
                    let [x, z] = [body[0] - self.position[0], body[1] - self.position[1]];
                    self.yaw = x.atan2(z);
                }
                (self.track, self.position) = (track, body);
                return Some(far);
            }
        }
        None
    }
}

impl Ways<'_> {
    fn spot(&self, stay: Stay) -> Option<&Spot> {
        self.people.spots.get(stay.spot()?)
    }

    fn step(&self, spot: Stay) -> Option<[f32; 2]> {
        self.people.step(self.person, spot)
    }

    fn is_dry(&self, spot: Stay) -> bool {
        spot == Stay::Home || self.spot(spot).is_some_and(|s| s.roof)
    }

    /// The short way between a step and a place: straight, or around whoever stands there.
    /// `ends`: exactly there, however near others are; else as near as others let them,
    /// since they go on anyway.
    fn past(&self, from: [f32; 2], to: [f32; 2], ends: bool, taken: &[[f32; 2]]) -> Vec<[f32; 2]> {
        let in_the_way = |a: [f32; 2], b: [f32; 2]| {
            taken.iter().find(|them| {
                // Not nearer than one is already, or has to come.
                let at_end = if ends {
                    distance(to, **them)
                } else {
                    f32::INFINITY
                };
                let least = distance(from, **them).min(at_end) - 0.01;
                track::from_leg(**them, a, b) < manners::GAP.min(least)
            })
        };
        let Some(them) = in_the_way(from, to) else {
            return vec![from, to];
        };
        let [x, z] = Track::start(&[from, to]).direction(&[from, to]);
        // On the right, or else on the left.
        let sides = [PASSING, -PASSING].map(|side| [them[0] - z * side, them[1] + x * side]);
        let is_open = |via: &[f32; 2]| {
            let middle = self.collision.ground_at(*via);
            is_dry_ground(self.people, self.collision, *via)
                && in_the_way(from, *via).is_none()
                && (!ends || in_the_way(*via, to).is_none())
                && [from, to].into_iter().all(|end| {
                    let end = self.collision.ground_at(end);
                    self.collision.is_path_free(end, middle, BODY_RADIUS)
                })
        };
        match sides.into_iter().find(is_open) {
            Some(via) => vec![from, via, to],
            None => vec![from, to],
        }
    }

    /// What one does at a spot when the day does not say it.
    fn usual(&self, spot: Stay) -> ActivityId {
        self.spot(spot).map_or(self.config.indoors, |s| s.doing)
    }

    /// One of the places of a spot, or somewhere around its step if all are taken.
    fn free_place(&self, spot: Stay, taken: &[[f32; 2]]) -> Option<[f32; 2]> {
        let spot = self.spot(spot)?;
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

/// The place that decides which area somebody belongs to: their door, or where their day begins.
fn residence(people: &People, person: &Person) -> [f32; 2] {
    let spots = person.day.iter().map(|entry| entry.spot);
    let mut steps = spots.filter_map(|spot| people.step(person, spot));
    let home = person.home.or_else(|| steps.next());
    home.unwrap_or_default()
}

/// Whether one can stand there, and with dry feet.
fn is_dry_ground(people: &People, collision: &CollisionWorld, at: [f32; 2]) -> bool {
    let ground = collision.ground_at(at);
    let sea = collision.terrain().and_then(|t| t.water_level());
    collision.is_free(ground, BODY_RADIUS)
        && sea.is_none_or(|level| ground.y > level)
        && !people.is_in_water(at)
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use super::*;
    use gamedata::ids::SpotId;
    use gamedata::{DayEntry, GameData, Obstacle, PersonKind, Registry, Route};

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
                person: &people.persons[person],
                config: &self.data.game.townsfolk,
                collision: &self.collision,
            }
        }
    }

    impl Ways<'_> {
        /// A spot (or home) by its name in the people file.
        fn named(&self, spot: &str) -> Stay {
            match spot {
                "home" => Stay::Home,
                spot => Stay::Spot(self.people.spots[spot].id),
            }
        }

        fn name(&self, stay: Stay) -> String {
            self.people.stay_label(stay).into_owned()
        }
    }

    impl Town {
        fn doing(&self, one: &Townsperson) -> String {
            self.data.activities.label(one.doing).into_owned()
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
        let target = ways.named(spot);
        one.look(ways, moment, &[], &[]);
        for tick in 0..10_000u16 {
            if one.spot == target && matches!(one.state, State::Standing | State::Indoors) {
                return f32::from(tick) * TICK_DT;
            }
            one.walk(ways, moment, &[], &[]);
        }
        panic!("{} never came to {spot}", ways.person.key);
    }

    #[test]
    fn who_is_interrupted_goes_on_or_back_whichever_is_shorter() {
        let town = Town::new();
        let ways = town.ways("weaver");
        // From the loom to the market, 83 m.
        let start = || {
            let mut one = Townsperson::settled(&ways, &at(9.0, false), &[]);
            assert_eq!((one.spot, one.state), (ways.named("loom"), State::Standing));
            one.look(&ways, &at(10.0, false), &[], &[]);
            one
        };
        let walk = |one: &mut Townsperson, seconds: u32| {
            for _ in 0..seconds * TICK_HZ {
                one.walk(&ways, &at(10.0, false), &[], &[]);
            }
        };
        let mut early = start();
        walk(&mut early, 10);
        let back = arrive_at(&mut early, &ways, &at(16.0, false), "loom");
        assert!((9.0..12.0).contains(&back), "{back} s");
        // Home is 5 m from the loom and 79 m from the market.
        let mut late = start();
        walk(&mut late, 55);
        late.look(&ways, &at(19.0, false), &[], &[]);
        assert_eq!(
            (late.spot, late.to),
            (ways.named("sell_cloth"), ways.named("loom"))
        );
        // The market again, before having turned round completely.
        let on = arrive_at(&mut late, &ways, &at(10.0, true), "sell_cloth");
        assert!((5.0..12.0).contains(&on), "{on} s");
    }

    #[test]
    fn from_everywhere_there_is_a_way_to_everywhere() {
        let town = Town::new();
        for person in &town.data.people["town"].persons {
            let mut spots: Vec<Stay> = person.day.iter().map(|e| e.spot).collect();
            spots.extend(
                person
                    .round
                    .iter()
                    .chain(&person.rain)
                    .chain(&person.storm_at_night),
            );
            for from in spots.iter().copied() {
                for to in spots.iter().copied() {
                    let mut at = from;
                    let mut hops = 0;
                    while at != to {
                        let (next, line) = person.first_way(at, to).unwrap();
                        assert!(!line.is_empty());
                        at = next;
                        hops += 1;
                        assert!(hops < 20, "{}: {from:?} to {to:?}", person.key);
                    }
                }
            }
        }
    }

    #[test]
    fn there_is_room_for_everybody_at_every_spot() {
        let town = Town::new();
        let ways = town.ways("smith");
        for spot in &ways.people.spots {
            let key = &spot.key;
            let mut taken: Vec<[f32; 2]> = Vec::new();
            for _ in 0..6 {
                let place = ways.free_place(Stay::Spot(spot.id), &taken).unwrap();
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
        assert_eq!(one.spot, ways.named("crane_quay"));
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
            &[],
        );
        assert_eq!(one.state, State::Standing);
        arrive_at(&mut one, &ways, &later, "warehouse_door");
        arrive_at(&mut one, &ways, &at(13.5, true), "hall_east");
        assert_eq!(town.doing(&one), "chat");
        arrive_at(&mut one, &ways, &at(13.6, false), "warehouse_door");
        assert_eq!(town.doing(&one), "carry");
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
            let ways = town.ways(who);
            ways.name(Townsperson::settled(&ways, &moment, &[]).spot)
        };
        assert_eq!(spot("fisher", 17.0, false, false), "pier_end");
        assert_eq!(spot("fisher", 17.0, true, false), "boathouse");
        assert_eq!(spot("fisher", 20.0, true, true), "home");
        assert_eq!(spot("watchman", 20.0, true, true), "gate_arch");
        assert_eq!(spot("mouser", 20.0, true, true), "mouser_rain");
        // Asleep, or the watchman by day: at home they stay there.
        assert_eq!(spot("smith", 3.0, true, false), "home");
        assert_eq!(spot("watchman", 10.0, true, false), "home");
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
        let step = ways.step(ways.named("tavern_inside")).unwrap();
        // At the start of the core, and in the rain as well.
        for raining in [false, true] {
            let one = Townsperson::settled(&ways, &at(15.0, raining), &[]);
            assert_eq!(one.state, State::Indoors);
            assert_eq!(
                (one.spot, one.position),
                (ways.named("tavern_inside"), step)
            );
            assert_eq!(one.place, None);
        }
        // Another activity at the same spot brings them out, and "inside" in again.
        let mut people = town.data.people["town"].clone();
        let person = people.persons.by_key_mut("innkeeper").unwrap();
        person.day[3].spot = ways.named("tavern_inside");
        let person = person.clone();
        let ways = Ways {
            people: &people,
            person: &person,
            ..ways
        };
        let mut one = Townsperson::settled(&ways, &at(15.0, false), &[]);
        one.look(&ways, &at(18.0, false), &[], &[]);
        assert_eq!(
            (one.state, one.doing),
            (State::Settling, ways.config.walking)
        );
        while one.state != State::Standing {
            one.walk(&ways, &at(18.0, false), &[], &[]);
        }
        assert_eq!(town.doing(&one), "serve");
        one.look(&ways, &at(15.0, false), &[], &[]);
        assert_eq!((one.state, one.place), (State::Rising, None));
        while one.state == State::Rising {
            one.walk(&ways, &at(15.0, false), &[], &[]);
        }
        assert_eq!((one.state, one.position), (State::Indoors, step));
    }

    #[test]
    fn distances_are_those_of_the_ways() {
        let town = Town::new();
        let ways = town.ways("smith");
        let (smith, anvil) = (ways.person, ways.named("anvil"));
        let distances: HashMap<Stay, f32> = smith.distances_to(anvil);
        assert_eq!(distances[&anvil], 0.0);
        let way = smith.way(Stay::Home, anvil).unwrap();
        let length: f32 = way.windows(2).map(|w| distance(w[0], w[1])).sum();
        assert!(length > 5.0 && (distances[&Stay::Home] - length).abs() < 0.1);
        assert_eq!(distances.len(), 6);
    }

    /// Some people between two places, 20 m apart in the open, and what is built there.
    struct Street {
        people: People,
        config: TownsfolkConfig,
        collision: CollisionWorld,
        folk: Townsfolk,
        tick: u32,
    }

    const WEST: [f32; 2] = [-10.0, 0.0];
    const EAST: [f32; 2] = [10.0, 0.0];

    impl Street {
        /// `persons`: who comes from where on which line. All set out at once.
        fn new(persons: &[(PersonKind, Vec<[f32; 2]>)], boxes: &[([f32; 2], [f32; 2])]) -> Self {
            let town = Town::new();
            let mut map = town.data.maps["town"].clone();
            (map.terrain, map.portal, map.npc) = (None, vec![], vec![]);
            let solid = |(center, half_extents): &([f32; 2], [f32; 2])| Obstacle::Box {
                center: *center,
                half_extents: *half_extents,
                height: 3.0,
                rotation: 0.0,
            };
            map.obstacle = boxes.iter().map(solid).collect();
            let mut people = town.data.people["town"].clone();
            let (spot, person) = (
                people.spots["anvil"].clone(),
                people.persons["smith"].clone(),
            );
            people.spots = Registry::default();
            people.persons = Registry::default();
            for (i, (kind, line)) in (1..).zip(persons) {
                let [from, to] = [SpotId(2 * i), SpotId(2 * i + 1)];
                for (id, at) in [(from, line[0]), (to, line[line.len() - 1])] {
                    let spot = Spot {
                        id,
                        key: format!("spot{id}"),
                        places: vec![at],
                        step: at,
                        ..spot.clone()
                    };
                    people.spots.insert(spot);
                }
                let doing = town.data.activities["stand"].id;
                let [from, to] = [from, to].map(Stay::Spot);
                let entry = |hour: f64, spot: Stay| DayEntry {
                    from: hour,
                    spot,
                    doing,
                };
                people.persons.insert(Person {
                    id: PersonId(i),
                    key: format!("p{i}"),
                    kind: *kind,
                    home: None,
                    rain: None,
                    storm_at_night: None,
                    round: vec![],
                    day: vec![entry(6.0, from), entry(12.0, to)],
                    routes: vec![Route {
                        from,
                        to,
                        line: line.clone(),
                    }],
                    ..person.clone()
                });
            }
            let collision = CollisionWorld::new(&map);
            let mut street = Self {
                folk: Townsfolk::of(&map, &town.data, &collision, None),
                collision,
                config: town.data.game.townsfolk.clone(),
                people,
                tick: 0,
            };
            for person in &street.people.persons {
                let ways = Ways {
                    people: &street.people,
                    person,
                    config: &street.config,
                    collision: &street.collision,
                };
                let one = Townsperson::settled(&ways, &at(7.0, false), &[]);
                street.folk.persons.push(one);
            }
            street
        }

        fn tick(&mut self) {
            self.tick += 1;
            if self.tick.is_multiple_of(DECIDE_INTERVAL) {
                self.folk
                    .look_out(&self.people, &self.config, &self.collision);
            }
            let moment = Moment {
                tick: self.tick,
                ..at(12.0, false)
            };
            for (index, person) in self.people.persons.iter().enumerate() {
                let ways = Ways {
                    people: &self.people,
                    person,
                    config: &self.config,
                    collision: &self.collision,
                };
                self.folk.move_one(index, &ways, &moment, None, None);
            }
        }

        /// Until all have arrived: seconds, how close any two came, and where all were
        /// in every tick.
        fn run(&mut self) -> (f32, f32, Vec<Vec<[f32; 2]>>) {
            let (mut least, mut places) = (f32::INFINITY, Vec::new());
            let is_there = |p: &Townsperson| p.state == State::Standing && p.spot == p.target;
            for tick in 1..4000u16 {
                self.tick();
                let persons = &self.folk.persons;
                let now: Vec<[f32; 2]> = persons.iter().map(|p| p.position).collect();
                for (i, a) in now.iter().enumerate() {
                    for b in &now[..i] {
                        least = least.min(distance(*a, *b));
                    }
                }
                places.push(now);
                if tick > 40 && persons.iter().all(is_there) {
                    return (f32::from(tick) * TICK_DT, least, places);
                }
            }
            panic!("not all arrived: {:?}", places.last());
        }
    }

    /// Seconds for 20 m, and until everybody has looked at the clock.
    const ALONE: f32 = 20.0 / 1.3 + 1.0;

    use PersonKind::{Cat, Child, Person as Adult};

    #[test]
    fn who_comes_towards_another_keeps_to_the_right_without_a_jump() {
        let line = vec![WEST, EAST];
        let back = vec![EAST, WEST];
        let mut street = Street::new(&[(Adult, line), (Adult, back)], &[]);
        let (seconds, least, places) = street.run();
        assert!(least > 0.6, "{least}");
        assert!(seconds < ALONE + 0.5, "{seconds} s");
        // Towards +x, +z is on the right.
        let most = |who: usize| places.iter().map(|p| p[who][1]).fold(0.0, f32::max);
        let least = |who: usize| places.iter().map(|p| p[who][1]).fold(0.0, f32::min);
        assert!((0.3..0.4).contains(&most(0)) && (-0.4..-0.3).contains(&least(1)));
        assert!(least(0) > -0.01 && most(1) < 0.01);
        for two in places.windows(2) {
            for (a, b) in two[0].iter().zip(&two[1]) {
                assert!((b[1] - a[1]).abs() <= track::SIDEWAYS * TICK_DT + 1e-4);
                assert!(distance(*a, *b) <= 1.3 * TICK_DT + 1e-4);
            }
        }
    }

    #[test]
    fn who_is_faster_overtakes_on_the_left() {
        let slow = vec![[-6.0, 0.0], EAST];
        let mut street = Street::new(&[(Cat, slow), (Child, vec![WEST, [14.0, 0.0]])], &[]);
        let (_, least, places) = street.run();
        assert!(least >= manners::GAP - 1e-3, "{least}");
        let left = places.iter().map(|p| p[1][1]).fold(0.0, f32::min);
        assert!(left < -0.3, "{left}");
    }

    #[test]
    fn who_is_faster_follows_where_there_is_no_room() {
        // An alley one metre wide.
        let walls = [([0.0, 1.5], [9.0, 1.0]), ([0.0, -1.5], [9.0, 1.0])];
        let slow = vec![[-8.5, 0.0], [10.5, 0.0], [12.0, 4.0]];
        let mut street = Street::new(&[(Cat, slow), (Child, vec![WEST, [14.0, 0.0]])], &walls);
        let (seconds, least, places) = street.run();
        assert!(least >= manners::GAP - 1e-3, "{least}");
        assert!(places.iter().all(|p| p[1][0] > 8.0 || p[1][1].abs() < 0.21));
        assert!(seconds < 35.0, "{seconds} s");
    }

    #[test]
    fn crossing_ways_and_crowds_come_to_no_collision() {
        let north = vec![[0.0, -10.0], [0.0, 10.0]];
        let south = vec![[0.4, 10.0], [0.4, -10.0]];
        let east = vec![WEST, EAST];
        let west = vec![[10.0, 0.3], [-10.0, 0.3]];
        let cases = [
            vec![(Adult, east.clone()), (Adult, north.clone())],
            vec![(Adult, north.clone()), (Adult, east.clone())],
            vec![
                (Adult, east),
                (Child, west),
                (Adult, north),
                (Adult, south),
                (Cat, vec![[-7.0, -7.0], [7.0, 7.0]]),
            ],
        ];
        for persons in cases {
            let (seconds, least, _) = Street::new(&persons, &[]).run();
            assert!(least >= manners::GAP - 1e-3, "{least}");
            assert!(seconds < ALONE + 10.0, "{seconds} s");
        }
    }

    #[test]
    fn who_meets_another_before_a_narrow_place_waits() {
        // A gate one metre wide and three long, nearer to one of them.
        let walls = [([3.0, 3.5], [1.5, 3.0]), ([3.0, -3.5], [1.5, 3.0])];
        let persons = [(Adult, vec![WEST, EAST]), (Adult, vec![EAST, WEST])];
        let (seconds, least, _) = Street::new(&persons, &walls).run();
        println!("{seconds} s, {least} m");
        assert!(least >= manners::GAP - 1e-3, "{least}");
        assert!(seconds < ALONE + 10.0, "{seconds} s");
    }

    #[test]
    fn who_stands_in_the_way_is_passed() {
        let still = (Adult, vec![[0.0, 0.0], [0.0, 0.05]]);
        let walks = (Adult, vec![WEST, EAST]);
        let (seconds, least, _) = Street::new(&[still.clone(), walks.clone()], &[]).run();
        assert!(least >= manners::GAP - 1e-3 && seconds < ALONE + 1.0);
        // In an alley with room for one only: in the end, through them.
        let walls = [([0.0, 1.5], [9.0, 1.0]), ([0.0, -1.5], [9.0, 1.0])];
        let (seconds, _, _) = Street::new(&[still, walks], &walls).run();
        assert!(seconds < ALONE + manners::PUSHES + 5.0, "{seconds} s");
    }

    /// The worst there can be: an alley without room, entered from both ends at once.
    #[test]
    fn nobody_is_stuck_for_good() {
        let walls = [([0.0, 1.5], [9.0, 1.0]), ([0.0, -1.5], [9.0, 1.0])];
        let persons = [
            (Adult, vec![WEST, EAST]),
            (Adult, vec![EAST, WEST]),
            (Child, vec![[12.0, 0.0], [-12.0, 0.0]]),
        ];
        let mut street = Street::new(&persons, &walls);
        let (seconds, least, places) = street.run();
        println!("{seconds} s, {least} m");
        assert!(seconds < 60.0, "{seconds} s");
        // The same every time.
        assert_eq!(places, Street::new(&persons, &walls).run().2);
    }
}
