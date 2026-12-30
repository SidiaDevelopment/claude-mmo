//! Somebody of the town who follows a player for a quest: they leave their day,
//! walk behind the player, and go back to their day afterwards.
//!
//! ```text
//!  their day ─▶ Following ─▶ Returning ─▶ their day, from the step of a spot
//!               arrived, lost, or the
//!               quest went on without them
//! ```
//!
//! Following they walk along a line like on every other way, so they make room
//! for others as usual. The line is where the player went, which is free by
//! that, and is cut short where one can walk straight.

use collision::path::{NavGrid, PathFinder};
use collision::CollisionWorld;
use gamedata::{MapDef, People, TownsfolkConfig};
use protocol::{EntityId, PersonId, Vec3, TICK_HZ};
use serde::{Deserialize, Serialize};
use story::{Escort, Event};

use super::track::distance;
use super::{
    is_dry_ground, Moment, State, Townsfolk, Townsperson, Ways, BODY_RADIUS, DECIDE_INTERVAL,
};
use crate::sim::map::MapState;

/// They begin to follow somebody who is no farther away than this, in metres.
const BEGINS_WITHIN: f32 = 12.0;
/// So near to the player they have to be to have arrived with them.
const BESIDE: f32 = 6.0;
/// Farther apart than this for so long, and they have lost each other.
const APART: f32 = 30.0;
const LOST_AFTER: u32 = 20 * TICK_HZ;
/// How often the two are looked at.
const CHECK_INTERVAL: u32 = 5;

/// They stop this far behind the player, and set out again once there is so much
/// more between them.
const BEHIND: f32 = 2.0;
const SLACK: f32 = 0.8;
/// Metres per second for each metre that is too much.
const HASTE: f32 = 1.6;
/// The player has gone on once they are this far from the end of the line.
const CRUMB: f32 = 0.6;
/// Points of the line that lie behind are forgotten from so many on.
const BEHIND_THEM: usize = 32;
/// Cells to look at for a way; enough for a whole town.
const MAX_VISITED: usize = 32 * 1024;

#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
pub(super) struct Follow {
    pub leader: EntityId,
    /// Stands and waits until the player goes on.
    pub waits: bool,
    /// Ticks that the two have been too far apart.
    apart: u32,
}

/// Where people get to off the ways of their day.
pub(super) struct Streets {
    /// None where nobody lives.
    grid: Option<NavGrid>,
    finder: PathFinder,
}

impl Streets {
    /// `window`: the part of the map that is of interest.
    pub fn of(
        map: &MapDef,
        people: Option<&People>,
        collision: &CollisionWorld,
        (min, max): ([f32; 2], [f32; 2]),
    ) -> Self {
        Self {
            grid: people.map(|_| NavGrid::within(map, collision, BODY_RADIUS, min, max)),
            finder: PathFinder::with_limit(MAX_VISITED),
        }
    }

    /// A line from one place to another with dry feet.
    fn way(
        &mut self,
        people: &People,
        collision: &CollisionWorld,
        from: [f32; 2],
        to: [f32; 2],
    ) -> Option<Vec<[f32; 2]>> {
        if is_open(people, collision, from, to) {
            return Some(vec![from, to]);
        }
        let ground = |at| collision.ground_at(at);
        let dry = |at: Vec3| is_dry_ground(people, collision, [at.x, at.z]);
        let grid = self.grid.as_ref()?;
        let (start, goal) = (ground(from), ground(to));
        let points = self
            .finder
            .find_through(grid, collision, start, goal, |_, next| dry(next))?;
        let points = points.into_iter().map(|p| [p.x, p.z]).chain([to]);
        // Straight on past every corner that is none.
        let mut line = vec![from];
        let (mut last, mut open) = (from, None);
        for point in points {
            if !is_open(people, collision, last, point) {
                last = open.unwrap_or(point);
                line.push(last);
            }
            open = Some(point);
        }
        line.push(to);
        Some(line)
    }
}

/// Whether one can walk straight from one place to another, with dry feet.
fn is_open(people: &People, collision: &CollisionWorld, from: [f32; 2], to: [f32; 2]) -> bool {
    let steps = distance(from, to).ceil().clamp(1.0, 64.0);
    let between = |step: u8| {
        let share = f32::from(step) / steps;
        [0, 1].map(|i| from[i] + (to[i] - from[i]) * share)
    };
    collision.is_path_free(
        collision.ground_at(from),
        collision.ground_at(to),
        BODY_RADIUS,
    ) && (1..steps as u8).all(|step| is_dry_ground(people, collision, between(step)))
}

impl Townsperson {
    /// Metres per second, if nobody is in the way.
    pub(super) fn speed(&self, config: &TownsfolkConfig, usual: gamedata::PersonKind) -> f32 {
        let usual = config.speed(usual);
        match self.follows {
            Some(Follow { waits: true, .. }) => 0.0,
            Some(_) => {
                let fastest = config.follow_speed;
                let most = fastest / HASTE + BEHIND;
                let too_much = self.track.rest(&self.line, most) - BEHIND;
                // Never slower than an evening walk, but for the last step.
                (too_much * HASTE).max(usual * 0.5).min(fastest)
            }
            None => usual,
        }
    }

    fn follow(&mut self, ways: &Ways, leader: EntityId, line: Vec<[f32; 2]>) {
        self.follows = Some(Follow {
            leader,
            waits: false,
            apart: 0,
        });
        self.state = State::Following;
        self.place = None;
        self.overstayed = 0;
        self.set_doing(ways.config.walking);
        self.set_out(line);
    }

    /// The player is there now.
    pub(super) fn lead(&mut self, ways: &Ways, moment: &Moment, to: [f32; 2]) {
        let last = self.line.last().copied();
        if last.is_none_or(|last| distance(last, to) > CRUMB) {
            self.line.push(to);
        }
        if self.track.next > BEHIND_THEM {
            // The direction of the line needs the last few of them.
            let past = self.track.next - 4;
            self.line.drain(..past);
            self.track.next -= past;
        }
        let decides = moment.tick.is_multiple_of(DECIDE_INTERVAL);
        let ahead = self.line.len().saturating_sub(self.track.next);
        if decides && ahead > 1 && is_open(ways.people, ways.collision, self.position, to) {
            self.set_out(vec![self.position, to]);
        }
        let apart = distance(self.position, to);
        if let Some(follow) = &mut self.follows {
            let enough = if follow.waits { BEHIND + SLACK } else { BEHIND };
            follow.waits = apart <= enough;
        }
        if apart <= BEHIND {
            // They may have come to them another way.
            self.set_out(vec![self.position, to]);
            let [x, z] = [to[0] - self.position[0], to[1] - self.position[1]];
            if x.hypot(z) > 0.1 {
                self.yaw = x.atan2(z);
            }
        }
    }

    /// Back to their day: along a line to the step of where they should be now.
    /// Without one they are gone, and appear there.
    fn go_home(&mut self, ways: &Ways, line: Option<Vec<[f32; 2]>>) {
        self.follows = None;
        self.overstayed = 0;
        self.to = self.target;
        self.set_doing(ways.config.walking);
        match line {
            Some(line) => {
                self.state = State::Returning;
                self.set_out(line);
            }
            None => {
                self.state = State::Indoors;
                self.spot = self.target;
                self.position = ways.step(self.spot).unwrap_or(self.position);
                self.line.clear();
            }
        }
    }
}

impl Townsfolk {
    /// Whom somebody in the world follows.
    pub fn leader_of(&self, id: EntityId) -> Option<EntityId> {
        self.person(id)?.follows.map(|follow| follow.leader)
    }

    pub(super) fn leader_of_person(&self, id: PersonId) -> Option<EntityId> {
        let person = self.persons.iter().find(|p| p.id == id)?;
        person.follows.map(|follow| follow.leader)
    }

    pub(super) fn followers_of(&self, leader: EntityId) -> Vec<PersonId> {
        let follows = |p: &&Townsperson| p.follows.is_some_and(|f| f.leader == leader);
        self.persons.iter().filter(follows).map(|p| p.id).collect()
    }
}

impl MapState {
    fn wanted_escorts(&self, id: EntityId) -> Vec<Escort> {
        let quests = self.player(id).map(|p| &p.character.stories.now.quests);
        quests.map_or_else(Vec::new, |quests| quests.escorts(&self.data.stories))
    }

    /// Sends everybody home who follows a player for nothing any more.
    pub(in crate::sim) fn dismiss_followers(&mut self, id: EntityId) {
        let followers = self.townsfolk.followers_of(id);
        if followers.is_empty() {
            return;
        }
        let wanted = self.wanted_escorts(id);
        for person in followers {
            if !wanted.iter().any(|escort| escort.who == person) {
                self.send_home(person);
            }
        }
    }

    /// Lets those follow a player whom its quests need: who is near, and not
    /// with somebody else. Talking to them tries it again.
    pub(in crate::sim) fn begin_escorts(&mut self, id: EntityId, which: impl Fn(&Escort) -> bool) {
        let mut wanted = self.wanted_escorts(id);
        wanted.retain(which);
        for escort in wanted {
            match self.townsfolk.leader_of_person(escort.who) {
                None => {
                    let player = self.player(id);
                    let player = player.filter(|p| p.is_active() && p.session.is_some());
                    let Some(at) = player.map(|p| p.character.position) else {
                        return;
                    };
                    if self.townsfolk.is_here(escort.who) {
                        self.let_follow(id, at, escort.who);
                    } else {
                        self.ask_for_person(id, escort.who);
                    }
                }
                Some(leader) if leader == id => {}
                Some(_) => self.say_busy(id, &escort),
            }
        }
    }

    fn say_busy(&self, id: EntityId, escort: &Escort) {
        let text = self.ask_stories(id, |stories, view, dice| {
            stories
                .get(escort.story)?
                .busy_text(escort.stage, view, dice)
        });
        if let Some(text) = text.flatten().filter(|text| !text.is_empty()) {
            self.notice(id, &text);
        }
    }

    /// The core that has somebody says that they are with somebody else.
    pub(in crate::sim) fn person_is_busy(&mut self, id: EntityId, person: PersonId) {
        for escort in self.wanted_escorts(id) {
            if escort.who == person {
                self.say_busy(id, &escort);
            }
        }
    }

    /// Lets somebody of ours follow a player, if they are near. `at`: where that is; another
    /// core may own it.
    pub(super) fn let_follow(&mut self, id: EntityId, at: Vec3, person: PersonId) -> bool {
        let data = self.data.clone();
        let to = [at.x, at.z];
        let Some(people) = data.people.get(self.def.id) else {
            return false;
        };
        let persons = self.townsfolk.persons.iter_mut().zip(&people.persons);
        let found = persons
            .filter(|(one, _)| one.id == person && one.entity.is_some())
            .find(|(one, _)| distance(one.position, to) <= BEGINS_WITHIN);
        let Some((one, person)) = found else {
            return false;
        };
        let ways = Ways {
            people,
            person,
            config: &data.game.townsfolk,
            collision: &self.collision,
        };
        let from = one.position;
        let line = self
            .townsfolk
            .streets
            .way(people, &self.collision, from, to);
        // Behind a counter there may be no way for the grid: straight on, then.
        one.follow(&ways, id, line.unwrap_or_else(|| vec![from, to]));
        true
    }

    pub(super) fn send_home(&mut self, person: PersonId) {
        if let Some(home) = self.foreign_home_of(person) {
            return self.give_back(person, home);
        }
        let data = self.data.clone();
        let Some(people) = data.people.get(self.def.id) else {
            return;
        };
        let persons = self.townsfolk.persons.iter_mut().zip(&people.persons);
        let found = persons.enumerate().find(|(_, (one, _))| one.id == person);
        let Some((index, (one, person))) = found else {
            return;
        };
        let ways = Ways {
            people,
            person,
            config: &data.game.townsfolk,
            collision: &self.collision,
        };
        let from = one.position;
        let step = ways.step(one.target);
        let line = step.and_then(|to| {
            self.townsfolk
                .streets
                .way(people, &self.collision, from, to)
        });
        one.go_home(&ways, line);
        // One who cannot walk there is gone at once.
        self.show_or_hide(index, from);
    }

    /// The player dies, or leaves the map or the game: whoever follows is lost.
    pub(in crate::sim) fn lose_followers(&mut self, id: EntityId) {
        for person in self.townsfolk.followers_of(id) {
            self.lose(id, person);
        }
    }

    fn lose(&mut self, id: EntityId, person: PersonId) {
        self.send_home(person);
        self.escort_is_lost(id, person);
    }

    /// What becomes of the quests of a player who has lost somebody.
    pub(super) fn escort_is_lost(&mut self, id: EntityId, person: PersonId) {
        let mut wanted = self.wanted_escorts(id);
        wanted.retain(|escort| escort.who == person);
        let data = self.data.clone();
        let Some(player) = self.players.get(&id) else {
            return;
        };
        let quests = &player.character.stories.now.quests;
        let lost = wanted.into_iter();
        let lost = lost.filter_map(|escort| quests.lost(&data.stories, escort));
        let lost: Vec<_> = lost.collect();
        self.begin_all(id, lost);
        self.go_on(id);
    }

    /// Finds those who have arrived with their player, or lost them.
    pub(in crate::sim) fn check_escorts(&mut self) {
        self.report_guests();
        if !self.tick.is_multiple_of(CHECK_INTERVAL) {
            return;
        }
        let persons = self.townsfolk.persons.iter();
        let follows = persons.filter_map(|p| Some((p.id, p.position, p.follows?.leader)));
        let follows: Vec<_> = follows.collect();
        for (person, position, leader) in follows {
            let at = self.player(leader).filter(|p| p.is_active());
            let Some(at) = at.map(|p| p.character.position) else {
                self.lose(leader, person);
                continue;
            };
            let apart = distance(position, [at.x, at.z]);
            if apart <= BESIDE {
                self.arrive_with(leader, person, at);
            }
            let persons = &mut self.townsfolk.persons;
            let follow = persons.iter_mut().find(|p| p.id == person);
            let Some(follow) = follow.and_then(|p| p.follows.as_mut()) else {
                continue;
            };
            follow.apart = match apart > APART {
                true => follow.apart.saturating_add(CHECK_INTERVAL),
                false => 0,
            };
            if follow.apart >= LOST_AFTER {
                self.lose(leader, person);
            }
        }
    }

    fn arrive_with(&mut self, id: EntityId, person: PersonId, at: Vec3) {
        let wanted = self.wanted_escorts(id).into_iter();
        let there = wanted.filter(|e| e.who == person && self.is_at(at, e.to));
        let mut places: Vec<_> = there.map(|escort| escort.to).collect();
        places.sort_unstable();
        places.dedup();
        if places.is_empty() {
            return;
        }
        for to in places {
            self.happened(id, Event::Escorted { who: person, to });
        }
        self.go_on(id);
    }
}
