//! The items a bot was told it has, and the requests about them that are
//! still unanswered. After a crash of the core the database must hold exactly
//! what the bot was told, except that each unanswered request may or may not
//! have been carried out.

use std::collections::BTreeMap;

use gamedata::GameData;
use protocol::{
    ActionKind, EntityId, GameEvent, GameRequest, ItemId, ItemLocation, ItemRequest, ItemView,
    ShopRequest, BAG_SLOTS, EQUIP_SLOTS,
};
use rules::{Inventory, Item, Layout, Operation, Place, Reason, TemplateRules};
use uuid::Uuid;

#[derive(Debug, Clone, PartialEq)]
pub enum Asked {
    PickUp {
        drop: EntityId,
        /// `None` if the bot asked for something that it did not see.
        template: Option<ItemId>,
    },
    Item {
        req: u32,
        op: ItemRequest,
    },
    Shop {
        req: u32,
        op: ShopRequest,
    },
}

#[derive(Debug, Default, Clone)]
pub struct Belongings {
    /// By item id, as last confirmed by the server.
    pub items: BTreeMap<Uuid, ItemView>,
    /// Unanswered requests, oldest first.
    pub pending: Vec<Asked>,
}

/// How the database differs from what the bot was told.
#[derive(Debug, PartialEq, Eq)]
pub struct Explained {
    /// Unanswered requests that had been carried out all the same.
    pub committed_unanswered: usize,
    pub committed_pick_ups: usize,
}

impl Belongings {
    pub fn enter(&mut self, items: &[ItemView]) {
        self.items = items.iter().map(|i| (i.id, i.clone())).collect();
        self.pending.clear();
    }

    pub fn asked(&mut self, request: &GameRequest, template: Option<ItemId>) {
        match request {
            GameRequest::PickUp { drop } => {
                self.pending.push(Asked::PickUp {
                    drop: *drop,
                    template,
                });
            }
            GameRequest::Item { req, op } => self.pending.push(Asked::Item {
                req: *req,
                op: op.clone(),
            }),
            GameRequest::Shop { req, op } => self.pending.push(Asked::Shop {
                req: *req,
                op: op.clone(),
            }),
            _ => {}
        }
    }

    /// Units of each template, over all stacks.
    pub fn units(&self) -> BTreeMap<ItemId, u32> {
        let mut units = BTreeMap::new();
        for item in self.items.values() {
            *units.entry(item.template).or_default() += u32::from(item.quantity);
        }
        units
    }

    pub fn units_of(&self, template: ItemId) -> u32 {
        let stacks = self.items.values().filter(|i| i.template == template);
        stacks.map(|i| u32::from(i.quantity)).sum()
    }

    /// Returns how many picked up units arrived.
    pub fn apply(&mut self, event: &GameEvent) -> u32 {
        let mut looted = 0;
        match event {
            GameEvent::InventoryChanged { upserts, removed } => {
                // A picked up item may join a stack, so what shows it is not
                // a new item but a larger number of units.
                let before = self.units();
                for id in removed {
                    self.items.remove(id);
                }
                for item in upserts {
                    self.items.insert(item.id, item.clone());
                }
                for (gained, units) in self.units() {
                    if units > before.get(&gained).copied().unwrap_or(0) {
                        looted += u32::from(self.answered(
                            |asked| matches!(asked, Asked::PickUp { template, .. } if *template == Some(gained)),
                        ));
                    }
                }
            }
            GameEvent::ShopResult { req, .. } => {
                self.answered(|asked| matches!(asked, Asked::Shop { req: r, .. } if r == req));
            }
            GameEvent::ItemResult { req, .. } => {
                self.answered(|asked| matches!(asked, Asked::Item { req: r, .. } if r == req));
            }
            GameEvent::ActionRejected {
                action: ActionKind::PickUp,
                ..
            } => {
                self.answered(|asked| matches!(asked, Asked::PickUp { .. }));
            }
            _ => {}
        }
        looted
    }

    fn answered(&mut self, which: impl Fn(&Asked) -> bool) -> bool {
        let found = self.pending.iter().position(which);
        found.map(|at| self.pending.remove(at)).is_some()
    }

    pub fn pending_pick_ups(&self) -> usize {
        self.pending
            .iter()
            .filter(|a| matches!(a, Asked::PickUp { .. }))
            .count()
    }

    pub fn worn(&self, slot: u16) -> Option<&ItemView> {
        self.items
            .values()
            .find(|i| i.location == ItemLocation::Equipped && i.slot == slot)
    }

    pub fn in_bag(&self, template: ItemId) -> Option<&ItemView> {
        self.bag().find(|i| i.template == template)
    }

    pub fn bag(&self) -> impl Iterator<Item = &ItemView> {
        self.items
            .values()
            .filter(|i| i.location == ItemLocation::Bag)
    }

    /// Checks `stored` (the database) against what the bot was told. The
    /// error says what does not add up.
    pub fn explain(&self, stored: &[ItemView], data: &GameData) -> Result<Explained, String> {
        let told = snapshot(self.items.values());
        let actual = snapshot(stored);
        if actual.len() != stored.len() {
            return Err("the database holds an item twice".into());
        }
        // Few requests are ever open, so trying every combination is cheap.
        let open = self.pending.len().min(12);
        let mut subsets: Vec<u32> = (0..1u32 << open).collect();
        subsets.sort_by_key(|s| s.count_ones());
        for subset in subsets {
            let carried_out = self
                .pending
                .iter()
                .take(open)
                .enumerate()
                .filter(|(i, _)| subset & (1 << i) != 0);
            let carried_out: Vec<&Asked> = carried_out.map(|(_, asked)| asked).collect();
            if self
                .after(&carried_out, data)
                .is_some_and(|expected| same(&expected, &actual, &told))
            {
                return Ok(Explained {
                    committed_unanswered: carried_out.len(),
                    committed_pick_ups: carried_out
                        .iter()
                        .filter(|a| matches!(a, Asked::PickUp { .. }))
                        .count(),
                });
            }
        }
        let missing: Vec<_> = told
            .iter()
            .filter(|(id, item)| actual.get(id) != Some(item))
            .collect();
        let extra: Vec<_> = actual
            .iter()
            .filter(|(id, item)| told.get(id) != Some(item))
            .collect();
        Err(format!(
            "told but not stored: {missing:?}; stored but not told: {extra:?}; unanswered: {:?}",
            self.pending
        ))
    }

    /// The items after some of the unanswered requests; `None` if one of them
    /// would have been refused.
    fn after(&self, carried_out: &[&Asked], data: &GameData) -> Option<Snapshot> {
        let layout = Layout {
            bag_slots: BAG_SLOTS,
            equipment_slots: EQUIP_SLOTS,
        };
        let items = self.items.values().map(|i| Item {
            id: i.id,
            template: i.template,
            place: place(i),
            quantity: i.quantity,
        });
        let mut inventory = Inventory::restore(layout, items).ok()?;
        for asked in carried_out {
            let rules = |template: ItemId| template_rules(data, template);
            // The ids of new items are unknown; `same` allows for that.
            let add = |template, units, reason| {
                inventory.plan_add(Uuid::nil(), template, units, reason, rules, Uuid::new_v4)
            };
            let plan = match asked {
                Asked::PickUp { template, .. } => add((*template)?, 1, Reason::Loot),
                Asked::Shop { op, .. } => match op {
                    ShopRequest::Buy { item, quantity, .. } => {
                        add(*item, *quantity, Reason::ShopBuy)
                    }
                    ShopRequest::Sell { item, quantity, .. } => {
                        let sale = Operation::Sell {
                            item: *item,
                            units: *quantity,
                        };
                        inventory.plan(Uuid::nil(), sale, rules)
                    }
                },
                Asked::Item { op, .. } => inventory.plan(Uuid::nil(), operation(op), rules),
            };
            inventory.apply(&plan.ok()?.changes).ok()?;
        }
        Some(
            inventory
                .items()
                .map(|i| (i.id, (i.template, i.place, i.quantity)))
                .collect(),
        )
    }
}

type Snapshot = BTreeMap<Uuid, (ItemId, Place, u16)>;

pub fn template_rules(data: &GameData, template: ItemId) -> TemplateRules {
    let def = data.items.get(template);
    TemplateRules {
        equipment_slot: def.and_then(|d| d.kind.equip_slot()),
        max_stack: def.map_or(1, |d| d.max_stack),
    }
}

fn place(item: &ItemView) -> Place {
    match item.location {
        ItemLocation::Bag => Place::Bag(item.slot),
        ItemLocation::Equipped => Place::Equipped(item.slot),
    }
}

fn snapshot<'a>(items: impl IntoIterator<Item = &'a ItemView>) -> Snapshot {
    items
        .into_iter()
        .map(|i| (i.id, (i.template, place(i), i.quantity)))
        .collect()
}

/// Whether both hold the same items in the same places, where items the bot
/// had not been told of may have any id.
fn same(expected: &Snapshot, actual: &Snapshot, told: &Snapshot) -> bool {
    let split = |all: &Snapshot| {
        let (known, new): (Vec<_>, Vec<_>) = all
            .clone()
            .into_iter()
            .partition(|(id, _)| told.contains_key(id));
        let mut new: Vec<_> = new.into_iter().map(|(_, what)| what).collect();
        new.sort();
        (known, new)
    };
    split(expected) == split(actual)
}

fn operation(op: &ItemRequest) -> Operation {
    match *op {
        ItemRequest::MoveInBag { item, to_slot } => Operation::MoveInBag { item, to_slot },
        ItemRequest::Equip { item } => Operation::Equip { item },
        ItemRequest::Unequip { item } => Operation::Unequip { item },
        ItemRequest::Destroy { item } => Operation::Destroy { item },
        ItemRequest::Use { item } => Operation::Use { item },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn data() -> GameData {
        GameData::load(concat!(env!("CARGO_MANIFEST_DIR"), "/../../data")).unwrap()
    }

    fn id(template: &str) -> ItemId {
        data().items[template].id
    }

    fn item(template: &str, slot: u16) -> ItemView {
        ItemView {
            id: Uuid::new_v4(),
            template: id(template),
            location: ItemLocation::Bag,
            slot,
            quantity: 1,
        }
    }

    fn having(items: &[ItemView]) -> Belongings {
        let mut b = Belongings::default();
        b.enter(items);
        b
    }

    #[test]
    fn answers_settle_requests() {
        let mut b = having(&[]);
        b.asked(
            &GameRequest::PickUp { drop: EntityId(1) },
            Some(id("wolf_pelt")),
        );
        let sword = item("rusty_sword", 0);
        let op = ItemRequest::Equip { item: sword.id };
        b.asked(&GameRequest::Item { req: 7, op }, None);
        let pelt = item("wolf_pelt", 0);
        let changed = GameEvent::InventoryChanged {
            upserts: vec![pelt.clone()],
            removed: vec![],
        };
        assert_eq!(b.apply(&changed), 1);
        assert_eq!(b.pending.len(), 1);
        b.apply(&GameEvent::ItemResult {
            req: 7,
            result: Ok(()),
        });
        assert!(b.pending.is_empty());
        let removed = GameEvent::InventoryChanged {
            upserts: vec![],
            removed: vec![pelt.id],
        };
        assert_eq!(b.apply(&removed), 0);
        assert!(b.items.is_empty());
    }

    #[test]
    fn stacks_grow_and_shrink() {
        let data = data();
        let mut stack = item("wolf_pelt", 0);
        stack.quantity = 4;
        let mut b = having(&[stack.clone()]);
        b.asked(
            &GameRequest::PickUp { drop: EntityId(1) },
            Some(id("wolf_pelt")),
        );
        let mut grown = stack.clone();
        grown.quantity = 5;
        let explained = b.explain(&[grown.clone()], &data).unwrap();
        assert_eq!(explained.committed_pick_ups, 1);
        assert!(b
            .explain(&[stack.clone(), item("wolf_pelt", 1)], &data)
            .is_err());
        let changed = |to: &ItemView| GameEvent::InventoryChanged {
            upserts: vec![to.clone()],
            removed: vec![],
        };
        assert_eq!(b.apply(&changed(&grown)), 1);
        assert!(b.pending.is_empty());
        // Fewer units answer no pick-up.
        b.asked(
            &GameRequest::PickUp { drop: EntityId(2) },
            Some(id("wolf_pelt")),
        );
        assert_eq!(b.apply(&changed(&stack)), 0);
        assert_eq!((b.pending.len(), b.units_of(id("wolf_pelt"))), (1, 4));
        // A unit vanished without anybody asking.
        let mut less = stack.clone();
        less.quantity = 3;
        assert!(b.explain(&[less], &data).is_err());
    }

    #[test]
    fn the_database_must_match_what_was_told() {
        let data = data();
        let items = [item("rusty_sword", 0), item("wolf_pelt", 1)];
        let b = having(&items);
        assert_eq!(
            b.explain(&items, &data),
            Ok(Explained {
                committed_unanswered: 0,
                committed_pick_ups: 0
            })
        );
        assert!(b.explain(&items[..1], &data).is_err(), "a lost item");
        let extra = [&items[..], &[item("wolf_pelt", 2)]].concat();
        assert!(b.explain(&extra, &data).is_err(), "an item from nowhere");
        let mut moved = items.clone();
        moved[1].slot = 5;
        assert!(b.explain(&moved, &data).is_err(), "an unasked move");
    }

    #[test]
    fn unanswered_requests_may_or_may_not_have_happened() {
        let data = data();
        let items = [item("rusty_sword", 0), item("leather_cap", 1)];
        let mut b = having(&items);
        b.asked(
            &GameRequest::Item {
                req: 1,
                op: ItemRequest::Equip { item: items[0].id },
            },
            None,
        );
        b.asked(
            &GameRequest::PickUp { drop: EntityId(9) },
            Some(id("iron_sword")),
        );
        let committed =
            |stored: &[ItemView]| b.explain(stored, &data).map(|e| e.committed_unanswered);
        assert_eq!(committed(&items), Ok(0));
        let mut equipped = items.clone();
        equipped[0].location = ItemLocation::Equipped;
        assert_eq!(committed(&equipped), Ok(1));
        // The new item goes to the slot the sword has left.
        let both = [&equipped[..], &[item("iron_sword", 0)]].concat();
        assert_eq!(
            b.explain(&both, &data),
            Ok(Explained {
                committed_unanswered: 2,
                committed_pick_ups: 1
            })
        );
        let only_pick_up = [&items[..], &[item("iron_sword", 2)]].concat();
        assert_eq!(committed(&only_pick_up), Ok(1));
        // Two items from one drop, or another item than the drop.
        let twice = [&both[..], &[item("iron_sword", 2)]].concat();
        assert!(committed(&twice).is_err());
        let wrong = [&items[..], &[item("wolf_pelt", 2)]].concat();
        assert!(committed(&wrong).is_err());
    }
}
