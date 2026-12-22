//! Buying from and selling to non-player characters.

use collision::distance;
use gamedata::ItemDef;
use protocol::{EntityId, ShopError, ShopRequest};
use rules::{Operation, Reason, RuleError};
use uuid::Uuid;

use super::map::{MapState, Player};
use super::operations::{template_rules, Plan};
use crate::store::GoldReason;

/// Most units in one purchase.
const MAX_UNITS: u16 = 99;

impl MapState {
    pub(super) fn plan_shopping(
        &self,
        customer: EntityId,
        request: &ShopRequest,
    ) -> Result<Plan, ShopError> {
        let player = self
            .player(customer)
            .filter(|p| !p.is_dead())
            .ok_or(ShopError::WrongState)?;
        match request {
            ShopRequest::Buy {
                npc,
                item,
                quantity,
            } => self.plan_purchase(customer, player, *npc, item, *quantity),
            ShopRequest::Sell {
                npc,
                item,
                quantity,
            } => self.plan_sale(player, *npc, *item, *quantity),
        }
    }

    /// What the shop of an NPC in reach sells.
    fn shop(&self, player: &Player, npc: EntityId) -> Result<&[String], ShopError> {
        let (def, position) = self
            .npc(npc)
            .filter(|(def, _)| player.sees(npc) && !def.sells.is_empty())
            .ok_or(ShopError::InvalidNpc)?;
        if distance(player.character.position, position) > self.data.game.economy.shop_range {
            return Err(ShopError::OutOfRange);
        }
        Ok(&def.sells)
    }

    fn plan_purchase(
        &self,
        customer: EntityId,
        player: &Player,
        npc: EntityId,
        item: &str,
        quantity: u16,
    ) -> Result<Plan, ShopError> {
        let sells = self.shop(player, npc)?;
        let def = self
            .data
            .items
            .get(item)
            .filter(|_| sells.iter().any(|s| s == item))
            .ok_or(ShopError::NotSold)?;
        if !(1..=MAX_UNITS).contains(&quantity) {
            return Err(ShopError::InvalidQuantity);
        }
        let price = u64::from(def.value) * u64::from(quantity);
        let gold = player.character.belongings.gold();
        if gold < price {
            return Err(ShopError::NotEnoughGold);
        }
        // Gold in an open offer is spoken for, like the items in it.
        if gold - price < self.offered_gold(customer) {
            return Err(ShopError::Busy);
        }
        let plan = player
            .character
            .belongings
            .inventory()
            .plan_add(
                Uuid::new_v4(),
                item,
                quantity,
                Reason::ShopBuy,
                |t| template_rules(&self.data, t),
                Uuid::new_v4,
            )
            .map_err(|error| match error {
                RuleError::BagFull => ShopError::BagFull,
                _ => ShopError::Failed,
            })?;
        Ok(Plan {
            gold: -i64::try_from(price).map_err(|_| ShopError::NotEnoughGold)?,
            gold_reason: GoldReason::ShopBuy,
            ..plan.into()
        })
    }

    fn plan_sale(
        &self,
        player: &Player,
        npc: EntityId,
        item: Uuid,
        quantity: u16,
    ) -> Result<Plan, ShopError> {
        self.shop(player, npc)?;
        let inventory = player.character.belongings.inventory();
        let def = inventory
            .get(item)
            .and_then(|i| self.data.items.get(&i.template))
            .filter(|def| def.value > 0)
            .ok_or(ShopError::InvalidItem)?;
        let units = quantity;
        let plan = inventory
            .plan(Uuid::new_v4(), Operation::Sell { item, units }, |t| {
                template_rules(&self.data, t)
            })
            .map_err(|error| match error {
                RuleError::InvalidQuantity => ShopError::InvalidQuantity,
                RuleError::Locked => ShopError::Busy,
                _ => ShopError::InvalidItem,
            })?;
        let price = sale_price(def, self.data.game.economy.sell_ratio);
        Ok(Plan {
            gold: i64::from(price) * i64::from(units),
            gold_reason: GoldReason::ShopSell,
            ..plan.into()
        })
    }
}

/// What a shop pays for one unit.
fn sale_price(item: &ItemDef, sell_ratio: f32) -> u32 {
    ((item.value as f32 * sell_ratio).floor() as u32).max(1)
}
