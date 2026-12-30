//! Encoding helpers. No I/O: callers own the sockets.
//!
//! Stream framing: `u32` little-endian body length, then the postcard body.
//! Datagrams are a bare postcard body.

use serde::{de::DeserializeOwned, Serialize};

#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum CodecError {
    #[error("message could not be encoded")]
    Encode,
    #[error("message could not be decoded")]
    Decode,
    #[error("message has {0} trailing bytes")]
    TrailingBytes(usize),
    #[error("frame of {len} bytes exceeds the limit of {max}")]
    FrameTooLarge { len: usize, max: usize },
}

/// Encodes a message body (no length prefix). Use for datagrams and for
/// payloads carried inside gRPC envelopes.
pub fn encode<T: Serialize>(msg: &T) -> Result<Vec<u8>, CodecError> {
    postcard::to_stdvec(msg).map_err(|_| CodecError::Encode)
}

/// Encodes a message as one stream frame (length prefix + body).
pub fn encode_frame<T: Serialize>(msg: &T) -> Result<Vec<u8>, CodecError> {
    let body = encode(msg)?;
    let len = u32::try_from(body.len()).map_err(|_| CodecError::Encode)?;
    let mut out = Vec::with_capacity(body.len() + 4);
    out.extend_from_slice(&len.to_le_bytes());
    out.extend_from_slice(&body);
    Ok(out)
}

/// Decodes a message body. Never panics on hostile input. The whole slice
/// must be consumed.
pub fn decode<T: DeserializeOwned>(bytes: &[u8]) -> Result<T, CodecError> {
    let (value, rest) = postcard::take_from_bytes::<T>(bytes).map_err(|_| CodecError::Decode)?;
    if rest.is_empty() {
        Ok(value)
    } else {
        Err(CodecError::TrailingBytes(rest.len()))
    }
}

/// Incremental splitter of a byte stream into frame bodies.
///
/// Feed it whatever the stream delivers with [`FrameReader::push`], then call
/// [`FrameReader::next_frame`] until it returns `Ok(None)`. A frame whose
/// declared length exceeds `max_frame` is an error; the caller must then close
/// the connection (the reader does not resynchronise).
#[derive(Debug)]
pub struct FrameReader {
    buf: Vec<u8>,
    max_frame: usize,
}

impl FrameReader {
    pub fn new(max_frame: usize) -> Self {
        Self {
            buf: Vec::new(),
            max_frame,
        }
    }

    pub fn push(&mut self, bytes: &[u8]) {
        self.buf.extend_from_slice(bytes);
    }

    /// Bytes buffered but not yet returned as a frame.
    pub fn buffered(&self) -> usize {
        self.buf.len()
    }

    pub fn next_frame(&mut self) -> Result<Option<Vec<u8>>, CodecError> {
        if self.buf.len() < 4 {
            return Ok(None);
        }
        let len = u32::from_le_bytes([self.buf[0], self.buf[1], self.buf[2], self.buf[3]]) as usize;
        if len > self.max_frame {
            return Err(CodecError::FrameTooLarge {
                len,
                max: self.max_frame,
            });
        }
        if self.buf.len() < 4 + len {
            return Ok(None);
        }
        let frame = self.buf[4..4 + len].to_vec();
        self.buf.drain(..4 + len);
        Ok(Some(frame))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::*;
    use proptest::prelude::*;

    #[test]
    fn frame_round_trip_split_across_reads() {
        let msg = ClientMsg::CreateCharacter {
            name: "Alice".into(),
        };
        let frame = encode_frame(&msg).unwrap();
        let mut reader = FrameReader::new(MAX_CLIENT_FRAME);
        for b in &frame[..frame.len() - 1] {
            reader.push(&[*b]);
            assert_eq!(reader.next_frame().unwrap(), None);
        }
        reader.push(&frame[frame.len() - 1..]);
        let body = reader.next_frame().unwrap().unwrap();
        assert_eq!(decode::<ClientMsg>(&body).unwrap(), msg);
        assert_eq!(reader.next_frame().unwrap(), None);
    }

    /// Ids of a core that runs one area are large: the area is in the upper bits.
    #[test]
    fn what_the_view_of_the_cores_needs_survives() {
        let owners = vec![(EntityId(1), 0), (EntityId(9 << 28 | 12_345), 8)];
        for msg in [
            ServerMsg::Owners(owners),
            ServerMsg::CoreInfo {
                area: 8,
                core: "core-a8".into(),
            },
        ] {
            assert_eq!(decode::<ServerMsg>(&encode(&msg).unwrap()).unwrap(), msg);
        }
        let on = ClientMsg::DebugCores(true);
        assert_eq!(decode::<ClientMsg>(&encode(&on).unwrap()).unwrap(), on);
    }

    #[test]
    fn oversized_frame_is_rejected() {
        let mut reader = FrameReader::new(16);
        reader.push(&1000u32.to_le_bytes());
        assert!(matches!(
            reader.next_frame(),
            Err(CodecError::FrameTooLarge { .. })
        ));
    }

    #[test]
    fn trailing_bytes_are_rejected() {
        let mut body = encode(&ClientMsg::ListCharacters).unwrap();
        body.push(0);
        assert_eq!(
            decode::<ClientMsg>(&body),
            Err(CodecError::TrailingBytes(1))
        );
    }

    /// An id travels as its number alone, in one to three bytes. Whether
    /// there is such a thing is for the receiver to check.
    #[test]
    fn ids_travel_as_numbers() {
        for (id, bytes) in [(1, 1), (127, 1), (128, 2), (u16::MAX, 3), (0, 1)] {
            assert_eq!(encode(&ItemId(id)).unwrap().len(), bytes, "{id}");
            let msg = GameRequest::UseSkill {
                skill: SkillId(id),
                target: None,
            };
            let body = encode(&msg).unwrap();
            assert_eq!(decode::<GameRequest>(&body).unwrap(), msg);
        }
    }

    /// New messages are appended: what older ones look like stays the same.
    #[test]
    fn conversations_and_quests_travel() {
        let requests = [
            (GameRequest::CancelLogout, vec![9]),
            (
                GameRequest::Talk {
                    target: EntityId(5),
                },
                vec![10, 5],
            ),
            (GameRequest::TalkContinue, vec![11]),
            (GameRequest::TalkChoose { option: 255 }, vec![12, 255]),
            (GameRequest::TalkLeave, vec![13]),
            (
                GameRequest::Use {
                    object: ObjectId(2),
                },
                vec![14, 2],
            ),
            (
                GameRequest::AnswerQuest {
                    story: StoryId(6),
                    accept: true,
                },
                vec![15, 6, 1],
            ),
        ];
        for (request, bytes) in requests {
            assert_eq!(encode(&request).unwrap(), bytes);
            assert_eq!(decode::<GameRequest>(&bytes).unwrap(), request);
        }
        let events = [
            GameEvent::TalkLine {
                speaker: TalkSpeaker::Entity(EntityId(7)),
                text: "Größe".into(),
            },
            GameEvent::TalkEnded {
                shop: Some(EntityId(7)),
            },
            GameEvent::Quest {
                story: StoryId(3),
                phase: QuestPhase::Active,
                stage: Some(10),
                counts: vec![3, 0],
                values: vec![-7, i64::MAX],
                time_left: Some(90),
            },
            GameEvent::Notice { text: "Hm.".into() },
            GameEvent::Marks {
                marks: vec![(EntityId(7), Mark::HandIn), (EntityId(8), Mark::Nothing)],
            },
            GameEvent::Useful {
                objects: vec![ObjectId(2)],
            },
            GameEvent::QuestOffered {
                story: StoryId(6),
                from: "Robin".into(),
                seconds: 30,
            },
            GameEvent::StoriesReloaded,
        ];
        for event in events {
            let msg = ServerMsg::Game(event);
            assert_eq!(decode::<ServerMsg>(&encode(&msg).unwrap()).unwrap(), msg);
        }
    }

    /// The most that there can be to choose from fits into a frame.
    #[test]
    fn the_largest_choice_fits() {
        let msg = ServerMsg::Game(GameEvent::TalkOptions {
            options: vec!["€".repeat(MAX_TALK_TEXT); MAX_TALK_OPTIONS],
        });
        assert!(encode(&msg).unwrap().len() <= MAX_SERVER_FRAME);
    }

    proptest! {
        #[test]
        fn garbage_never_panics(bytes in proptest::collection::vec(any::<u8>(), 0..600)) {
            let _ = decode::<ClientMsg>(&bytes);
            let _ = decode::<ServerMsg>(&bytes);
            let _ = decode::<ClientDatagram>(&bytes);
            let _ = decode::<ServerDatagram>(&bytes);
            let _ = decode::<GameRequest>(&bytes);
            let _ = decode::<MoveUpdate>(&bytes);
            let _ = decode::<SocialRequest>(&bytes);
            let _ = decode::<SocialEvent>(&bytes);
            let mut reader = FrameReader::new(MAX_CLIENT_FRAME);
            reader.push(&bytes);
            while let Ok(Some(_)) = reader.next_frame() {}
        }
    }
}
