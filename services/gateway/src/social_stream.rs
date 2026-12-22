//! A client's social stream: chat, friends, parties and guilds.
//!
//! Its events wait in a queue of their own. A client that does not read them
//! loses the oldest ones; nobody waits for it, and its gameplay goes on.

use std::collections::VecDeque;
use std::sync::{Arc, Mutex};

use protocol::{SocialEvent, MAX_SERVER_FRAME, MAX_SOCIAL_FRAME};
use quinn::{RecvStream, SendStream};
use tokio::sync::Notify;
use tokio_util::task::AbortOnDropHandle;

use crate::frames::{FrameError, Frames};

/// Events waiting for a client that reads slowly, or that has not opened its
/// social stream yet.
const CAPACITY: usize = 256;

/// The events for one client. Outlives its social streams.
#[derive(Clone, Default)]
pub struct SocialQueue(Arc<Queue>);

#[derive(Default)]
struct Queue {
    /// Encoded `SocialEvent`s.
    events: Mutex<VecDeque<Vec<u8>>>,
    added: Notify,
}

impl SocialQueue {
    pub fn push(&self, event: &SocialEvent) {
        match protocol::encode(event) {
            Ok(event) => self.push_encoded(event),
            Err(e) => tracing::error!("cannot encode a social event: {e}"),
        }
    }

    pub fn push_encoded(&self, event: Vec<u8>) {
        if event.len() > MAX_SERVER_FRAME {
            tracing::error!(bytes = event.len(), "social event too large; dropped");
            return;
        }
        let mut events = self.events();
        if events.len() >= CAPACITY {
            // The oldest: a later `State` makes the earlier ones obsolete.
            events.pop_front();
        }
        events.push_back(event);
        drop(events);
        self.0.added.notify_one();
    }

    fn events(&self) -> std::sync::MutexGuard<'_, VecDeque<Vec<u8>>> {
        self.0.events.lock().unwrap_or_else(|e| e.into_inner())
    }

    async fn pop(&self) -> Vec<u8> {
        loop {
            if let Some(event) = self.events().pop_front() {
                return event;
            }
            self.0.added.notified().await;
        }
    }
}

/// An open social stream. Dropping it closes the stream.
pub struct SocialStream {
    frames: Frames,
    _writer: AbortOnDropHandle<()>,
}

impl SocialStream {
    pub fn new(mut send: SendStream, recv: RecvStream, queue: SocialQueue) -> Self {
        let writer = tokio::spawn(async move {
            loop {
                let event = queue.pop().await;
                // `push_encoded` limits the length, so this cannot truncate.
                let len = event.len() as u32;
                if send.write_all(&len.to_le_bytes()).await.is_err()
                    || send.write_all(&event).await.is_err()
                {
                    return;
                }
            }
        });
        Self {
            frames: Frames::new(recv, MAX_SOCIAL_FRAME),
            _writer: AbortOnDropHandle::new(writer),
        }
    }
}

/// The next frame of the stream; waits forever if there is no stream.
pub async fn next_frame(stream: &mut Option<SocialStream>) -> Result<Vec<u8>, FrameError> {
    match stream {
        Some(stream) => stream.frames.next().await,
        None => std::future::pending().await,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn keeps_the_newest_events_in_order() {
        let queue = SocialQueue::default();
        for i in 0..CAPACITY as u32 + 10 {
            queue.push_encoded(i.to_le_bytes().to_vec());
        }
        queue.push_encoded(vec![0; MAX_SERVER_FRAME + 1]);
        for i in 10..CAPACITY as u32 + 10 {
            assert_eq!(queue.pop().await, i.to_le_bytes());
        }
        let waiting = tokio::spawn({
            let queue = queue.clone();
            async move { queue.pop().await }
        });
        tokio::task::yield_now().await;
        queue.push_encoded(vec![7]);
        assert_eq!(waiting.await.unwrap(), [7]);
    }
}
