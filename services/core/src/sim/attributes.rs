//! What level and equipment make of a character.

use gamedata::GameData;
use protocol::{SelfStats, EQUIP_SLOTS};
use rules::Place;

use super::map::Character;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Attributes {
    pub max_hp: u32,
    pub max_mana: u32,
    pub attack: u32,
    /// Taken off every hit.
    pub defense: u32,
}

impl Attributes {
    pub fn of(character: &Character, data: &GameData) -> Self {
        let (player, progression) = (&data.game.player, &data.game.progression);
        let levels = u32::from(character.level().saturating_sub(1));
        let grown =
            |base: u32, per_level: u32| base.saturating_add(per_level.saturating_mul(levels));
        let mut sum = Self {
            max_hp: grown(player.max_hp, progression.hp_per_level),
            max_mana: grown(player.max_mana, progression.mana_per_level),
            attack: grown(player.base_attack, progression.attack_per_level),
            defense: 0,
        };
        let inventory = character.belongings.inventory();
        let worn = (0..EQUIP_SLOTS).filter_map(|slot| inventory.at(Place::Equipped(slot)));
        for item in worn.filter_map(|i| data.items.get(&i.template)) {
            sum.max_hp = sum.max_hp.saturating_add(item.max_hp);
            sum.attack = sum.attack.saturating_add(item.attack);
            sum.defense = sum.defense.saturating_add(item.defense);
        }
        sum
    }
}

pub fn self_stats(character: &Character, data: &GameData) -> SelfStats {
    let attributes = Attributes::of(character, data);
    let (level, xp, xp_next) = data.game.progression.level_for(character.xp());
    SelfStats {
        hp: character.hp,
        max_hp: attributes.max_hp,
        mana: character.mana,
        max_mana: attributes.max_mana,
        attack: attributes.attack,
        defense: attributes.defense,
        level,
        xp,
        xp_next,
        gold: character.belongings.gold(),
    }
}
