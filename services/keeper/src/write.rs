//! What is to be written: the result of planning, before it is anywhere else
//! than in a [`crate::book::Book`]'s draft.

use keeping::Progress;
use rules::Change;
use uuid::Uuid;

/// The core that owns a character, and since which epoch.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Owner {
    pub core: std::sync::Arc<str>,
    pub epoch: i64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GoldReason {
    Loot,
    ShopBuy,
    ShopSell,
    Trade,
    Story,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ItemChange {
    /// Who has the item afterwards (or had it, if it is destroyed).
    pub owner: Uuid,
    /// Who had it before, if that is somebody else.
    pub previous_owner: Option<Uuid>,
    pub change: Change,
}

#[derive(Debug, Clone, PartialEq)]
pub struct GoldChange {
    pub character: Uuid,
    /// Never 0.
    pub delta: i64,
    pub balance_after: i64,
    pub reason: GoldReason,
    pub counterparty: Option<Uuid>,
}

/// One request that changes something, to be written completely or not at all.
#[derive(Debug, Clone, PartialEq)]
pub struct Write {
    /// The id of the request. It marks every audit row, and a request is written
    /// once at most.
    pub op: Uuid,
    /// The characters it touches: two for a trade, otherwise one.
    pub owners: Vec<(Uuid, Owner)>,
    /// In the order they have to be made. An item may occur more than once.
    pub items: Vec<ItemChange>,
    pub gold: Vec<GoldChange>,
    /// The state of a character after an exchange of a story. If something
    /// newer is stored, or its owner is another, nothing is written.
    pub progress: Option<(Uuid, Progress)>,
}

#[derive(Debug, Clone, thiserror::Error)]
pub enum WriteError {
    /// Nothing was written, and nothing can be at the moment.
    #[error("database: {0}")]
    Unavailable(String),
    /// Nothing was written; one of the writes is why.
    #[error("not possible: {0}")]
    Refused(String),
    /// Nothing was written; it may work soon.
    #[error("somebody else is in the way: {0}")]
    Contended(String),
    /// The same for a single write: it was done before.
    #[error("written before")]
    Repeated,
    /// The same: the character has another owner.
    #[error("no longer the owner")]
    NotOwner,
    /// The same: a newer state of the character is stored than the one that the
    /// exchange of a story leads to.
    #[error("a newer state is stored")]
    Outdated,
}

/// What is stored of a character.
#[derive(Debug, Clone, PartialEq)]
pub struct Stored {
    pub name: String,
    pub owner: Option<Owner>,
    pub items: Vec<rules::Item>,
    pub gold: i64,
}
