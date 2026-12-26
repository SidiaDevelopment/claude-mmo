//! The social stream: chat, friends, ignore, parties and guilds.
//!
//! Everything here is about *characters* (not accounts) and is only
//! available while the character is in the world. Other players are always
//! named by character name; names are matched without regard to case.

use ids::MapId;
use serde::{Deserialize, Serialize};

/// Longest chat message, in bytes of UTF-8.
pub const MAX_CHAT_LEN: usize = 200;
pub const MAX_FRIENDS: usize = 50;
pub const MAX_IGNORES: usize = 50;
pub const MAX_PARTY_SIZE: usize = 5;
pub const MAX_GUILD_SIZE: usize = 50;
pub const MIN_GUILD_NAME_LEN: usize = 3;
pub const MAX_GUILD_NAME_LEN: usize = 20;
/// Largest social frame body the gateway accepts from a client, in bytes.
pub const MAX_SOCIAL_FRAME: usize = 1024;

/// Guild names: 3..=20 characters, ASCII letters and digits with single
/// spaces between words.
pub fn is_valid_guild_name(name: &str) -> bool {
    let len = name.len();
    (MIN_GUILD_NAME_LEN..=MAX_GUILD_NAME_LEN).contains(&len)
        && name.chars().all(|c| c.is_ascii_alphanumeric() || c == ' ')
        && !name.starts_with(' ')
        && !name.ends_with(' ')
        && !name.contains("  ")
}

/// Chat text rules: 1..=MAX_CHAT_LEN bytes, no control characters, not only
/// whitespace.
pub fn is_valid_chat_text(text: &str) -> bool {
    !text.is_empty()
        && text.len() <= MAX_CHAT_LEN
        && !text.chars().any(char::is_control)
        && !text.trim().is_empty()
}

// ---------------------------------------------------------------------------
// Client -> server
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum SocialRequest {
    /// Say something. Delivered back to the sender too (as confirmation),
    /// except whispers, which come back as `ChatScope::WhisperTo`.
    Chat {
        channel: ChatChannel,
        text: String,
    },

    /// Ask for a fresh `SocialEvent::State`.
    Refresh,

    FriendAdd {
        name: String,
    },
    FriendRemove {
        name: String,
    },
    IgnoreAdd {
        name: String,
    },
    IgnoreRemove {
        name: String,
    },

    /// Invite a player to this player's party (creating one if needed).
    /// Only the leader may invite once the party exists.
    PartyInvite {
        name: String,
    },
    /// Answer the invitation from `from`.
    PartyAccept {
        from: String,
    },
    PartyDecline {
        from: String,
    },
    PartyLeave,
    /// Leader only.
    PartyKick {
        name: String,
    },

    GuildCreate {
        name: String,
    },
    /// Leader only.
    GuildInvite {
        name: String,
    },
    /// Answer the invitation to the guild named `guild`.
    GuildAccept {
        guild: String,
    },
    GuildDecline {
        guild: String,
    },
    GuildLeave,
    /// Leader only.
    GuildKick {
        name: String,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum ChatChannel {
    /// Everyone online.
    Global,
    /// Everyone on the sender's map.
    Map,
    Party,
    Guild,
    /// One online player, by character name.
    Whisper {
        to: String,
    },
}

// ---------------------------------------------------------------------------
// Server -> client
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum SocialEvent {
    Chat {
        scope: ChatScope,
        from: String,
        text: String,
    },
    /// A chat message by this player was not delivered.
    ChatRejected {
        reason: ChatError,
    },
    /// The complete social state of this player. Sent when the character
    /// enters the world, on `Refresh`, and whenever anything in it changes
    /// (including friends or members coming online or changing map).
    State(Box<SocialState>),
    PartyInvited {
        from: String,
    },
    GuildInvited {
        guild: String,
        from: String,
    },
    /// A social request by this player could not be done.
    RequestFailed {
        error: SocialError,
    },
    /// Something worth a line in the chat log.
    Notice(SocialNotice),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum ChatScope {
    Global,
    Map,
    Party,
    Guild,
    /// A whisper received from `from`.
    Whisper,
    /// Confirmation of a whisper this player sent; `from` is this player.
    WhisperTo {
        to: String,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ChatError {
    /// Too many messages; try again in a moment.
    RateLimited,
    /// Empty, too long, or containing control characters.
    InvalidText,
    NotInParty,
    NotInGuild,
    /// Whisper target unknown or offline. (Also the answer when the target
    /// ignores the sender, so ignoring cannot be detected.)
    NoSuchPlayer,
    /// The character is not in the world.
    NotInWorld,
    /// The chat service (or, for party and guild chat, the social service)
    /// is not reachable right now.
    Unavailable,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum SocialError {
    NoSuchPlayer,
    /// The other player must be online for this.
    Offline,
    /// A player cannot befriend, ignore, invite or kick themselves.
    SelfTarget,
    AlreadyListed,
    NotListed,
    ListFull,
    /// The invited player is already in a party / guild.
    AlreadyInGroup,
    GroupFull,
    NotLeader,
    NotInParty,
    NotInGuild,
    /// This player is already in a guild (`GuildCreate`, `GuildAccept`).
    AlreadyInGuild,
    InvalidName,
    NameTaken,
    /// No such invitation (never sent, answered already, or expired).
    NoInvite,
    NotInWorld,
    /// The social service is not reachable right now.
    Unavailable,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum SocialNotice {
    FriendOnline { name: String },
    FriendOffline { name: String },
    PartyJoined { name: String },
    PartyLeft { name: String },
    PartyKicked { name: String },
    PartyDisbanded,
    PartyInviteDeclined { name: String },
    GuildJoined { name: String },
    GuildLeft { name: String },
    GuildKicked { name: String },
    GuildInviteDeclined { name: String },
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct SocialState {
    pub friends: Vec<MemberView>,
    pub ignores: Vec<String>,
    pub party: Option<GroupView>,
    pub guild: Option<GroupView>,
}

/// A party or a guild as its members see it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GroupView {
    /// Guild name; empty for a party.
    pub name: String,
    pub leader: String,
    pub members: Vec<MemberView>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MemberView {
    pub name: String,
    pub online: bool,
    /// The map the character is on, when online.
    pub map: Option<MapId>,
}
