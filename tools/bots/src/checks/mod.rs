//! The named checks of `bots check` and their common parts.

mod core_kill_loot;
mod double_login;
mod malformed;
mod reused_ticket;
mod service_restart;

pub use core_kill_loot::run as core_kill_loot;
pub use double_login::run as double_login;
pub use malformed::run as malformed;
pub use reused_ticket::run as reused_ticket;
pub use service_restart::run as service_restart;
