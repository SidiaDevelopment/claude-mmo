//! The one place where the client touches the social stream.
//!
//! `netclient` does not offer that stream yet. Wanted from it:
//!
//! ```text
//! Session::send_social(&self, request: &SocialRequest) -> Result<(), SendError>
//! Event::Social(SocialEvent)    // from Session::try_event, in between the others
//! ```
//!
//! with the stream opened by the first `send_social` (the client sends
//! `Refresh` as soon as a character is in the world). Then this file goes
//! away: `Network::send_social` calls the session and `Network::poll` turns
//! `Event::Social` into `NetEvent::Social`.
//!
//! Until then every request is answered as if the services were down, so the
//! player is told instead of waiting for nothing.

use std::collections::VecDeque;

use protocol::{ChatError, SocialError, SocialEvent, SocialRequest};

#[derive(Default)]
pub struct SocialLink {
    answers: VecDeque<SocialEvent>,
}

impl SocialLink {
    pub fn send(&mut self, request: &SocialRequest) {
        self.answers.extend(match request {
            // Not asked for by the player: nothing to explain.
            SocialRequest::Refresh => None,
            SocialRequest::Chat { .. } => Some(SocialEvent::ChatRejected {
                reason: ChatError::Unavailable,
            }),
            _ => Some(SocialEvent::RequestFailed {
                error: SocialError::Unavailable,
            }),
        });
    }

    pub fn poll(&mut self) -> Option<SocialEvent> {
        self.answers.pop_front()
    }
}
