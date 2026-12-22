//! What a bot does on the social stream while it plays: talks now and then,
//! and forms parties with players it meets.

use std::time::Duration;

use protocol::{ChatChannel, EntityKind, SocialRequest};
use rand::seq::IteratorRandom;
use rand::RngExt;
use tokio::time::Instant;

use crate::view::WorldView;

#[derive(Debug, Default)]
pub struct Chatter {
    introduced: bool,
    /// Invitations answered so far.
    answered: usize,
    next: Option<Instant>,
}

impl Chatter {
    /// The gateway sends social events only to those who have asked once per
    /// connection.
    pub fn reconnected(&mut self) {
        self.introduced = false;
    }

    pub fn decide(&mut self, view: &WorldView, now: Instant) -> Option<SocialRequest> {
        view.me.as_ref()?;
        if !std::mem::replace(&mut self.introduced, true) {
            return Some(SocialRequest::Refresh);
        }
        let social = &view.social;
        if let Some(from) = social.party_invites.get(self.answered) {
            self.answered += 1;
            return Some(SocialRequest::PartyAccept { from: from.clone() });
        }
        let mut rng = rand::rng();
        let pause = Duration::from_secs(rng.random_range(15..45));
        let next = *self.next.get_or_insert(now + pause);
        if now < next {
            return None;
        }
        self.next = Some(now + pause);
        let party = social.state.as_ref().and_then(|s| s.party.as_ref());
        let say = |channel| SocialRequest::Chat {
            channel,
            text: format!("message {}", rand::random::<u16>()),
        };
        let neighbour = view.entities.values().filter_map(|e| match &e.kind {
            EntityKind::Player { name, .. } => Some(name.clone()),
            _ => None,
        });
        let neighbour = neighbour.choose(&mut rng);
        Some(match (rng.random_range(0..4), neighbour) {
            (0, Some(name)) if party.is_none() => SocialRequest::PartyInvite { name },
            (0, _) if party.is_some() => say(ChatChannel::Party),
            (1, Some(to)) => say(ChatChannel::Whisper { to }),
            (2, _) => say(ChatChannel::Global),
            _ => say(ChatChannel::Map),
        })
    }
}
