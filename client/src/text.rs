//! Plain words for everything that can go wrong. All texts shown for protocol
//! and network errors are here.

use netclient::{CloseReason, ConnectError, LoginError};
use protocol::{
    ActionError, ActionKind, ChatError, HelloReject, ItemError, KickReason, LeaveReason,
    LogoutCancel, LogoutEvent, ShopError, SocialError, SocialNotice, TradeClosed, TradeError,
    WorldError, MAX_CHARACTERS_PER_ACCOUNT, MAX_CHAT_LEN, MAX_GUILD_NAME_LEN, MAX_NAME_LEN,
    MIN_GUILD_NAME_LEN, MIN_NAME_LEN,
};

const NAME_RULE_HINT: &str = "letters and digits only, starting with a letter";

pub fn name_rule() -> String {
    format!("{MIN_NAME_LEN} to {MAX_NAME_LEN} characters, {NAME_RULE_HINT}")
}

pub fn login_error(error: &LoginError) -> String {
    match error {
        LoginError::InvalidUsername => {
            format!("That user name is not allowed. Use {}.", name_rule())
        }
        LoginError::InvalidPassword => {
            "That password is not allowed. Use 8 to 128 characters.".into()
        }
        LoginError::UsernameTaken => {
            "That user name is already taken. Choose another one, or log in.".into()
        }
        LoginError::InvalidCredentials => "Wrong user name or password.".into(),
        LoginError::InvalidKey => {
            "You are not logged in on this computer any more. Enter your password.".into()
        }
        LoginError::RateLimited => "Too many attempts. Wait a minute and try again.".into(),
        LoginError::UnexpectedAnswer { status, .. } => {
            format!("The login server has a problem (status {status}). Try again later.")
        }
        LoginError::BadAddress(e) => format!("The login server address is wrong: {e}"),
        LoginError::Tls(e) => format!(
            "The login server could not prove its identity, so nothing was sent. \
             Is the certificate file (ca.pem) the right one? ({e})"
        ),
        LoginError::Unreachable(_) => {
            "Cannot reach the login server. Is it running, and are you online?".into()
        }
        LoginError::Timeout => "The login server did not answer in time. Try again.".into(),
        LoginError::Interrupted => "The login was interrupted. Try again.".into(),
    }
}

pub fn connect_error(error: &ConnectError) -> String {
    match error {
        ConnectError::BadAddress(e) => format!("The game server address is wrong: {e}"),
        ConnectError::Tls(e) => format!(
            "The game server could not prove its identity. \
             Is the certificate file (ca.pem) the right one? ({e})"
        ),
        ConnectError::Unreachable(_) => {
            "Cannot reach the game server. Is it running, and are you online?".into()
        }
        ConnectError::Timeout(_) => "The game server did not answer in time. Try again.".into(),
        ConnectError::Rejected(HelloReject::VersionMismatch { server_version }) => format!(
            "This client does not fit the server (client version {}, server version \
             {server_version}). Update the older one.",
            protocol::PROTOCOL_VERSION
        ),
        ConnectError::Rejected(HelloReject::BadTicket) => {
            "The login expired before the game server saw it. Log in again.".into()
        }
        ConnectError::Rejected(HelloReject::Unavailable) => {
            "The game server cannot check logins right now. Try again in a moment.".into()
        }
        ConnectError::Closed(reason) => close_reason(reason),
        ConnectError::Interrupted => "Connecting was interrupted. Try again.".into(),
    }
}

pub fn close_reason(reason: &CloseReason) -> String {
    match reason {
        CloseReason::Local => "You logged out.".into(),
        CloseReason::Kicked { reason, .. } => kick_reason(reason).into(),
        CloseReason::ServerClosed { .. } | CloseReason::StreamEnded => {
            "The game server closed the connection.".into()
        }
        CloseReason::BadServerData(_) => {
            "The game server sent something this client does not understand. \
             Client and server may be different versions."
                .into()
        }
        CloseReason::TimedOut | CloseReason::Lost(_) => {
            "The connection to the game server was lost.".into()
        }
    }
}

fn kick_reason(reason: &KickReason) -> &'static str {
    match reason {
        KickReason::LoggedInElsewhere => {
            "You were disconnected because your account logged in somewhere else."
        }
        KickReason::ProtocolViolation => {
            "You were disconnected because the server did not understand this client."
        }
        KickReason::RateLimited => {
            "You were disconnected because this client sent too much at once."
        }
        KickReason::ServerShutdown => "The game server is shutting down. Try again later.",
    }
}

/// `None` if the player asked for it and needs no explanation.
pub fn leave_reason(reason: &LeaveReason) -> Option<&'static str> {
    match reason {
        LeaveReason::Requested => None,
        LeaveReason::CoreUnavailable => {
            Some("The part of the world you were in went offline. Try again in a moment.")
        }
        LeaveReason::Removed => Some(
            "The server removed your character from the world. It was saved; you can enter again.",
        ),
        LeaveReason::TransferFailed => Some(
            "The way to the next place was blocked. Your character is safe; enter the world again.",
        ),
    }
}

pub fn world_error(error: &WorldError) -> String {
    match error {
        WorldError::InvalidName => format!("That name is not allowed. Use {}.", name_rule()),
        WorldError::NameTaken => "That name is already taken.".into(),
        WorldError::TooManyCharacters => {
            format!("You already have {MAX_CHARACTERS_PER_ACCOUNT} characters.")
        }
        WorldError::NoSuchCharacter => "That character does not exist.".into(),
        WorldError::AlreadyInWorld => "You are already in the world.".into(),
        WorldError::NotInWorld => "You are not in the world.".into(),
        WorldError::Unavailable => {
            "The world is not available right now. Try again in a moment.".into()
        }
        WorldError::Internal => "The server had a problem. Try again.".into(),
    }
}

pub fn action_error(action: ActionKind, error: ActionError) -> String {
    let what = match action {
        ActionKind::StartAttack => "attack",
        ActionKind::UseSkill => "use that skill",
        ActionKind::PickUp => "pick that up",
        ActionKind::Respawn => "respawn",
    };
    let why = match error {
        ActionError::InvalidTarget if action == ActionKind::PickUp => "it is gone",
        ActionError::InvalidTarget => "that target cannot be attacked",
        ActionError::OutOfRange => "it is too far away",
        ActionError::OnCooldown => "it is not ready yet",
        ActionError::UnknownSkill => "the server does not know it",
        ActionError::WrongState if action == ActionKind::Respawn => "you are not dead",
        ActionError::WrongState => "you are dead or on your way to another place",
        ActionError::NotYours => "it belongs to someone else",
        ActionError::BagFull => "your bag is full",
        ActionError::Busy => "the server is busy, try again",
        ActionError::NotEnoughMana => "you do not have enough mana",
        ActionError::SafeZone => "this is a safe place",
    };
    format!("You cannot {what}: {why}.")
}

/// `what` completes "Could not ...".
pub fn item_error(what: &str, error: ItemError) -> String {
    let why = match error {
        ItemError::NoSuchItem => "you no longer have it",
        ItemError::InvalidSlot => "there is no such slot",
        ItemError::NotEquippable => "it cannot be equipped",
        ItemError::WrongLocation => "it is not where it needs to be",
        ItemError::BagFull => "your bag is full",
        ItemError::Busy => "it is part of a trade, or another change is still being saved",
        ItemError::Failed => "the server could not save the change; nothing was lost",
        ItemError::NotUsable => "it cannot be used",
        ItemError::OnCooldown => "you have to wait a moment after the last potion",
        ItemError::WrongState => "you are dead or on your way to another place",
    };
    format!("Could not {what}: {why}.")
}

/// `what` completes "Could not ...".
pub fn shop_error(what: &str, error: ShopError) -> String {
    let why = match error {
        ShopError::InvalidNpc => "the merchant is not here any more",
        ShopError::OutOfRange => "the merchant is too far away",
        ShopError::NotSold => "the merchant does not deal in that",
        ShopError::InvalidQuantity => "you do not have that many",
        ShopError::NotEnoughGold => "you do not have enough gold",
        ShopError::BagFull => "your bag is full",
        ShopError::InvalidItem => "you no longer have it in your bag",
        ShopError::WrongState => "you are dead or on your way to another place",
        ShopError::Busy => "it is part of a trade, or another change is still being saved",
        ShopError::Failed => "the server could not save it; you kept your gold and items",
    };
    format!("Could not {what}: {why}.")
}

/// `partner`: the other player, if known.
pub fn trade_closed(reason: TradeClosed, partner: Option<&str>) -> String {
    let partner = partner.unwrap_or("the other player");
    match reason {
        TradeClosed::Completed => format!("Trade with {partner} completed."),
        TradeClosed::Cancelled => "The trade was cancelled. Nothing changed hands.".into(),
        TradeClosed::Declined => format!("No trade: {partner} declined."),
        TradeClosed::Expired => "The invitation to trade was not answered in time.".into(),
        TradeClosed::PartnerLeft => {
            format!("The trade ended because {partner} left. Nothing changed hands.")
        }
        TradeClosed::TooFar => {
            "The trade ended because you were too far apart. Nothing changed hands.".into()
        }
        TradeClosed::Died => {
            "The trade ended because one of you died. Nothing changed hands.".into()
        }
        TradeClosed::BagFull => "The trade did not happen: one of you has no room in the bag for \
             what they would get. Nothing changed hands."
            .into(),
        TradeClosed::Failed => {
            "The trade could not be saved, so it did not happen. Nothing changed hands.".into()
        }
    }
}

pub fn trade_error(error: TradeError) -> String {
    match error {
        TradeError::InvalidTarget => "You cannot trade with them right now.",
        TradeError::OutOfRange => "You are too far apart to trade. Walk closer.",
        TradeError::Busy => "One of you is already trading or busy. Try again in a moment.",
        TradeError::WrongState => "That trade is not possible any more.",
        TradeError::InvalidItem => "You can only offer things that are in your bag.",
        TradeError::NotEnoughGold => "You do not have that much gold.",
        TradeError::StaleVersion => {
            "The offer changed before you confirmed, so nothing was confirmed. Look at it again."
        }
    }
    .into()
}

pub fn chat_error(error: ChatError) -> String {
    match error {
        ChatError::RateLimited => {
            "You are writing too fast. Wait a few seconds; that message was not sent.".into()
        }
        ChatError::InvalidText => {
            format!("That message was not sent. Messages have 1 to {MAX_CHAT_LEN} characters.")
        }
        ChatError::NotInParty => "Not sent: you are not in a party.".into(),
        ChatError::NotInGuild => "Not sent: you are not in a guild.".into(),
        ChatError::NoSuchPlayer => "Not sent: there is no such player online.".into(),
        ChatError::NotInWorld => "Not sent: you are not in the world.".into(),
        ChatError::Unavailable => {
            "Chat is not available right now. The game goes on; try again later.".into()
        }
    }
}

pub fn guild_name_rule() -> String {
    format!(
        "{MIN_GUILD_NAME_LEN} to {MAX_GUILD_NAME_LEN} letters, digits or single spaces between them"
    )
}

pub fn social_error(error: SocialError) -> String {
    match error {
        SocialError::NoSuchPlayer => "There is no player with that name.".into(),
        SocialError::Offline => "That player is not online.".into(),
        SocialError::SelfTarget => "That is you.".into(),
        SocialError::AlreadyListed => "That player is already on the list.".into(),
        SocialError::NotListed => "That player is not on the list.".into(),
        SocialError::ListFull => "There is no room for another one.".into(),
        SocialError::AlreadyInGroup => "Already in a party. One has to leave it first.".into(),
        SocialError::GroupFull => "There is no room for another member.".into(),
        SocialError::NotLeader => "Only the leader can do that.".into(),
        SocialError::NotInParty => "Not in a party.".into(),
        SocialError::NotInGuild => "Not in a guild.".into(),
        SocialError::AlreadyInGuild => "Already in a guild. One has to leave it first.".into(),
        SocialError::InvalidName => {
            format!("That name is not allowed. Use {}.", guild_name_rule())
        }
        SocialError::NameTaken => "There is already a guild with that name.".into(),
        SocialError::NoInvite => "That invitation is over.".into(),
        SocialError::NotInWorld => "You are not in the world.".into(),
        SocialError::Unavailable => {
            "Friends, parties and guilds are not available right now. Try again later.".into()
        }
    }
}

/// `me`: the player's own name, to say "you".
pub fn notice(notice: &SocialNotice, me: &str) -> String {
    let who = |name: &str, yours: &str, theirs: &str| {
        if name.eq_ignore_ascii_case(me) {
            format!("You {yours}.")
        } else {
            format!("{name} {theirs}.")
        }
    };
    match notice {
        SocialNotice::FriendOnline { name } => format!("{name} is online now."),
        SocialNotice::FriendOffline { name } => format!("{name} went offline."),
        SocialNotice::PartyJoined { name } => who(name, "joined the party", "joined the party"),
        SocialNotice::PartyLeft { name } => who(name, "left the party", "left the party"),
        SocialNotice::PartyKicked { name } => who(
            name,
            "were removed from the party",
            "was removed from the party",
        ),
        SocialNotice::PartyDisbanded => "The party is over: nobody else is left.".into(),
        SocialNotice::PartyInviteDeclined { name } => {
            format!("{name} does not want to join your party.")
        }
        SocialNotice::GuildJoined { name } => who(name, "joined the guild", "joined the guild"),
        SocialNotice::GuildLeft { name } => who(name, "left the guild", "left the guild"),
        SocialNotice::GuildKicked { name } => who(
            name,
            "were removed from the guild",
            "was removed from the guild",
        ),
        SocialNotice::GuildInviteDeclined { name } => {
            format!("{name} does not want to join your guild.")
        }
    }
}

/// Why the player cannot leave the world, or not any more. `None` if it is
/// what the player wanted or explains itself.
pub fn logout_problem(event: &LogoutEvent) -> Option<String> {
    match event {
        LogoutEvent::InCombat { seconds_left } => Some(format!(
            "You cannot leave during combat ({seconds_left} s)."
        )),
        LogoutEvent::Cancelled {
            reason: LogoutCancel::Combat,
        } => Some("Leaving was interrupted: you are in combat.".to_owned()),
        LogoutEvent::Cancelled {
            reason: LogoutCancel::Requested | LogoutCancel::MapChange,
        }
        | LogoutEvent::Started { .. } => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn notices_say_you_to_the_player() {
        let joined = |name: &str| SocialNotice::PartyJoined { name: name.into() };
        assert_eq!(notice(&joined("Mira"), "Mira"), "You joined the party.");
        assert_eq!(notice(&joined("Bob"), "Mira"), "Bob joined the party.");
    }

    #[test]
    fn nothing_changed_hands_unless_it_did() {
        for reason in [
            TradeClosed::Cancelled,
            TradeClosed::PartnerLeft,
            TradeClosed::TooFar,
            TradeClosed::Died,
            TradeClosed::BagFull,
            TradeClosed::Failed,
        ] {
            let text = trade_closed(reason, Some("Bob"));
            assert!(text.contains("Nothing changed hands"), "{text}");
        }
        let done = trade_closed(TradeClosed::Completed, Some("Bob"));
        assert_eq!(done, "Trade with Bob completed.");
    }
}
