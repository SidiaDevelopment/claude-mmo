//! Items and the shop of the pretend server, by the rules of the real one.

use gamedata::GameData;
use protocol::{
    GameEvent, ItemError, ItemId, ItemLocation, ItemRequest, ItemView, ShopError, ShopRequest,
    BAG_SLOTS, EQUIP_SLOTS, TICK_HZ,
};
use rules::{Inventory, Item, Layout, Operation, Place, Plan, Reason, RuleError, TemplateRules};
use uuid::Uuid;

use super::FakeServer;
use crate::game::shop;

pub struct Bag(pub Inventory);

pub fn template_rules(data: &GameData, template: ItemId) -> TemplateRules {
    let def = data.items.get(template);
    TemplateRules {
        equipment_slot: def.and_then(|d| d.kind.equip_slot()),
        max_stack: def.map_or(1, |d| d.max_stack),
    }
}

/// `contents` by the keys of the data files.
pub fn filled(data: &GameData, contents: &[(&str, Place, u16)]) -> Inventory {
    let layout = Layout {
        bag_slots: BAG_SLOTS,
        equipment_slots: EQUIP_SLOTS,
    };
    let items = contents.iter().filter_map(|(template, place, quantity)| {
        Some(Item {
            id: Uuid::new_v4(),
            template: data.items.id_of(template)?,
            place: *place,
            quantity: *quantity,
        })
    });
    // The contents are written below and tested.
    Inventory::restore(layout, items).unwrap_or_else(|_| Inventory::new(layout))
}

pub fn view(item: &Item) -> ItemView {
    let (location, slot) = match item.place {
        Place::Bag(slot) => (ItemLocation::Bag, slot),
        Place::Equipped(slot) => (ItemLocation::Equipped, slot),
    };
    ItemView {
        id: item.id,
        template: item.template,
        location,
        slot,
        quantity: item.quantity,
    }
}

impl Bag {
    pub fn new(data: &GameData) -> Self {
        Self(filled(
            data,
            &[
                ("iron_sword", Place::Equipped(0), 1),
                ("leather_cap", Place::Equipped(1), 1),
                ("leather_vest", Place::Equipped(2), 1),
                ("copper_ring", Place::Equipped(3), 1),
                ("health_potion", Place::Bag(0), 7),
                ("mana_potion", Place::Bag(1), 4),
                ("rusty_sword", Place::Bag(2), 1),
                ("wolf_pelt", Place::Bag(3), 12),
                ("boar_tusk", Place::Bag(4), 5),
                ("iron_helm", Place::Bag(6), 1),
                ("stolen_coin_purse", Place::Bag(9), 3),
            ],
        ))
    }

    pub fn views(&self) -> Vec<ItemView> {
        self.0.items().map(view).collect()
    }

    /// What is different from before, as the server would report it.
    pub fn changes_since(&self, before: &[ItemView]) -> GameEvent {
        let now = self.views();
        let gone = before.iter().filter(|b| !now.iter().any(|n| n.id == b.id));
        GameEvent::InventoryChanged {
            removed: gone.map(|i| i.id).collect(),
            upserts: now.into_iter().filter(|n| !before.contains(n)).collect(),
        }
    }
}

fn item_error(error: RuleError) -> ItemError {
    match error {
        RuleError::NoSuchItem => ItemError::NoSuchItem,
        RuleError::InvalidSlot => ItemError::InvalidSlot,
        RuleError::NotEquippable => ItemError::NotEquippable,
        RuleError::WrongLocation => ItemError::WrongLocation,
        RuleError::BagFull => ItemError::BagFull,
        RuleError::Locked => ItemError::Busy,
        RuleError::InvalidQuantity | RuleError::Inconsistent => ItemError::Failed,
    }
}

impl FakeServer {
    pub(super) fn apply(&mut self, plan: &Plan) {
        let before = self.bag.views();
        if self.bag.0.apply(&plan.changes).is_ok() {
            let event = self.bag.changes_since(&before);
            self.event(event);
        }
    }

    pub(super) fn plan(&self, operation: Operation) -> Result<Plan, RuleError> {
        let rules = |t: ItemId| template_rules(&self.data, t);
        self.bag.0.plan(Uuid::new_v4(), operation, rules)
    }

    pub(super) fn plan_gain(&self, template: ItemId, units: u16) -> Result<Plan, RuleError> {
        let rules = |t: ItemId| template_rules(&self.data, t);
        let id = Uuid::new_v4();
        self.bag
            .0
            .plan_add(id, template, units, Reason::Loot, rules, Uuid::new_v4)
    }

    pub(super) fn gain(&mut self, template: ItemId, units: u16) -> bool {
        let plan = self.plan_gain(template, units);
        if let Ok(plan) = &plan {
            self.apply(plan);
        }
        plan.is_ok()
    }

    pub(super) fn item_request(&mut self, req: u32, op: &ItemRequest) {
        let result = self.change_item(op);
        self.event(GameEvent::ItemResult { req, result });
        self.send_stats();
    }

    fn change_item(&mut self, op: &ItemRequest) -> Result<(), ItemError> {
        if self.dead {
            return Err(ItemError::WrongState);
        }
        let (operation, used) = match *op {
            ItemRequest::MoveInBag { item, to_slot } => {
                (Operation::MoveInBag { item, to_slot }, None)
            }
            ItemRequest::Equip { item } => (Operation::Equip { item }, None),
            ItemRequest::Unequip { item } => (Operation::Unequip { item }, None),
            ItemRequest::Destroy { item } => (Operation::Destroy { item }, None),
            ItemRequest::Use { item } => {
                let found = self.bag.0.get(item).ok_or(ItemError::NoSuchItem)?;
                let def = self.data.items.get(found.template).cloned();
                let def = def.filter(|d| d.heal > 0 || d.restore_mana > 0);
                let def = def.ok_or(ItemError::NotUsable)?;
                if self.tick < self.potion_ready {
                    return Err(ItemError::OnCooldown);
                }
                (Operation::Use { item }, Some(def))
            }
        };
        let plan = self.plan(operation).map_err(item_error)?;
        self.apply(&plan);
        if let Some(def) = used {
            let stats = self.stats();
            self.hp = (self.hp + def.heal).min(stats.max_hp);
            self.mana = (self.mana + def.restore_mana).min(stats.max_mana);
            let wait = self.data.game.economy.potion_cooldown_ms * TICK_HZ / 1000;
            self.potion_ready = self.tick + wait;
            self.send_health();
        }
        Ok(())
    }

    pub(super) fn shop_request(&mut self, req: u32, op: &ShopRequest) {
        let result = self.trade_with_shop(op);
        self.event(GameEvent::ShopResult { req, result });
        self.send_stats();
    }

    fn trade_with_shop(&mut self, op: &ShopRequest) -> Result<(), ShopError> {
        let (plan, gold) = match op {
            ShopRequest::Buy { item, quantity, .. } => {
                let def = self.data.items.get(*item).ok_or(ShopError::NotSold)?;
                let price = shop::buy_price(def, *quantity);
                let rest = self.gold.checked_sub(price);
                let rest = rest.ok_or(ShopError::NotEnoughGold)?;
                let plan = self.plan_gain(*item, *quantity);
                (plan.map_err(|_| ShopError::BagFull)?, rest)
            }
            ShopRequest::Sell { item, quantity, .. } => {
                let found = self.bag.0.get(*item).ok_or(ShopError::InvalidItem)?;
                let def = self.data.items.get(found.template);
                let price = def.and_then(|d| shop::sell_price(&self.data, d, *quantity));
                let price = price.ok_or(ShopError::NotSold)?;
                let units = *quantity;
                let sell = Operation::Sell { item: *item, units };
                let plan = self.plan(sell).map_err(|e| match e {
                    RuleError::Locked => ShopError::Busy,
                    RuleError::InvalidQuantity => ShopError::InvalidQuantity,
                    _ => ShopError::InvalidItem,
                })?;
                (plan, self.gold + price)
            }
        };
        self.apply(&plan);
        self.gold = gold;
        Ok(())
    }
}
