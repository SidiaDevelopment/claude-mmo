//! Chat, friends, party and guild as the server describes them. Belongs to
//! the character, not to a map: it goes on when the map changes.

pub mod chat;
pub mod link;

use protocol::{
    ChatChannel, ChatScope, GroupView, SocialError, SocialEvent, SocialNotice, SocialRequest,
    SocialState,
};

use crate::text;
use chat::{ChatLog, Kind, Parsed};

/// How long the server keeps an invitation.
const INVITE_SECONDS: f64 = 60.0;
/// After answering an invitation the buttons rest this long. It stays open
/// if the server refuses, for example because the party is full.
const ANSWER_SECONDS: f64 = 2.0;

#[derive(Debug, Clone, PartialEq)]
pub struct Invite {
    /// Who asks.
    pub from: String,
    /// Name of the guild; `None` for a party.
    pub guild: Option<String>,
    pub until: f64,
    answered_until: f64,
}

impl Invite {
    pub fn waiting(&self, now: f64) -> bool {
        now < self.answered_until
    }
}

#[derive(Debug, Default)]
pub struct Social {
    pub state: SocialState,
    /// The server has sent the state at least once.
    pub known: bool,
    pub invites: Vec<Invite>,
    pub chat: ChatLog,
    /// Where the next line goes.
    pub channel: Channel,
    me: String,
    requests: Vec<SocialRequest>,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Channel(pub Option<ChatChannel>);

impl Channel {
    /// Everybody on the map, unless the player chose something else.
    pub fn get(&self) -> ChatChannel {
        self.0.clone().unwrap_or(ChatChannel::Map)
    }
}

impl Social {
    /// A character has entered the world.
    pub fn begin(&mut self, me: &str) {
        let same = self.me == me;
        let chat = std::mem::take(&mut self.chat);
        *self = Self {
            me: me.to_owned(),
            // Another character has not read these.
            chat: if same { chat } else { ChatLog::default() },
            ..Self::default()
        };
        self.requests.push(SocialRequest::Refresh);
    }

    pub fn take_requests(&mut self) -> Vec<SocialRequest> {
        std::mem::take(&mut self.requests)
    }

    pub fn me(&self) -> &str {
        &self.me
    }

    pub fn leads(&self, group: &GroupView) -> bool {
        group.leader.eq_ignore_ascii_case(&self.me)
    }

    pub fn is_friend(&self, name: &str) -> bool {
        let mut friends = self.state.friends.iter();
        friends.any(|f| f.name.eq_ignore_ascii_case(name))
    }

    pub fn is_ignored(&self, name: &str) -> bool {
        let mut ignores = self.state.ignores.iter();
        ignores.any(|i| i.eq_ignore_ascii_case(name))
    }

    pub fn is_in_party(&self, name: &str) -> bool {
        self.state.party.as_ref().is_some_and(|p| has(p, name))
    }

    pub fn is_in_guild(&self, name: &str) -> bool {
        self.state.guild.as_ref().is_some_and(|g| has(g, name))
    }

    pub fn expire(&mut self, now: f64) {
        self.invites.retain(|i| now < i.until);
    }

    // --- The player -----------------------------------------------------------

    /// Asks the server for something that is not a chat line. What it would
    /// certainly refuse is explained at once.
    pub fn ask(&mut self, request: SocialRequest, now: f64) -> Result<(), String> {
        let answered = match &request {
            SocialRequest::GuildCreate { name } if !protocol::is_valid_guild_name(name) => {
                return Err(text::social_error(SocialError::InvalidName));
            }
            SocialRequest::PartyAccept { from } => Some((from.clone(), false, false)),
            SocialRequest::PartyDecline { from } => Some((from.clone(), false, true)),
            SocialRequest::GuildAccept { guild } => Some((guild.clone(), true, false)),
            SocialRequest::GuildDecline { guild } => Some((guild.clone(), true, true)),
            _ => None,
        };
        if let Some((name, guild, declined)) = answered {
            let is_it = |i: &Invite| match &i.guild {
                Some(g) => guild && g.eq_ignore_ascii_case(&name),
                None => !guild && i.from.eq_ignore_ascii_case(&name),
            };
            if declined {
                // Nothing comes back for this.
                self.invites.retain(|i| !is_it(i));
            } else if let Some(invite) = self.invites.iter_mut().find(|i| is_it(i)) {
                invite.answered_until = now + ANSWER_SECONDS;
            }
        }
        self.requests.push(request);
        Ok(())
    }

    /// A line typed into the chat window.
    pub fn say(&mut self, line: &str) -> Result<(), String> {
        let last = self.chat.last_whisper().map(str::to_owned);
        let parsed = chat::parse(line, &self.channel.get(), last.as_deref());
        match parsed? {
            Parsed::Nothing => {}
            Parsed::Switch(channel) => self.channel = Channel(Some(channel)),
            Parsed::Send(channel, text) => {
                self.channel = Channel(Some(channel.clone()));
                self.requests.push(SocialRequest::Chat { channel, text });
            }
        }
        Ok(())
    }

    // --- The server -----------------------------------------------------------

    /// Returns what the player has to be told besides the chat window.
    pub fn on_event(&mut self, event: SocialEvent, now: f64) -> Option<String> {
        match event {
            SocialEvent::Chat { scope, from, text } => self.chat.message(scope, &from, &text, now),
            SocialEvent::ChatRejected { reason } => {
                return Some(text::chat_error(reason));
            }
            SocialEvent::State(state) => {
                self.known = true;
                if state.party.is_some() {
                    self.invites.retain(|i| i.guild.is_some());
                }
                if state.guild.is_some() {
                    self.invites.retain(|i| i.guild.is_none());
                }
                self.state = *state;
            }
            SocialEvent::PartyInvited { from } => {
                let line = format!("{from} invites you to a party.");
                self.chat.add(Kind::Notice, None, line, now);
                self.invited(from, None, now);
            }
            SocialEvent::GuildInvited { guild, from } => {
                let line = format!("{from} invites you to the guild {guild}.");
                self.chat.add(Kind::Notice, None, line, now);
                self.invited(from, Some(guild), now);
            }
            SocialEvent::RequestFailed { error } => {
                if error == SocialError::NoInvite {
                    self.invites.retain(|i| !i.waiting(now));
                }
                for invite in &mut self.invites {
                    invite.answered_until = 0.0;
                }
                return Some(text::social_error(error));
            }
            SocialEvent::Notice(notice) => {
                let line = text::notice(&notice, &self.me);
                self.chat.add(Kind::Notice, None, line, now);
                self.gone(&notice);
            }
        }
        None
    }

    fn invited(&mut self, from: String, guild: Option<String>, now: f64) {
        self.invites.retain(|i| i.guild != guild || i.from != from);
        self.invites.push(Invite {
            from,
            guild,
            until: now + INVITE_SECONDS,
            answered_until: 0.0,
        });
    }

    /// The state that follows says so too, but may take a moment.
    fn gone(&mut self, notice: &SocialNotice) {
        let me = |name: &String| name.eq_ignore_ascii_case(&self.me);
        match notice {
            SocialNotice::PartyDisbanded => self.state.party = None,
            SocialNotice::PartyLeft { name } | SocialNotice::PartyKicked { name } if me(name) => {
                self.state.party = None;
            }
            SocialNotice::GuildLeft { name } | SocialNotice::GuildKicked { name } if me(name) => {
                self.state.guild = None;
            }
            _ => {}
        }
    }
}

fn has(group: &GroupView, name: &str) -> bool {
    let mut members = group.members.iter();
    members.any(|m| m.name.eq_ignore_ascii_case(name))
}

/// What a scope is called at the start of a line.
pub fn scope_label(scope: &ChatScope) -> String {
    match scope {
        ChatScope::Global => "Global".into(),
        ChatScope::Map => "Map".into(),
        ChatScope::Party => "Party".into(),
        ChatScope::Guild => "Guild".into(),
        ChatScope::Whisper => "Whisper".into(),
        ChatScope::WhisperTo { to } => format!("To {to}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use protocol::MemberView;

    fn member(name: &str) -> MemberView {
        MemberView {
            name: name.into(),
            online: true,
            map: Some("town".into()),
        }
    }

    fn group(names: &[&str]) -> GroupView {
        GroupView {
            name: String::new(),
            leader: names[0].into(),
            members: names.iter().map(|n| member(n)).collect(),
        }
    }

    fn social() -> Social {
        let mut social = Social::default();
        social.begin("Mira");
        assert_eq!(social.take_requests(), [SocialRequest::Refresh]);
        social
    }

    fn state(party: Option<GroupView>) -> SocialEvent {
        SocialEvent::State(Box::new(SocialState {
            friends: vec![member("Bob")],
            ignores: vec!["Troll".into()],
            party,
            guild: None,
        }))
    }

    #[test]
    fn lists_are_what_the_server_sent() {
        let mut s = social();
        let add = SocialRequest::FriendAdd { name: "Bob".into() };
        s.ask(add, 0.0).unwrap();
        assert!(!s.is_friend("Bob"), "only asked");
        s.on_event(state(Some(group(&["Mira", "Bob"]))), 0.0);
        assert!(s.is_friend("bob") && s.is_ignored("TROLL") && s.is_in_party("Bob"));
        assert!(s.leads(s.state.party.as_ref().unwrap()));
        assert!(!s.leads(&group(&["Bob", "Mira"])));
    }

    #[test]
    fn an_invitation_ends_by_joining_declining_or_time() {
        let invited = || SocialEvent::PartyInvited { from: "Bob".into() };
        let accept = || SocialRequest::PartyAccept { from: "Bob".into() };
        let mut s = social();
        s.on_event(invited(), 0.0);
        s.on_event(invited(), 5.0);
        assert_eq!(s.invites.len(), 1);
        s.ask(accept(), 6.0).unwrap();
        assert!(s.invites[0].waiting(6.1));
        let full = SocialEvent::RequestFailed {
            error: SocialError::GroupFull,
        };
        assert!(s.on_event(full, 6.2).is_some());
        assert!(!s.invites[0].waiting(6.3), "it can be answered again");
        s.ask(accept(), 7.0).unwrap();
        s.on_event(state(Some(group(&["Bob", "Mira"]))), 7.1);
        assert!(s.invites.is_empty());

        s.on_event(invited(), 8.0);
        let decline = SocialRequest::PartyDecline { from: "Bob".into() };
        s.ask(decline, 9.0).unwrap();
        assert!(s.invites.is_empty());

        s.on_event(invited(), 10.0);
        s.expire(10.0 + INVITE_SECONDS);
        assert!(s.invites.is_empty());

        s.on_event(invited(), 100.0);
        s.ask(accept(), 101.0).unwrap();
        let over = SocialEvent::RequestFailed {
            error: SocialError::NoInvite,
        };
        s.on_event(over, 101.1);
        assert!(s.invites.is_empty());
    }

    #[test]
    fn leaving_shows_at_once() {
        let mut s = social();
        s.on_event(state(Some(group(&["Bob", "Mira"]))), 0.0);
        let left = |name: &str| SocialEvent::Notice(SocialNotice::PartyLeft { name: name.into() });
        s.on_event(left("Bob"), 1.0);
        assert!(s.state.party.is_some());
        s.on_event(left("Mira"), 1.0);
        assert!(s.state.party.is_none());
    }

    #[test]
    fn a_bad_guild_name_is_not_even_sent() {
        let mut s = social();
        let create = SocialRequest::GuildCreate { name: "x".into() };
        assert!(s.ask(create, 0.0).unwrap_err().contains("3 to 20"));
        assert!(s.take_requests().is_empty());
    }

    #[test]
    fn a_line_goes_to_the_chosen_channel_and_stays_there() {
        let mut s = social();
        s.say("hello").unwrap();
        s.say("/p ready?").unwrap();
        s.say("go").unwrap();
        let sent = |channel, text: &str| SocialRequest::Chat {
            channel,
            text: text.into(),
        };
        assert_eq!(
            s.take_requests(),
            [
                sent(ChatChannel::Map, "hello"),
                sent(ChatChannel::Party, "ready?"),
                sent(ChatChannel::Party, "go"),
            ]
        );
    }

    #[test]
    fn another_character_starts_afresh() {
        let mut s = social();
        s.on_event(state(None), 0.0);
        s.chat.add(Kind::Notice, None, "old".into(), 0.0);
        s.begin("Mira");
        assert!(!s.known && s.chat.lines().count() == 1);
        s.begin("Other");
        assert_eq!(s.chat.lines().count(), 0);
    }
}
