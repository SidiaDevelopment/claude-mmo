//! Friends, party, guild and chat of the pretend server.

use protocol::{
    ChatChannel, ChatError, ChatScope, GroupView, MemberView, SocialError, SocialEvent,
    SocialNotice, SocialRequest, SocialState,
};

use super::{FakeServer, HERO, PARTNER};

pub struct Circle {
    state: SocialState,
}

fn member(name: &str, map: Option<&str>) -> MemberView {
    MemberView {
        name: name.into(),
        online: map.is_some(),
        map: map.map(str::to_owned),
    }
}

impl Circle {
    pub fn new() -> Self {
        Self {
            state: SocialState {
                friends: vec![
                    member(PARTNER, Some("town")),
                    member("Tobias", Some("town")),
                    member("Wendelin", None),
                ],
                ignores: vec!["GoldSeller99".into()],
                party: None,
                guild: None,
            },
        }
    }

    /// The hero is on another map now.
    pub fn moved(&mut self, map: &str) {
        let groups = [&mut self.state.party, &mut self.state.guild];
        for group in groups.into_iter().flatten() {
            for member in group.members.iter_mut().filter(|m| m.name == HERO) {
                member.map = Some(map.to_owned());
            }
        }
    }
}

impl FakeServer {
    pub(super) fn send_state(&mut self) {
        let state = Box::new(self.circle.state.clone());
        self.social_out.push_back(SocialEvent::State(state));
    }

    fn notice(&mut self, notice: SocialNotice) {
        self.social_out.push_back(SocialEvent::Notice(notice));
    }

    fn fail(&mut self, error: SocialError) {
        self.social_out
            .push_back(SocialEvent::RequestFailed { error });
    }

    fn chat(&mut self, scope: ChatScope, from: &str, text: &str) {
        self.social_out.push_back(SocialEvent::Chat {
            scope,
            from: from.into(),
            text: text.into(),
        });
    }

    fn party(&self, others: &[(&str, Option<&str>)]) -> GroupView {
        let mut members = vec![member(PARTNER, Some("town"))];
        members.push(member(HERO, Some(&self.map.key)));
        members.extend(others.iter().map(|(n, map)| member(n, *map)));
        GroupView {
            name: String::new(),
            leader: PARTNER.into(),
            members,
        }
    }

    pub fn send_social(&mut self, request: &SocialRequest) {
        if !self.in_world {
            return self.fail(SocialError::NotInWorld);
        }
        let state = &mut self.circle.state;
        match request {
            SocialRequest::Refresh => {}
            SocialRequest::Chat { channel, text } => return self.said(channel, text),
            SocialRequest::FriendAdd { name } => {
                if state.friends.iter().any(|f| &f.name == name) {
                    return self.fail(SocialError::AlreadyListed);
                }
                state.friends.push(member(name, None));
                state.friends.sort_by(|a, b| a.name.cmp(&b.name));
            }
            SocialRequest::FriendRemove { name } => state.friends.retain(|f| &f.name != name),
            SocialRequest::IgnoreAdd { name } => state.ignores.push(name.clone()),
            SocialRequest::IgnoreRemove { name } => state.ignores.retain(|i| i != name),
            SocialRequest::PartyInvite { name } | SocialRequest::GuildInvite { name } => {
                let known = state.friends.iter().find(|f| &f.name == name);
                match known.map(|f| f.online) {
                    Some(true) => {}
                    Some(false) => self.fail(SocialError::Offline),
                    None => self.fail(SocialError::NoSuchPlayer),
                }
                return;
            }
            SocialRequest::PartyAccept { .. } => {
                let party = self.party(&[("Tobias", Some("town")), ("Wendelin", None)]);
                self.circle.state.party = Some(party);
                self.notice(SocialNotice::PartyJoined { name: HERO.into() });
            }
            SocialRequest::PartyLeave => {
                state.party = None;
                self.notice(SocialNotice::PartyLeft { name: HERO.into() });
            }
            SocialRequest::PartyKick { name } => remove(&mut state.party, name),
            SocialRequest::GuildCreate { name } => {
                if state.guild.is_some() {
                    return self.fail(SocialError::AlreadyInGuild);
                }
                if name == "Red Lanterns" {
                    return self.fail(SocialError::NameTaken);
                }
                let here = Some(self.map.key.as_str());
                state.guild = Some(GroupView {
                    name: name.clone(),
                    leader: HERO.into(),
                    members: vec![
                        member(HERO, here),
                        member("Old Henrik", Some("town")),
                        member("Isolde", Some("meadow")),
                        member("Wendelin", None),
                    ],
                });
                self.notice(SocialNotice::GuildJoined { name: HERO.into() });
            }
            SocialRequest::GuildLeave => state.guild = None,
            SocialRequest::GuildKick { name } => remove(&mut state.guild, name),
            SocialRequest::PartyDecline { .. }
            | SocialRequest::GuildAccept { .. }
            | SocialRequest::GuildDecline { .. } => return,
        }
        self.send_state();
    }

    fn said(&mut self, channel: &ChatChannel, text: &str) {
        let state = &self.circle.state;
        let refused = match channel {
            ChatChannel::Party if state.party.is_none() => Some(ChatError::NotInParty),
            ChatChannel::Guild if state.guild.is_none() => Some(ChatError::NotInGuild),
            ChatChannel::Whisper { to }
                if !state.friends.iter().any(|f| f.online && &f.name == to) =>
            {
                Some(ChatError::NoSuchPlayer)
            }
            _ => None,
        };
        if let Some(reason) = refused {
            self.social_out
                .push_back(SocialEvent::ChatRejected { reason });
            return;
        }
        let scope = match channel {
            ChatChannel::Global => ChatScope::Global,
            ChatChannel::Map => ChatScope::Map,
            ChatChannel::Party => ChatScope::Party,
            ChatChannel::Guild => ChatScope::Guild,
            ChatChannel::Whisper { to } => ChatScope::WhisperTo { to: to.clone() },
        };
        self.chat(scope, HERO, text);
    }

    pub(super) fn talk_cue(&mut self, name: &str) -> bool {
        match name {
            "small_talk" => {
                self.chat(
                    ChatScope::Global,
                    "Isolde",
                    "Selling a ruby ring, meet me at the well in Stonebridge",
                );
                self.chat(ChatScope::Map, "Tobias", "Is the merchant buying tusks?");
                self.chat(ChatScope::Map, "Old Henrik", "She buys everything, lad.");
            }
            "group_talk" => {
                self.chat(ChatScope::Party, PARTNER, "Greyfang is up, who is coming?");
                self.chat(
                    ChatScope::Guild,
                    "Old Henrik",
                    "Welcome! Potions are in the usual place.",
                );
                self.chat(
                    ChatScope::Whisper,
                    PARTNER,
                    "bring some mana potions please",
                );
            }
            "party_invite" => {
                let from = PARTNER.to_owned();
                self.social_out
                    .push_back(SocialEvent::PartyInvited { from });
            }
            "guild_invite" => {
                self.social_out.push_back(SocialEvent::GuildInvited {
                    guild: "Red Lanterns".into(),
                    from: "Isolde".into(),
                });
            }
            "friend_online" => {
                let friends = self.circle.state.friends.iter_mut();
                for friend in friends.filter(|f| f.name == "Wendelin") {
                    *friend = member("Wendelin", Some("meadow"));
                }
                self.notice(SocialNotice::FriendOnline {
                    name: "Wendelin".into(),
                });
                self.send_state();
            }
            "too_fast" => {
                let reason = ChatError::RateLimited;
                self.social_out
                    .push_back(SocialEvent::ChatRejected { reason });
            }
            _ => return false,
        }
        true
    }
}

fn remove(group: &mut Option<GroupView>, name: &str) {
    if let Some(group) = group {
        group.members.retain(|m| m.name != name);
    }
}
