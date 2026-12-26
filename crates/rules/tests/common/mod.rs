//! Shared by the test files: templates, shorthands and a plain model of the
//! database that carries out change lists on its own.
#![allow(dead_code)]

use std::collections::{BTreeMap, HashSet};

use proptest::prelude::*;
use rules::{
    Action, Change, Inventory, Item, ItemId, Layout,
    Place::{self, Bag, Equipped},
    TemplateRules,
};
use uuid::Uuid;

pub const LAYOUT: Layout = Layout {
    bag_slots: 4,
    equipment_slots: 4,
};

pub const SWORD: ItemId = ItemId(1);
pub const HELMET: ItemId = ItemId(2);
pub const ARMOR: ItemId = ItemId(3);
pub const RING: ItemId = ItemId(4);
pub const CAPE: ItemId = ItemId(5);
pub const PELT: ItemId = ItemId(6);
pub const POTION: ItemId = ItemId(7);
pub const ARROW: ItemId = ItemId(8);
pub const ENDLESS: ItemId = ItemId(9);
pub const ZERO: ItemId = ItemId(10);

pub const TEMPLATES: [ItemId; 8] = [SWORD, HELMET, ARMOR, RING, CAPE, PELT, POTION, ARROW];

/// A cape belongs in a slot that does not exist. A potion stacks to 10,
/// an arrow to 3.
pub fn rules_of(template: ItemId) -> TemplateRules {
    let (equipment_slot, max_stack) = match template {
        SWORD => (Some(0), 1),
        HELMET => (Some(1), 1),
        ARMOR => (Some(2), 1),
        RING => (Some(3), 1),
        CAPE => (Some(9), 1),
        POTION => (None, 10),
        ARROW => (None, 3),
        ENDLESS => (None, u16::MAX),
        ZERO => (None, 0),
        _ => (None, 1),
    };
    TemplateRules {
        equipment_slot,
        max_stack,
    }
}

pub fn id(n: u128) -> Uuid {
    Uuid::from_u128(n)
}

pub fn item(n: u128, template: ItemId, place: Place, quantity: u16) -> Item {
    Item {
        id: id(n),
        template: template,
        place,
        quantity,
    }
}

pub fn inventory(items: &[(u128, ItemId, Place, u16)]) -> Inventory {
    let items = items.iter().map(|(n, t, p, q)| item(*n, *t, *p, *q));
    Inventory::restore(LAYOUT, items).unwrap()
}

/// The contents as (item number, place, quantity), in place order.
pub fn contents(inventory: &Inventory) -> Vec<(u128, Place, u16)> {
    let entry = |i: &Item| (i.id.as_u128(), i.place, i.quantity);
    inventory.items().map(entry).collect()
}

pub type Units = BTreeMap<ItemId, u64>;

pub fn units<'a>(items: impl IntoIterator<Item = &'a Item>) -> Units {
    let mut units = Units::new();
    for item in items {
        *units.entry(item.template).or_default() += u64::from(item.quantity);
    }
    units
}

/// Everything that must hold for an inventory at any time.
pub fn check_sound(inventory: &Inventory) -> Result<(), TestCaseError> {
    let layout = inventory.layout();
    let items: Vec<&Item> = inventory.items().collect();
    let places: HashSet<Place> = items.iter().map(|i| i.place).collect();
    let ids: HashSet<Uuid> = items.iter().map(|i| i.id).collect();
    prop_assert_eq!(places.len(), items.len(), "one item per place");
    prop_assert_eq!(ids.len(), items.len(), "one place per item");
    for item in items {
        let in_bounds = match item.place {
            Bag(s) => s < layout.bag_slots,
            Equipped(s) => s < layout.equipment_slots,
        };
        prop_assert!(in_bounds, "{:?}", item);
        let max = rules_of(item.template).max_stack;
        prop_assert!((1..=max).contains(&item.quantity), "{:?}", item);
    }
    Ok(())
}

/// The items table: one row per item with its owner, and the ids that were
/// ever used (the audit remembers them).
#[derive(Debug, Clone)]
pub struct Database<O> {
    pub rows: BTreeMap<Uuid, (O, Item)>,
    used: HashSet<Uuid>,
}

impl<O: Copy + PartialEq + std::fmt::Debug> Database<O> {
    pub fn new() -> Self {
        Self {
            rows: BTreeMap::new(),
            used: HashSet::new(),
        }
    }

    pub fn insert(&mut self, owner: O, inventory: &Inventory) {
        for item in inventory.items() {
            assert!(self.used.insert(item.id));
            self.rows.insert(item.id, (owner, item.clone()));
        }
    }

    /// Carries out one change the way the core's SQL does: the row must be
    /// exactly as the change says it was.
    pub fn write(&mut self, before: O, after: O, change: &Change) -> Result<(), TestCaseError> {
        if let Action::Create { at, quantity } = change.action {
            prop_assert!(self.used.insert(change.item), "id used before");
            let item = Item {
                id: change.item,
                template: change.template,
                place: at,
                quantity,
            };
            self.rows.insert(change.item, (after, item));
            return Ok(());
        }
        let Some((owner, row)) = self.rows.get_mut(&change.item) else {
            return Err(TestCaseError::fail(format!("no row for {change:?}")));
        };
        prop_assert_eq!(*owner, before);
        prop_assert_eq!(&row.template, &change.template);
        prop_assert_eq!(Some(row.place), change.from());
        match change.action {
            Action::Create { .. } => unreachable!(),
            Action::Move { to, quantity, .. } => {
                prop_assert_eq!(row.quantity, quantity);
                *owner = after;
                row.place = to;
            }
            Action::Adjust { from, to, .. } => {
                prop_assert_eq!(before, after);
                prop_assert_eq!(row.quantity, from);
                prop_assert!(from != to && to > 0);
                row.quantity = to;
            }
            Action::Destroy { quantity, .. } => {
                prop_assert_eq!(before, after);
                prop_assert_eq!(row.quantity, quantity);
                self.rows.remove(&change.item);
            }
        }
        Ok(())
    }

    /// The rows of an owner are exactly the items of the inventory.
    pub fn check_equals(&self, owner: O, inventory: &Inventory) -> Result<(), TestCaseError> {
        let mut rows: Vec<&Item> = self
            .rows
            .values()
            .filter(|(o, _)| *o == owner)
            .map(|(_, i)| i)
            .collect();
        rows.sort_by_key(|i| i.place);
        prop_assert_eq!(rows, inventory.items().collect::<Vec<_>>());
        Ok(())
    }
}

/// A random inventory. Its items are numbered from `first_id`.
pub fn any_inventory(first_id: u128) -> impl Strategy<Value = Inventory> {
    // Half of the items are stacks (the last two templates).
    let template = prop_oneof![0usize..6, 6usize..8];
    let bag = prop::collection::btree_map(0u16..30, (template, any::<u16>()), 0..=30);
    let worn = prop::collection::btree_map(0u16..4, Just(()), 0..=4);
    // Small bags are full more often.
    (prop_oneof![1u16..=6, 1u16..=30], bag, worn).prop_map(move |(bag_slots, bag, worn)| {
        let layout = Layout {
            bag_slots,
            equipment_slots: 4,
        };
        let in_bag = bag
            .into_iter()
            .filter(|(slot, _)| *slot < bag_slots)
            .map(|(slot, (t, q))| {
                let max = rules_of(TEMPLATES[t]).max_stack;
                (TEMPLATES[t], Bag(slot), q % max + 1)
            });
        let worn = worn
            .into_keys()
            .map(|slot| (TEMPLATES[slot as usize], Equipped(slot), 1));
        let items = in_bag
            .chain(worn)
            .enumerate()
            .map(|(n, (t, p, q))| item(first_id + n as u128, t, p, q));
        Inventory::restore(layout, items).unwrap()
    })
}
