//! Conversations with NPCs and townspeople: who may speak to whom, what ends
//! it, and what the client is told. What is said comes from
//! [`super::stories`].
//!
//! A conversation is where the player is, and goes to another core with it. If another core owns
//! the one spoken to, it is told who speaks to them, so that they stop and listen.

use std::collections::HashMap;

use collision::distance;
use protocol::{
    EntityId, GameEvent, TalkSpeaker, Vec3, MAX_TALK_OPTIONS, TALK_BREAK_RANGE, TALK_RANGE, TICK_HZ,
};
use serde::{Deserialize, Serialize};
use story::{Entry, Event, Happened, Run, Speaker, Talk, Waits, Who};

use super::border::Message;
use super::map::MapState;
use super::stories::cut;
use super::wire;

/// A conversation ends after so long without an answer of the player.
const PATIENCE: u32 = 60 * TICK_HZ;
/// The core of whoever is spoken to is told so again after so many ticks, and forgets it after
/// this many without.
const REPEAT: u32 = TICK_HZ;
const FORGET: u32 = 2 * TICK_HZ;

/// Every player has at most one. Several can speak to the same person.
#[derive(Debug, Serialize, Deserialize)]
pub(super) struct Conversation {
    /// The one spoken to.
    target: EntityId,
    who: Who,
    /// When the player last said something. Walking about does not count.
    heard: u32,
    /// What the player can choose to talk about, while that is open.
    #[serde(with = "wire::entry_list")]
    topics: Vec<Entry>,
    /// Set while a line or a choice waits for the player.
    run: Option<Run>,
    /// What is to be done as soon as nothing else is being written.
    next: Option<Next>,
}

/// What the core of whoever is spoken to was told.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct Told {
    area: u8,
    target: EntityId,
    heard: u32,
    at: u32,
}

/// A player of another core who speaks to somebody of ours.
#[derive(Debug)]
pub(super) struct Listener {
    /// The core that said so.
    from: u8,
    target: EntityId,
    heard: u32,
    until: u32,
}

#[derive(Debug, Serialize, Deserialize)]
enum Next {
    /// Find out what they have to say.
    Greet,
    Begin(#[serde(with = "wire::entry")] Entry),
    Answer(Run, Happened),
}

impl MapState {
    /// An NPC or townsperson on the map.
    pub(super) fn somebody(&self, id: EntityId) -> Option<(Who, Vec3)> {
        if let Some((npc, position)) = self.npc(id) {
            return Some((Who::Npc(npc.id), position));
        }
        if let Some(ghost) = self.ghosts.get(&id) {
            return Some((Who::Person(ghost.person()?), ghost.position));
        }
        let (person, [x, z]) = self.townsfolk.whereabouts(id)?;
        Some((Who::Person(person), Vec3::new(x, 0.0, z)))
    }

    /// `Talk`. Without effect if it is not possible.
    pub(super) fn begin_talk(&mut self, id: EntityId, target: EntityId) {
        let Some((who, position)) = self.somebody(target) else {
            return;
        };
        let Some(player) = self.player(id).filter(|p| p.is_active()) else {
            return;
        };
        let near = distance(player.character.position, position) <= TALK_RANGE;
        if !near
            || !player.sees(target)
            || self.is_trading(id)
            || player.logout.is_some()
            || self.is_in_a_hurry(target)
        {
            return;
        }
        self.end_talk(id, None);
        let tick = self.tick;
        if let Some(player) = self.players.get_mut(&id) {
            player.talk = Some(Conversation {
                target,
                who,
                heard: tick,
                topics: Vec::new(),
                run: None,
                next: Some(Next::Greet),
            });
        }
        // The objectives come first, and what follows from them: whoever is
        // spoken to answers for that.
        self.happened(id, Event::Talked(who));
        self.go_on(id);
    }

    /// `TalkContinue`.
    pub(super) fn continue_talk(&mut self, id: EntityId) {
        self.answer(id, |talk| {
            let run = talk.run.take_if(|run| run.waits == Waits::Continue)?;
            Some(Next::Answer(run, Happened::Continued))
        });
    }

    /// `TalkChoose`, with a place in the list last sent.
    pub(super) fn choose_talk(&mut self, id: EntityId, option: u8) {
        let option = usize::from(option);
        self.answer(id, |talk| {
            if let Some(topic) = talk.topics.get(option).copied() {
                talk.topics.clear();
                return Some(Next::Begin(topic));
            }
            let Waits::Choice(shown) = &talk.run.as_ref()?.waits else {
                return None;
            };
            let chosen = Happened::Chosen(*shown.get(option)?);
            Some(Next::Answer(talk.run.take()?, chosen))
        });
    }

    fn answer(&mut self, id: EntityId, answer: impl FnOnce(&mut Conversation) -> Option<Next>) {
        let tick = self.tick;
        let talk = self.players.get_mut(&id).and_then(|p| p.talk.as_mut());
        let Some(talk) = talk else {
            return;
        };
        let Some(next) = answer(talk) else {
            return;
        };
        talk.next = Some(next);
        talk.heard = tick;
        self.go_on(id);
    }

    /// Does what is next in a player's conversation. False if there is
    /// nothing. The run of an exchange must have ended before.
    pub(super) fn go_on_talking(&mut self, id: EntityId) -> bool {
        let talk = self.players.get_mut(&id).and_then(|p| p.talk.as_mut());
        let Some(talk) = talk else {
            return false;
        };
        let who = talk.who;
        match talk.next.take() {
            None => return false,
            Some(Next::Greet) => self.greet(id, who),
            Some(Next::Begin(entry)) => self.begin_with(id, entry, who),
            Some(Next::Answer(run, happened)) => self.take(id, run, happened, None),
        }
        true
    }

    fn greet(&mut self, id: EntityId, who: Who) {
        self.begin_escorts(id, |escort| Who::Person(escort.who) == who);
        let talk = self.ask_stories(id, |stories, view, dice| stories.talk(who, view, dice));
        match talk {
            None | Some(Talk::Nothing) => self.end_talk(id, None),
            Some(Talk::Begin(entry)) => self.begin_with(id, entry, who),
            Some(Talk::Choose(mut topics)) => {
                topics.truncate(MAX_TALK_OPTIONS);
                let texts = topics.iter().map(|t| cut(&t.text)).collect();
                if let Some(talk) = self.players.get_mut(&id).and_then(|p| p.talk.as_mut()) {
                    talk.topics = topics.into_iter().map(|t| t.entry).collect();
                }
                self.offer(id, texts);
            }
        }
    }

    fn begin_with(&mut self, id: EntityId, entry: Entry, who: Who) {
        self.take(id, Run::talk(entry, who), Happened::Begun, None);
    }

    /// A run of the conversation waits for the player, or has ended. If the
    /// player left while it waited for an exchange, there is nobody to go on
    /// with; what it did stays done.
    pub(super) fn talked(&mut self, id: EntityId, run: Option<Run>, shop: Option<Who>) {
        let talk = self.players.get_mut(&id).and_then(|p| p.talk.as_mut());
        // Not a conversation that began in the meantime.
        let Some(talk) = talk.filter(|talk| !matches!(talk.next, Some(Next::Greet))) else {
            return;
        };
        match run {
            Some(run) => talk.run = Some(run),
            None => {
                let shop = shop.filter(|who| *who == talk.who).map(|_| talk.target);
                self.end_talk(id, shop);
            }
        }
    }

    /// Whether there is somebody to say something to; see [`Self::talked`].
    fn listens(&self, id: EntityId) -> Option<&Conversation> {
        let talk = self.player(id)?.talk.as_ref()?;
        (!matches!(talk.next, Some(Next::Greet))).then_some(talk)
    }

    pub(super) fn say(&self, id: EntityId, speaker: Speaker, text: &str) {
        let Some(talk) = self.listens(id) else {
            return;
        };
        let speaker = match speaker {
            Speaker::Player => TalkSpeaker::Player,
            Speaker::Narrator => TalkSpeaker::Narrator,
            Speaker::Who(who) if who == talk.who => TalkSpeaker::Entity(talk.target),
            // Somebody else who is not here cannot be shown.
            Speaker::Who(who) => self
                .entity_of(who)
                .map_or(TalkSpeaker::Narrator, TalkSpeaker::Entity),
        };
        let text = cut(text);
        self.send(id, GameEvent::TalkLine { speaker, text });
    }

    fn entity_of(&self, who: Who) -> Option<EntityId> {
        match who {
            Who::Person(person) => {
                let mut ghosts = self.ghosts.iter();
                let copy = ghosts.find(|(_, g)| g.person() == Some(person));
                let own = self.townsfolk.entity_of(person);
                own.or(copy.map(|(id, _)| *id))
            }
            Who::Npc(npc) => {
                let mut fixtures = self.fixtures.keys().chain(self.ghosts.keys()).copied();
                fixtures.find(|id| self.npc(*id).is_some_and(|(def, _)| def.id == npc))
            }
        }
    }

    pub(super) fn offer(&self, id: EntityId, options: Vec<String>) {
        if self.listens(id).is_some() {
            self.send(id, GameEvent::TalkOptions { options });
        }
    }

    /// Ends the conversation of a player, if there is one. An exchange that
    /// is being written goes on.
    pub(super) fn end_talk(&mut self, id: EntityId, shop: Option<EntityId>) {
        let talk = self.players.get_mut(&id).and_then(|p| p.talk.take());
        if talk.is_some() {
            self.send(id, GameEvent::TalkEnded { shop });
        }
    }

    /// Ends conversations with players who went away or fell silent, and with
    /// people who have to go on with their day.
    pub(super) fn check_talks(&mut self) {
        let mut over = Vec::new();
        for (id, player) in &self.players {
            let Some(talk) = &player.talk else {
                continue;
            };
            let at = player.character.position;
            let near = self
                .somebody(talk.target)
                .is_some_and(|(_, there)| distance(at, there) <= TALK_BREAK_RANGE);
            let writing = player.character.stories.pending.is_some();
            let silent = !writing && self.tick.saturating_sub(talk.heard) >= PATIENCE;
            if !near || silent || self.is_in_a_hurry(talk.target) {
                over.push(*id);
            }
        }
        for id in over {
            self.end_talk(id, None);
        }
        self.speak_abroad();
    }

    fn is_in_a_hurry(&self, id: EntityId) -> bool {
        self.townsfolk.is_in_a_hurry(id) || self.ghosts.get(&id).is_some_and(|g| g.is_hurried())
    }

    /// Tells other cores which of our players speak to somebody of theirs.
    fn speak_abroad(&mut self) {
        let tick = self.tick;
        let Some(area) = &mut self.area else {
            return;
        };
        area.listeners.retain(|_, one| tick < one.until);
        let mut told = std::mem::take(&mut area.spoken_to);
        let mut now = HashMap::new();
        let mut news = Vec::new();
        for (id, player) in &self.players {
            let before = told.remove(id);
            let talk = player.talk.as_ref();
            let copy = talk.and_then(|talk| Some((talk, self.ghosts.get(&talk.target)?)));
            let current = copy.filter(|(_, copy)| copy.person().is_some());
            let current = current.map(|(talk, copy)| Told {
                area: copy.area,
                target: talk.target,
                heard: talk.heard,
                at: tick,
            });
            if let Some(before) = before {
                let same = |now: &Told| {
                    Told {
                        at: before.at,
                        ..*now
                    } == before
                };
                if current.as_ref().is_some_and(same) && tick.saturating_sub(before.at) < REPEAT {
                    now.insert(*id, before);
                    continue;
                }
                if current.is_none_or(|now| now.area != before.area) {
                    news.push((before.area, *id, None));
                }
            }
            if let Some(current) = current {
                news.push((current.area, *id, Some((current.target, current.heard))));
                now.insert(*id, current);
            }
        }
        // Those who are gone are forgotten by themselves: their next core may have spoken for
        // them already.
        area.spoken_to = now;
        for (to, player, talk) in news {
            area.post(to, Message::Speaks { player, talk });
        }
    }

    /// A player of another core speaks to somebody of ours, or does not any more.
    pub(super) fn hear_from_abroad(
        &mut self,
        from: u8,
        player: EntityId,
        talk: Option<(EntityId, u32)>,
    ) {
        let until = self.tick.saturating_add(FORGET);
        let Some(area) = &mut self.area else {
            return;
        };
        match talk {
            Some((target, heard)) => {
                let one = Listener {
                    from,
                    target,
                    heard,
                    until,
                };
                area.listeners.insert(player, one);
            }
            None => {
                if area.listeners.get(&player).is_some_and(|l| l.from == from) {
                    area.listeners.remove(&player);
                }
            }
        }
    }

    /// A player goes to another core: whomever it speaks to goes on listening until that core
    /// has said so too.
    pub(super) fn keep_listening(&mut self, id: EntityId) {
        let talk = self.player(id).and_then(|p| p.talk.as_ref());
        let subject = talk.map(|talk| (talk.target, talk.heard));
        let own = self.area.as_ref().map(|area| area.index);
        if let (Some(subject), Some(own)) = (subject, own) {
            self.hear_from_abroad(own, id, Some(subject));
        }
    }

    /// Who is spoken to, and where the one stands who spoke last.
    pub(super) fn listeners(&self) -> HashMap<EntityId, [f32; 2]> {
        let mut last: HashMap<EntityId, ((u32, u32), [f32; 2])> = HashMap::new();
        let own = self.players.iter().filter_map(|(id, player)| {
            let talk = player.talk.as_ref()?;
            Some((*id, talk.target, talk.heard, player.character.position))
        });
        let area = self.area.as_ref();
        let others = area.into_iter().flat_map(|area| &area.listeners);
        let others = others.filter_map(|(id, one)| {
            let copy = self.ghosts.get(id)?;
            Some((*id, one.target, one.heard, copy.position))
        });
        for (id, target, heard, at) in own.chain(others) {
            // Whoever follows one player does not stop for another.
            let leader = self.townsfolk.leader_of(target);
            if leader.is_some_and(|leader| leader != id) {
                continue;
            }
            let since = (heard, id.0);
            let known = last.entry(target).or_insert((since, [at.x, at.z]));
            if known.0 < since {
                *known = (since, [at.x, at.z]);
            }
        }
        last.into_iter().map(|(id, (_, at))| (id, at)).collect()
    }
}
