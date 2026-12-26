//! Formats of the files under `data/` and a loader that validates them.
//!
//! Every thing has a data holder: a plain, serialisable value with the number
//! that identifies it, its text key, its name and its balancing. In the files
//! the holders refer to each other by key; the loader replaces that by ids,
//! and from there on only ids are compared, stored and sent.
//!
//! The core is authoritative for everything in here; the client and the bots
//! load the same files for display and prediction. Only the lead changes the
//! formats.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use ids::{ActivityId, AreaId, Id, ItemId, MapId, MonsterId, NpcId, ObjectId, SkillId};
use serde::{Deserialize, Serialize};

use numbers::{Entry, File, Numbers};
use people::PeopleFile;

mod numbers;
mod people;
mod places;
mod registry;
mod stories;
mod terrain;

pub use ids;
pub use people::{DayEntry, People, Person, PersonKind, Pose, Route, Spot, Stay};
pub use places::{Area, ObjectDef, Shape};
pub use registry::{Registry, Thing};
pub use stories::{StoryFiles, StoryProblem};
pub use story;
pub use terrain::{sin_cos_degrees, Heightfield, Terrain, TerrainConfig};

#[derive(Debug, thiserror::Error)]
pub enum DataError {
    #[error("cannot read {path}: {source}")]
    Io {
        path: PathBuf,
        source: std::io::Error,
    },
    #[error("cannot parse {path}: {source}")]
    Parse {
        path: PathBuf,
        source: Box<toml::de::Error>,
    },
    #[error("invalid game data: {0}")]
    Invalid(String),
    /// Every error in every story, not only the first.
    #[error("invalid stories:\n{}", stories::lines(.0))]
    Stories(Vec<StoryProblem>),
}

// ------------------------------------------------------------- game.toml ---

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GameConfig {
    pub player: PlayerConfig,
    pub world: WorldConfig,
    pub progression: ProgressionConfig,
    pub economy: EconomyConfig,
    pub logout: LogoutConfig,
    pub party: PartyConfig,
    pub townsfolk: TownsfolkConfig,
    /// Matters only on maps with a height file.
    #[serde(default)]
    pub terrain: TerrainConfig,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ProgressionConfig {
    pub max_level: u8,
    /// Experience needed to go from level N to N+1, for N = 1..max_level-1.
    pub xp_to_next: Vec<u32>,
    pub hp_per_level: u32,
    pub mana_per_level: u32,
    pub attack_per_level: u32,
}

impl ProgressionConfig {
    /// Level and progress within it for a total amount of experience:
    /// (level, xp within the level, xp needed for the next level or 0 at max).
    pub fn level_for(&self, total_xp: u64) -> (u8, u32, u32) {
        let mut level = 1u8;
        let mut rest = total_xp;
        for need in &self.xp_to_next {
            if level >= self.max_level || rest < u64::from(*need) {
                break;
            }
            rest -= u64::from(*need);
            level += 1;
        }
        if level >= self.max_level {
            return (self.max_level, 0, 0);
        }
        let need = self.xp_to_next[usize::from(level) - 1];
        (level, rest.min(u64::from(need)) as u32, need)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LogoutConfig {
    /// A requested logout takes this long, and a character whose client is
    /// gone stays in the world this long. The core setting
    /// `LOGOUT_SECONDS` overrides it (used by the test backend).
    pub seconds: u8,
    /// A character is in combat for this long after it was hit or hit
    /// something. A logout cannot be started in combat.
    pub combat_seconds: u8,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EconomyConfig {
    /// Fraction of an item's `value` a shop pays when buying it from a player.
    pub sell_ratio: f32,
    /// Shared cooldown of all consumables.
    pub potion_cooldown_ms: u32,
    pub shop_range: f32,
    pub trade_range: f32,
    /// A trade is cancelled if the two players get farther apart than this.
    pub trade_break_range: f32,
    pub trade_invite_secs: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PartyConfig {
    /// Party members on the same map within this distance of the kill share
    /// its experience.
    pub share_range: f32,
    /// Each additional member in range adds this fraction to the total
    /// experience before it is split evenly.
    pub bonus_per_member: f32,
}

/// How the people of `maps/<key>.people.toml` go about their day.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TownsfolkConfig {
    /// What somebody does who is on the way to somewhere.
    pub walking: ActivityId,
    /// What somebody does who is in a building, and so not to be seen.
    pub indoors: ActivityId,
    /// What somebody does whom a player speaks to.
    pub talking: ActivityId,
    /// Metres per second.
    pub walk_speed: f32,
    pub child_speed: f32,
    pub cat_speed: f32,
    /// At most, of whoever follows a player for a quest.
    pub follow_speed: f32,
    /// Who goes round some spots stays at each for so many seconds: a random
    /// time in [min, max].
    pub round_pause_secs: [u32; 2],
    pub cat_pause_secs: [u32; 2],
}

impl TownsfolkConfig {
    pub fn speed(&self, kind: PersonKind) -> f32 {
        match kind {
            PersonKind::Person => self.walk_speed,
            PersonKind::Child => self.child_speed,
            PersonKind::Cat => self.cat_speed,
        }
    }

    pub fn pause_secs(&self, kind: PersonKind) -> [u32; 2] {
        match kind {
            PersonKind::Person | PersonKind::Child => self.round_pause_secs,
            PersonKind::Cat => self.cat_pause_secs,
        }
    }

    fn is_valid(&self) -> bool {
        let speeds = [
            self.walk_speed,
            self.child_speed,
            self.cat_speed,
            self.follow_speed,
        ];
        let pauses = [self.round_pause_secs, self.cat_pause_secs];
        speeds.iter().all(|v| v.is_finite() && *v > 0.0)
            && pauses
                .iter()
                .all(|[min, max]| 0 < *min && min <= max && *max <= 3600)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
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
    pub max_mana: u32,
    /// Mana regenerates all the time, also in combat.
    pub mana_regen_per_5s: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WorldConfig {
    pub start_map: MapId,
    pub view_distance: f32,
    pub loot_lifetime_secs: u32,
    pub loot_pickup_range: f32,
    /// Real minutes that one day of the world lasts.
    pub day_minutes: u32,
}

// ------------------------------------------------------------ items.toml ---

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ItemKind {
    Weapon,
    Head,
    Chest,
    Ring,
    Material,
    Consumable,
}

impl ItemKind {
    /// Equipment slot number (see `protocol::EQUIP_SLOT_*`) this kind goes
    /// into, if it can be equipped.
    pub fn equip_slot(self) -> Option<u16> {
        match self {
            ItemKind::Weapon => Some(0),
            ItemKind::Head => Some(1),
            ItemKind::Chest => Some(2),
            ItemKind::Ring => Some(3),
            ItemKind::Material | ItemKind::Consumable => None,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ItemDef {
    pub id: ItemId,
    pub key: String,
    pub name: String,
    pub kind: ItemKind,
    /// Bonuses while equipped (equipment kinds only).
    #[serde(default)]
    pub attack: u32,
    #[serde(default)]
    pub defense: u32,
    #[serde(default)]
    pub max_hp: u32,
    /// Restored when used (consumables only).
    #[serde(default)]
    pub heal: u32,
    #[serde(default)]
    pub restore_mana: u32,
    /// How many units share one bag slot. 1 = does not stack. Equipment
    /// never stacks.
    #[serde(default = "one")]
    pub max_stack: u16,
    /// Shop price in gold. Shops pay `economy.sell_ratio` of it. 0 = cannot
    /// be sold to a shop.
    #[serde(default)]
    pub value: u32,
    /// Path under `assets/` of the model shown in the hand (weapons), used by
    /// the client only.
    #[serde(default)]
    pub model: Option<String>,
}

fn one() -> u16 {
    1
}

fn one_f32() -> f32 {
    1.0
}

// --------------------------------------------------------- monsters.toml ---

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LootEntry {
    pub item: ItemId,
    /// Probability 0..=1, rolled independently per entry.
    pub chance: f32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MonsterDef {
    pub id: MonsterId,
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
    /// Experience for the kill (shared in a party).
    pub xp: u32,
    /// Gold for the kill, a random amount in [min, max], to the loot owner.
    #[serde(default)]
    pub gold: [u32; 2],
    #[serde(default)]
    pub elite: bool,
    /// Display only: model scale and colour tint [r, g, b] in 0..=1.
    #[serde(default = "one_f32")]
    pub scale: f32,
    #[serde(default)]
    pub tint: Option<[f32; 3]>,
    #[serde(default)]
    pub loot: Vec<LootEntry>,
}

// ----------------------------------------------------------- skills.toml ---

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SkillDef {
    pub id: SkillId,
    pub key: String,
    pub name: String,
    pub effect: SkillEffect,
    pub mana_cost: u32,
    pub cooldown_ms: u32,
    /// `damage`: reach to the target. `area_damage`: radius around the
    /// caster. Unused for `heal`.
    #[serde(default)]
    pub range: f32,
    /// For `damage` and `area_damage`.
    #[serde(default)]
    pub damage_multiplier: f32,
    /// For `heal`: health restored to the caster.
    #[serde(default)]
    pub heal: u32,
    /// Hotbar position 1..=4 in the client.
    pub hotkey: u8,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SkillEffect {
    /// Hits the targeted enemy.
    Damage,
    /// Hits every enemy within `range` of the caster. Needs no target.
    AreaDamage,
    /// Heals the caster. Needs no target.
    Heal,
}

// ------------------------------------------------------- maps/<key>.toml ---

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "shape", rename_all = "snake_case", deny_unknown_fields)]
pub enum Obstacle {
    /// Box. `center` and `half_extents` are [x, z].
    Box {
        center: [f32; 2],
        half_extents: [f32; 2],
        height: f32,
        /// Turned by this many degrees around its centre, in the direction of
        /// a character's yaw: +z turns towards +x. The point (a, b) of the box
        /// lies at center + (a cos + b sin, b cos - a sin). The sine and
        /// cosine of [`sin_cos_degrees`] are the same on every platform.
        #[serde(default)]
        rotation: f32,
    },
    Cylinder {
        center: [f32; 2],
        radius: f32,
        height: f32,
    },
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Spawner {
    pub monster: MonsterId,
    pub center: [f32; 2],
    pub radius: f32,
    pub count: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Portal {
    pub name: String,
    pub center: [f32; 2],
    pub radius: f32,
    pub target_map: MapId,
    /// Where the character appears on the target map.
    pub target_pos: [f32; 2],
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NpcPlacement {
    pub npc: NpcId,
    pub position: [f32; 2],
    #[serde(default)]
    pub yaw: f32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MapDef {
    pub id: MapId,
    pub key: String,
    pub name: String,
    /// No fighting here: attacks and damaging skills are refused.
    #[serde(default)]
    pub safe: bool,
    /// Playable rectangle, [x, z].
    pub min: [f32; 2],
    pub max: [f32; 2],
    pub spawn: [f32; 2],
    pub spawn_radius: f32,
    #[serde(default)]
    pub obstacle: Vec<Obstacle>,
    #[serde(default)]
    pub spawner: Vec<Spawner>,
    #[serde(default)]
    pub portal: Vec<Portal>,
    #[serde(default)]
    pub npc: Vec<NpcPlacement>,
    /// Parts of the map that stories can name.
    #[serde(default)]
    pub area: Vec<Area>,
    /// Things that players can use.
    #[serde(default)]
    pub object: Vec<ObjectDef>,
    /// The ground, if the map file has a `[terrain]` section with a height
    /// file. None: flat at height 0. Set by [`GameData::load`]; the pictures
    /// it is made of are files of their own.
    #[serde(skip)]
    pub terrain: Option<Arc<Terrain>>,
}

// ------------------------------------------------------------- npcs.toml ---

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NpcDef {
    pub id: NpcId,
    pub key: String,
    pub name: String,
    /// Path under `assets/`, used by the client only.
    pub model: String,
    /// Items this NPC sells, at each item's `value`. Empty = not a shop.
    #[serde(default)]
    pub sells: Vec<ItemId>,
}

// -------------------------------------------------------- activities.toml ---

/// Something that townsfolk do.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ActivityDef {
    pub id: ActivityId,
    pub key: String,
    pub name: String,
}

// ---------------------------------------------------------------- loader ---

/// Everything under `data/`, validated.
#[derive(Debug, Clone)]
pub struct GameData {
    pub game: GameConfig,
    pub items: Registry<ItemDef>,
    pub monsters: Registry<MonsterDef>,
    pub skills: Registry<SkillDef>,
    pub npcs: Registry<NpcDef>,
    pub activities: Registry<ActivityDef>,
    pub maps: Registry<MapDef>,
    /// Who lives on a map. Maps without a people file are not in here.
    pub people: Registry<People>,
    /// NPC interactions and quests, ready to be run.
    pub stories: story::Stories,
}

/// The entries of a file with one kind of things, and the ids of that kind.
fn numbered<I: ids::Id>(
    dir: &Path,
    name: &str,
    retired: &mut File,
) -> Result<(Vec<Entry>, Numbers<I>), DataError> {
    let mut ids = Numbers::new();
    ids.retire(retired, I::KIND)?;
    let mut file = File::read(&dir.join(name))?;
    let entries = file.entries(I::KIND)?;
    file.finish()?;
    entries.iter().try_for_each(|entry| ids.add(entry))?;
    Ok((entries, ids))
}

/// Data holders from entries whose keys `resolve` has replaced.
fn holders<T: Thing + serde::de::DeserializeOwned>(
    entries: Vec<Entry>,
    resolve: impl Fn(&mut Entry) -> Result<(), DataError>,
) -> Result<Registry<T>, DataError> {
    let holders = entries.into_iter().map(|mut entry| {
        resolve(&mut entry)?;
        entry.into_holder()
    });
    holders.collect()
}

impl GameData {
    /// Loads and validates the data directory (the folder containing
    /// `game.toml`).
    pub fn load(dir: impl AsRef<Path>) -> Result<Self, DataError> {
        let (mut data, stories) = Self::load_with_story_files(dir)?;
        data.stories = stories.compile()?;
        Ok(data)
    }

    /// The stories as they are in their files now, for the rest of the data as
    /// it was loaded: while a server or a client runs. Changes nothing.
    pub fn read_stories(&self, dir: impl AsRef<Path>) -> Result<story::Stories, DataError> {
        let dir = dir.as_ref();
        let mut retired = File::read(&dir.join("retired.toml"))?;
        let retired = stories::Retired::take(&mut retired)?;
        StoryFiles::read(dir, self, retired)?.compile()
    }

    /// For tools and the editor: the stories as they are in their files, also
    /// if something is wrong with them. `stories` of the data is empty.
    pub fn load_with_story_files(dir: impl AsRef<Path>) -> Result<(Self, StoryFiles), DataError> {
        let dir = dir.as_ref();
        let mut retired = File::read(&dir.join("retired.toml"))?;
        let (items, item_ids) = numbered::<ItemId>(dir, "items.toml", &mut retired)?;
        let (monsters, monster_ids) = numbered::<MonsterId>(dir, "monsters.toml", &mut retired)?;
        let (skills, _) = numbered::<SkillId>(dir, "skills.toml", &mut retired)?;
        let (npcs, npc_ids) = numbered::<NpcId>(dir, "npcs.toml", &mut retired)?;
        let (activities, activity_ids) =
            numbered::<ActivityId>(dir, "activities.toml", &mut retired)?;
        let mut map_ids = Numbers::<MapId>::new();
        map_ids.retire(&mut retired, MapId::KIND)?;
        let mut area_ids = Numbers::<AreaId>::new();
        area_ids.retire(&mut retired, AreaId::KIND)?;
        let mut object_ids = Numbers::<ObjectId>::new();
        object_ids.retire(&mut retired, ObjectId::KIND)?;
        let retired_stories = stories::Retired::take(&mut retired)?;
        retired.finish()?;

        let items = holders(items, |_| Ok(()))?;
        let skills = holders(skills, |_| Ok(()))?;
        let activities = holders(activities, |_| Ok(()))?;
        let monsters = holders(monsters, |m| m.resolve(&["loot", "item"], &item_ids))?;
        let npcs = holders(npcs, |n| n.resolve(&["sells"], &item_ids))?;

        let maps_dir = dir.join("maps");
        let entries = std::fs::read_dir(&maps_dir).map_err(|source| DataError::Io {
            path: maps_dir.clone(),
            source,
        })?;
        let mut paths: Vec<PathBuf> = entries
            .filter_map(|e| e.ok().map(|e| e.path()))
            .filter(|p| p.extension().is_some_and(|x| x == "toml"))
            .collect();
        paths.sort();
        let (mut map_files, mut people_files) = (Vec::new(), Vec::new());
        let (mut spot_ids, mut person_ids) = (Numbers::new(), Numbers::new());
        for path in paths {
            let file = File::read(&path)?;
            // `<map>.people.toml` lies beside `<map>.toml`.
            if let Some(map) = file.name.strip_suffix(".people.toml").map(str::to_owned) {
                people_files.push(PeopleFile::new(map, file, &mut spot_ids, &mut person_ids)?);
                continue;
            }
            let entry = file.into_entry();
            map_ids.add(&entry)?;
            let key = entry.table.get("key").and_then(toml::Value::as_str);
            if key != entry.name.strip_suffix(".toml") {
                let key = key.unwrap_or_default();
                return Err(entry.error(format!("a map must be in a file named {key}.toml")));
            }
            for area in entry.entries(AreaId::KIND) {
                area_ids.add(&area)?;
            }
            for object in entry.entries(ObjectId::KIND) {
                object_ids.add(&object)?;
            }
            map_files.push(entry);
        }

        let mut game = File::read(&dir.join("game.toml"))?.into_entry();
        game.resolve(&["world", "start_map"], &map_ids)?;
        game.resolve(&["townsfolk", "walking"], &activity_ids)?;
        game.resolve(&["townsfolk", "indoors"], &activity_ids)?;
        game.resolve(&["townsfolk", "talking"], &activity_ids)?;
        let game: GameConfig = game.into_holder()?;
        if !game.terrain.is_valid() {
            return Err(DataError::Invalid(
                "game.toml [terrain]: max_slope_degrees must be 1..=85 and wading_depth not negative"
                    .into(),
            ));
        }

        let maps = map_files.into_iter().map(|mut entry| {
            entry.resolve(&["spawner", "monster"], &monster_ids)?;
            entry.resolve(&["portal", "target_map"], &map_ids)?;
            entry.resolve(&["npc", "npc"], &npc_ids)?;
            let terrain = match entry.table.remove("terrain") {
                Some(section) => {
                    let file = section.try_into::<terrain::TerrainFile>();
                    let file = file.map_err(|e| entry.error(format!("terrain: {e}")))?;
                    let terrain = file.load(&maps_dir, &game.terrain);
                    let terrain = terrain.map_err(|e| entry.error(format!("terrain: {e}")))?;
                    Some(Arc::new(terrain))
                }
                None => None,
            };
            let mut map: MapDef = entry.into_holder()?;
            map.terrain = terrain;
            Ok(map)
        });
        let maps = maps.collect::<Result<Registry<MapDef>, DataError>>()?;

        for file in &people_files {
            file.add_ids(&mut spot_ids, &mut person_ids)?;
        }
        let people = people_files.into_iter().map(|file| {
            let Some(map) = maps.by_key(&file.map) else {
                return Err(DataError::Invalid(format!(
                    "{0}.people.toml: there is no map {0:?}",
                    file.map
                )));
            };
            People::new(file, map, &spot_ids, &activity_ids)
        });
        let people = people.collect::<Result<_, _>>()?;

        let data = Self {
            game,
            items,
            monsters,
            skills,
            npcs,
            activities,
            maps,
            people,
            stories: story::Stories::default(),
        };
        data.validate()?;
        let stories = StoryFiles::read(dir, &data, retired_stories)?;
        Ok((data, stories))
    }

    /// An area and the map that it is on.
    pub fn area(&self, id: AreaId) -> Option<(&MapDef, &Area)> {
        let mut areas = self
            .maps
            .iter()
            .flat_map(|m| m.area.iter().map(move |a| (m, a)));
        areas.find(|(_, area)| area.id == id)
    }

    /// An object and the map that it is on.
    pub fn object(&self, id: ObjectId) -> Option<(&MapDef, &ObjectDef)> {
        let mut objects = self
            .maps
            .iter()
            .flat_map(|m| m.object.iter().map(move |o| (m, o)));
        objects.find(|(_, object)| object.id == id)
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
        candidates
            .into_iter()
            .find(|c| c.join("game.toml").is_file())
    }

    fn validate(&self) -> Result<(), DataError> {
        let bad = |msg: String| Err(DataError::Invalid(msg));
        let pos = |v: f32| v.is_finite() && v > 0.0;

        let p = &self.game.player;
        if p.max_hp == 0
            || p.attack_interval_ms == 0
            || !pos(p.attack_range)
            || !pos(p.move_speed)
            || !pos(p.radius)
        {
            return bad(
                "game.toml [player]: hp, interval, range, speed and radius must be positive".into(),
            );
        }
        if !(1..=100).contains(&p.respawn_hp_percent) {
            return bad("game.toml [player]: respawn_hp_percent must be 1..=100".into());
        }
        let g = &self.game.progression;
        if g.max_level < 1
            || g.xp_to_next.len() != usize::from(g.max_level) - 1
            || g.xp_to_next.contains(&0)
        {
            return bad(
                "game.toml [progression]: xp_to_next needs max_level - 1 positive entries".into(),
            );
        }
        let e = &self.game.economy;
        if !(e.sell_ratio > 0.0 && e.sell_ratio <= 1.0)
            || !pos(e.shop_range)
            || !pos(e.trade_range)
            || e.trade_break_range < e.trade_range
            || e.trade_invite_secs == 0
        {
            return bad("game.toml [economy]: sell_ratio must be in (0, 1], ranges positive, trade_break_range >= trade_range".into());
        }
        let pt = &self.game.party;
        if !pos(pt.share_range) || !(pt.bonus_per_member >= 0.0 && pt.bonus_per_member <= 1.0) {
            return bad(
                "game.toml [party]: share_range must be positive and bonus_per_member in 0..=1"
                    .into(),
            );
        }
        if !self.game.townsfolk.is_valid() {
            return bad("game.toml [townsfolk]: speeds must be positive and pauses [min, max] from 1 to 3600 seconds".into());
        }
        let w = &self.game.world;
        if !pos(w.view_distance)
            || !pos(w.loot_pickup_range)
            || w.loot_lifetime_secs == 0
            || w.day_minutes == 0
        {
            return bad(
                "game.toml [world]: distances, lifetimes and day_minutes must be positive".into(),
            );
        }

        for item in &self.items {
            if item.name.is_empty() {
                return bad(format!("item {}: name is empty", item.key));
            }
            let equip_bonus = item.attack + item.defense + item.max_hp;
            let use_effect = item.heal + item.restore_mana;
            match item.kind {
                ItemKind::Weapon if item.attack == 0 => {
                    return bad(format!("item {}: a weapon needs attack > 0", item.key))
                }
                ItemKind::Head | ItemKind::Chest | ItemKind::Ring if equip_bonus == 0 => {
                    return bad(format!(
                        "item {}: equipment needs attack, defense or max_hp",
                        item.key
                    ))
                }
                ItemKind::Material if equip_bonus + use_effect != 0 => {
                    return bad(format!(
                        "item {}: a material has no bonuses or effects",
                        item.key
                    ))
                }
                ItemKind::Consumable if use_effect == 0 || equip_bonus != 0 => {
                    return bad(format!(
                        "item {}: a consumable needs heal or restore_mana, and nothing else",
                        item.key
                    ))
                }
                _ => {}
            }
            if item.kind.equip_slot().is_some() && (use_effect != 0 || item.max_stack != 1) {
                return bad(format!(
                    "item {}: equipment cannot stack or be used",
                    item.key
                ));
            }
            if item.max_stack == 0 || item.max_stack > 999 {
                return bad(format!("item {}: max_stack must be 1..=999", item.key));
            }
        }

        for m in &self.monsters {
            if m.max_hp == 0 || m.attack_interval_ms == 0 || m.respawn_secs == 0 {
                return bad(format!(
                    "monster {}: max_hp, attack_interval_ms and respawn_secs must be > 0",
                    m.key
                ));
            }
            if ![
                m.attack_range,
                m.move_speed,
                m.radius,
                m.aggro_radius,
                m.leash_radius,
            ]
            .iter()
            .all(|v| pos(*v))
            {
                return bad(format!(
                    "monster {}: ranges, speed and radius must be positive",
                    m.key
                ));
            }
            if m.leash_radius < m.aggro_radius {
                return bad(format!(
                    "monster {}: leash_radius must be at least aggro_radius",
                    m.key
                ));
            }
            if m.gold[0] > m.gold[1] || !pos(m.scale) {
                return bad(format!(
                    "monster {}: gold must be [min, max] and scale positive",
                    m.key
                ));
            }
            if m.tint
                .is_some_and(|t| t.iter().any(|c| !(0.0..=1.0).contains(c)))
            {
                return bad(format!(
                    "monster {}: tint components must be in 0..=1",
                    m.key
                ));
            }
            let mut seen = HashSet::new();
            for l in &m.loot {
                let item = self.items.label(l.item);
                if !(l.chance > 0.0 && l.chance <= 1.0) {
                    return bad(format!(
                        "monster {}: loot chance for {item} must be in (0, 1]",
                        m.key
                    ));
                }
                if !seen.insert(l.item) {
                    return bad(format!("monster {}: loot item {item} listed twice", m.key));
                }
            }
        }

        let mut hotkeys = HashSet::new();
        for s in &self.skills {
            let ok = match s.effect {
                SkillEffect::Damage | SkillEffect::AreaDamage => {
                    pos(s.damage_multiplier) && pos(s.range) && s.heal == 0
                }
                SkillEffect::Heal => s.heal > 0 && s.damage_multiplier == 0.0,
            };
            if !ok || s.cooldown_ms == 0 {
                return bad(format!(
                    "skill {}: fields do not fit its effect, or cooldown is 0",
                    s.key
                ));
            }
            if !(1..=4).contains(&s.hotkey) || !hotkeys.insert(s.hotkey) {
                return bad(format!("skill {}: hotkey must be 1..=4 and unique", s.key));
            }
        }

        for n in &self.npcs {
            for item in &n.sells {
                if self.items.get(*item).is_none_or(|def| def.value == 0) {
                    return bad(format!(
                        "npc {}: item {} has no value and cannot be sold",
                        n.key,
                        self.items.label(*item)
                    ));
                }
            }
        }

        for map in &self.maps {
            let all = [
                map.min[0],
                map.min[1],
                map.max[0],
                map.max[1],
                map.spawn[0],
                map.spawn[1],
                map.spawn_radius,
            ];
            if !all.iter().all(|v| v.is_finite())
                || map.min[0] >= map.max[0]
                || map.min[1] >= map.max[1]
            {
                return bad(format!("map {}: min must be below max", map.key));
            }
            let inside = |p: [f32; 2]| {
                p[0] > map.min[0] && p[0] < map.max[0] && p[1] > map.min[1] && p[1] < map.max[1]
            };
            if !inside(map.spawn) || map.spawn_radius < 0.0 {
                return bad(format!("map {}: spawn must be inside the map", map.key));
            }
            if let Some(terrain) = &map.terrain {
                let (low, high) = terrain.heights().bounds();
                if (0..2).any(|i| low[i] > map.min[i] || high[i] < map.max[i]) {
                    return bad(format!(
                        "map {}: the height file must cover the whole map",
                        map.key
                    ));
                }
            }
            // What characters have to get to must not lie on ground that is
            // too steep or under water.
            let on_ground = |what: &str, map: &MapDef, [x, z]: [f32; 2]| {
                match &map.terrain {
                Some(t) if !t.is_walkable(x, z) => Err(DataError::Invalid(format!(
                    "map {}: {what} at [{x}, {z}] is on ground that is too steep or too deep under water",
                    map.key
                ))),
                _ => Ok(()),
            }
            };
            on_ground("the spawn", map, map.spawn)?;
            for p in &map.portal {
                on_ground("a portal", map, p.center)?;
                if let Some(target) = self.maps.get(p.target_map) {
                    on_ground("the arrival from a portal", target, p.target_pos)?;
                }
            }
            for n in &map.npc {
                on_ground("an npc", map, n.position)?;
            }
            for s in &map.spawner {
                on_ground("a spawner", map, s.center)?;
            }
            for o in &map.obstacle {
                let ok = match o {
                    Obstacle::Box {
                        center,
                        half_extents,
                        height,
                        rotation,
                    } => {
                        inside(*center)
                            && rotation.abs() <= 360.0
                            && pos(half_extents[0])
                            && pos(half_extents[1])
                            && pos(*height)
                    }
                    Obstacle::Cylinder {
                        center,
                        radius,
                        height,
                    } => inside(*center) && pos(*radius) && pos(*height),
                };
                if !ok {
                    return bad(format!(
                        "map {}: obstacle {o:?} is invalid or outside the map",
                        map.key
                    ));
                }
            }
            for p in &map.portal {
                let Some(target) = self.maps.get(p.target_map) else {
                    return bad(format!(
                        "map {}: portal {:?} leads nowhere",
                        map.key, p.name
                    ));
                };
                let t = p.target_pos;
                let target_inside = t[0] > target.min[0]
                    && t[0] < target.max[0]
                    && t[1] > target.min[1]
                    && t[1] < target.max[1];
                if !inside(p.center) || !pos(p.radius) || !target_inside || p.target_map == map.id {
                    return bad(format!("map {}: portal {:?} is invalid", map.key, p.name));
                }
                // Arriving must not put the character straight into a portal back.
                for back in &target.portal {
                    let d =
                        ((back.center[0] - t[0]).powi(2) + (back.center[1] - t[1]).powi(2)).sqrt();
                    if d < back.radius + 2.0 {
                        return bad(format!(
                            "map {}: portal {:?} arrives inside a portal of {}",
                            map.key, p.name, target.key
                        ));
                    }
                }
            }
            for n in &map.npc {
                if !self.npcs.contains(n.npc) || !inside(n.position) || !n.yaw.is_finite() {
                    return bad(format!(
                        "map {}: npc {:?} is outside the map",
                        map.key,
                        self.npcs.label(n.npc)
                    ));
                }
            }
            for area in &map.area {
                if area.name.trim().is_empty() || !area.shape.is_valid(inside) {
                    return bad(format!(
                        "map {}: area {} needs a name, and a circle, or a polygon of at least 3 points, inside the map",
                        map.key, area.key
                    ));
                }
            }
            for object in &map.object {
                let is_named =
                    !object.name.trim().is_empty() && object.model.as_deref() != Some("");
                if !is_named || !inside(object.position) || !object.yaw_degrees.is_finite() {
                    return bad(format!(
                        "map {}: object {} needs a name, a place inside the map, and no empty model",
                        map.key, object.key
                    ));
                }
                on_ground(&format!("the object {}", object.key), map, object.position)?;
            }
            if map.safe && !map.spawner.is_empty() {
                return bad(format!(
                    "map {}: a safe map cannot have monster spawners",
                    map.key
                ));
            }
            for s in &map.spawner {
                if !inside(s.center) || !pos(s.radius) || s.count == 0 {
                    return bad(format!(
                        "map {}: spawner for {} is invalid",
                        map.key,
                        self.monsters.label(s.monster)
                    ));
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
        assert!(data.maps.contains(data.game.world.start_map));
        assert!(!data.monsters.is_empty());
        assert_eq!(data.skills.len(), 4);
        assert!(data.maps.iter().any(|m| m.safe));
        assert!(data.monsters.iter().any(|m| m.elite));
        let p = &data.game.progression;
        assert_eq!(p.level_for(0), (1, 0, p.xp_to_next[0]));
        assert_eq!(p.level_for(u64::from(p.xp_to_next[0])).0, 2);
        assert_eq!(p.level_for(u64::MAX / 2), (p.max_level, 0, 0));
    }
}
