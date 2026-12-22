//! Prices and what is on offer, from the data files. The server decides; this
//! only predicts what it will say.

use gamedata::{GameData, ItemDef};
use protocol::{EntityId, ShopRequest};

use super::inventory::item_name;

/// Units in one purchase or sale (architecture, section 14).
pub const MAX_QUANTITY: u16 = 99;

/// The shop window that is open.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OpenShop {
    pub npc: EntityId,
    /// Key in `npcs.toml`.
    pub key: String,
}

pub fn buy_price(def: &ItemDef, quantity: u16) -> u64 {
    u64::from(def.value) * u64::from(quantity)
}

/// What a shop pays: a part of the value per unit, rounded down, at least 1.
/// `None` if shops do not take the item.
pub fn sell_price(data: &GameData, def: &ItemDef, quantity: u16) -> Option<u64> {
    if def.value == 0 {
        return None;
    }
    let unit = (f64::from(def.value) * f64::from(data.game.economy.sell_ratio)).floor();
    Some((unit as u64).max(1) * u64::from(quantity))
}

/// The things an NPC sells, in the order of the data file.
pub fn goods<'a>(data: &'a GameData, npc: &str) -> Vec<&'a ItemDef> {
    let sells = data.npcs.get(npc).map(|n| n.sells.as_slice());
    let keys = sells.unwrap_or_default().iter();
    keys.filter_map(|key| data.items.get(key)).collect()
}

/// Completes "Could not ...".
pub fn describe(data: &GameData, op: &ShopRequest, template: Option<&str>) -> String {
    match op {
        ShopRequest::Buy { item, .. } => format!("buy {}", item_name(data, item)),
        ShopRequest::Sell { .. } => match template {
            Some(template) => format!("sell {}", item_name(data, template)),
            None => "sell that".to_owned(),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::game::testing::data;

    #[test]
    fn prices_come_from_the_data() {
        let data = data();
        let potion = &data.items["health_potion"];
        assert_eq!(buy_price(potion, 5), u64::from(potion.value) * 5);
        let ratio = f64::from(data.game.economy.sell_ratio);
        for def in data.items.values().filter(|d| d.value > 0) {
            let unit = ((f64::from(def.value) * ratio).floor() as u64).max(1);
            assert_eq!(sell_price(&data, def, 1), Some(unit), "{}", def.key);
            assert_eq!(sell_price(&data, def, 7), Some(unit * 7), "{}", def.key);
        }
    }

    #[test]
    fn cheap_things_bring_one_and_worthless_ones_nothing() {
        let data = data();
        let worth = |value| ItemDef {
            value,
            ..data.items["wolf_pelt"].clone()
        };
        assert_eq!(sell_price(&data, &worth(1), 1), Some(1));
        assert_eq!(sell_price(&data, &worth(1), 3), Some(3), "rounded per unit");
        assert_eq!(sell_price(&data, &worth(0), 3), None);
    }

    #[test]
    fn the_merchant_has_goods() {
        let data = data();
        let keys: Vec<_> = goods(&data, "merchant").iter().map(|d| &d.key).collect();
        assert_eq!(keys.len(), data.npcs["merchant"].sells.len());
        assert!(goods(&data, "nobody").is_empty());
    }
}
