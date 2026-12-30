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

use ids::asset::Claimed;
use ids::{ActivityId, AreaId, ItemId, MapId, MonsterId, NpcId, ObjectId, SkillId, StoryId};
use serde::{Deserialize, Serialize};

use map::problem::Problem as MapProblem;
use map::resolve::{resolve, Kinds, Resolved, RetiredIds};
use map::{MapFiles, Scene};
use numbers::{Entry, File, Numbers};

pub mod areas;
pub mod assets;
pub mod map;
mod numbers;
mod people;
mod places;
mod registry;
mod stories;
mod strips;
mod terrain;

pub use ids;
pub use people::{DayEntry, People, Person, PersonKind, Pose, Route, Spot, Stay};
pub use places::{Area, ObjectDef, Shape};
pub use registry::{Registry, Thing};
pub use stories::{StoryFiles, StoryProblem};
pub use story;
pub use strips::Strips;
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
    /// Every error in every map, not only the first.
    #[error("invalid maps:\n{}", map::problem::lines(.0))]
    Maps(Vec<MapProblem>),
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

/// How the people of the maps go about their day.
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
    /// `damage`, `blast`: reach to the target. `area_damage`: radius around the
    /// caster. Unused for `heal`.
    #[serde(default)]
    pub range: f32,
    /// For all but `heal`.
    #[serde(default)]
    pub damage_multiplier: f32,
    /// For `blast`: how far from the place it hits.
    #[serde(default)]
    pub radius: f32,
    /// For `blast`: the time from its use until it hits.
    #[serde(default)]
    pub delay_ms: u32,
    /// For `blast`: its look, an effect of `assets/vfx` with the point `target`.
    #[serde(default)]
    pub vfx: Option<String>,
    /// For `heal`: health restored to the caster.
    #[serde(default)]
    pub heal: u32,
    /// Hotbar position 1..=4 in the client. One without is on no button: the
    /// secret one, on Ctrl+G.
    #[serde(default)]
    pub hotkey: Option<u8>,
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
    /// Strikes the place where the targeted enemy is, some time after its use,
    /// and hits every enemy within `radius` of it then.
    Blast,
}

// -------------------------------------------------------- maps/<key>.map ---
//
// What the game goes by. How it is written in the file is in `map::file`.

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
    /// 0 looks along +z, 90 along +x.
    #[serde(default)]
    pub yaw_degrees: f32,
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
    /// The ground for feet. None: flat at height 0. The picture it is made of
    /// is a file of its own.
    #[serde(skip)]
    pub terrain: Option<Arc<Terrain>>,
    /// How it looks and what stands there. The obstacles above follow from it.
    #[serde(skip)]
    pub scene: Arc<Scene>,
}

impl MapDef {
    /// Whether nobody can fight there: the whole map is safe, or an area around the place is.
    pub fn is_safe_at(&self, x: f32, z: f32) -> bool {
        self.safe || self.area.iter().any(|a| a.safe && a.contains([x, z]))
    }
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
    /// Who lives on a map. Maps without people are not in here.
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
    ids.retire(retired)?;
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

/// The maps as they are in their files, and what they are checked against.
#[derive(Debug, Clone)]
pub struct MapSources {
    /// With the maps, but its people have no steps and no ways, and it has no stories.
    pub data: GameData,
    pub files: MapFiles,
    pub retired: RetiredIds,
    pub stories: StoryFiles,
}

/// What is only needed while loading.
struct Files {
    /// The ids of the components.
    claimed: Claimed,
    maps: MapFiles,
    retired: RetiredIds,
    retired_stories: HashSet<StoryId>,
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
        let retired = retired.ids()?;
        // That no map component has the id of a piece was checked when all was loaded.
        StoryFiles::read(dir, self, retired, Claimed::default())?.compile()
    }

    /// For tools and the editor: the stories as they are in their files, also
    /// if something is wrong with them. `stories` of the data is empty.
    pub fn load_with_story_files(dir: impl AsRef<Path>) -> Result<(Self, StoryFiles), DataError> {
        let (mut data, files) = Self::load_parts(dir.as_ref(), false)?;
        for draft in &files.maps.drafts {
            let key = &draft.file.key;
            let Some((map, people)) = data.maps.by_key(key).zip(data.people.by_key_mut(key)) else {
                continue;
            };
            let stale = |why: &str| {
                DataError::Invalid(format!("{key}.ways {why}: run `scripts\\mmo.ps1 maps`"))
            };
            let ways = draft.ways.as_ref();
            let ways = ways.ok_or_else(|| stale("is missing or cannot be read"))?;
            if ways.fingerprint != map::ways::fingerprint(map, people) {
                return Err(stale("was made for another state of the map"));
            }
            people
                .walk(map, ways)
                .map_err(|e| DataError::Invalid(format!("{key}.ways: {e}")))?;
        }
        let claimed = files.claimed;
        let stories = StoryFiles::read(dir.as_ref(), &data, files.retired_stories, claimed)?;
        Ok((data, stories))
    }

    /// For the tool and the editor of maps: also if ways are missing or stale.
    pub fn load_map_sources(dir: impl AsRef<Path>) -> Result<MapSources, DataError> {
        Self::map_sources(dir.as_ref(), false)
    }

    /// The same also if something is wrong with the maps, so that an editor can open them
    /// and put it right. [`Self::check_maps`] says what it is. A file that is no map at all
    /// is refused here as well.
    pub fn load_maps_to_repair(dir: impl AsRef<Path>) -> Result<MapSources, DataError> {
        Self::map_sources(dir.as_ref(), true)
    }

    fn map_sources(dir: &Path, broken: bool) -> Result<MapSources, DataError> {
        let (data, files) = Self::load_parts(dir, broken)?;
        let claimed = files.claimed;
        let stories = StoryFiles::read(dir, &data, files.retired_stories, claimed)?;
        Ok(MapSources {
            data,
            files: files.maps,
            retired: files.retired,
            stories,
        })
    }

    /// `broken`: go on with what is left of maps that have problems.
    fn load_parts(dir: &Path, broken: bool) -> Result<(Self, Files), DataError> {
        let mut retired = File::read(&dir.join("retired.toml"))?;
        let (items, item_ids) = numbered::<ItemId>(dir, "items.toml", &mut retired)?;
        let (monsters, _) = numbered::<MonsterId>(dir, "monsters.toml", &mut retired)?;
        let (skills, _) = numbered::<SkillId>(dir, "skills.toml", &mut retired)?;
        let (npcs, _) = numbered::<NpcId>(dir, "npcs.toml", &mut retired)?;
        let (activities, activity_ids) =
            numbered::<ActivityId>(dir, "activities.toml", &mut retired)?;
        let retired_ids = RetiredIds {
            maps: retired.ids()?,
            areas: retired.ids()?,
            objects: retired.ids()?,
        };
        let retired_stories = retired.ids()?;
        retired.finish()?;

        let items = holders(items, |_| Ok(()))?;
        let skills = holders(skills, |_| Ok(()))?;
        let activities = holders(activities, |_| Ok(()))?;
        let monsters = holders(monsters, |m| m.resolve(&["loot", "item"], &item_ids))?;
        let npcs = holders(npcs, |n| n.resolve(&["sells"], &item_ids))?;

        let maps_dir = dir.join("maps");
        let mut map_files = MapFiles::read(&maps_dir).map_err(DataError::Invalid)?;
        let map_ids = map_files.drafts.iter().map(|draft| &draft.file);
        let map_ids = Numbers::known(map_ids.map(|map| (map.key.as_str(), map.id)));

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

        let read = map_files.read_pictures(&maps_dir, &game.terrain);
        read.map_err(DataError::Invalid)?;
        let kinds = Kinds {
            monsters: &monsters,
            npcs: &npcs,
            activities: &activities,
        };
        let Resolved {
            maps,
            people,
            mut problems,
        } = resolve(
            &map_files.drafts,
            &map_files.components,
            kinds,
            &retired_ids,
        );
        problems.retain(|problem| !problem.is_warning);
        if !broken && !problems.is_empty() {
            return Err(DataError::Maps(problems));
        }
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
        let mut claimed = Claimed::default();
        map_files
            .components
            .claim(&mut claimed)
            .map_err(DataError::Invalid)?;
        let files = Files {
            claimed,
            maps: map_files,
            retired: retired_ids,
            retired_stories,
        };
        Ok((data, files))
    }

    /// Checks maps as an editor has them against the rest of the data as it was loaded, and
    /// makes of them what the game would go by.
    pub fn check_maps(&self, files: &MapFiles, retired: &RetiredIds) -> Resolved {
        let kinds = Kinds {
            monsters: &self.monsters,
            npcs: &self.npcs,
            activities: &self.activities,
        };
        resolve(&files.drafts, &files.components, kinds, retired)
    }

    /// Areas and objects of the old maps are on the large one as well, which is the one that
    /// is played.
    fn large_map_first(&self) -> impl Iterator<Item = &MapDef> {
        let large = self.maps.by_key(areas::WORLD_KEY);
        let others = self.maps.iter().filter(|m| m.key != areas::WORLD_KEY);
        large.into_iter().chain(others)
    }

    /// An area and the map that it is on.
    pub fn area(&self, id: AreaId) -> Option<(&MapDef, &Area)> {
        let mut areas = self
            .large_map_first()
            .flat_map(|m| m.area.iter().map(move |a| (m, a)));
        areas.find(|(_, area)| area.id == id)
    }

    /// An object and the map that it is on.
    pub fn object(&self, id: ObjectId) -> Option<(&MapDef, &ObjectDef)> {
        let mut objects = self
            .large_map_first()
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
            .find(|c| vfs::is_file(c.join("game.toml")))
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
            let blast = s.effect == SkillEffect::Blast;
            let ok = match s.effect {
                SkillEffect::Damage | SkillEffect::AreaDamage => {
                    pos(s.damage_multiplier) && pos(s.range) && s.heal == 0
                }
                SkillEffect::Heal => s.heal > 0 && s.damage_multiplier == 0.0,
                SkillEffect::Blast => {
                    pos(s.damage_multiplier) && pos(s.range) && pos(s.radius) && s.heal == 0
                }
            };
            let only_blast = s.radius != 0.0 || s.delay_ms != 0 || s.vfx.is_some();
            if !ok || (only_blast && !blast) || s.cooldown_ms == 0 {
                return bad(format!(
                    "skill {}: fields do not fit its effect, or cooldown is 0",
                    s.key
                ));
            }
            if s.hotkey.is_some_and(|key| !(1..=4).contains(&key)) || !hotkeys.insert(s.hotkey) {
                return bad(format!(
                    "skill {}: hotkey must be 1..=4 and unique, and only one skill has none",
                    s.key
                ));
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
        assert_eq!(data.skills.len(), 5);
        assert!(data.maps.iter().any(|m| m.safe));
        assert!(data.monsters.iter().any(|m| m.elite));
        let p = &data.game.progression;
        assert_eq!(p.level_for(0), (1, 0, p.xp_to_next[0]));
        assert_eq!(p.level_for(u64::from(p.xp_to_next[0])).0, 2);
        assert_eq!(p.level_for(u64::MAX / 2), (p.max_level, 0, 0));
    }
}
