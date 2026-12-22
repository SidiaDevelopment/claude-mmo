//! The social stream (docs/architecture.md, section 16): chat, friends,
//! parties and guilds, on a second stream so that they never delay the game.
//!
//! The stream is opened by the first request, because the gateway does not
//! see a stream before its first bytes. If the gateway ends the stream, the
//! game goes on, and the next request opens a new one.

use protocol::{FrameReader, SocialEvent, SocialRequest, MAX_SERVER_FRAME, MAX_SOCIAL_FRAME};
use quinn::{Connection, ReadError, RecvStream, SendStream, VarInt, WriteError};
use tokio::sync::mpsc;

use crate::session::{CloseReason, SendError, Shared};

pub(crate) fn encode_request(request: &SocialRequest) -> Result<Vec<u8>, SendError> {
    let frame = protocol::encode_frame(request).map_err(|_| SendError::Encode)?;
    let len = frame.len().saturating_sub(4);
    if len > MAX_SOCIAL_FRAME {
        return Err(SendError::TooLarge {
            len,
            max: MAX_SOCIAL_FRAME,
        });
    }
    Ok(frame)
}

/// Why reading or writing one stream stopped.
enum End {
    /// Only this stream is over.
    Stream,
    /// The whole connection is over; the gameplay stream finds out why.
    Connection,
    BadData(String),
}

/// Returns only if the server sends something invalid.
pub(crate) async fn run(
    conn: &Connection,
    mut requests: mpsc::Receiver<Vec<u8>>,
    shared: &Shared,
) -> CloseReason {
    // A request that did not get through completely when its stream ended.
    // The server cannot have acted on it, so it is safe to send it again, but
    // only once: a server that refuses every stream must not cause a loop.
    let mut unsent = None;
    loop {
        let retried = unsent.is_some();
        let mut current = match unsent.take() {
            Some(frame) => Some(frame),
            None => requests.recv().await,
        };
        if current.is_none() {
            break;
        }
        let Ok((mut send, recv)) = conn.open_bi().await else {
            break;
        };
        let mut sent = 0usize;
        let end = tokio::select! {
            end = read(recv, shared) => end,
            end = write(&mut send, &mut current, &mut requests, &mut sent) => end,
        };
        // Harmless if the stream is already closed.
        let _ = send.reset(VarInt::from_u32(0));
        match end {
            End::Stream => tracing::debug!(sent, "the server ended the social stream"),
            End::Connection => break,
            End::BadData(what) => return CloseReason::BadServerData(what),
        }
        if retried && sent == 0 {
            tracing::debug!("gave up a social request: two streams ended before it was sent");
        } else {
            unsent = current;
        }
    }
    std::future::pending().await
}

/// `current` is the request being written, and stays set until all of it has
/// been handed to the connection.
async fn write(
    send: &mut SendStream,
    current: &mut Option<Vec<u8>>,
    requests: &mut mpsc::Receiver<Vec<u8>>,
    sent: &mut usize,
) -> End {
    loop {
        if current.is_none() {
            *current = requests.recv().await;
        }
        let Some(frame) = current else {
            // The session is gone, and this task with it in a moment.
            return std::future::pending().await;
        };
        match send.write_all(frame).await {
            Ok(()) => {
                *current = None;
                *sent += 1;
            }
            Err(WriteError::ConnectionLost(_)) => return End::Connection,
            Err(_) => return End::Stream,
        }
    }
}

async fn read(mut recv: RecvStream, shared: &Shared) -> End {
    let mut frames = FrameReader::new(MAX_SERVER_FRAME);
    let bad = |e: protocol::CodecError| End::BadData(format!("social event: {e}"));
    loop {
        loop {
            let event = match frames.next_frame() {
                Ok(None) => break,
                Ok(Some(body)) => protocol::decode::<SocialEvent>(&body),
                Err(e) => Err(e),
            };
            match event {
                Ok(event) => shared.push_social(event).await,
                Err(e) => return bad(e),
            }
        }
        match recv.read_chunk(64 * 1024, true).await {
            Ok(Some(chunk)) => frames.push(&chunk.bytes),
            Err(ReadError::ConnectionLost(_)) => return End::Connection,
            Ok(None) | Err(_) => return End::Stream,
        }
    }
}
