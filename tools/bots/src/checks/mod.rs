//! The named checks of `bots check` and their common parts.

mod borders;
mod core_kill_loot;
mod double_login;
mod edge_kill;
mod leaving;
mod malformed;
mod quests;
mod reused_ticket;
mod service_restart;
mod social;
mod trade;
mod transfer;

pub use borders::run as borders;
pub use core_kill_loot::run as core_kill_loot;
pub use double_login::run as double_login;
pub use edge_kill::run as edge_kill;
pub use malformed::run as malformed;
pub use quests::run as quests;
pub use reused_ticket::run as reused_ticket;
pub use service_restart::run as service_restart;
pub use social::run as social;
pub use trade::run as trade;
pub use transfer::run as transfer;
