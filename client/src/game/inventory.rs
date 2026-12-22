//! What the server says the player owns, and the item requests under way.

use std::collections::{BTreeMap, HashMap};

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

/// The two kinds of potion the action bar has a button for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Potion {
    Health,
    Mana,
}

impl Potion {
    pub fn fits(self, def: &ItemDef) -> bool {
        def.kind == ItemKind::Consumable
            && match self {
                Self::Health => def.heal > 0,
                Self::Mana => def.restore_mana > 0,
            }
    }
}

impl Inventory {
    pub fn new(items: Vec<ItemView>) -> Self {
        Self {
            items: items.into_iter().map(|i| (i.id, i)).collect(),
        }
    }

    /// Applies `InventoryChanged`. Returns what the player has more of than
    /// before, by template; moving, merging and wearing are not gains.
    pub fn apply(&mut self, upserts: Vec<ItemView>, removed: &[Uuid]) -> Vec<(String, u32)> {
        let before = self.totals();
        for id in removed {
            self.items.remove(id);
        }
        for item in upserts {
            self.items.insert(item.id, item);
        }
        let gained = |(template, now): (String, u32)| {
            let more = now.saturating_sub(before.get(&template).copied().unwrap_or(0));
            (more > 0).then_some((template, more))
        };
        self.totals().into_iter().filter_map(gained).collect()
    }

    fn totals(&self) -> BTreeMap<String, u32> {
        let mut totals = BTreeMap::new();
        for item in self.items.values() {
            *totals.entry(item.template.clone()).or_default() += u32::from(item.quantity);
        }
        totals
    }

    pub fn get(&self, id: Uuid) -> Option<&ItemView> {
        self.items.get(&id)
    }

    pub fn in_bag(&self, slot: u16) -> Option<&ItemView> {
        self.at(ItemLocation::Bag, slot)
    }

    /// What is worn in one of the `EQUIP_SLOT_...`.
    pub fn worn(&self, slot: u16) -> Option<&ItemView> {
        self.at(ItemLocation::Equipped, slot)
    }

    pub fn weapon(&self) -> Option<&ItemView> {
        self.worn(EQUIP_SLOT_WEAPON)
    }

    fn at(&self, location: ItemLocation, slot: u16) -> Option<&ItemView> {
        self.items
            .values()
            .find(|i| i.location == location && i.slot == slot)
    }

    /// The bag's contents in slot order.
    pub fn bag(&self) -> Vec<&ItemView> {
        let in_bag = |i: &&ItemView| i.location == ItemLocation::Bag;
        let mut bag: Vec<_> = self.items.values().filter(in_bag).collect();
        bag.sort_by_key(|i| i.slot);
        bag
    }

    pub fn bag_count(&self) -> usize {
        self.bag().len()
    }

    pub fn bag_full(&self) -> bool {
        self.bag_count() >= usize::from(BAG_SLOTS)
    }

    /// Whether `quantity` more of a template fit, on stacks or free slots.
    pub fn has_room(&self, def: &ItemDef, quantity: u16) -> bool {
        let stack = u32::from(def.max_stack.max(1));
        let free = usize::from(BAG_SLOTS).saturating_sub(self.bag_count());
        let on_stacks: u32 = self
            .bag()
            .iter()
            .filter(|i| i.template == def.key)
            .map(|i| stack.saturating_sub(u32::from(i.quantity)))
            .sum();
        on_stacks + stack * free as u32 >= u32::from(quantity)
    }

    /// The bag item of a template (or [`ANY_WEAPON`]) in the lowest slot.
    pub fn first_in_bag(&self, data: &GameData, template: &str) -> Option<&ItemView> {
        let mut bag = self.bag().into_iter();
        bag.find(|i| matches(data, i, template))
    }

    /// How many units of a template are in the bag.
    pub fn count(&self, data: &GameData, template: &str) -> u32 {
        let bag = self.bag().into_iter();
        bag.filter(|i| matches(data, i, template))
            .map(|i| u32::from(i.quantity))
            .sum()
    }

    /// The first potion of a kind, and how many there are in all.
    pub fn potion(&self, data: &GameData, potion: Potion) -> Option<(&ItemView, u32)> {
        let fits = |i: &&ItemView| data.items.get(&i.template).is_some_and(|d| potion.fits(d));
        let found: Vec<_> = self.bag().into_iter().filter(fits).collect();
        let count = found.iter().map(|i| u32::from(i.quantity)).sum();
        found.first().map(|first| (*first, count))
    }

    pub fn is_equipped(&self, data: &GameData, template: &str) -> bool {
        let mut worn = self.items.values();
        worn.any(|i| i.location == ItemLocation::Equipped && matches(data, i, template))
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

/// "Wolf Pelt x3", or only the name for a single one.
pub fn stack_name(data: &GameData, template: &str, quantity: u32) -> String {
    let name = item_name(data, template);
    if quantity > 1 {
        format!("{name} x{quantity}")
    } else {
        name.to_owned()
    }
}

/// The number in the corner of a slot. None for things that do not stack.
pub fn stack_label(quantity: u16) -> Option<String> {
    (quantity > 1).then(|| quantity.to_string())
}

pub fn slot_name(slot: u16) -> &'static str {
    match slot {
        protocol::EQUIP_SLOT_WEAPON => "Weapon",
        protocol::EQUIP_SLOT_HEAD => "Head",
        protocol::EQUIP_SLOT_CHEST => "Chest",
        protocol::EQUIP_SLOT_RING => "Ring",
        _ => "Equipment",
    }
}

pub fn item_stats(def: &ItemDef) -> String {
    let kind = match def.kind {
        ItemKind::Weapon => "Weapon",
        ItemKind::Head => "Head",
        ItemKind::Chest => "Chest",
        ItemKind::Ring => "Ring",
        ItemKind::Material => "Material, for selling",
        ItemKind::Consumable => "Potion",
    };
    let mut parts = vec![kind.to_owned()];
    for (amount, what) in [
        (def.attack, "attack"),
        (def.defense, "defense"),
        (def.max_hp, "max health"),
    ] {
        if amount > 0 {
            parts.push(format!("+{amount} {what}"));
        }
    }
    for (amount, what) in [(def.heal, "health"), (def.restore_mana, "mana")] {
        if amount > 0 {
            parts.push(format!("restores {amount} {what}"));
        }
    }
    parts.join(", ")
}

/// Completes "Could not ...".
pub fn describe(op: &ItemRequest) -> &'static str {
    match op {
        ItemRequest::MoveInBag { .. } => "move the item",
        ItemRequest::Equip { .. } => "equip the item",
        ItemRequest::Unequip { .. } => "unequip the item",
        ItemRequest::Destroy { .. } => "destroy the item",
        ItemRequest::Use { .. } => "use the item",
    }
}

/// Numbered requests sent and not answered yet.
#[derive(Debug)]
pub struct OpenRequests<T> {
    last: u32,
    open: HashMap<u32, T>,
}

impl<T> Default for OpenRequests<T> {
    fn default() -> Self {
        Self {
            last: 0,
            open: HashMap::new(),
        }
    }
}

impl<T> OpenRequests<T> {
    /// Returns the request number to send.
    pub fn open(&mut self, what: T) -> u32 {
        self.last = self.last.wrapping_add(1);
        self.open.insert(self.last, what);
        self.last
    }

    /// What the answered request wanted to do.
    pub fn close(&mut self, req: u32) -> Option<T> {
        self.open.remove(&req)
    }

    pub fn any_open(&self) -> bool {
        !self.open.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::game::testing::{data, item, stack};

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
    fn four_things_can_be_worn() {
        let worn = |template, slot| ItemView {
            location: ItemLocation::Equipped,
            ..item(template, slot)
        };
        let inv = Inventory::new(vec![
            worn("iron_sword", 0),
            worn("leather_cap", 1),
            worn("copper_ring", 3),
            item("leather_vest", 2),
        ]);
        let name = |slot| inv.worn(slot).map(|i| i.template.as_str());
        assert_eq!(name(0), Some("iron_sword"));
        assert_eq!(name(1), Some("leather_cap"));
        assert_eq!(name(2), None, "slot 2 of the bag is not the chest");
        assert_eq!(name(3), Some("copper_ring"));
        assert_eq!(inv.bag_count(), 1);
        assert!(inv.is_equipped(&data(), "copper_ring"));
        assert!(inv.is_equipped(&data(), ANY_WEAPON));
        assert!(!inv.is_equipped(&data(), "leather_vest"));
    }

    #[test]
    fn gains_count_units_not_stacks() {
        let pelts = stack("wolf_pelt", 0, 3);
        let mut inv = Inventory::new(vec![pelts.clone()]);
        let more = ItemView {
            quantity: 5,
            ..pelts.clone()
        };
        let gained = inv.apply(vec![more, item("boar_tusk", 1)], &[]);
        assert_eq!(gained, [("boar_tusk".into(), 1), ("wolf_pelt".into(), 2)]);
        // Two stacks become one: nothing gained, nothing lost.
        let second = stack("wolf_pelt", 2, 2);
        inv.apply(vec![second.clone()], &[]);
        let merged = ItemView {
            quantity: 7,
            ..pelts
        };
        assert!(inv.apply(vec![merged], &[second.id]).is_empty());
        assert_eq!(inv.count(&data(), "wolf_pelt"), 7);
    }

    #[test]
    fn stacks_are_labelled() {
        assert_eq!(stack_label(1), None);
        assert_eq!(stack_label(12).as_deref(), Some("12"));
        assert_eq!(stack_name(&data(), "wolf_pelt", 1), "Wolf Pelt");
        assert_eq!(stack_name(&data(), "wolf_pelt", 3), "Wolf Pelt x3");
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
    fn potions_for_the_action_bar() {
        let inv = Inventory::new(vec![
            stack("health_potion", 7, 4),
            stack("health_potion", 3, 2),
            stack("wolf_pelt", 0, 9),
        ]);
        let (first, count) = inv.potion(&data(), Potion::Health).unwrap();
        assert_eq!((first.slot, count), (3, 6));
        assert!(inv.potion(&data(), Potion::Mana).is_none());
    }

    #[test]
    fn room_is_on_stacks_too() {
        let data = data();
        let potion = &data.items["health_potion"];
        let mut items: Vec<_> = (1..BAG_SLOTS).map(|s| item("rusty_sword", s)).collect();
        items.push(stack("health_potion", 0, potion.max_stack - 2));
        let inv = Inventory::new(items);
        assert!(inv.bag_full());
        assert!(inv.has_room(potion, 2) && !inv.has_room(potion, 3));
        assert!(!inv.has_room(&data.items["leather_cap"], 1));
    }

    #[test]
    fn answers_are_matched_to_requests() {
        let mut requests = OpenRequests::default();
        let id = Uuid::nil();
        let first = requests.open(ItemRequest::Equip { item: id });
        let second = requests.open(ItemRequest::Destroy { item: id });
        assert_ne!(first, second);
        let what = |op: Option<ItemRequest>| op.map(|op| describe(&op));
        assert_eq!(what(requests.close(second)), Some("destroy the item"));
        assert_eq!(what(requests.close(first)), Some("equip the item"));
        assert!(!requests.any_open() && requests.close(first).is_none());
    }
}
