//! Who hears what.

use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::Arc;
use std::time::Instant;

use edge_link::{Arrival, Handler, Hub, Player, Players};
use protocol::{ChatChannel, ChatError, ChatScope, SocialEvent, SocialRequest};
use tokio::sync::Notify;
use uuid::Uuid;

use crate::limiter::Limiter;

/// Contexts of offline characters are kept, in case social is away when they
/// come back, but not without limit.
const MAX_CONTEXTS: usize = 10_000;

/// What social said about a character.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Context {
    pub party: Option<Uuid>,
    pub guild: Option<Uuid>,
    pub ignores: HashSet<Uuid>,
}

impl Context {
    fn group(&self, group: Group) -> Option<Uuid> {
        match group {
            Group::Party => self.party,
            Group::Guild => self.guild,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Group {
    Party,
    Guild,
}

/// A message to a party or guild that waits until the changes social has
/// reported before it are known here. Without this, a player who has just
/// joined could be told that it is not in a party.
struct Held {
    /// Number of the refresh round that has to finish first.
    round: u64,
    from: Uuid,
    group: Group,
    text: String,
}

#[derive(Default)]
pub struct Room {
    limiter: Limiter,
    /// Absent: never fetched. For online characters possibly out of date;
    /// then the character is in `stale` or being fetched.
    contexts: HashMap<Uuid, Context>,
    /// Characters whose context has to be fetched.
    stale: HashSet<Uuid>,
    /// Signalled when something is added to `stale`.
    changed: Arc<Notify>,
    rounds_started: u64,
    rounds_finished: u64,
    /// The last round could not reach social: do not wait for it.
    social_away: bool,
    held: VecDeque<Held>,
}

impl Room {
    pub fn changed(&self) -> Arc<Notify> {
        self.changed.clone()
    }

    // ------------------------------------------- driven by `contexts` ----

    /// The context of this character may have changed.
    pub fn mark_stale(&mut self, players: &Players, character: Uuid) {
        self.mark(players, character);
        self.changed.notify_one();
    }

    fn mark(&mut self, players: &Players, character: Uuid) {
        if players.get(character).is_some() {
            self.stale.insert(character);
        } else {
            // What is kept of offline characters is only what is certain.
            self.contexts.remove(&character);
        }
    }

    /// Changes may have been missed.
    pub fn mark_all_stale(&mut self, players: &Players) {
        self.contexts.retain(|c, _| players.get(*c).is_some());
        self.stale.extend(players.iter().map(|p| p.character));
        self.changed.notify_one();
    }

    /// Starts a refresh round: returns the characters to fetch.
    pub fn start_round(&mut self) -> Vec<Uuid> {
        self.rounds_started += 1;
        self.stale.drain().collect()
    }

    pub fn set_context(&mut self, players: &Players, character: Uuid, context: Context) {
        if players.get(character).is_some() {
            self.contexts.insert(character, context);
        } else {
            self.contexts.remove(&character);
        }
    }

    /// Ends a round. `failed` are the characters that were not fetched.
    pub fn finish_round(&mut self, players: &Players, failed: Vec<Uuid>) {
        self.social_away = !failed.is_empty();
        for character in failed {
            self.mark(players, character);
        }
        self.rounds_finished = self.rounds_started;
        while let Some(held) = self.held.pop_front() {
            if held.round > self.rounds_finished && !self.social_away {
                self.held.push_front(held);
                break;
            }
            self.say_to_group(players, held.from, held.group, held.text);
        }
    }

    // -------------------------------------------------------- messages ----

    fn hears(&self, listener: Uuid, speaker: Uuid) -> bool {
        self.contexts
            .get(&listener)
            .is_none_or(|c| !c.ignores.contains(&speaker))
    }

    /// Delivers to those of `audience` who do not ignore the speaker.
    fn say(
        &self,
        players: &Players,
        from: &Player,
        scope: ChatScope,
        text: String,
        audience: impl Fn(&Player) -> bool,
    ) {
        let event = SocialEvent::Chat {
            scope,
            from: from.name.clone(),
            text,
        };
        let listeners = players.iter().filter(|p| {
            p.character == from.character
                || (audience(p) && self.hears(p.character, from.character))
        });
        players.send_all(listeners.map(|p| p.character), &event);
    }

    fn whisper(
        &self,
        players: &Players,
        from: &Player,
        to: &str,
        text: String,
    ) -> Result<(), ChatError> {
        // One answer for unknown, offline and ignoring, so that being
        // ignored cannot be noticed.
        let to = players
            .by_name(to)
            .filter(|p| self.hears(p.character, from.character))
            .ok_or(ChatError::NoSuchPlayer)?;
        let event = |scope| SocialEvent::Chat {
            scope,
            from: from.name.clone(),
            text: text.clone(),
        };
        players.send(to.character, &event(ChatScope::Whisper));
        let to = to.name.clone();
        players.send(from.character, &event(ChatScope::WhisperTo { to }));
        Ok(())
    }

    fn group_message(&mut self, players: &Players, from: Uuid, group: Group, text: String) {
        let round = self.rounds_started + u64::from(!self.stale.is_empty());
        if round > self.rounds_finished && !self.social_away {
            self.held.push_back(Held {
                round,
                from,
                group,
                text,
            });
        } else {
            self.say_to_group(players, from, group, text);
        }
    }

    fn say_to_group(&self, players: &Players, from: Uuid, group: Group, text: String) {
        let Some(from) = players.get(from) else {
            return;
        };
        let context = self.contexts.get(&from.character);
        let id = match (context.map(|c| c.group(group)), group) {
            (Some(Some(id)), _) => id,
            (Some(None), Group::Party) => {
                return reject(players, from.character, ChatError::NotInParty)
            }
            (Some(None), Group::Guild) => {
                return reject(players, from.character, ChatError::NotInGuild)
            }
            (None, _) => return reject(players, from.character, ChatError::Unavailable),
        };
        let scope = match group {
            Group::Party => ChatScope::Party,
            Group::Guild => ChatScope::Guild,
        };
        self.say(players, from, scope, text, |p| {
            let context = self.contexts.get(&p.character);
            context.and_then(|c| c.group(group)) == Some(id)
        });
    }

    fn chat(
        &mut self,
        players: &Players,
        from: &Player,
        channel: ChatChannel,
        text: String,
    ) -> Result<(), ChatError> {
        if !protocol::is_valid_chat_text(&text) {
            return Err(ChatError::InvalidText);
        }
        if !self.limiter.allow(from.character, Instant::now()) {
            return Err(ChatError::RateLimited);
        }
        match channel {
            ChatChannel::Global => self.say(players, from, ChatScope::Global, text, |_| true),
            ChatChannel::Map => {
                self.say(players, from, ChatScope::Map, text, |p| p.map == from.map);
            }
            ChatChannel::Party => self.group_message(players, from.character, Group::Party, text),
            ChatChannel::Guild => self.group_message(players, from.character, Group::Guild, text),
            ChatChannel::Whisper { to } => self.whisper(players, from, &to, text)?,
        }
        Ok(())
    }
}

fn reject(players: &Players, character: Uuid, reason: ChatError) {
    players.send(character, &SocialEvent::ChatRejected { reason });
}

impl Handler for Room {
    const NOT_IN_WORLD: SocialEvent = SocialEvent::ChatRejected {
        reason: ChatError::NotInWorld,
    };

    fn online(&mut self, _: &Hub<Self>, players: &Players, character: Uuid, arrival: Arrival) {
        if arrival != Arrival::Moved {
            self.mark_stale(players, character);
        }
    }

    fn offline(&mut self, players: &Players, player: Player) {
        if self.stale.remove(&player.character) && !self.social_away {
            self.contexts.remove(&player.character);
        }
        if self.contexts.len() > MAX_CONTEXTS {
            self.contexts.retain(|c, _| players.get(*c).is_some());
        }
    }

    fn request(&mut self, players: &Players, character: Uuid, request: SocialRequest) {
        let SocialRequest::Chat { channel, text } = request else {
            // The gateway sends everything else to the social service.
            tracing::debug!("request that is not chat ignored");
            return;
        };
        let Some(from) = players.get(character) else {
            return;
        };
        if let Err(reason) = self.chat(players, from, channel, text) {
            reject(players, character, reason);
        }
    }
}
