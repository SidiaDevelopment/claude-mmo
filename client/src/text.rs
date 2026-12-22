//! Plain words for everything that can go wrong. All texts shown for protocol
//! and network errors are here.

use netclient::{CloseReason, ConnectError, LoginError};
use protocol::{
    ActionError, ActionKind, HelloReject, ItemError, KickReason, LeaveReason, WorldError,
    MAX_CHARACTERS_PER_ACCOUNT, MAX_NAME_LEN, MIN_NAME_LEN,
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
        ActionError::WrongState => "you are dead",
        ActionError::NotYours => "it belongs to someone else",
        ActionError::BagFull => "your bag is full",
        ActionError::Busy => "the server is busy, try again",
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
        ItemError::Busy => "too many changes at once, try again",
        ItemError::Failed => "the server could not save the change; nothing was lost",
    };
    format!("Could not {what}: {why}.")
}
