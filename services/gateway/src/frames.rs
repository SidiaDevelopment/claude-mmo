//! Reads length-prefixed frames from a client's stream.

use protocol::FrameReader;
use quinn::RecvStream;

pub struct Frames {
    stream: RecvStream,
    reader: FrameReader,
}

pub enum FrameError {
    /// Oversized frame, or the stream ended inside one.
    Malformed,
    /// The client closed the stream or the connection.
    Closed,
}

impl Frames {
    pub fn new(stream: RecvStream, max_frame: usize) -> Self {
        Self {
            stream,
            reader: FrameReader::new(max_frame),
        }
    }

    /// Cancel-safe: received bytes are in `reader` before the next await.
    pub async fn next(&mut self) -> Result<Vec<u8>, FrameError> {
        loop {
            match self.reader.next_frame() {
                Ok(Some(frame)) => return Ok(frame),
                Ok(None) => {}
                Err(_) => return Err(FrameError::Malformed),
            }
            match self.stream.read_chunk(2048, true).await {
                Ok(Some(chunk)) => self.reader.push(&chunk.bytes),
                Ok(None) if self.reader.buffered() > 0 => return Err(FrameError::Malformed),
                Ok(None) | Err(_) => return Err(FrameError::Closed),
            }
        }
    }
}
