//! Wire contract between the game client and the gateway.
//!
//! Everything a client and the backend say to each other over QUIC is defined
//! here. The encoding is `postcard` (compact binary). Enum variant ORDER is
//! part of the wire format: only append variants, never reorder or remove,
//! and bump [`PROTOCOL_VERSION`] on any change.
//!
//! Transport layout (see docs/architecture.md, "Networking"):
//! * Gameplay stream: the first bidirectional QUIC stream opened by the
//!   client. Carries length-prefixed frames of [`ClientMsg`] / [`ServerMsg`].
//! * Social stream: the second bidirectional QUIC stream opened by the client
//!   (after `HelloOk`). Carries length-prefixed frames of [`SocialRequest`] /
//!   [`SocialEvent`]: chat, friends, ignore, parties, guilds.
//! * Datagrams: [`ClientDatagram`] / [`ServerDatagram`], movement only.
//!
//! Things of the game (items, monsters, maps, ...) are named by their ids
//! only, never by the text keys of the data files. Both sides look up the
//! rest in their own copy of `data/`. A decoded id can be one that does not
//! exist: the server refuses the request, the client shows a placeholder.
//!
//! Only the lead changes this crate.

pub mod codec;
mod messages;
mod social;

pub use codec::{decode, encode, encode_frame, CodecError, FrameReader};
pub use ids::{ActivityId, ItemId, MapId, MonsterId, NpcId, ObjectId, PersonId, SkillId, StoryId};
pub use messages::*;
pub use social::*;

/// Bumped on every wire change. Checked in `ClientMsg::Hello`.
pub const PROTOCOL_VERSION: u16 = 7;

/// QUIC ALPN identifier.
pub const ALPN: &[u8] = b"mmo-game";

/// Simulation rate of every core. The client predicts its own movement with
/// the same fixed step.
pub const TICK_HZ: u32 = 20;
pub const TICK_DT: f32 = 1.0 / TICK_HZ as f32;

/// Largest frame body the gateway accepts from a client, in bytes.
pub const MAX_CLIENT_FRAME: usize = 2048;
/// Largest frame body a client accepts from the gateway, in bytes.
pub const MAX_SERVER_FRAME: usize = 256 * 1024;
/// Largest datagram the gateway accepts from a client, in bytes.
pub const MAX_CLIENT_DATAGRAM: usize = 512;

/// A client repeats its newest inputs in each movement datagram so that a
/// single lost datagram does not lose an input.
pub const MAX_INPUTS_PER_DATAGRAM: usize = 4;

pub const MIN_NAME_LEN: usize = 3;
pub const MAX_NAME_LEN: usize = 16;
pub const MAX_CHARACTERS_PER_ACCOUNT: usize = 4;

/// Bag size. Mirrored by a CHECK constraint in the database schema and by
/// `rules::BAG_SLOTS`.
pub const BAG_SLOTS: u16 = 30;

/// A conversation begins with somebody at most this far away, in metres, and
/// ends when the player is farther than `TALK_BREAK_RANGE`.
pub const TALK_RANGE: f32 = 4.0;
pub const TALK_BREAK_RANGE: f32 = 6.0;
/// An object can be used by a player at most this far away, in metres.
pub const USE_RANGE: f32 = 3.0;
/// Most answers or topics to choose from at once.
pub const MAX_TALK_OPTIONS: usize = 32;
/// Longest line, answer or notice, in characters. The server cuts longer ones.
pub const MAX_TALK_TEXT: usize = 2000;

/// Character and account names: 3..=16 ASCII letters or digits, starting with
/// a letter. Used by both the client (early feedback) and the servers
/// (authoritative).
pub fn is_valid_name(name: &str) -> bool {
    let len = name.len();
    (MIN_NAME_LEN..=MAX_NAME_LEN).contains(&len)
        && name.chars().all(|c| c.is_ascii_alphanumeric())
        && name.chars().next().is_some_and(|c| c.is_ascii_alphabetic())
}
