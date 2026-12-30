//! Loot drops. A drop is a claim that exists only in the memory of the core that
//! it was dropped at, and stays there; it becomes an item when the keeper has
//! written that, whichever core the player belongs to.

use collision::distance;
use protocol::{ActionError, EntityId, ItemId, Vec3};
use uuid::Uuid;

use super::map::{ticks, MapState};
use super::monsters::Monster;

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
            };
            self.drops.insert(id, drop);
        }
    }

    /// Lets a player pick up a drop of this core.
    pub(super) fn pick_up(&mut self, id: EntityId, drop: EntityId) -> Result<(), ActionError> {
        let player = self
            .player(id)
            .filter(|p| p.is_active())
            .ok_or(ActionError::WrongState)?;
        let found = self.drops.get(&drop).filter(|_| player.sees(drop));
        let position = found.ok_or(ActionError::InvalidTarget)?.position;
        let character = player.character.id;
        let range = self.data.game.world.loot_pickup_range;
        let is_near = distance(player.character.position, position) <= range;
        self.reserve_drop(drop, character, is_near)?;
        self.grant(drop, id, None);
        Ok(())
    }

    /// Nobody else can have it until it is [taken](Self::take_drop) or
    /// [free](Self::free_drop) again.
    pub(super) fn reserve_drop(
        &mut self,
        id: EntityId,
        character: Uuid,
        is_near: bool,
    ) -> Result<(), ActionError> {
        let drop = self.drops.get_mut(&id).ok_or(ActionError::InvalidTarget)?;
        if drop.owner != character {
            return Err(ActionError::NotYours);
        }
        if !is_near {
            return Err(ActionError::OutOfRange);
        }
        if drop.reserved {
            return Err(ActionError::Busy);
        }
        drop.reserved = true;
        Ok(())
    }

    /// Makes a reserved drop available again.
    pub(super) fn free_drop(&mut self, id: EntityId) {
        if let Some(drop) = self.drops.get_mut(&id) {
            drop.reserved = false;
        }
    }

    /// Removes a drop that has become an item.
    pub(super) fn take_drop(&mut self, id: EntityId) {
        self.remove_drop(id);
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
