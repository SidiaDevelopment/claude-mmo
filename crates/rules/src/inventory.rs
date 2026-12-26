use std::collections::{BTreeMap, BTreeSet, HashSet};

use ids::ItemId;
use uuid::Uuid;

use crate::replay::Replay;

/// Where an item is. A place holds at most one item.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Place {
    Bag(u16),
    Equipped(u16),
}

/// An item, or a stack of `quantity` units that share one id.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Item {
    pub id: Uuid,
    /// Which kind of item it is; opaque to the rules.
    pub template: ItemId,
    pub place: Place,
    /// At least 1.
    pub quantity: u16,
}

/// How many places a character has.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Layout {
    pub bag_slots: u16,
    pub equipment_slots: u16,
}

impl Layout {
    pub(crate) fn contains(self, place: Place) -> bool {
        match place {
            Place::Bag(slot) => slot < self.bag_slots,
            Place::Equipped(slot) => slot < self.equipment_slots,
        }
    }
}

/// What the rules need to know about a template. Supplied by the caller.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TemplateRules {
    /// The equipment slot such an item goes in; None if it cannot be equipped.
    pub equipment_slot: Option<u16>,
    /// How many units share a place. 1 (or 0) means it does not stack.
    pub max_stack: u16,
}

/// Something a player asks for. All of them are about whole stacks, except
/// `Use` and `Sell`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Operation {
    /// Move a bag item to a bag slot. Onto a stack of the same template with
    /// room left, as many units as fit are merged into it and the rest stays
    /// where it was. Anything else there is swapped.
    MoveInBag { item: Uuid, to_slot: u16 },
    /// Equip a bag item. What was equipped takes the vacated bag slot.
    Equip { item: Uuid },
    /// Move an equipped item to the first free bag slot.
    Unequip { item: Uuid },
    /// Destroy a bag item for good.
    Destroy { item: Uuid },
    /// Remove one unit of a bag item. Whether it is usable at all is for the
    /// caller to decide.
    Use { item: Uuid },
    /// Remove units of a bag item. The gold is the caller's business.
    Sell { item: Uuid, units: u16 },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Reason {
    Loot,
    Equip,
    Unequip,
    Rearrange,
    Destroy,
    Use,
    Merge,
    ShopBuy,
    ShopSell,
    Trade,
    /// Given or taken by a story.
    Story,
}

/// What happens to one item. The variants are the actions of the database
/// audit: mint, move, adjust, destroy.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    Create {
        at: Place,
        quantity: u16,
    },
    /// The quantity stays the same.
    Move {
        from: Place,
        to: Place,
        quantity: u16,
    },
    /// The quantity changes from `from` to `to` (at least 1) in place.
    Adjust {
        at: Place,
        from: u16,
        to: u16,
    },
    /// The item and all its `quantity` units are gone.
    Destroy {
        at: Place,
        quantity: u16,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Change {
    pub item: Uuid,
    pub template: ItemId,
    pub action: Action,
    pub reason: Reason,
}

impl Change {
    /// Where the item was; None for a new one.
    pub fn from(&self) -> Option<Place> {
        match self.action {
            Action::Create { .. } => None,
            Action::Move { from, .. } => Some(from),
            Action::Adjust { at, .. } | Action::Destroy { at, .. } => Some(at),
        }
    }

    /// Where the item is afterwards; None for a destroyed one.
    pub fn to(&self) -> Option<Place> {
        match self.action {
            Action::Create { at, .. } | Action::Adjust { at, .. } => Some(at),
            Action::Move { to, .. } => Some(to),
            Action::Destroy { .. } => None,
        }
    }

    /// `item_audit.quantity`: the units after the change or, for a destroyed
    /// item, the units destroyed.
    pub fn quantity(&self) -> u16 {
        match self.action {
            Action::Create { quantity, .. }
            | Action::Move { quantity, .. }
            | Action::Destroy { quantity, .. } => quantity,
            Action::Adjust { to, .. } => to,
        }
    }
}

/// All changes of one operation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Plan {
    /// The id the caller gave the operation.
    pub op_id: Uuid,
    /// Empty if everything is already as requested.
    pub changes: Vec<Change>,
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
    /// The operation would move, change or remove a locked item.
    #[error("the item is locked")]
    Locked,
    /// No units at all, or more than the stack has.
    #[error("invalid quantity")]
    InvalidQuantity,
    /// Items or changes that contradict each other or the inventory. Never
    /// the result of planning an operation with a fresh item id.
    #[error("inconsistent items")]
    Inconsistent,
}

/// The items of one character. Equality includes the locks; compare
/// [`Inventory::items`] to leave them out.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Inventory {
    layout: Layout,
    /// Keyed by place, which makes "one item per place" structural.
    items: BTreeMap<Place, Item>,
    locked: BTreeSet<Uuid>,
}

impl Inventory {
    pub fn new(layout: Layout) -> Self {
        Self {
            layout,
            items: BTreeMap::new(),
            locked: BTreeSet::new(),
        }
    }

    /// Builds an inventory from stored items, none locked. `Inconsistent` if
    /// two share an id or a place, `InvalidSlot` if one is outside the layout,
    /// `InvalidQuantity` if one has no units.
    ///
    /// A stack above its template's maximum (which may have been lowered
    /// since) is accepted: it can be used up, but never grows.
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
            if item.quantity == 0 {
                return Err(RuleError::InvalidQuantity);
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

    /// Makes exactly these items the locked ones, instead of those locked so
    /// far: the items of the character's open trade offer. `NoSuchItem`, with
    /// the locks unchanged, if one does not exist.
    pub fn set_locked(&mut self, items: impl IntoIterator<Item = Uuid>) -> Result<(), RuleError> {
        let locked: BTreeSet<Uuid> = items.into_iter().collect();
        if locked.iter().any(|id| self.get(*id).is_none()) {
            return Err(RuleError::NoSuchItem);
        }
        self.locked = locked;
        Ok(())
    }

    pub fn unlock_all(&mut self) {
        self.locked.clear();
    }

    pub fn is_locked(&self, item: Uuid) -> bool {
        self.locked.contains(&item)
    }

    /// Checks an operation and returns the changes it consists of.
    /// `op_id` is any id for the operation; `rules` describes templates.
    pub fn plan(
        &self,
        op_id: Uuid,
        operation: Operation,
        rules: impl Fn(ItemId) -> TemplateRules,
    ) -> Result<Plan, RuleError> {
        let changes = match operation {
            Operation::MoveInBag { item, to_slot } => {
                let item = self.bag_item(item)?;
                let to = Place::Bag(to_slot);
                if !self.layout.contains(to) {
                    return Err(RuleError::InvalidSlot);
                }
                self.move_in_bag(item, to, rules(item.template).max_stack)?
            }
            Operation::Equip { item } => {
                let item = self.bag_item(item)?;
                let to = rules(item.template)
                    .equipment_slot
                    .map(Place::Equipped)
                    .filter(|to| self.layout.contains(*to))
                    .ok_or(RuleError::NotEquippable)?;
                // Only one unit can be worn.
                if item.quantity != 1 {
                    return Err(RuleError::NotEquippable);
                }
                self.exchange(item, to, Reason::Equip, Reason::Unequip)?
            }
            Operation::Unequip { item } => {
                let item = self.get(item).ok_or(RuleError::NoSuchItem)?;
                if !matches!(item.place, Place::Equipped(_)) {
                    return Err(RuleError::WrongLocation);
                }
                self.unlocked(item)?;
                let slot = self.first_free_bag_slot().ok_or(RuleError::BagFull)?;
                vec![relocate(item, Place::Bag(slot), Reason::Unequip)]
            }
            Operation::Destroy { item } => {
                let item = self.bag_item(item)?;
                vec![remove(item, item.quantity, Reason::Destroy)?]
            }
            Operation::Use { item } => vec![remove(self.bag_item(item)?, 1, Reason::Use)?],
            Operation::Sell { item, units } => {
                vec![remove(self.bag_item(item)?, units, Reason::ShopSell)?]
            }
        };
        Ok(Plan { op_id, changes })
    }

    /// Plans adding units: first to existing stacks of the template in the
    /// bag, then to free bag slots, both in slot order. `BagFull` if they do
    /// not all fit. Locked stacks are left alone.
    ///
    /// `new_id` is called once for each new item, in slot order; each id must
    /// be one that was never used before.
    pub fn plan_add(
        &self,
        op_id: Uuid,
        template: ItemId,
        units: u16,
        reason: Reason,
        rules: impl Fn(ItemId) -> TemplateRules,
        mut new_id: impl FnMut() -> Uuid,
    ) -> Result<Plan, RuleError> {
        if units == 0 {
            return Err(RuleError::InvalidQuantity);
        }
        let max_stack = rules(template).max_stack.max(1);
        let mut after = self.clone();
        let (mut changes, mut left) = after.fill_stacks(template, units, max_stack, reason);
        while left > 0 {
            let slot = after.first_free_bag_slot().ok_or(RuleError::BagFull)?;
            let item = Item {
                id: new_id(),
                template,
                place: Place::Bag(slot),
                quantity: left.min(max_stack),
            };
            if after.get(item.id).is_some() {
                return Err(RuleError::Inconsistent);
            }
            left -= item.quantity;
            changes.push(change(
                &item,
                Action::Create {
                    at: item.place,
                    quantity: item.quantity,
                },
                reason,
            ));
            after.put(item);
        }
        Ok(Plan { op_id, changes })
    }

    /// Plans taking units out of the bag and then adding others, all or
    /// nothing. The room of what is taken is free for what is added. Of
    /// several stacks the smallest is taken first; what is locked or worn is
    /// never taken.
    ///
    /// `NoSuchItem` if there are not enough units to take, `BagFull` if what
    /// is added does not fit. `new_id` is as in [`Inventory::plan_add`].
    pub fn plan_exchange(
        &self,
        op_id: Uuid,
        take: &[(ItemId, u16)],
        add: &[(ItemId, u16)],
        reason: Reason,
        rules: impl Fn(ItemId) -> TemplateRules,
        mut new_id: impl FnMut() -> Uuid,
    ) -> Result<Plan, RuleError> {
        let mut after = self.clone();
        let mut changes = Vec::new();
        for (template, units) in take {
            let mut left = *units;
            let mut stacks: Vec<Item> = after
                .items()
                .filter(|i| matches!(i.place, Place::Bag(_)) && i.template == *template)
                .filter(|i| !after.is_locked(i.id))
                .cloned()
                .collect();
            stacks.sort_by_key(|i| i.quantity);
            for stack in stacks {
                if left == 0 {
                    break;
                }
                let taken = left.min(stack.quantity);
                left -= taken;
                let change = remove(&stack, taken, reason)?;
                after.apply(std::slice::from_ref(&change))?;
                changes.push(change);
            }
            if left > 0 {
                return Err(RuleError::NoSuchItem);
            }
        }
        for (template, units) in add {
            let plan = after.plan_add(op_id, *template, *units, reason, &rules, &mut new_id)?;
            after.apply(&plan.changes)?;
            changes.extend(plan.changes);
        }
        Ok(Plan { op_id, changes })
    }

    /// Makes planned changes, all or none. `Inconsistent` if they do not fit
    /// this inventory (it has changed since they were planned).
    ///
    /// Locks are not checked: these changes are already committed, and
    /// refusing them would only make the memory wrong. The lock of an item
    /// that is destroyed goes with it.
    pub fn apply(&mut self, changes: &[Change]) -> Result<(), RuleError> {
        let mut replay = Replay::new();
        replay.load((), self.items())?;
        for change in changes {
            replay.make((), (), change)?;
        }
        let items = replay.result((), self.layout)?;
        self.replace_items(items);
        Ok(())
    }

    pub(crate) fn replace_items(&mut self, items: BTreeMap<Place, Item>) {
        let ids: HashSet<Uuid> = items.values().map(|i| i.id).collect();
        self.locked.retain(|id| ids.contains(id));
        self.items = items;
    }

    pub(crate) fn take(&mut self, place: Place) -> Option<Item> {
        self.items.remove(&place)
    }

    pub(crate) fn put(&mut self, item: Item) {
        self.items.insert(item.place, item);
    }

    /// Adds units to unlocked bag stacks with room and returns the changes
    /// and how many units are left over.
    pub(crate) fn fill_stacks(
        &mut self,
        template: ItemId,
        mut units: u16,
        max_stack: u16,
        reason: Reason,
    ) -> (Vec<Change>, u16) {
        let mut changes = Vec::new();
        for item in self.items.values_mut() {
            let usable = matches!(item.place, Place::Bag(_))
                && item.template == template
                && !self.locked.contains(&item.id);
            let added = units.min(max_stack.saturating_sub(item.quantity));
            if usable && added > 0 {
                let quantity = item.quantity + added;
                changes.push(adjust(item, quantity, reason));
                item.quantity = quantity;
                units -= added;
            }
        }
        (changes, units)
    }

    /// An unlocked item in the bag.
    fn bag_item(&self, id: Uuid) -> Result<&Item, RuleError> {
        let item = self.get(id).ok_or(RuleError::NoSuchItem)?;
        if !matches!(item.place, Place::Bag(_)) {
            return Err(RuleError::WrongLocation);
        }
        self.unlocked(item)?;
        Ok(item)
    }

    fn unlocked(&self, item: &Item) -> Result<(), RuleError> {
        if self.is_locked(item.id) {
            Err(RuleError::Locked)
        } else {
            Ok(())
        }
    }

    fn move_in_bag(
        &self,
        item: &Item,
        to: Place,
        max_stack: u16,
    ) -> Result<Vec<Change>, RuleError> {
        if item.place == to {
            return Ok(Vec::new());
        }
        if let Some(target) = self.at(to).filter(|t| t.template == item.template) {
            let merged = item.quantity.min(max_stack.saturating_sub(target.quantity));
            if merged > 0 {
                self.unlocked(target)?;
                return Ok(vec![
                    adjust(target, target.quantity + merged, Reason::Merge),
                    remove(item, merged, Reason::Merge)?,
                ]);
            }
        }
        self.exchange(item, to, Reason::Rearrange, Reason::Rearrange)
    }

    /// Moves `item` to `to`; an item already there goes the opposite way.
    fn exchange(
        &self,
        item: &Item,
        to: Place,
        reason: Reason,
        displaced: Reason,
    ) -> Result<Vec<Change>, RuleError> {
        let mut changes = vec![relocate(item, to, reason)];
        if let Some(other) = self.at(to) {
            self.unlocked(other)?;
            changes.push(relocate(other, item.place, displaced));
        }
        Ok(changes)
    }
}

pub(crate) fn change(item: &Item, action: Action, reason: Reason) -> Change {
    Change {
        item: item.id,
        template: item.template,
        action,
        reason,
    }
}

fn relocate(item: &Item, to: Place, reason: Reason) -> Change {
    let action = Action::Move {
        from: item.place,
        to,
        quantity: item.quantity,
    };
    change(item, action, reason)
}

fn adjust(item: &Item, quantity: u16, reason: Reason) -> Change {
    let action = Action::Adjust {
        at: item.place,
        from: item.quantity,
        to: quantity,
    };
    change(item, action, reason)
}

/// Removes units: the stack shrinks, or is destroyed with its last unit.
pub(crate) fn remove(item: &Item, units: u16, reason: Reason) -> Result<Change, RuleError> {
    if units == 0 || units > item.quantity {
        return Err(RuleError::InvalidQuantity);
    }
    if units < item.quantity {
        return Ok(adjust(item, item.quantity - units, reason));
    }
    let action = Action::Destroy {
        at: item.place,
        quantity: item.quantity,
    };
    Ok(change(item, action, reason))
}
