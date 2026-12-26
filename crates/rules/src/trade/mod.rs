mod gold;
mod machine;
mod plan;
#[cfg(kani)]
mod proofs;

use std::collections::HashSet;

use ids::ItemId;
use uuid::Uuid;

pub use gold::GoldChange;
pub use machine::{Side, TradeStatus};
pub use plan::{TradeChange, TradePlan};

use crate::inventory::{Inventory, Place, TemplateRules};
use machine::Machine;

#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum TradeError {
    #[error("the trade is over")]
    Closed,
    #[error("the trade has changed since that version")]
    StaleVersion,
    #[error("not both sides have confirmed the current version")]
    NotConfirmed,
    /// An offered item does not exist, is not in the bag, or is listed twice.
    #[error("an item cannot be offered")]
    InvalidItem,
    /// An offered item is locked by something else than this offer.
    #[error("an offered item is locked")]
    Locked,
    #[error("not enough gold")]
    NotEnoughGold,
    /// An offered item is no longer exactly what was offered and confirmed.
    #[error("an offered item has changed")]
    OfferChanged,
    /// This side has no room for what it would receive.
    #[error("the bag of one side is full")]
    BagFull(Side),
    /// A side would have more gold than can be stored.
    #[error("too much gold")]
    TooMuchGold,
    /// The version cannot increase any further.
    #[error("the offers were changed too often")]
    TooManyChanges,
    /// The two inventories contradict each other (they share an item).
    #[error("inconsistent items")]
    Inconsistent,
}

/// An item or whole stack, as it was when it was offered.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OfferedItem {
    pub id: Uuid,
    pub template: ItemId,
    pub quantity: u16,
}

/// What one side gives.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Offer {
    pub items: Vec<OfferedItem>,
    pub gold: u64,
}

/// What one side has when the trade completes.
#[derive(Debug, Clone, Copy)]
pub struct Party<'a> {
    pub inventory: &'a Inventory,
    pub gold: u64,
}

/// An open trade between two parties, and what became of it.
///
/// The caller keeps the offered items locked: after each successful
/// [`Trade::set_offer`] it calls [`Inventory::set_locked`] with
/// [`Trade::offered_items`], and [`Inventory::unlock_all`] when the trade is
/// over. Should an item change all the same, the trade fails with
/// `OfferChanged`; it never trades something else than was confirmed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Trade {
    machine: Machine,
    offers: [Offer; 2],
}

impl Default for Trade {
    fn default() -> Self {
        Self::new()
    }
}

impl Trade {
    /// Two empty, unconfirmed offers at version 1.
    pub fn new() -> Self {
        Self::starting_at(1)
    }

    /// Two empty, unconfirmed offers at this version. Whoever holds several
    /// trades one after the other starts each above the versions of all
    /// earlier ones; then a late confirmation of an earlier trade is stale.
    pub fn starting_at(version: u32) -> Self {
        Self {
            machine: Machine::starting_at(version),
            offers: [Offer::default(), Offer::default()],
        }
    }

    pub fn status(&self) -> TradeStatus {
        self.machine.status
    }

    pub fn version(&self) -> u32 {
        self.machine.version
    }

    pub fn offer(&self, side: Side) -> &Offer {
        &self.offers[side.index()]
    }

    /// The ids of the items a side offers, for [`Inventory::set_locked`].
    pub fn offered_items(&self, side: Side) -> impl Iterator<Item = Uuid> + '_ {
        self.offer(side).items.iter().map(|i| i.id)
    }

    /// Whether a side has confirmed the current version.
    pub fn has_confirmed(&self, side: Side) -> bool {
        self.machine.confirmed[side.index()]
    }

    /// Open and confirmed by both: [`Trade::complete`] may be called.
    pub fn is_ready(&self) -> bool {
        self.machine.check_ready().is_ok()
    }

    /// Replaces the offer of `side`, who has `inventory` and `gold_owned`.
    /// Success clears both confirmations and increases the version, even if
    /// the new offer equals the old one. An error changes nothing.
    pub fn set_offer(
        &mut self,
        side: Side,
        items: &[Uuid],
        gold: u64,
        inventory: &Inventory,
        gold_owned: u64,
    ) -> Result<(), TradeError> {
        self.machine.check_open()?;
        let mut seen = HashSet::new();
        let mut offered = Vec::new();
        for id in items {
            let item = inventory
                .get(*id)
                .filter(|i| matches!(i.place, Place::Bag(_)))
                .filter(|i| seen.insert(i.id))
                .ok_or(TradeError::InvalidItem)?;
            // What is in the current offer is locked because of it.
            if inventory.is_locked(*id) && !self.offered_items(side).any(|o| o == *id) {
                return Err(TradeError::Locked);
            }
            offered.push(OfferedItem {
                id: item.id,
                template: item.template,
                quantity: item.quantity,
            });
        }
        if gold > gold_owned {
            return Err(TradeError::NotEnoughGold);
        }
        self.machine.change_offer()?;
        self.offers[side.index()] = Offer {
            items: offered,
            gold,
        };
        Ok(())
    }

    /// `side` agrees to the trade as it was at `version`. `StaleVersion` if
    /// that is not the current one. Confirming twice is fine.
    pub fn confirm(&mut self, side: Side, version: u32) -> Result<(), TradeError> {
        self.machine.confirm(side, version)
    }

    /// Ends the trade with nothing changing hands. `Closed` if it is over
    /// already; in particular a completed trade cannot be cancelled.
    pub fn cancel(&mut self) -> Result<(), TradeError> {
        self.machine.cancel()
    }

    /// Ends the trade by exchanging the offers, and returns everything that
    /// has to be persisted for it. This works at most once: afterwards the
    /// trade is `Completed`, whether or not the plan can be persisted. If it
    /// cannot, the caller just does not apply it, and nothing has changed.
    ///
    /// `NotConfirmed` leaves the trade open. Any other error ends it as
    /// `Cancelled`: what was confirmed is not possible.
    ///
    /// `parties` are A and B. Received stacks are placed like added units:
    /// they fill up unlocked stacks of the template and only the rest needs a
    /// free slot. The places of items given away count as free.
    pub fn complete(
        &mut self,
        op_id: Uuid,
        parties: [Party<'_>; 2],
        rules: impl Fn(ItemId) -> TemplateRules,
    ) -> Result<TradePlan, TradeError> {
        self.machine.check_ready()?;
        match plan::exchange(op_id, &self.offers, parties, rules) {
            Ok(plan) => {
                self.machine.complete()?;
                Ok(plan)
            }
            Err(error) => {
                self.machine.cancel()?;
                Err(error)
            }
        }
    }
}
