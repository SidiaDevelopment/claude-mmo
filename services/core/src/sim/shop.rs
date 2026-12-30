//! Buying from and selling to non-player characters. Whether the customer stands
//! before a shop that sells something is checked here, everything about gold and
//! items by the keeper.

use collision::distance;
use keeping::Act;
use protocol::{EntityId, ItemId, ShopError, ShopRequest};

use super::map::{MapState, Player};

impl MapState {
    pub(super) fn plan_shopping(
        &self,
        customer: EntityId,
        request: &ShopRequest,
    ) -> Result<Act, ShopError> {
        let player = self
            .player(customer)
            .filter(|p| !p.is_dead())
            .ok_or(ShopError::WrongState)?;
        match *request {
            ShopRequest::Buy {
                npc,
                item,
                quantity,
            } => {
                if !self.shop(player, npc)?.contains(&item) {
                    return Err(ShopError::NotSold);
                }
                Ok(Act::Buy { item, quantity })
            }
            ShopRequest::Sell {
                npc,
                item,
                quantity,
            } => {
                self.shop(player, npc)?;
                Ok(Act::Sell { item, quantity })
            }
        }
    }

    /// What the shop of an NPC in reach sells.
    fn shop(&self, player: &Player, npc: EntityId) -> Result<&[ItemId], ShopError> {
        let (def, position) = self
            .npc(npc)
            .filter(|(def, _)| player.sees(npc) && !def.sells.is_empty())
            .ok_or(ShopError::InvalidNpc)?;
        if distance(player.character.position, position) > self.data.game.economy.shop_range {
            return Err(ShopError::OutOfRange);
        }
        Ok(&def.sells)
    }
}
