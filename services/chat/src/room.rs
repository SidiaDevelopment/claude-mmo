//! Who hears what.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::time::{Duration, Instant};

use edge_link::{Arrival, Handler, Hub, Player, Players};
use protocol::{ChatChannel, ChatError, ChatScope, SocialEvent, SocialRequest};
use tokio::sync::Notify;
use uuid::Uuid;

use crate::limiter::Limiter;

/// Contexts of offline characters are kept, so that global and map chat reach
/// them if they come back while social is away, but not without limit.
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

/// Whom a message that not everybody may read is for.
#[derive(Debug, Clone)]
enum Private {
    Group(Group),
    /// A character by name, as the sender typed it.
    Whisper(String),
}

struct Message {
    from: Uuid,
    to: Private,
    text: String,
}

/// A private message that waits until the changes social has reported
/// before it are known here. Without this, a player who has just joined
/// could be told that it is not in a party.
struct Held {
    /// Number of the refresh round that has to finish first.
    round: u64,
    since: Instant,
    message: Message,
}

/// A held message whose recipients changed again meanwhile waits for one more
/// round, but only if it is not older than this.
const HOLD_AGAIN: Duration = Duration::from_secs(1);

/// Private messages are delivered only on contexts that are *certain* (see
/// [`Room::is_certain`]); in doubt they are refused.
#[derive(Default)]
pub struct Room {
    limiter: Limiter,
    /// What social last said. Absent: unknown.
    contexts: HashMap<Uuid, Context>,
    /// Characters whose context has to be fetched. True: because social has
    /// reported a change; false: because they came online, or because changes
    /// may have been missed.
    stale: HashMap<Uuid, bool>,
    /// The part of `stale` the current round is fetching.
    fetching: HashMap<Uuid, bool>,
    /// Characters with a reported change that could not be fetched. Their
    /// ignore list is known to be possibly wrong.
    doubtful: HashSet<Uuid>,
    /// Signalled when something is added to `stale`.
    changed: Arc<Notify>,
    rounds_started: u64,
    rounds_finished: u64,
    /// Social reports changes at the moment. If not, any context may have
    /// changed unseen.
    following: bool,
    /// The last round could not fetch everything: waiting is of no use.
    failing: bool,
    held: Vec<Held>,
}

impl Room {
    pub fn changed(&self) -> Arc<Notify> {
        self.changed.clone()
    }

    // ------------------------------------------- driven by `contexts` ----

    /// Social says that the context of this character may have changed.
    pub fn context_changed(&mut self, players: &Players, character: Uuid) {
        self.mark(players, character, true);
        self.changed.notify_one();
    }

    fn mark(&mut self, players: &Players, character: Uuid, reported: bool) {
        if players.get(character).is_some() {
            *self.stale.entry(character).or_default() |= reported;
        } else {
            // What is kept of offline characters is only what is certain.
            self.contexts.remove(&character);
        }
    }

    /// From now on social reports every change. Earlier ones may have been
    /// missed.
    pub fn following(&mut self, players: &Players) {
        self.following = true;
        self.contexts.retain(|c, _| players.get(*c).is_some());
        for player in players.iter() {
            self.mark(players, player.character, false);
        }
        self.changed.notify_one();
    }

    /// Social no longer reports changes.
    pub fn not_following(&mut self, players: &Players) {
        self.following = false;
        self.release(players);
    }

    /// Starts a refresh round: returns the characters to fetch.
    pub fn start_round(&mut self) -> Vec<Uuid> {
        self.rounds_started += 1;
        self.fetching = std::mem::take(&mut self.stale);
        self.fetching.keys().copied().collect()
    }

    pub fn set_context(&mut self, players: &Players, character: Uuid, context: Context) {
        self.doubtful.remove(&character);
        if players.get(character).is_some() {
            self.contexts.insert(character, context);
        } else {
            self.contexts.remove(&character);
        }
    }

    /// Ends a round. `failed` are the characters that were not fetched.
    pub fn finish_round(&mut self, players: &Players, failed: Vec<Uuid>) {
        self.failing = !failed.is_empty();
        let fetching = std::mem::take(&mut self.fetching);
        for character in failed {
            let reported = fetching.get(&character) == Some(&true);
            if reported && players.get(character).is_some() {
                self.doubtful.insert(character);
            }
            self.mark(players, character, reported);
        }
        self.rounds_finished = self.rounds_started;
        self.release(players);
    }

    /// Decides about the held messages that have waited long enough.
    fn release(&mut self, players: &Players) {
        for held in std::mem::take(&mut self.held) {
            if held.round > self.rounds_finished && self.can_wait() {
                self.held.push(held);
                continue;
            }
            let Err(reason) = self.deliver(players, &held.message) else {
                continue;
            };
            let again = reason == ChatError::Unavailable
                && self.can_wait()
                && held.since.elapsed() < HOLD_AGAIN;
            if again {
                let round = self.next_round();
                self.held.push(Held { round, ..held });
            } else {
                reject(players, held.message.from, reason);
            }
        }
    }

    /// True if a refresh can be expected to succeed soon.
    fn can_wait(&self) -> bool {
        self.following && !self.failing
    }

    /// The round after which everything reported so far is known.
    fn next_round(&self) -> u64 {
        self.rounds_started + u64::from(!self.stale.is_empty())
    }

    // -------------------------------------------------------- messages ----

    /// The context is known and social has not reported a change since, nor
    /// can one have gone unseen.
    fn is_certain(&self, character: Uuid) -> bool {
        self.following
            && self.contexts.contains_key(&character)
            && !self.stale.contains_key(&character)
            && !self.fetching.contains_key(&character)
    }

    /// Whether the listener is known not to ignore the speaker, as far as
    /// social has told.
    fn hears(&self, listener: Uuid, speaker: Uuid) -> bool {
        !self.doubtful.contains(&listener)
            && self
                .contexts
                .get(&listener)
                .is_some_and(|c| !c.ignores.contains(&speaker))
    }

    /// Delivers to those of `audience` who do not ignore the speaker.
    fn say(
        &self,
        players: &Players,
        from: &Player,
        scope: ChatScope,
        text: &str,
        audience: impl Fn(&Player) -> bool,
    ) {
        let event = SocialEvent::Chat {
            scope,
            from: from.name.clone(),
            text: text.to_owned(),
        };
        let listeners = players.iter().filter(|p| {
            p.character == from.character
                || (audience(p) && self.hears(p.character, from.character))
        });
        players.send_all(listeners.map(|p| p.character), &event);
    }

    /// Delivers a private message now, holds it, or refuses it.
    fn private(&mut self, players: &Players, message: Message) -> Result<(), ChatError> {
        let wait = match &message.to {
            Private::Group(_) => !self.stale.is_empty() || !self.fetching.is_empty(),
            Private::Whisper(to) => players
                .by_name(to)
                .is_some_and(|p| !self.is_certain(p.character)),
        };
        if wait && self.can_wait() {
            self.held.push(Held {
                round: self.next_round(),
                since: Instant::now(),
                message,
            });
            return Ok(());
        }
        self.deliver(players, &message)
    }

    /// Delivers a private message, or says why not. `Unavailable` means that
    /// something needed is not certain.
    fn deliver(&self, players: &Players, message: &Message) -> Result<(), ChatError> {
        // Otherwise the sender has gone; there is nobody to answer.
        let Some(from) = players.get(message.from) else {
            return Ok(());
        };
        match &message.to {
            Private::Group(group) => self.say_to_group(players, from, *group, &message.text),
            Private::Whisper(to) => self.whisper(players, from, to, &message.text),
        }
    }

    fn whisper(
        &self,
        players: &Players,
        from: &Player,
        to: &str,
        text: &str,
    ) -> Result<(), ChatError> {
        if !self.following {
            return Err(ChatError::Unavailable);
        }
        // One answer for unknown, offline and ignoring, so that being
        // ignored cannot be noticed.
        let to = players.by_name(to).ok_or(ChatError::NoSuchPlayer)?;
        if !self.is_certain(to.character) {
            return Err(ChatError::Unavailable);
        }
        if !self.hears(to.character, from.character) {
            return Err(ChatError::NoSuchPlayer);
        }
        let event = |scope| SocialEvent::Chat {
            scope,
            from: from.name.clone(),
            text: text.to_owned(),
        };
        players.send(to.character, &event(ChatScope::Whisper));
        let to = to.name.clone();
        players.send(from.character, &event(ChatScope::WhisperTo { to }));
        Ok(())
    }

    fn say_to_group(
        &self,
        players: &Players,
        from: &Player,
        group: Group,
        text: &str,
    ) -> Result<(), ChatError> {
        if !self.is_certain(from.character) {
            return Err(ChatError::Unavailable);
        }
        let group_of = |c: Uuid| self.contexts.get(&c).and_then(|c| c.group(group));
        let (scope, not_member) = match group {
            Group::Party => (ChatScope::Party, ChatError::NotInParty),
            Group::Guild => (ChatScope::Guild, ChatError::NotInGuild),
        };
        let id = group_of(from.character).ok_or(not_member)?;
        let is_member = |p: &Player| group_of(p.character) == Some(id);
        // Someone who was a member may have been kicked.
        if !players
            .iter()
            .filter(|p| is_member(p))
            .all(|p| self.is_certain(p.character))
        {
            return Err(ChatError::Unavailable);
        }
        self.say(players, from, scope, text, is_member);
        Ok(())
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
        let to = match channel {
            ChatChannel::Global => {
                self.say(players, from, ChatScope::Global, &text, |_| true);
                return Ok(());
            }
            ChatChannel::Map => {
                self.say(players, from, ChatScope::Map, &text, |p| p.map == from.map);
                return Ok(());
            }
            ChatChannel::Party => Private::Group(Group::Party),
            ChatChannel::Guild => Private::Group(Group::Guild),
            ChatChannel::Whisper { to } => Private::Whisper(to),
        };
        let from = from.character;
        self.private(players, Message { from, to, text })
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
            self.mark(players, character, false);
            self.changed.notify_one();
        }
    }

    fn offline(&mut self, players: &Players, player: Player) {
        let character = player.character;
        let fetching = self.fetching.get(&character).copied();
        let pending = self.stale.remove(&character).or(fetching);
        let doubtful = self.doubtful.remove(&character);
        // Changes are not fetched for offline characters: keep only what is
        // right, or, while social is away, the last that was known.
        if doubtful || pending.is_some_and(|reported| reported || self.following) {
            self.contexts.remove(&character);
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
