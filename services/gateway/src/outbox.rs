//! Sends frames on a client's gameplay stream from its own task, so that a
//! client that reads slowly delays nobody else.

use std::time::Duration;

use protocol::{ServerMsg, MAX_SERVER_FRAME};
use tokio::sync::mpsc;
use tokio::task::JoinHandle;

/// Frames waiting for a slow client before it is given up.
const CAPACITY: usize = 2048;

/// The client is too slow or its stream is gone; the connection has to end.
#[derive(Debug)]
pub struct Stuck;

pub struct Outbox {
    frames: mpsc::Sender<Vec<u8>>,
    writer: JoinHandle<()>,
}

impl Outbox {
    pub fn new(mut stream: quinn::SendStream) -> Self {
        let (frames, mut queue) = mpsc::channel::<Vec<u8>>(CAPACITY);
        // Before anything on the social stream, whose priority is 0.
        let _ = stream.set_priority(1);
        let writer = tokio::spawn(async move {
            while let Some(frame) = queue.recv().await {
                if stream.write_all(&frame).await.is_err() {
                    return;
                }
            }
            // Wait until the client has everything: closing the connection
            // discards data that is still in flight.
            if stream.finish().is_ok() {
                let _ = stream.stopped().await;
            }
        });
        Self { frames, writer }
    }

    pub fn send(&self, msg: &ServerMsg) -> Result<(), Stuck> {
        match protocol::encode_frame(msg) {
            Ok(frame) => self.frames.try_send(frame).map_err(|_| Stuck),
            Err(e) => {
                tracing::error!("cannot encode a message: {e}");
                Ok(())
            }
        }
    }

    /// Sends an already encoded `ServerMsg`.
    pub fn send_encoded(&self, body: &[u8]) -> Result<(), Stuck> {
        let len = match u32::try_from(body.len()) {
            Ok(len) if body.len() <= MAX_SERVER_FRAME => len,
            _ => {
                tracing::error!(
                    bytes = body.len(),
                    "a core sent a message that is too large; dropped"
                );
                return Ok(());
            }
        };
        let mut frame = Vec::with_capacity(4 + body.len());
        frame.extend_from_slice(&len.to_le_bytes());
        frame.extend_from_slice(body);
        self.frames.try_send(frame).map_err(|_| Stuck)
    }

    /// Delivers what is queued, but waits no longer than `limit`.
    pub async fn finish(self, limit: Duration) {
        let Self { frames, mut writer } = self;
        drop(frames);
        if tokio::time::timeout(limit, &mut writer).await.is_err() {
            writer.abort();
        }
    }
}
