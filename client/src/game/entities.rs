//! Everything else the player sees: players, monsters, loot, merchants and
//! portals.

use engine::Vec3;
use gamedata::GameData;
use protocol::{EntityKind, EntitySpawn};

use super::interpolation::Track;
use super::inventory::item_name;
use super::to_glam;

#[derive(Debug, Clone, PartialEq)]
pub enum Kind {
    Player {
        weapon: Option<String>,
        level: u8,
    },
    Monster {
        key: String,
        elite: bool,
    },
    Loot {
        item: String,
        yours: bool,
    },
    Npc {
        key: String,
        sells: bool,
    },
    /// Somebody of the town with a daily routine. `person`: key in the people file of
    /// the map, `doing`: an activity key, or "walk".
    Townsperson {
        person: String,
        doing: String,
    },
    Portal {
        target_map: String,
    },
}

#[derive(Debug)]
pub struct Entity {
    pub kind: Kind,
    pub name: String,
    pub track: Track,
    /// Both 0 for what has no health.
    pub hp: u32,
    pub max_hp: u32,
    pub dead: bool,
}

impl Entity {
    /// `map`: key of the map it is on.
    pub fn new(data: &GameData, map: &str, spawn: EntitySpawn) -> Self {
        let alive = |kind, name| (kind, name, 0, 0, false);
        let (kind, name, hp, max_hp, dead) = match spawn.kind {
            EntityKind::Player {
                name,
                hp,
                max_hp,
                dead,
                weapon,
                level,
            } => (Kind::Player { weapon, level }, name, hp, max_hp, dead),
            EntityKind::Monster {
                monster,
                hp,
                max_hp,
            } => {
                let def = data.monsters.get(&monster);
                let name = def.map_or_else(|| monster.clone(), |m| m.name.clone());
                let kind = Kind::Monster {
                    key: monster,
                    elite: def.is_some_and(|m| m.elite),
                };
                (kind, name, hp, max_hp, hp == 0)
            }
            EntityKind::Loot { item, yours } => {
                let name = item_name(data, &item).to_owned();
                alive(Kind::Loot { item, yours }, name)
            }
            EntityKind::Npc { npc } => {
                let def = data.npcs.get(&npc);
                let name = def.map_or_else(|| npc.clone(), |n| n.name.clone());
                let sells = def.is_some_and(|n| !n.sells.is_empty());
                alive(Kind::Npc { key: npc, sells }, name)
            }
            EntityKind::Townsperson { person, doing } => {
                let def = data.people.get(map).and_then(|p| p.person(&person));
                let name = def.map_or_else(|| person.clone(), |p| p.name.clone());
                alive(Kind::Townsperson { person, doing }, name)
            }
            EntityKind::Portal { name, target_map } => alive(Kind::Portal { target_map }, name),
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

    pub fn is_shop(&self) -> bool {
        matches!(self.kind, Kind::Npc { sells: true, .. })
    }

    pub fn is_portal(&self) -> bool {
        matches!(self.kind, Kind::Portal { .. })
    }

    /// Players, monsters and merchants can be selected.
    pub fn is_targetable(&self) -> bool {
        self.is_player() || self.is_monster() || matches!(self.kind, Kind::Npc { .. })
    }

    /// 0 for what has no level.
    pub fn level(&self) -> u8 {
        match self.kind {
            Kind::Player { level, .. } => level,
            _ => 0,
        }
    }

    pub fn newest_position(&self) -> Vec3 {
        self.track.newest().0
    }
}
