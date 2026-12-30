//! Loot drops. A drop is a claim that exists only in memory; it becomes an
//! item when the transaction of a pick-up commits.

use collision::distance;
use protocol::{ActionError, EntityId, ItemId, Vec3};
use uuid::Uuid;

use super::map::{ticks, MapState};
use super::monsters::Monster;
use crate::persistence::PickedDrop;

/// How far from the dead monster its drops land, in metres.
const SCATTER: f32 = 0.8;

pub(super) struct Drop {
    /// Becomes the id of the operation that picks it up, which can happen only
    /// once, and of the item, if one is created.
    pub drop_id: Uuid,
    pub template: ItemId,
    /// The character that may pick it up.
    pub owner: Uuid,
    pub position: Vec3,
    pub expires: u32,
    /// Someone is picking it up. It does not expire meanwhile.
    pub reserved: bool,
    /// How often it was given to another core.
    pub hop: u32,
}

impl MapState {
    pub(super) fn drop_loot(&mut self, monster: &Monster) {
        let Some(owner) = monster.top_damager() else {
            return;
        };
        let lifetime = ticks(self.data.game.world.loot_lifetime_secs.saturating_mul(1000));
        for entry in &monster.def.loot {
            if fastrand::f32() >= entry.chance {
                continue;
            }
            let near = [monster.position.x, monster.position.z];
            let position = self.scatter(near, SCATTER, 0.1).unwrap_or(monster.position);
            let id = self.new_entity_id();
            self.show(id, position, 0.0, false);
            let drop = Drop {
                drop_id: Uuid::new_v4(),
                template: entry.item,
                owner,
                position,
                expires: self.tick.saturating_add(lifetime),
                reserved: false,
                hop: 0,
            };
            self.drops.insert(id, drop);
        }
    }

    /// Checks a pick-up and reserves the drop for it.
    pub fn reserve_drop(
        &mut self,
        player: EntityId,
        entity: EntityId,
    ) -> Result<PickedDrop, ActionError> {
        let player = self
            .players
            .get(&player)
            .filter(|p| p.is_active())
            .ok_or(ActionError::WrongState)?;
        let range = self.data.game.world.loot_pickup_range;
        let visible = player.sees(entity);
        let drop = self
            .drops
            .get_mut(&entity)
            .filter(|_| visible)
            .ok_or(ActionError::InvalidTarget)?;
        if drop.owner != player.character.id {
            return Err(ActionError::NotYours);
        }
        if distance(player.character.position, drop.position) > range {
            return Err(ActionError::OutOfRange);
        }
        if drop.reserved {
            return Err(ActionError::Busy);
        }
        drop.reserved = true;
        Ok(PickedDrop {
            map: 0,
            entity,
            drop_id: drop.drop_id,
        })
    }

    /// Makes a reserved drop available again.
    pub fn free_drop(&mut self, picked: PickedDrop) {
        if let Some(drop) = self
            .drops
            .get_mut(&picked.entity)
            .filter(|d| d.drop_id == picked.drop_id)
        {
            drop.reserved = false;
        }
    }

    /// Removes a drop that has become an item.
    pub fn take_drop(&mut self, picked: PickedDrop) {
        if self
            .drops
            .get(&picked.entity)
            .is_some_and(|d| d.drop_id == picked.drop_id)
        {
            self.remove_drop(picked.entity);
        }
    }

    pub fn drop_template(&self, picked: PickedDrop) -> Option<ItemId> {
        self.drops
            .get(&picked.entity)
            .filter(|d| d.drop_id == picked.drop_id)
            .map(|d| d.template)
    }

    pub(super) fn expire_drops(&mut self) {
        let tick = self.tick;
        let expired: Vec<EntityId> = self
            .drops
            .iter()
            .filter(|(_, d)| !d.reserved && tick >= d.expires)
            .map(|(id, _)| *id)
            .collect();
        for id in expired {
            self.remove_drop(id);
        }
    }

    fn remove_drop(&mut self, id: EntityId) {
        if let Some(drop) = self.drops.remove(&id) {
            self.grid.remove(id, drop.position);
        }
    }
}
