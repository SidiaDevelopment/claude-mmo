//! The user interface. Every panel reads state and returns or pushes
//! [`Action`]s; [`crate::app`] carries them out. A new panel is a new module.

pub mod characters;
pub mod help;
pub mod hud;
pub mod inventory;
pub mod login;
pub mod theme;

use protocol::ItemRequest;
use uuid::Uuid;

use crate::net::Mode;

/// What the player wants, from a button, a key or a script.
#[derive(Debug, Clone, PartialEq)]
pub enum Action {
    LogIn {
        username: String,
        password: String,
        mode: Mode,
    },
    /// Stop logging in, or log out.
    Disconnect,
    CreateCharacter(String),
    EnterWorld(Uuid),
    LeaveWorld,
    ToggleAttack,
    UseSkill(usize),
    PickUp,
    Respawn,
    Item(ItemRequest),
    ToggleInventory,
    ToggleHelp,
}
