//! Everything else the player sees: players, monsters and loot.

use engine::Vec3;
use gamedata::GameData;
use protocol::{EntityKind, EntitySpawn};

use super::interpolation::Track;
use super::inventory::item_name;
use super::to_glam;

#[derive(Debug, Clone, PartialEq)]
pub enum Kind {
    Player { weapon: Option<String> },
    Monster { key: String },
    Loot { item: String, yours: bool },
}

#[derive(Debug)]
pub struct Entity {
    pub kind: Kind,
    pub name: String,
    pub track: Track,
    /// Both 0 for loot.
    pub hp: u32,
    pub max_hp: u32,
    pub dead: bool,
}

impl Entity {
    pub fn new(data: &GameData, spawn: EntitySpawn) -> Self {
        let (kind, name, hp, max_hp, dead) = match spawn.kind {
            EntityKind::Player {
                name,
                hp,
                max_hp,
                dead,
                weapon,
            } => (Kind::Player { weapon }, name, hp, max_hp, dead),
            EntityKind::Monster {
                monster,
                hp,
                max_hp,
            } => {
                let name = data.monsters.get(&monster).map(|m| m.name.clone());
                let name = name.unwrap_or_else(|| monster.clone());
                (Kind::Monster { key: monster }, name, hp, max_hp, hp == 0)
            }
            EntityKind::Loot { item, yours } => {
                let name = item_name(data, &item).to_owned();
                (Kind::Loot { item, yours }, name, 0, 0, false)
            }
        };
        Self {
            kind,
            name,
            track: Track::new(to_glam(spawn.position), spawn.yaw),
            hp,
            max_hp,
            dead,
        }
    }

    pub fn is_monster(&self) -> bool {
        matches!(self.kind, Kind::Monster { .. })
    }

    pub fn is_player(&self) -> bool {
        matches!(self.kind, Kind::Player { .. })
    }

    pub fn is_my_loot(&self) -> bool {
        matches!(self.kind, Kind::Loot { yours: true, .. })
    }

    /// Players and monsters can be selected, loot cannot.
    pub fn is_targetable(&self) -> bool {
        self.is_player() || self.is_monster()
    }

    pub fn newest_position(&self) -> Vec3 {
        self.track.newest().0
    }
}
