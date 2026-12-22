//! What the server says the player owns, and the item requests under way.

use std::collections::HashMap;

use gamedata::{GameData, ItemDef, ItemKind};
use protocol::{ItemLocation, ItemRequest, ItemView, BAG_SLOTS, EQUIP_SLOT_WEAPON};
use uuid::Uuid;

/// Selects items by template in scripts: any weapon.
pub const ANY_WEAPON: &str = "any_weapon";

/// Changed only by [`Inventory::apply`]: a request changes nothing here until
/// the server confirms it.
#[derive(Debug, Default)]
pub struct Inventory {
    items: HashMap<Uuid, ItemView>,
}

impl Inventory {
    pub fn new(items: Vec<ItemView>) -> Self {
        Self {
            items: items.into_iter().map(|i| (i.id, i)).collect(),
        }
    }

    /// Applies `InventoryChanged`. Returns the items that are new.
    pub fn apply(&mut self, upserts: Vec<ItemView>, removed: &[Uuid]) -> Vec<ItemView> {
        for id in removed {
            self.items.remove(id);
        }
        let mut new = Vec::new();
        for item in upserts {
            if self.items.insert(item.id, item.clone()).is_none() {
                new.push(item);
            }
        }
        new
    }

    pub fn get(&self, id: Uuid) -> Option<&ItemView> {
        self.items.get(&id)
    }

    pub fn in_bag(&self, slot: u16) -> Option<&ItemView> {
        self.at(ItemLocation::Bag, slot)
    }

    pub fn weapon(&self) -> Option<&ItemView> {
        self.at(ItemLocation::Equipped, EQUIP_SLOT_WEAPON)
    }

    fn at(&self, location: ItemLocation, slot: u16) -> Option<&ItemView> {
        self.items
            .values()
            .find(|i| i.location == location && i.slot == slot)
    }

    pub fn bag_count(&self) -> usize {
        self.items
            .values()
            .filter(|i| i.location == ItemLocation::Bag)
            .count()
    }

    pub fn bag_full(&self) -> bool {
        self.bag_count() >= usize::from(BAG_SLOTS)
    }

    /// The bag item of a template (or [`ANY_WEAPON`]) in the lowest slot.
    pub fn first_in_bag(&self, data: &GameData, template: &str) -> Option<&ItemView> {
        self.items
            .values()
            .filter(|i| i.location == ItemLocation::Bag && matches(data, i, template))
            .min_by_key(|i| i.slot)
    }

    pub fn is_equipped(&self, data: &GameData, template: &str) -> bool {
        self.weapon().is_some_and(|i| matches(data, i, template))
    }
}

fn matches(data: &GameData, item: &ItemView, template: &str) -> bool {
    item.template == template
        || (template == ANY_WEAPON
            && data
                .items
                .get(&item.template)
                .is_some_and(|d| d.kind == ItemKind::Weapon))
}

/// Name to show for an item template, also if the data files do not know it.
pub fn item_name<'a>(data: &'a GameData, template: &'a str) -> &'a str {
    data.items.get(template).map_or(template, |d| &d.name)
}

pub fn item_stats(def: &ItemDef) -> String {
    match def.kind {
        ItemKind::Weapon => format!("Weapon, +{} attack", def.attack),
        ItemKind::Material => "Material".to_owned(),
    }
}

/// Requests sent and not answered yet, to say what an error is about.
#[derive(Debug, Default)]
pub struct ItemRequests {
    last: u32,
    open: HashMap<u32, &'static str>,
}

impl ItemRequests {
    /// Returns the request number to send.
    pub fn open(&mut self, op: &ItemRequest) -> u32 {
        self.last = self.last.wrapping_add(1);
        let what = match op {
            ItemRequest::MoveInBag { .. } => "move the item",
            ItemRequest::Equip { .. } => "equip the item",
            ItemRequest::Unequip { .. } => "unequip the item",
            ItemRequest::Destroy { .. } => "destroy the item",
        };
        self.open.insert(self.last, what);
        self.last
    }

    /// What the answered request wanted to do.
    pub fn close(&mut self, req: u32) -> &'static str {
        self.open.remove(&req).unwrap_or("change the inventory")
    }

    pub fn any_open(&self) -> bool {
        !self.open.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::game::testing::{data, item};

    #[test]
    fn a_swap_moves_both_items() {
        let (a, b) = (item("rusty_sword", 0), item("wolf_pelt", 1));
        let mut inv = Inventory::new(vec![a.clone(), b.clone()]);
        let moved = |i: &ItemView, slot| ItemView { slot, ..i.clone() };
        let new = inv.apply(vec![moved(&a, 1), moved(&b, 0)], &[]);
        assert!(new.is_empty(), "moving is not gaining");
        assert_eq!(inv.in_bag(0).map(|i| i.id), Some(b.id));
        assert_eq!(inv.in_bag(1).map(|i| i.id), Some(a.id));
        assert_eq!(inv.bag_count(), 2);
    }

    #[test]
    fn equipping_empties_the_bag_slot() {
        let sword = item("iron_sword", 4);
        let mut inv = Inventory::new(vec![sword.clone()]);
        assert!(inv.weapon().is_none());
        let equipped = ItemView {
            location: ItemLocation::Equipped,
            slot: EQUIP_SLOT_WEAPON,
            ..sword.clone()
        };
        inv.apply(vec![equipped], &[]);
        assert_eq!(inv.weapon().map(|i| i.id), Some(sword.id));
        assert!(inv.in_bag(4).is_none() && inv.bag_count() == 0);
        assert!(inv.is_equipped(&data(), "iron_sword"));
        assert!(inv.is_equipped(&data(), ANY_WEAPON));
        assert!(!inv.is_equipped(&data(), "rusty_sword"));
    }

    #[test]
    fn gains_and_removals() {
        let (a, b) = (item("wolf_pelt", 0), item("wolf_pelt", 1));
        let mut inv = Inventory::new(vec![a.clone()]);
        let new = inv.apply(vec![b.clone()], &[a.id, Uuid::from_u128(999)]);
        assert_eq!(new, vec![b.clone()]);
        assert!(inv.get(a.id).is_none() && inv.get(b.id).is_some());
    }

    #[test]
    fn finds_the_first_of_a_template() {
        let (late, early) = (item("rusty_sword", 9), item("rusty_sword", 2));
        let inv = Inventory::new(vec![late, early.clone(), item("wolf_pelt", 0)]);
        let find = |t| inv.first_in_bag(&data(), t).map(|i| i.id);
        assert_eq!(find("rusty_sword"), Some(early.id));
        assert_eq!(find(ANY_WEAPON), Some(early.id));
        assert_eq!(find("iron_sword"), None);
    }

    #[test]
    fn full_at_the_protocol_limit() {
        let items = (0..BAG_SLOTS).map(|s| item("wolf_pelt", s)).collect();
        assert!(Inventory::new(items).bag_full());
    }

    #[test]
    fn answers_are_matched_to_requests() {
        let mut requests = ItemRequests::default();
        let id = Uuid::nil();
        let first = requests.open(&ItemRequest::Equip { item: id });
        let second = requests.open(&ItemRequest::Destroy { item: id });
        assert_ne!(first, second);
        assert_eq!(requests.close(second), "destroy the item");
        assert_eq!(requests.close(first), "equip the item");
        assert!(!requests.any_open());
    }
}
