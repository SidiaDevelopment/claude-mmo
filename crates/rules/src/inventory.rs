use std::collections::{BTreeMap, HashSet};

use uuid::Uuid;

/// Where an item is. A place holds at most one item.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Place {
    Bag(u16),
    Equipped(u16),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Item {
    pub id: Uuid,
    /// Which kind of item it is; opaque to the rules.
    pub template: String,
    pub place: Place,
}

/// How many places a character has.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Layout {
    pub bag_slots: u16,
    pub equipment_slots: u16,
}

impl Layout {
    fn contains(self, place: Place) -> bool {
        match place {
            Place::Bag(slot) => slot < self.bag_slots,
            Place::Equipped(slot) => slot < self.equipment_slots,
        }
    }
}

/// Something a player asks for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Operation {
    /// Move a bag item to a bag slot, swapping with what is there.
    MoveInBag { item: Uuid, to_slot: u16 },
    /// Equip a bag item. What was equipped takes the vacated bag slot.
    Equip { item: Uuid },
    /// Move an equipped item to the first free bag slot.
    Unequip { item: Uuid },
    /// Destroy a bag item for good.
    Destroy { item: Uuid },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Reason {
    Loot,
    Equip,
    Unequip,
    Rearrange,
    Destroy,
}

/// One item changing its place. `from` is None for a new item, `to` is None
/// for a destroyed one; never both.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Change {
    pub item: Uuid,
    pub template: String,
    pub from: Option<Place>,
    pub to: Option<Place>,
    pub reason: Reason,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum RuleError {
    #[error("no such item")]
    NoSuchItem,
    #[error("no such slot")]
    InvalidSlot,
    #[error("the item cannot be equipped")]
    NotEquippable,
    #[error("the item is not in the right place for this")]
    WrongLocation,
    #[error("the bag is full")]
    BagFull,
    /// Items or changes that contradict each other or the inventory. Never
    /// the result of planning an operation.
    #[error("inconsistent items")]
    Inconsistent,
}

/// The items of one character.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Inventory {
    layout: Layout,
    /// Keyed by place, which makes "one item per place" structural.
    items: BTreeMap<Place, Item>,
}

impl Inventory {
    pub fn new(layout: Layout) -> Self {
        Self {
            layout,
            items: BTreeMap::new(),
        }
    }

    /// Builds an inventory from stored items. `Inconsistent` if two share an
    /// id or a place, `InvalidSlot` if one is outside the layout.
    pub fn restore(
        layout: Layout,
        items: impl IntoIterator<Item = Item>,
    ) -> Result<Self, RuleError> {
        let mut inventory = Self::new(layout);
        let mut ids = HashSet::new();
        for item in items {
            if !layout.contains(item.place) {
                return Err(RuleError::InvalidSlot);
            }
            if !ids.insert(item.id) || inventory.items.insert(item.place, item).is_some() {
                return Err(RuleError::Inconsistent);
            }
        }
        Ok(inventory)
    }

    pub fn layout(&self) -> Layout {
        self.layout
    }

    /// All items, the bag first, in slot order.
    pub fn items(&self) -> impl Iterator<Item = &Item> {
        self.items.values()
    }

    pub fn get(&self, id: Uuid) -> Option<&Item> {
        self.items.values().find(|i| i.id == id)
    }

    pub fn at(&self, place: Place) -> Option<&Item> {
        self.items.get(&place)
    }

    pub fn first_free_bag_slot(&self) -> Option<u16> {
        (0..self.layout.bag_slots).find(|slot| !self.items.contains_key(&Place::Bag(*slot)))
    }

    /// Checks an operation and returns the changes it consists of. Empty if
    /// everything is already as requested.
    ///
    /// `equipment_slot` tells in which equipment slot an item of a template
    /// goes, or None if it cannot be equipped.
    pub fn plan(
        &self,
        operation: Operation,
        equipment_slot: impl Fn(&str) -> Option<u16>,
    ) -> Result<Vec<Change>, RuleError> {
        match operation {
            Operation::MoveInBag { item, to_slot } => {
                let item = self.bag_item(item)?;
                let to = Place::Bag(to_slot);
                if !self.layout.contains(to) {
                    return Err(RuleError::InvalidSlot);
                }
                if item.place == to {
                    return Ok(Vec::new());
                }
                Ok(self.exchange(item, to, Reason::Rearrange, Reason::Rearrange))
            }
            Operation::Equip { item } => {
                let item = self.bag_item(item)?;
                let to = equipment_slot(&item.template)
                    .map(Place::Equipped)
                    .ok_or(RuleError::NotEquippable)?;
                if !self.layout.contains(to) {
                    return Err(RuleError::NotEquippable);
                }
                Ok(self.exchange(item, to, Reason::Equip, Reason::Unequip))
            }
            Operation::Unequip { item } => {
                let item = self.get(item).ok_or(RuleError::NoSuchItem)?;
                if !matches!(item.place, Place::Equipped(_)) {
                    return Err(RuleError::WrongLocation);
                }
                let slot = self.first_free_bag_slot().ok_or(RuleError::BagFull)?;
                Ok(vec![relocate(
                    item,
                    Some(Place::Bag(slot)),
                    Reason::Unequip,
                )])
            }
            Operation::Destroy { item } => {
                Ok(vec![relocate(self.bag_item(item)?, None, Reason::Destroy)])
            }
        }
    }

    /// Plans adding a new item to the first free bag slot.
    pub fn plan_mint(&self, id: Uuid, template: &str) -> Result<Change, RuleError> {
        if self.get(id).is_some() {
            return Err(RuleError::Inconsistent);
        }
        let slot = self.first_free_bag_slot().ok_or(RuleError::BagFull)?;
        Ok(Change {
            item: id,
            template: template.to_owned(),
            from: None,
            to: Some(Place::Bag(slot)),
            reason: Reason::Loot,
        })
    }

    /// Makes planned changes, all or none. `Inconsistent` if they do not fit
    /// this inventory (it has changed since they were planned).
    pub fn apply(&mut self, changes: &[Change]) -> Result<(), RuleError> {
        let mut items = self.items.clone();
        // Take everything out first and put it back second, for swaps.
        for change in changes {
            if let Some(from) = change.from {
                let taken = items.remove(&from).ok_or(RuleError::Inconsistent)?;
                if taken.id != change.item || taken.template != change.template {
                    return Err(RuleError::Inconsistent);
                }
            } else if change.to.is_none() || self.get(change.item).is_some() {
                return Err(RuleError::Inconsistent);
            }
        }
        for change in changes {
            let Some(place) = change.to else { continue };
            let item = Item {
                id: change.item,
                template: change.template.clone(),
                place,
            };
            let free = self.layout.contains(place) && !items.values().any(|i| i.id == item.id);
            if !free || items.insert(place, item).is_some() {
                return Err(RuleError::Inconsistent);
            }
        }
        self.items = items;
        Ok(())
    }

    fn bag_item(&self, id: Uuid) -> Result<&Item, RuleError> {
        let item = self.get(id).ok_or(RuleError::NoSuchItem)?;
        if matches!(item.place, Place::Bag(_)) {
            Ok(item)
        } else {
            Err(RuleError::WrongLocation)
        }
    }

    /// Moves `item` to `to`; an item already there goes the opposite way.
    fn exchange(&self, item: &Item, to: Place, reason: Reason, displaced: Reason) -> Vec<Change> {
        let mut changes = vec![relocate(item, Some(to), reason)];
        if let Some(other) = self.at(to) {
            changes.push(relocate(other, Some(item.place), displaced));
        }
        changes
    }
}

fn relocate(item: &Item, to: Option<Place>, reason: Reason) -> Change {
    Change {
        item: item.id,
        template: item.template.clone(),
        from: Some(item.place),
        to,
        reason,
    }
}
