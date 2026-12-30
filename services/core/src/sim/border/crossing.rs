//! How a player gets from the core of one area to that of another.
//!
//! ```text
//!  Draining ─nothing is written─▶ Asking ─moved─▶ Owned ─▶ gone, a copy stays
//!   │ came back, or the             │ └ no answer ─▶ Checking ─ not ours ─▶ dropped
//!   ▼ other core is silent          ▼                   │ ours
//!  as before ◀────────────────── not possible ◀─────────┘
//! ```
//!
//! The character plays on here all the time; only its items and gold are not written meanwhile,
//! which takes no longer than one call to world. Once the database names the other core as the
//! owner, this one can write nothing any more, and the other one gets the character with the
//! next packet. So at any time one core at most can write it, and one at most simulates it.
//! Should this core die before the packet is out, or the line break, the character is entered
//! again from what is stored: nothing it has is lost or there twice, only what it did since its
//! last save.

use std::sync::Arc;
use std::time::{Duration, Instant};

use protocol::{ActionError, EntityId, GameRequest, TradeClosed, TICK_HZ};
use rpc::core::DropReason;
use uuid::Uuid;

use super::travel::{Papers, Traveller};
use super::{Message, Packet, Said};
use crate::area::{HandOverAnswer, HandOverCall, HandOverOutcome};
use crate::persistence::{Job, StayId};
use crate::sim::belongings::Check;
use crate::sim::outbox::{LinkId, Session};
use crate::sim::{Phase, Saving, Sim, Stay};
use crate::store::StoreError;

/// Before it is tried again.
const RETRY_TICKS: u32 = TICK_HZ;
/// How long a character that belongs to another core already waits for the line to it.
const LINE_LIMIT: Duration = Duration::from_secs(5);
/// How long the client of a character that has arrived may take to follow.
const FOLLOW_LIMIT: Duration = Duration::from_secs(5);
/// How long a client may be here before its character.
const EARLY_LIMIT: Duration = Duration::from_secs(2);
/// Bound on what such a client can say.
const MAX_SAID: usize = 256;
/// How long clients are remembered whose gateway may not know yet that they are gone.
const REMEMBER: Duration = Duration::from_secs(30);

pub(in crate::sim) struct Crossing {
    to: u8,
    step: Step,
}

enum Step {
    /// Something is still being written.
    Draining,
    /// World has been asked.
    Asking,
    /// World has not answered; the database is asked who the owner is.
    Checking(Check),
    /// By the other core, which cannot be reached at the moment.
    Owned {
        epoch: i64,
        address: String,
        give_up: Instant,
    },
}

/// A client whose character has not arrived yet.
pub(in crate::sim) struct Early {
    link: LinkId,
    epoch: i64,
    session: Arc<str>,
    until: Instant,
    /// What it has said meanwhile.
    said: Vec<Said>,
}

/// A client whose character has been handed over.
pub(in crate::sim) struct Gone {
    to: u8,
    session: Arc<str>,
    until: Instant,
}

fn millis(duration: Duration) -> u32 {
    u32::try_from(duration.as_millis()).unwrap_or(u32::MAX)
}

impl Sim {
    fn crossing_mut(&mut self, character: Uuid) -> Option<&mut Crossing> {
        match &mut self.stays.get_mut(&character)?.phase {
            Phase::Active { crossing, .. } => crossing.as_mut(),
            _ => None,
        }
    }

    /// Whether a character is about to be handed to another core. Nothing it has is written then.
    pub(in crate::sim) fn is_crossing(&self, character: Uuid) -> bool {
        self.stays.get(&character).is_some_and(|stay| {
            matches!(
                stay.phase,
                Phase::Active {
                    crossing: Some(_),
                    ..
                }
            )
        })
    }

    // --------------------------------------------------------- going over there

    /// Hands over whoever has walked out of this area.
    pub(in crate::sim) fn cross_borders(&mut self, now: Instant) {
        if self.start.area.is_none() {
            return;
        }
        let answers = self.start.hand_overs.as_mut().map(|port| port.answers());
        for answer in answers.into_iter().flatten() {
            self.hand_over_answered(answer, now);
        }
        for map in 0..self.maps.len() {
            for (entity, character, to) in self.maps[map].strays() {
                self.begin_crossing(map, entity, character, to);
            }
        }
        let crossing = self.stays.iter().filter(|(_, stay)| {
            matches!(&stay.phase, Phase::Active { crossing: Some(crossing), .. }
                if matches!(crossing.step, Step::Draining | Step::Owned { .. }))
        });
        let crossing: Vec<Uuid> = crossing.map(|(id, _)| *id).collect();
        for character in crossing {
            self.go_on_crossing(character, now);
        }
        self.gone.retain(|_, gone| now < gone.until);
        self.refuse_late(now);
    }

    fn begin_crossing(&mut self, map: usize, entity: EntityId, character: Uuid, to: u8) {
        let Some(stay) = self.stays.get_mut(&character) else {
            return;
        };
        let Phase::Active {
            transfer: None,
            crossing: crossing @ None,
            leaves_at: None,
            ..
        } = &mut stay.phase
        else {
            return;
        };
        let step = Step::Draining;
        *crossing = Some(Crossing { to, step });
        let state = &mut self.maps[map];
        // Not completed any more, so nothing has to wait for it.
        let closed = [TradeClosed::PartnerLeft, TradeClosed::Cancelled];
        state.leave_deal(entity, closed[0], Some(closed[1]));
        if let Some(player) = state.player_mut(entity) {
            player.crossing = true;
        }
    }

    fn go_on_crossing(&mut self, character: Uuid, now: Instant) {
        let Some(stay) = self.stays.get(&character) else {
            return;
        };
        let Phase::Active {
            map,
            entity,
            crossing: Some(Crossing { to, step }),
            ..
        } = &stay.phase
        else {
            return;
        };
        let (map, entity, to) = (*map, *entity, *to);
        let state = &self.maps[map];
        let border = self.start.border.as_ref();
        let is_alive = border.is_some_and(|border| border.reachable(to))
            && state.area.as_ref().is_some_and(|area| area.is_alive(to));
        if let Step::Owned {
            epoch,
            address,
            give_up,
        } = step
        {
            if is_alive {
                let (epoch, address) = (*epoch, address.clone());
                self.deliver(character, to, epoch, address, now);
            } else if now >= *give_up {
                tracing::warn!(%character, to, "its new core cannot be reached");
                self.discard(character, DropReason::TransferFailed);
            }
            return;
        }
        let Some(player) = state.player(entity) else {
            return;
        };
        let position = player.character.position;
        let area = state.area.as_ref();
        if !is_alive || area.and_then(|area| area.strayed_to(position)) != Some(to) {
            return self.stop_crossing(character, 0);
        }
        // A save that is late would be refused, and the character with it.
        if stay.saving.in_flight || player.character.belongings.running.is_some() {
            return;
        }
        let call = HandOverCall {
            stay: StayId {
                character,
                instance: stay.instance,
            },
            epoch: stay.epoch,
            to_area: to,
            x: position.x,
            z: position.z,
        };
        let Some(port) = &mut self.start.hand_overs else {
            return self.stop_crossing(character, RETRY_TICKS);
        };
        port.ask(call);
        if let Some(crossing) = self.crossing_mut(character) {
            crossing.step = Step::Asking;
        }
    }

    /// The character stays, for the moment.
    fn stop_crossing(&mut self, character: Uuid, wait: u32) {
        let tick = self.tick;
        let Some(stay) = self.stays.get_mut(&character) else {
            return;
        };
        let Phase::Active {
            map,
            entity,
            crossing,
            ..
        } = &mut stay.phase
        else {
            return;
        };
        *crossing = None;
        if let Some(player) = self.maps[*map].player_mut(*entity) {
            player.crossing = false;
            player.stays_until = tick.saturating_add(wait);
        }
        self.run(character);
    }

    fn hand_over_answered(&mut self, answer: HandOverAnswer, now: Instant) {
        let HandOverCall { stay, .. } = answer.call;
        let character = stay.character;
        if !self.is_current(stay) {
            return;
        }
        let Some(crossing) = self.crossing_mut(character) else {
            return;
        };
        if !matches!(crossing.step, Step::Asking) {
            return;
        }
        match answer.outcome {
            HandOverOutcome::Moved {
                epoch,
                core_grpc_addr: address,
            } => {
                crossing.step = Step::Owned {
                    epoch,
                    address,
                    give_up: now + LINE_LIMIT,
                };
                // At once, if the line is there.
                self.go_on_crossing(character, now);
            }
            HandOverOutcome::StillOwner => self.stop_crossing(character, RETRY_TICKS),
            HandOverOutcome::NotOwner => self.discard(character, DropReason::NotOwner),
            HandOverOutcome::Unknown => {
                crossing.step = Step::Checking(Check::new(now));
                self.check_crossings(now);
            }
        }
    }

    /// Asks the database about those of whom world has not said who owns them.
    pub(in crate::sim) fn check_crossings(&mut self, now: Instant) {
        let mut jobs = Vec::new();
        for (character, stay) in &mut self.stays {
            let Phase::Active {
                crossing:
                    Some(Crossing {
                        step: Step::Checking(check),
                        ..
                    }),
                ..
            } = &mut stay.phase
            else {
                continue;
            };
            if check.start(now) {
                let id = StayId {
                    character: *character,
                    instance: stay.instance,
                };
                let epoch = stay.epoch;
                jobs.push(Job::Owns { stay: id, epoch });
            }
        }
        for job in jobs {
            self.submit(job);
        }
    }

    /// False if that was not asked for a crossing.
    pub(in crate::sim) fn owner_read_for_crossing(
        &mut self,
        character: Uuid,
        result: &Result<bool, StoreError>,
        now: Instant,
    ) -> bool {
        let Some(Crossing {
            step: Step::Checking(check),
            ..
        }) = self.crossing_mut(character)
        else {
            return false;
        };
        match result {
            Ok(true) => self.stop_crossing(character, RETRY_TICKS),
            Ok(false) => self.discard(character, DropReason::TransferFailed),
            Err(error) => {
                tracing::warn!(%character, %error, "could not read the owner; trying again");
                check.failed(now);
            }
        }
        true
    }

    /// The other core owns it: this one lets go of everything.
    fn deliver(&mut self, character: Uuid, to: u8, epoch: i64, address: String, now: Instant) {
        let Some(stay) = self.stays.get(&character) else {
            return;
        };
        let Phase::Active {
            map,
            entity,
            leaves_at,
            ..
        } = stay.phase
        else {
            return;
        };
        let rest = |at: Instant| millis(at.saturating_duration_since(now));
        let papers = Papers {
            epoch,
            last_save: stay.saving.last,
            save_in: rest(stay.saving.due),
            leaves_in: leaves_at.map(rest),
        };
        let state = &mut self.maps[map];
        let Some((traveller, session)) = state.send_off(entity, to, papers) else {
            return;
        };
        state.post(to, Message::Handover(Box::new(traveller)));
        self.stays.remove(&character);
        if let Some(session) = session {
            session.send_handed_over(character, address, epoch, to);
            let gone = Gone {
                to,
                session: session.id,
                until: now + REMEMBER,
            };
            self.gone.insert(character, gone);
        }
        tracing::debug!(%character, to, epoch, "handed over");
    }

    // ----------------------------------------------------------- coming from there

    /// Takes in what the other cores have sent since the last tick.
    pub(in crate::sim) fn drain_border(&mut self, now: Instant) {
        let Some(border) = &mut self.start.border else {
            return;
        };
        for (from, payload) in border.drain() {
            let packet: Packet = match protocol::decode(&payload) {
                Ok(packet) => packet,
                Err(error) => {
                    tracing::error!(from, %error, "a packet of another core is not readable");
                    continue;
                }
            };
            let Some(map) = self.maps.iter().position(|map| map.area.is_some()) else {
                return;
            };
            for message in self.maps[map].receive(from, packet) {
                self.heed(map, from, message, now);
            }
        }
        for map in &mut self.maps {
            map.check_neighbours();
        }
        for map in 0..self.maps.len() {
            for player in self.maps[map].tired_of_waiting() {
                self.maps[map].pick_up_refused(player, ActionError::InvalidTarget);
            }
        }
    }

    /// Sends the packets of this tick.
    pub(in crate::sim) fn fill_border(&mut self) {
        let Some(border) = &mut self.start.border else {
            return;
        };
        for map in &mut self.maps {
            for (to, packet) in map.packets(|area| border.reachable(area)) {
                match protocol::encode(&packet) {
                    Ok(payload) => border.send(to, payload),
                    Err(error) => tracing::error!(%error, "could not encode a packet"),
                }
            }
        }
    }

    fn heed(&mut self, map: usize, from: u8, message: Message, now: Instant) {
        let state = &mut self.maps[map];
        match message {
            Message::Strike {
                attacker,
                character,
                monster,
                skill,
                damage,
            } => state.take_strike(attacker, character, monster, skill, damage),
            Message::Bite {
                monster,
                attack,
                player,
            } => state.bite(monster, attack, player),
            Message::Reward {
                character,
                monster,
                xp,
                gold,
            } => state.reward(character, monster, xp, gold),
            Message::WantDrop { drop, character } => state.give_drop(from, drop, character),
            Message::NoDrop { drop } => {
                if let Some(player) = state.refused_drop(drop) {
                    state.pick_up_refused(player, ActionError::InvalidTarget);
                }
            }
            Message::Drop(drop) => {
                let id = drop.id;
                if let Some(player) = state.receive_drop(drop) {
                    let owner = state.player(player).map(|p| p.character.id);
                    self.pick_up(map, player, id);
                    if let Some(character) = owner {
                        self.run(character);
                    }
                }
            }
            Message::Speaks { player, talk } => state.hear_from_abroad(from, player, talk),
            Message::WantPerson { player, person } => state.lend_person(from, player, person),
            Message::PersonBusy { player, person } => state.person_is_busy(player, person),
            Message::Person(person) => state.receive_person(*person),
            Message::PersonHere { person } => state.person_is_at(from, person),
            Message::PersonGone { person } => state.person_is_gone(person),
            Message::Offer {
                character,
                offer,
                from,
            } => state.offer_from_abroad(character, offer, from),
            Message::Handover(traveller) => self.take_over(map, *traveller, now),
            Message::Client {
                character,
                session,
                said,
            } => self.said(character, &session, said, now),
        }
    }

    /// A character is ours now.
    fn take_over(&mut self, map: usize, traveller: Traveller, now: Instant) {
        let character = traveller.character;
        if let Some(stay) = self.stays.get(&character) {
            if stay.epoch >= traveller.epoch {
                tracing::warn!(%character, "handed over, but here at a newer epoch");
                return;
            }
            self.discard(character, DropReason::Evicted);
        }
        let (entity, epoch) = (traveller.entity, traveller.epoch);
        let wishes = traveller.wishes.clone();
        let after = |ms: u32| now + Duration::from_millis(ms.into());
        let saving = Saving {
            in_flight: false,
            due: after(traveller.save_in),
            failures: 0,
            last: traveller.last_save,
        };
        let mut session = traveller.session.as_deref().map(Session::expected);
        let mut leaves_at = traveller.leaves_in.map(after);
        let early = self.early.remove(&character);
        let early = early.filter(|e| e.epoch == epoch);
        let mut said = None;
        if let (Some(session), Some(early)) = (&mut session, early) {
            let link = self.links.get(&early.link);
            if let Some(link) = link.filter(|_| session.id == early.session) {
                session.connect(link.clone());
                said = Some((early.session, early.said));
            }
        }
        // Its gateway has to follow.
        let follows = session.as_ref().is_some_and(|s| !s.is_linked());
        let expected = follows.then(|| now + FOLLOW_LIMIT);
        if self.stop_by.is_some() {
            leaves_at = Some(now);
        }
        if !self.maps[map].take_in(traveller, session, map) {
            tracing::error!(%character, "a character that was handed over makes no sense");
            return;
        }
        self.gone.remove(&character);
        self.departed.remove(&character);
        self.last_instance += 1;
        let phase = Phase::Active {
            map,
            entity,
            leaves_at,
            transfer: None,
            crossing: None,
            expected,
        };
        let stay = Stay {
            instance: self.last_instance,
            epoch,
            saving,
            phase,
        };
        self.stays.insert(character, stay);
        tracing::debug!(%character, epoch, "taken over");
        for drop in wishes {
            self.request(character, map, entity, GameRequest::PickUp { drop });
        }
        self.run(character);
        if let Some((session, said)) = said {
            for said in said {
                self.said(character, &session, said, now);
            }
        }
    }

    // --------------------------------------------------------------- its client

    /// The gateway has followed a character, or is ahead of it.
    pub(in crate::sim) fn attach_handed_over(
        &mut self,
        link: LinkId,
        character: Uuid,
        epoch: i64,
        session: Arc<str>,
        now: Instant,
    ) {
        let Some(open) = self.links.get(&link).cloned() else {
            return;
        };
        let Some(stay) = self.stays.get_mut(&character).filter(|s| s.epoch >= epoch) else {
            let until = now + EARLY_LIMIT;
            let early = Early {
                link,
                epoch,
                session,
                until,
                said: Vec::new(),
            };
            self.early.insert(character, early);
            return;
        };
        if let Phase::Active {
            map,
            entity,
            leaves_at,
            expected,
            ..
        } = &mut stay.phase
        {
            let player = self.maps[*map].player_mut(*entity);
            let waiting = player.and_then(|p| p.session.as_mut());
            if let Some(waiting) = waiting.filter(|s| s.id == session && stay.epoch == epoch) {
                waiting.connect(open);
                (*expected, *leaves_at) = (None, None);
                return;
            }
        }
        open.send_dropped(&session, character, DropReason::NotOwner);
    }

    /// Clients whose character has never come, and characters whose client has not.
    fn refuse_late(&mut self, now: Instant) {
        for (character, early) in self.early.extract_if(|_, e| now >= e.until) {
            if let Some(link) = self.links.get(&early.link) {
                link.send_dropped(&early.session, character, DropReason::NotOwner);
            }
        }
        let late = self.stays.iter().filter_map(|(character, stay)| {
            let Phase::Active {
                map,
                entity,
                expected: Some(until),
                ..
            } = stay.phase
            else {
                return None;
            };
            (now >= until).then_some((*character, map, entity))
        });
        let late: Vec<_> = late.collect();
        for (character, map, entity) in late {
            tracing::warn!(%character, "its gateway has not followed");
            self.disconnected(character, map, entity, now);
        }
    }

    /// Something from a client. If its character has been handed over, that core gets it.
    pub(in crate::sim) fn said(
        &mut self,
        character: Uuid,
        session: &str,
        said: Said,
        now: Instant,
    ) {
        if let Some((map, entity)) = self.find_active(character, session) {
            match said {
                Said::Moves(inputs) => self.maps[map].push_inputs(entity, &inputs),
                Said::Game(request) => self.request(character, map, entity, request),
                Said::DebugCores(on) => {
                    if let Some(player) = self.maps[map].player_mut(entity) {
                        player.owners = on.then(Default::default);
                    }
                }
                Said::Gone => self.disconnected(character, map, entity, now),
            }
            return;
        }
        let early = self.early.get_mut(&character);
        if let Some(early) = early.filter(|e| *e.session == *session) {
            if early.said.len() < MAX_SAID {
                early.said.push(said);
            }
            return;
        }
        let gone = self.gone.get(&character);
        if let Some(to) = gone.filter(|g| *g.session == *session).map(|g| g.to) {
            let message = Message::Client {
                character,
                session: session.to_owned(),
                said,
            };
            if let Some(map) = self.maps.iter_mut().find(|map| map.area.is_some()) {
                map.post(to, message);
            }
        }
    }
}
