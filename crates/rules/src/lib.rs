//! Item rules as pure functions: no I/O, no async, no knowledge of the
//! database, the network or the game data files.
//!
//! An operation is done in two halves, so that the caller can write it to the
//! database in between:
//!
//! 1. [`Inventory::plan`] (or [`Inventory::plan_mint`]) checks the operation
//!    and returns the exact list of [`Change`]s, without changing anything.
//! 2. After the changes are committed, [`Inventory::apply`] makes them in
//!    memory.
//!
//! The changes of one plan belong together: they must be persisted in one
//! transaction. Between them two items may be in one place (a swap).

mod inventory;

pub use inventory::{Change, Inventory, Item, Layout, Operation, Place, Reason, RuleError};

/// Bag size of a character. Mirrored by a CHECK constraint in the database.
pub const BAG_SLOTS: u16 = 30;
