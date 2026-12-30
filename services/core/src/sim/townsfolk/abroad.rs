//! Somebody of the town on the core of another area.
//!
//! Whoever follows a player is on the core of that player, always: they are handed over together,
//! so everything about an escort happens in one place. When it is over they are given back to the
//! core that they live on, which lets them walk home. That core knows from signs of life that
//! they are still away. Without any it puts them back into their day, and whoever has them then
//! has to let go: so they are never gone for good, and never there twice for long.

use protocol::{ActivityId, EntityId, PersonId, TICK_HZ};
use serde::{Deserialize, Serialize};

use super::{residence, Follow, State, Townsfolk, Townsperson, Ways};
use crate::sim::border::{Message, Shape, Vital};
use crate::sim::grid::GridEntry;
use crate::sim::map::MapState;

/// How often the core that they live on is told that they are away.
const SIGN_OF_LIFE: u32 = TICK_HZ;
/// Nothing was heard of them for so long: they are gone, with the core that had them.
const MISSING: u32 = 5 * TICK_HZ;

/// Somebody on the way to another core. Whoever has this has the only one.
#[derive(Debug, Serialize, Deserialize)]
pub(in crate::sim) struct PersonState {
    pub person: PersonId,
    entity: EntityId,
    hop: u32,
    position: [f32; 2],
    yaw: f32,
    doing: ActivityId,
    pace: f32,
    /// What is left of their way, from where they are.
    line: Vec<[f32; 2]>,
    /// None: they go home.
    follows: Option<Follow>,
}

impl PersonState {
    pub fn leader(&self) -> Option<EntityId> {
        self.follows.map(|follow| follow.leader)
    }

    fn is_finite(&self) -> bool {
        let places = self.line.iter().chain([&self.position]).flatten();
        let numbers = places.chain([&self.yaw, &self.pace]);
        numbers.copied().all(f32::is_finite)
    }
}

impl Townsfolk {
    pub(super) fn index_of(&self, id: PersonId) -> Option<usize> {
        self.persons.iter().position(|p| p.id == id)
    }

    /// Whether this core takes care of them.
    pub(super) fn is_here(&self, id: PersonId) -> bool {
        self.persons.iter().any(|p| p.id == id && !p.elsewhere)
    }

    /// How often somebody in the world was handed to another core.
    pub fn hop_of(&self, id: EntityId) -> u32 {
        self.person(id).map_or(0, |p| p.hop)
    }
}

impl Townsperson {
    /// Another core takes care of them from now on. `back_by`: if they live here, when to stop
    /// waiting for a sign of them.
    fn leave(&mut self, back_by: u32) {
        (self.entity, self.follows, self.place) = (None, None, None);
        (self.state, self.elsewhere) = (State::Indoors, true);
        (self.attends, self.doing_changed) = (false, false);
        self.away_until = back_by;
        self.line.clear();
    }
}

impl MapState {
    fn own_area(&self) -> Option<u8> {
        self.area.as_ref().map(|area| area.index)
    }

    /// The core that somebody lives on. None if there is only one.
    fn home_of(&self, person: PersonId) -> Option<u8> {
        let grid = &self.area.as_ref()?.grid;
        let people = self.data.people.get(self.def.id)?;
        let [x, z] = residence(people, people.persons.get(person)?);
        Some(grid.index_at(x, z))
    }

    /// The core of another area that somebody lives on.
    pub(super) fn foreign_home_of(&self, person: PersonId) -> Option<u8> {
        self.home_of(person)
            .filter(|home| Some(*home) != self.own_area())
    }

    fn waits_until(&self, person: PersonId) -> u32 {
        match self.foreign_home_of(person) {
            Some(_) => u32::MAX,
            None => self.tick.saturating_add(MISSING),
        }
    }

    /// Takes somebody in the world off this core. A copy of them stays.
    fn send_person_off(&mut self, person: PersonId, to: u8) -> Option<PersonState> {
        let back_by = self.waits_until(person);
        let index = self.townsfolk.index_of(person)?;
        let one = self.townsfolk.persons.get_mut(index)?;
        let entity = one.entity?;
        let ahead = one.line.get(one.track.next..).unwrap_or_default();
        let state = PersonState {
            person,
            entity,
            hop: one.hop.saturating_add(1),
            position: one.position,
            yaw: one.yaw,
            doing: one.doing,
            pace: one.pace,
            line: std::iter::once(one.position)
                .chain(ahead.iter().copied())
                .collect(),
            follows: one.follows,
        };
        one.leave(back_by);
        let position = self.collision.ground_at(state.position);
        let vital = Vital::Person {
            doing: state.doing,
            hurried: false,
        };
        let shape = Shape::Person(person);
        self.pass_on(entity, to, state.hop, (position, state.yaw), shape, vital);
        Some(state)
    }

    /// Everybody who follows a player, to go to another core with it.
    pub(in crate::sim) fn send_followers_off(
        &mut self,
        leader: EntityId,
        to: u8,
    ) -> Vec<PersonState> {
        let followers = self.townsfolk.followers_of(leader).into_iter();
        followers
            .filter_map(|person| self.send_person_off(person, to))
            .collect()
    }

    /// Whom a player brings along from another core.
    pub(in crate::sim) fn receive_followers(&mut self, leader: EntityId, all: Vec<PersonState>) {
        for state in all {
            let person = state.person;
            if !self.take_person(state) {
                self.escort_is_lost(leader, person);
            }
        }
    }

    /// Somebody comes from another core: for a player of ours, or to go home.
    pub(in crate::sim) fn receive_person(&mut self, state: PersonState) {
        let person = state.person;
        let leader = state.leader();
        if let Some(leader) = leader.filter(|leader| self.players.contains_key(leader)) {
            self.receive_followers(leader, vec![state]);
            // The quest may have gone on meanwhile.
            return self.dismiss_followers(leader);
        }
        // The player may have been handed over since it asked for them.
        let gone_to = leader.and_then(|leader| self.ghosts.get(&leader));
        if let Some(area) = gone_to.filter(|g| g.is_prey()).map(|g| g.area) {
            return self.post(area, Message::Person(Box::new(state)));
        }
        let state = PersonState {
            follows: None,
            ..state
        };
        match self.foreign_home_of(person) {
            Some(home) => self.post(home, Message::Person(Box::new(state))),
            None => {
                if self.take_person(state) {
                    self.send_home(person);
                }
            }
        }
    }

    /// False if this core has them already, or it makes no sense.
    fn take_person(&mut self, state: PersonState) -> bool {
        let data = self.data.clone();
        let moment = self.moment();
        let people = data.people.get(self.def.id);
        let index = self.townsfolk.index_of(state.person);
        let (Some(people), Some(index)) = (people, index) else {
            return false;
        };
        let one = self.townsfolk.persons.get_mut(index);
        let one = one.filter(|p| p.elsewhere && state.is_finite());
        let (Some(one), Some(person)) = (one, people.persons.get(state.person)) else {
            return false;
        };
        let ways = Ways {
            people,
            person,
            config: &data.game.townsfolk,
            collision: &self.collision,
        };
        (one.elsewhere, one.entity, one.hop) = (false, Some(state.entity), state.hop);
        (one.position, one.yaw, one.pace) = (state.position, state.yaw, state.pace);
        (one.state, one.follows) = (State::Following, state.follows);
        // Whoever saw them here is told what they do, in case it was new.
        (one.doing, one.doing_changed) = (state.doing, true);
        (one.overstayed, one.held_up) = (0, 0);
        one.set_out(state.line);
        (one.target, one.target_doing) = one.wanted(&ways, &moment);
        let entry = GridEntry {
            id: state.entity,
            is_player: false,
            position: self.collision.ground_at(state.position),
            yaw: state.yaw,
            moved_tick: self.tick,
        };
        match self.ghosts.remove(&state.entity) {
            Some(copy) => self.grid.update(copy.position, entry),
            None => self.grid.insert(entry),
        }
        true
    }

    /// Lets the core that somebody lives on have them back. If it is not there they are gone
    /// at once, and it has them when it is.
    pub(super) fn give_back(&mut self, person: PersonId, home: u8) {
        if let Some(index) = self.townsfolk.index_of(person) {
            if let Some(one) = self.townsfolk.persons.get_mut(index) {
                one.follows = None;
            }
        }
        if self.area.as_ref().is_some_and(|area| area.is_alive(home)) {
            if let Some(state) = self.send_person_off(person, home) {
                self.post(home, Message::Person(Box::new(state)));
            }
        } else {
            self.drop_person(person);
        }
    }

    fn drop_person(&mut self, person: PersonId) {
        let Some(index) = self.townsfolk.index_of(person) else {
            return;
        };
        let Some(one) = self.townsfolk.persons.get_mut(index) else {
            return;
        };
        let from = one.position;
        one.state = State::Indoors;
        self.show_or_hide(index, from);
        let back_by = self.waits_until(person);
        if let Some(one) = self.townsfolk.persons.get_mut(index) {
            one.leave(back_by);
        }
    }

    // ------------------------------------------------------- beginning to follow

    /// A quest needs somebody whom another core takes care of.
    pub(super) fn ask_for_person(&mut self, player: EntityId, person: PersonId) {
        let mut ghosts = self.ghosts.values();
        let copy = ghosts.find(|g| g.person() == Some(person));
        if let Some(area) = copy.map(|g| g.area) {
            self.post(area, Message::WantPerson { player, person });
        }
    }

    /// Lets somebody follow a player of another core, and hands them over at once.
    pub(in crate::sim) fn lend_person(&mut self, to: u8, player: EntityId, person: PersonId) {
        let copy = self.ghosts.get(&player);
        let copy = copy.filter(|g| g.is_prey() && g.area == to);
        let Some(at) = copy.map(|g| g.position) else {
            return;
        };
        if !self.townsfolk.is_here(person) || self.townsfolk.leader_of_person(person).is_some() {
            return self.post(to, Message::PersonBusy { player, person });
        }
        if self.let_follow(player, at, person) {
            if let Some(state) = self.send_person_off(person, to) {
                self.post(to, Message::Person(Box::new(state)));
            }
        }
    }

    // ------------------------------------------------------------ signs of life

    /// Tells the cores that people live on who of theirs is here.
    pub(super) fn report_guests(&mut self) {
        if self.area.is_none() || !self.tick.is_multiple_of(SIGN_OF_LIFE) {
            return;
        }
        let here = self.townsfolk.persons.iter();
        let here = here.filter(|p| !p.elsewhere && p.entity.is_some());
        let here: Vec<PersonId> = here.map(|p| p.id).collect();
        for person in here {
            if let Some(home) = self.foreign_home_of(person) {
                self.post(home, Message::PersonHere { person });
            }
        }
    }

    /// Another core says that it has somebody who lives here.
    pub(in crate::sim) fn person_is_at(&mut self, area: u8, person: PersonId) {
        let until = self.tick.saturating_add(MISSING);
        let index = self.townsfolk.index_of(person);
        let one = index.and_then(|index| self.townsfolk.persons.get_mut(index));
        match one {
            Some(one) if one.elsewhere => one.away_until = until,
            // They were given up, and are here again.
            _ => self.post(area, Message::PersonGone { person }),
        }
    }

    /// The core that somebody lives on has them again.
    pub(in crate::sim) fn person_is_gone(&mut self, person: PersonId) {
        if !self.townsfolk.is_here(person) || self.foreign_home_of(person).is_none() {
            return;
        }
        let leader = self.townsfolk.leader_of_person(person);
        self.drop_person(person);
        if let Some(leader) = leader {
            self.escort_is_lost(leader, person);
        }
    }

    /// Whether somebody who lives here was away for too long without a sign.
    pub(super) fn is_missing(&self, index: usize) -> bool {
        let one = self.townsfolk.persons.get(index);
        one.is_some_and(|one| one.elsewhere && self.tick >= one.away_until)
    }
}
