//! What is asked of the belongings of one character: each request is checked
//! against the draft with the `rules` crate and becomes what has to be written.
//! A refused one changes nothing.

use std::sync::Arc;

use gamedata::ItemKind;
use keeping::{sale_price, Act, Ask, Exchange, Refusal, MAX_UNITS};
use protocol::{ActionError, ItemError, ItemId, ItemRequest, ShopError};
use rules::{Change, Operation, Reason, RuleError};
use uuid::Uuid;

use crate::book::{Draft, Held};
use crate::write::{GoldChange, GoldReason, ItemChange, Owner, Write};

fn operation(request: &ItemRequest) -> Operation {
    match *request {
        ItemRequest::MoveInBag { item, to_slot } => Operation::MoveInBag { item, to_slot },
        ItemRequest::Equip { item } => Operation::Equip { item },
        ItemRequest::Unequip { item } => Operation::Unequip { item },
        ItemRequest::Destroy { item } => Operation::Destroy { item },
        ItemRequest::Use { item } => Operation::Use { item },
    }
}

fn item_error(error: RuleError) -> Refusal {
    Refusal::Item(match error {
        RuleError::NoSuchItem => ItemError::NoSuchItem,
        RuleError::InvalidSlot => ItemError::InvalidSlot,
        RuleError::NotEquippable => ItemError::NotEquippable,
        RuleError::WrongLocation => ItemError::WrongLocation,
        RuleError::BagFull => ItemError::BagFull,
        // Part of an open trade offer.
        RuleError::Locked => ItemError::Busy,
        RuleError::InvalidQuantity | RuleError::Inconsistent => ItemError::Failed,
    })
}

impl Draft<'_> {
    /// Does what a core asks. Returns what has to be written for it.
    pub(crate) fn serve(&mut self, core: &Arc<str>, ask: &Ask) -> Result<Option<Write>, Refusal> {
        let Ask { id, character, .. } = *ask;
        let owner = self.held(character).and_then(|h| h.owner.clone());
        let owner = owner.ok_or(Refusal::NotOwner)?;
        if let Act::Loot { item } = ask.act {
            return self.loot(id, character, owner, item);
        }
        if owner.core != *core || owner.epoch != ask.epoch {
            return Err(Refusal::NotOwner);
        }
        match &ask.act {
            Act::Loot { .. } => Ok(None),
            Act::Item(request) => self.item(id, character, owner, request),
            Act::Earn { gold } => {
                let gold = (i64::from(*gold), GoldReason::Loot);
                self.change(id, character, owner, Vec::new(), gold)
            }
            Act::Buy { item, quantity } => self.buy(id, character, owner, *item, *quantity),
            Act::Sell { item, quantity } => self.sell(id, character, owner, *item, *quantity),
            Act::Exchange(exchange) => self.exchange(id, character, owner, exchange),
            Act::Invite { partner } => self.invite(character, *partner).map(|()| None),
            Act::Accept { deal } => self.accept(*deal, character).map(|()| None),
            Act::Offer { deal, items, gold } => {
                self.offer(*deal, character, items, *gold).map(|()| None)
            }
            Act::Confirm { deal, version } => self.confirm(id, *deal, character, *version),
        }
    }

    fn mine(&self, character: Uuid) -> Result<&Held, Refusal> {
        self.held(character).ok_or(Refusal::NotOwner)
    }

    /// Makes changes that have been checked. None if there are none.
    fn change(
        &mut self,
        op: Uuid,
        character: Uuid,
        owner: Owner,
        changes: Vec<Change>,
        (delta, reason): (i64, GoldReason),
    ) -> Result<Option<Write>, Refusal> {
        if changes.is_empty() && delta == 0 {
            return Ok(None);
        }
        let held = self.mine(character)?;
        let mut inventory = held.inventory.clone();
        inventory.apply(&changes).map_err(|_| Refusal::Failed)?;
        let gold = Self::balance(held.gold, delta).ok_or(Refusal::Failed)?;
        self.replace(character, inventory, gold);
        let gold = (delta != 0).then_some(GoldChange {
            character,
            delta,
            balance_after: i64::try_from(gold).unwrap_or(i64::MAX),
            reason,
            counterparty: None,
        });
        let items = changes.into_iter().map(|change| ItemChange {
            owner: character,
            previous_owner: None,
            change,
        });
        Ok(Some(Write {
            op,
            owners: vec![(character, owner)],
            items: items.collect(),
            gold: gold.into_iter().collect(),
            progress: None,
        }))
    }

    fn item(
        &mut self,
        op: Uuid,
        character: Uuid,
        owner: Owner,
        request: &ItemRequest,
    ) -> Result<Option<Write>, Refusal> {
        let inventory = &self.mine(character)?.inventory;
        if let ItemRequest::Use { item } = request {
            let item = inventory
                .get(*item)
                .ok_or(Refusal::Item(ItemError::NoSuchItem))?;
            let kind = self.data.items.get(item.template).map(|i| i.kind);
            if kind != Some(ItemKind::Consumable) {
                return Err(Refusal::Item(ItemError::NotUsable));
            }
        }
        let plan = inventory
            .plan(op, operation(request), self.rules())
            .map_err(item_error)?;
        self.change(op, character, owner, plan.changes, (0, GoldReason::Loot))
    }

    fn loot(
        &mut self,
        drop: Uuid,
        character: Uuid,
        owner: Owner,
        item: ItemId,
    ) -> Result<Option<Write>, Refusal> {
        let inventory = &self.mine(character)?.inventory;
        let plan = inventory.plan_add(drop, item, 1, Reason::Loot, self.rules(), || drop);
        let plan = match plan {
            Ok(plan) => plan,
            Err(RuleError::BagFull) => return Err(Refusal::Loot(ActionError::BagFull)),
            // It was picked up long ago, and is still there.
            Err(RuleError::Inconsistent) => return Ok(None),
            Err(_) => return Err(Refusal::Loot(ActionError::InvalidTarget)),
        };
        self.change(drop, character, owner, plan.changes, (0, GoldReason::Loot))
    }

    fn buy(
        &mut self,
        op: Uuid,
        character: Uuid,
        owner: Owner,
        item: ItemId,
        quantity: u16,
    ) -> Result<Option<Write>, Refusal> {
        let refused = |error| Err(Refusal::Shop(error));
        let Some(def) = self.data.items.get(item) else {
            return refused(ShopError::NotSold);
        };
        if !(1..=MAX_UNITS).contains(&quantity) {
            return refused(ShopError::InvalidQuantity);
        }
        let price = u64::from(def.value) * u64::from(quantity);
        let held = self.mine(character)?;
        let Some(left) = held.gold.checked_sub(price) else {
            return refused(ShopError::NotEnoughGold);
        };
        // Gold in an open offer is spoken for, like the items in it.
        if left < self.offered_gold(character) {
            return refused(ShopError::Busy);
        }
        let plan = held.inventory.plan_add(
            op,
            item,
            quantity,
            Reason::ShopBuy,
            self.rules(),
            Uuid::new_v4,
        );
        let plan = match plan {
            Ok(plan) => plan,
            Err(RuleError::BagFull) => return refused(ShopError::BagFull),
            Err(_) => return refused(ShopError::Failed),
        };
        let price = i64::try_from(price).unwrap_or(i64::MAX);
        let gold = (-price, GoldReason::ShopBuy);
        self.change(op, character, owner, plan.changes, gold)
    }

    fn sell(
        &mut self,
        op: Uuid,
        character: Uuid,
        owner: Owner,
        item: Uuid,
        units: u16,
    ) -> Result<Option<Write>, Refusal> {
        let inventory = &self.mine(character)?.inventory;
        let def = inventory
            .get(item)
            .and_then(|i| self.data.items.get(i.template))
            .filter(|def| def.value > 0)
            .ok_or(Refusal::Shop(ShopError::InvalidItem))?;
        let plan = inventory
            .plan(op, Operation::Sell { item, units }, self.rules())
            .map_err(|error| {
                Refusal::Shop(match error {
                    RuleError::InvalidQuantity => ShopError::InvalidQuantity,
                    RuleError::Locked => ShopError::Busy,
                    _ => ShopError::InvalidItem,
                })
            })?;
        let price = sale_price(def, self.data.game.economy.sell_ratio);
        let gold = i64::from(price) * i64::from(units);
        self.change(
            op,
            character,
            owner,
            plan.changes,
            (gold, GoldReason::ShopSell),
        )
    }

    fn exchange(
        &mut self,
        op: Uuid,
        character: Uuid,
        owner: Owner,
        exchange: &Exchange,
    ) -> Result<Option<Write>, Refusal> {
        let held = self.mine(character)?;
        if held.rev != exchange.seen {
            return Err(Refusal::Stale);
        }
        let delta = i64::from(exchange.give_gold) - i64::from(exchange.take_gold);
        // Gold in an open offer is spoken for, like the items in it.
        let left = held.gold.checked_sub(self.offered_gold(character));
        let left = left.and_then(|left| left.checked_sub(exchange.take_gold.into()));
        if left.is_none() || Self::balance(held.gold, delta).is_none() {
            return Err(Refusal::Story);
        }
        let plan = held
            .inventory
            .plan_exchange(
                op,
                &exchange.take,
                &exchange.give,
                Reason::Story,
                self.rules(),
                Uuid::new_v4,
            )
            .map_err(|_| Refusal::Story)?;
        let gold = (delta, GoldReason::Story);
        let write = self.change(op, character, owner.clone(), plan.changes, gold)?;
        // What a story remembers is written even if nothing changes hands.
        let mut write = write.unwrap_or_else(|| Write {
            op,
            owners: vec![(character, owner)],
            items: Vec::new(),
            gold: Vec::new(),
            progress: None,
        });
        write.progress = Some((character, exchange.progress.clone()));
        Ok(Some(write))
    }
}
