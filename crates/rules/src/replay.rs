//! Makes a list of changes, one after the other, on the items of one or two
//! owners. Strict: each change must find the item exactly as it says.

use std::collections::BTreeMap;

use uuid::Uuid;

use crate::inventory::{Action, Change, Item, Layout, Place, RuleError};

/// Items by id, each with its one owner. That places are not shared is only
/// checked at the end, because a swap passes through a shared place.
pub(crate) struct Replay<O> {
    items: BTreeMap<Uuid, (O, Item)>,
}

impl<O: Copy + PartialEq> Replay<O> {
    pub fn new() -> Self {
        Self {
            items: BTreeMap::new(),
        }
    }

    pub fn load<'a>(
        &mut self,
        owner: O,
        items: impl Iterator<Item = &'a Item>,
    ) -> Result<(), RuleError> {
        for item in items {
            if self.items.insert(item.id, (owner, item.clone())).is_some() {
                return Err(RuleError::Inconsistent);
            }
        }
        Ok(())
    }

    /// `before` and `after` are the owners before and after the change; only
    /// a move may change the owner.
    pub fn make(&mut self, before: O, after: O, change: &Change) -> Result<(), RuleError> {
        if before != after && !matches!(change.action, Action::Move { .. }) {
            return Err(RuleError::Inconsistent);
        }
        match change.action {
            Action::Create { at, quantity } => {
                let item = Item {
                    id: change.item,
                    template: change.template.clone(),
                    place: at,
                    quantity,
                };
                if quantity == 0 || self.items.insert(item.id, (after, item)).is_some() {
                    return Err(RuleError::Inconsistent);
                }
            }
            Action::Move { from, to, quantity } => {
                let (owner, item) = self.expect(before, change, from, quantity)?;
                *owner = after;
                item.place = to;
            }
            Action::Adjust { at, from, to } => {
                let (_, item) = self.expect(before, change, at, from)?;
                if to == 0 {
                    return Err(RuleError::Inconsistent);
                }
                item.quantity = to;
            }
            Action::Destroy { at, quantity } => {
                self.expect(before, change, at, quantity)?;
                self.items.remove(&change.item);
            }
        }
        Ok(())
    }

    fn expect(
        &mut self,
        owner: O,
        change: &Change,
        place: Place,
        quantity: u16,
    ) -> Result<&mut (O, Item), RuleError> {
        self.items
            .get_mut(&change.item)
            .filter(|(o, item)| {
                *o == owner
                    && item.template == change.template
                    && item.place == place
                    && item.quantity == quantity
            })
            .ok_or(RuleError::Inconsistent)
    }

    /// The items an owner has in the end.
    pub fn result(&self, owner: O, layout: Layout) -> Result<BTreeMap<Place, Item>, RuleError> {
        let mut places = BTreeMap::new();
        for (_, item) in self.items.values().filter(|(o, _)| *o == owner) {
            if !layout.contains(item.place) || places.insert(item.place, item.clone()).is_some() {
                return Err(RuleError::Inconsistent);
            }
        }
        Ok(places)
    }
}
