//! Item and trade rules as pure functions: no I/O, no async, no knowledge of
//! the database, the network or the game data files.
//!
//! # Inventories
//!
//! An operation is done in two halves, so that the caller can write it to the
//! database in between:
//!
//! 1. [`Inventory::plan`] (or [`Inventory::plan_add`]) checks the operation
//!    and returns a [`Plan`]: the exact list of [`Change`]s under the
//!    operation id the caller chose. Nothing changes yet.
//! 2. After the changes are committed, [`Inventory::apply`] makes them in
//!    memory.
//!
//! The changes of one plan belong together: they must be persisted in one
//! transaction, in the given order. Between them two items may be in one
//! place (a swap).
//!
//! What the rules need to know about item templates (equipment slot, stack
//! size) is supplied by the caller as a function to [`TemplateRules`].
//!
//! # Trades
//!
//! [`Trade`] is an open trade between two parties. Any change to an offer
//! clears both confirmations and increases the version; only when both sides
//! have confirmed the current version does [`Trade::complete`] return a
//! [`TradePlan`], once. It is persisted and applied like the plan of an
//! inventory operation, but for both sides together.

// `cfg(kani)` is set only by the model checker, see kani/run.ps1.
#![allow(unexpected_cfgs)]

mod inventory;
mod replay;
mod trade;

pub use ids::ItemId;
pub use inventory::{
    Action, Change, Inventory, Item, Layout, Operation, Place, Plan, Reason, RuleError,
    TemplateRules,
};
pub use trade::{
    GoldChange, Offer, OfferedItem, Party, Side, Trade, TradeChange, TradeError, TradePlan,
    TradeStatus,
};

/// Bag size of a character. Mirrored by a CHECK constraint in the database.
pub const BAG_SLOTS: u16 = 30;
/// Equipment slots of a character. Mirrored by a CHECK constraint in the
/// database.
pub const EQUIPMENT_SLOTS: u16 = 4;
