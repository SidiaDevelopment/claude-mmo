//! Formats of the files under `data/` and a loader that validates them.
//!
//! The core is authoritative for everything in here; the client and the bots
//! load the same files for display and prediction. Only the lead changes the
//! formats.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use serde::Deserialize;

#[derive(Debug, thiserror::Error)]
pub enum DataError {
    #[error("cannot read {path}: {source}")]
    Io { path: PathBuf, source: std::io::Error },
    #[error("cannot parse {path}: {source}")]
    Parse { path: PathBuf, source: Box<toml::de::Error> },
    #[error("invalid game data: {0}")]
    Invalid(String),
}

// ------------------------------------------------------------- game.toml ---

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GameConfig {
    pub player: PlayerConfig,
    pub world: WorldConfig,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PlayerConfig {
    pub max_hp: u32,
    pub base_attack: u32,
    pub attack_interval_ms: u32,
    pub attack_range: f32,
    pub move_speed: f32,
    pub radius: f32,
    pub respawn_hp_percent: u32,
    pub hp_regen_per_5s: u32,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WorldConfig {
    pub start_map: String,
    pub view_distance: f32,
    pub loot_lifetime_secs: u32,
    pub loot_pickup_range: f32,
}

// ------------------------------------------------------------ items.toml ---

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ItemKind {
    Weapon,
    Material,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ItemDef {
    pub key: String,
    pub name: String,
    pub kind: ItemKind,
    /// Attack power added while equipped. Required for weapons.
    #[serde(default)]
    pub attack: u32,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ItemsFile {
    #[serde(default)]
    item: Vec<ItemDef>,
}

// --------------------------------------------------------- monsters.toml ---

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LootEntry {
    pub item: String,
    /// Probability 0..=1, rolled independently per entry.
    pub chance: f32,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MonsterDef {
    pub key: String,
    pub name: String,
    /// Path under `assets/`, used by the client only.
    pub model: String,
    pub max_hp: u32,
    pub attack: u32,
    pub attack_interval_ms: u32,
    pub attack_range: f32,
    pub move_speed: f32,
    pub radius: f32,
    pub aggro_radius: f32,
    pub leash_radius: f32,
    pub respawn_secs: u32,
    #[serde(default)]
    pub loot: Vec<LootEntry>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct MonstersFile {
    #[serde(default)]
    monster: Vec<MonsterDef>,
}

// ----------------------------------------------------------- skills.toml ---

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SkillDef {
    pub key: String,
    pub name: String,
    pub damage_multiplier: f32,
    pub cooldown_ms: u32,
    pub range: f32,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SkillsFile {
    #[serde(default)]
    skill: Vec<SkillDef>,
}

// ------------------------------------------------------- maps/<key>.toml ---

#[derive(Debug, Clone, Deserialize)]
#[serde(tag = "shape", rename_all = "snake_case", deny_unknown_fields)]
pub enum Obstacle {
    /// Axis-aligned box. `center` and `half_extents` are [x, z].
    Box { center: [f32; 2], half_extents: [f32; 2], height: f32 },
    Cylinder { center: [f32; 2], radius: f32, height: f32 },
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Spawner {
    pub monster: String,
    pub center: [f32; 2],
    pub radius: f32,
    pub count: u32,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MapDef {
    pub key: String,
    pub name: String,
    /// Playable rectangle, [x, z].
    pub min: [f32; 2],
    pub max: [f32; 2],
    pub spawn: [f32; 2],
    pub spawn_radius: f32,
    #[serde(default)]
    pub obstacle: Vec<Obstacle>,
    #[serde(default)]
    pub spawner: Vec<Spawner>,
}

// ---------------------------------------------------------------- loader ---

/// Everything under `data/`, validated.
#[derive(Debug, Clone)]
pub struct GameData {
    pub game: GameConfig,
    pub items: HashMap<String, ItemDef>,
    pub monsters: HashMap<String, MonsterDef>,
    pub skills: HashMap<String, SkillDef>,
    pub maps: HashMap<String, MapDef>,
}

fn read<T: serde::de::DeserializeOwned>(path: &Path) -> Result<T, DataError> {
    let text = std::fs::read_to_string(path)
        .map_err(|source| DataError::Io { path: path.to_owned(), source })?;
    toml::from_str(&text).map_err(|source| DataError::Parse { path: path.to_owned(), source: Box::new(source) })
}

fn index<T>(what: &str, list: Vec<T>, key: impl Fn(&T) -> &str) -> Result<HashMap<String, T>, DataError> {
    let mut map = HashMap::new();
    for entry in list {
        let k = key(&entry).to_owned();
        if k.is_empty() || !k.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_') {
            return Err(DataError::Invalid(format!("{what} key {k:?} must be lowercase letters, digits or _")));
        }
        if map.insert(k.clone(), entry).is_some() {
            return Err(DataError::Invalid(format!("duplicate {what} key {k:?}")));
        }
    }
    Ok(map)
}

impl GameData {
    /// Loads and validates the data directory (the folder containing
    /// `game.toml`).
    pub fn load(dir: impl AsRef<Path>) -> Result<Self, DataError> {
        let dir = dir.as_ref();
        let game: GameConfig = read(&dir.join("game.toml"))?;
        let items = index("item", read::<ItemsFile>(&dir.join("items.toml"))?.item, |i| &i.key)?;
        let monsters = index("monster", read::<MonstersFile>(&dir.join("monsters.toml"))?.monster, |m| &m.key)?;
        let skills = index("skill", read::<SkillsFile>(&dir.join("skills.toml"))?.skill, |s| &s.key)?;

        let maps_dir = dir.join("maps");
        let mut map_list = Vec::new();
        let entries = std::fs::read_dir(&maps_dir)
            .map_err(|source| DataError::Io { path: maps_dir.clone(), source })?;
        let mut paths: Vec<PathBuf> = entries
            .filter_map(|e| e.ok().map(|e| e.path()))
            .filter(|p| p.extension().is_some_and(|x| x == "toml"))
            .collect();
        paths.sort();
        for path in paths {
            let map: MapDef = read(&path)?;
            let stem = path.file_stem().and_then(|s| s.to_str()).unwrap_or_default();
            if stem != map.key {
                return Err(DataError::Invalid(format!("map file {path:?} must be named {}.toml", map.key)));
            }
            map_list.push(map);
        }
        let maps = index("map", map_list, |m| &m.key)?;

        let data = Self { game, items, monsters, skills, maps };
        data.validate()?;
        Ok(data)
    }

    /// Looks for the data directory: `$MMO_DATA_DIR`, then `./data`, then
    /// `data` next to the executable or up to three folders above it.
    pub fn locate_dir() -> Option<PathBuf> {
        if let Ok(dir) = std::env::var("MMO_DATA_DIR") {
            return Some(PathBuf::from(dir));
        }
        let mut candidates = vec![PathBuf::from("data")];
        if let Ok(exe) = std::env::current_exe() {
            let mut dir = exe.parent().map(Path::to_owned);
            for _ in 0..4 {
                let Some(d) = dir else { break };
                candidates.push(d.join("data"));
                dir = d.parent().map(Path::to_owned);
            }
        }
        candidates.into_iter().find(|c| c.join("game.toml").is_file())
    }

    fn validate(&self) -> Result<(), DataError> {
        let bad = |msg: String| Err(DataError::Invalid(msg));
        let pos = |v: f32| v.is_finite() && v > 0.0;

        let p = &self.game.player;
        if p.max_hp == 0 || p.attack_interval_ms == 0 || !pos(p.attack_range) || !pos(p.move_speed) || !pos(p.radius) {
            return bad("game.toml [player]: hp, interval, range, speed and radius must be positive".into());
        }
        if !(1..=100).contains(&p.respawn_hp_percent) {
            return bad("game.toml [player]: respawn_hp_percent must be 1..=100".into());
        }
        let w = &self.game.world;
        if !self.maps.contains_key(&w.start_map) {
            return bad(format!("game.toml: start_map {:?} does not exist", w.start_map));
        }
        if !pos(w.view_distance) || !pos(w.loot_pickup_range) || w.loot_lifetime_secs == 0 {
            return bad("game.toml [world]: distances and lifetimes must be positive".into());
        }

        for item in self.items.values() {
            if item.name.is_empty() {
                return bad(format!("item {}: name is empty", item.key));
            }
            match item.kind {
                ItemKind::Weapon if item.attack == 0 => return bad(format!("item {}: a weapon needs attack > 0", item.key)),
                ItemKind::Material if item.attack != 0 => return bad(format!("item {}: only weapons have attack", item.key)),
                _ => {}
            }
        }

        for m in self.monsters.values() {
            if m.max_hp == 0 || m.attack_interval_ms == 0 || m.respawn_secs == 0 {
                return bad(format!("monster {}: max_hp, attack_interval_ms and respawn_secs must be > 0", m.key));
            }
            if ![m.attack_range, m.move_speed, m.radius, m.aggro_radius, m.leash_radius].iter().all(|v| pos(*v)) {
                return bad(format!("monster {}: ranges, speed and radius must be positive", m.key));
            }
            if m.leash_radius < m.aggro_radius {
                return bad(format!("monster {}: leash_radius must be at least aggro_radius", m.key));
            }
            let mut seen = HashSet::new();
            for l in &m.loot {
                if !self.items.contains_key(&l.item) {
                    return bad(format!("monster {}: loot item {:?} does not exist", m.key, l.item));
                }
                if !(l.chance > 0.0 && l.chance <= 1.0) {
                    return bad(format!("monster {}: loot chance for {} must be in (0, 1]", m.key, l.item));
                }
                if !seen.insert(&l.item) {
                    return bad(format!("monster {}: loot item {} listed twice", m.key, l.item));
                }
            }
        }

        for s in self.skills.values() {
            if !pos(s.damage_multiplier) || !pos(s.range) || s.cooldown_ms == 0 {
                return bad(format!("skill {}: multiplier, range and cooldown must be positive", s.key));
            }
        }

        for map in self.maps.values() {
            let all = [map.min[0], map.min[1], map.max[0], map.max[1], map.spawn[0], map.spawn[1], map.spawn_radius];
            if !all.iter().all(|v| v.is_finite()) || map.min[0] >= map.max[0] || map.min[1] >= map.max[1] {
                return bad(format!("map {}: min must be below max", map.key));
            }
            let inside = |p: [f32; 2]| p[0] > map.min[0] && p[0] < map.max[0] && p[1] > map.min[1] && p[1] < map.max[1];
            if !inside(map.spawn) || map.spawn_radius < 0.0 {
                return bad(format!("map {}: spawn must be inside the map", map.key));
            }
            for o in &map.obstacle {
                let ok = match o {
                    Obstacle::Box { center, half_extents, height } => {
                        inside(*center) && pos(half_extents[0]) && pos(half_extents[1]) && pos(*height)
                    }
                    Obstacle::Cylinder { center, radius, height } => inside(*center) && pos(*radius) && pos(*height),
                };
                if !ok {
                    return bad(format!("map {}: obstacle {o:?} is invalid or outside the map", map.key));
                }
            }
            for s in &map.spawner {
                if !self.monsters.contains_key(&s.monster) {
                    return bad(format!("map {}: spawner monster {:?} does not exist", map.key, s.monster));
                }
                if !inside(s.center) || !pos(s.radius) || s.count == 0 {
                    return bad(format!("map {}: spawner for {} is invalid", map.key, s.monster));
                }
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn repository_data_is_valid() {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../data");
        let data = GameData::load(dir).expect("data/ must load");
        assert!(data.maps.contains_key(&data.game.world.start_map));
        assert!(!data.monsters.is_empty());
        assert!(!data.skills.is_empty());
    }
}
