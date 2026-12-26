use ids::ItemId;
use uuid::Uuid;

use super::gold::{settle, GoldChange};
use super::{Offer, OfferedItem, Party, Side, TradeError};
use crate::inventory::{
    change, remove, Action, Change, Inventory, Item, Place, Reason, RuleError, TemplateRules,
};
use crate::replay::Replay;

/// One change of a trade, with the owners the database audit wants.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TradeChange {
    /// Who has the item after the change (or had it, if it is destroyed).
    pub owner: Side,
    /// Set only if the change hands the item over: who had it before. It is a
    /// `Move` then, from a place of the previous owner to one of the new.
    pub previous_owner: Option<Side>,
    pub change: Change,
}

/// Everything a completed trade does. To be persisted in one transaction, the
/// changes in the given order, and then applied.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TradePlan {
    /// The id the caller gave the operation.
    pub op_id: Uuid,
    /// An item can occur more than once, for example if a stack is partly
    /// merged and the rest is handed over. A stack that is merged completely
    /// is destroyed; its units are in the stacks of the receiver.
    pub changes: Vec<TradeChange>,
    /// For A and B. The deltas sum to zero.
    pub gold: [GoldChange; 2],
}

impl TradePlan {
    /// Makes the item changes in the inventories of A and B: all in both, or
    /// none. Like [`Inventory::apply`], this does not look at locks. The
    /// locks of items that change hands do not go with them.
    pub fn apply(&self, inventories: [&mut Inventory; 2]) -> Result<(), RuleError> {
        let [a, b] = inventories;
        let mut replay = Replay::new();
        replay.load(Side::A, a.items())?;
        replay.load(Side::B, b.items())?;
        for step in &self.changes {
            let before = step.previous_owner.unwrap_or(step.owner);
            replay.make(before, step.owner, &step.change)?;
        }
        let items_a = replay.result(Side::A, a.layout())?;
        let items_b = replay.result(Side::B, b.layout())?;
        a.replace_items(items_a);
        b.replace_items(items_b);
        Ok(())
    }
}

/// Plans the exchange of two offers.
pub(super) fn exchange(
    op_id: Uuid,
    offers: &[Offer; 2],
    parties: [Party<'_>; 2],
    rules: impl Fn(ItemId) -> TemplateRules,
) -> Result<TradePlan, TradeError> {
    let gold = settle(
        [parties[0].gold, parties[1].gold],
        [offers[0].gold, offers[1].gold],
    )?;
    let mut inventories = [parties[0].inventory.clone(), parties[1].inventory.clone()];
    // Both sides give first, so that both have the room this makes.
    let mut given: [Vec<Item>; 2] = Default::default();
    for side in Side::BOTH {
        for offered in &offers[side.index()].items {
            given[side.index()].push(take_offered(&mut inventories[side.index()], offered)?);
        }
    }
    let mut changes = Vec::new();
    for giver in Side::BOTH {
        let receiver = giver.other();
        for item in &given[giver.index()] {
            let max_stack = rules(item.template).max_stack;
            let inventory = &mut inventories[receiver.index()];
            receive(inventory, giver, item, max_stack, &mut changes)?;
        }
    }
    let plan = TradePlan {
        op_id,
        changes,
        gold,
    };
    // Also finds an item that both sides claim to have.
    let (mut a, mut b) = (parties[0].inventory.clone(), parties[1].inventory.clone());
    plan.apply([&mut a, &mut b])
        .map_err(|_| TradeError::Inconsistent)?;
    Ok(plan)
}

fn take_offered(inventory: &mut Inventory, offered: &OfferedItem) -> Result<Item, TradeError> {
    let place = inventory
        .get(offered.id)
        .filter(|i| {
            matches!(i.place, Place::Bag(_))
                && i.template == offered.template
                && i.quantity == offered.quantity
        })
        .map(|i| i.place);
    place
        .and_then(|place| inventory.take(place))
        .ok_or(TradeError::OfferChanged)
}

/// Puts one item from `giver` into the inventory of the other side.
fn receive(
    inventory: &mut Inventory,
    giver: Side,
    item: &Item,
    max_stack: u16,
    changes: &mut Vec<TradeChange>,
) -> Result<(), TradeError> {
    let receiver = giver.other();
    let own = |owner, change| TradeChange {
        owner,
        previous_owner: None,
        change,
    };
    let (filled, left) =
        inventory.fill_stacks(item.template, item.quantity, max_stack, Reason::Trade);
    changes.extend(filled.into_iter().map(|c| own(receiver, c)));
    let merged = item.quantity - left;
    if merged > 0 {
        let taken = remove(item, merged, Reason::Trade).map_err(|_| TradeError::Inconsistent)?;
        changes.push(own(giver, taken));
    }
    if left > 0 {
        let slot = inventory
            .first_free_bag_slot()
            .ok_or(TradeError::BagFull(receiver))?;
        let to = Place::Bag(slot);
        let action = Action::Move {
            from: item.place,
            to,
            quantity: left,
        };
        changes.push(TradeChange {
            owner: receiver,
            previous_owner: Some(giver),
            change: change(item, action, Reason::Trade),
        });
        inventory.put(Item {
            place: to,
            quantity: left,
            ..item.clone()
        });
    }
    Ok(())
}
