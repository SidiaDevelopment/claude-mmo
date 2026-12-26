//! The numbers and keys in the data files, and what the loader makes of them.

use std::path::{Path, PathBuf};

use gamedata::{GameData, ItemDef, MapDef, MonsterDef, NpcDef, SkillDef, Stay, Thing};
use ids::{ItemId, MapId, MonsterId, NpcId};

fn repository_data() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../data")
}

/// These numbers are in the database of every server: they must never change.
/// Whoever deletes a thing moves its number from here to data/retired.toml.
#[test]
fn ids_stay_as_they_are() {
    fn check<T: Thing>(things: &gamedata::Registry<T>, keys: &[&str]) {
        let expected = (1..).zip(keys.iter().copied());
        let known = things.iter().map(|t| (ids::Id::number(t.id()), t.key()));
        let known: Vec<_> = known.take(keys.len()).collect();
        assert_eq!(known, expected.collect::<Vec<_>>());
    }
    let data = GameData::load(repository_data()).unwrap();
    check(
        &data.items,
        &[
            "rusty_sword",
            "iron_sword",
            "bandit_saber",
            "wolf_fang_blade",
            "leather_cap",
            "iron_helm",
            "leather_vest",
            "chain_mail",
            "copper_ring",
            "ruby_ring",
            "health_potion",
            "mana_potion",
            "wolf_pelt",
            "boar_tusk",
            "stolen_coin_purse",
        ],
    );
    check(&data.maps, &["town", "meadow"]);
    check(&data.monsters, &["wolf", "boar", "bandit", "alpha_wolf"]);
    check(&data.npcs, &["merchant"]);
    check(
        &data.skills,
        &["power_strike", "whirlwind", "fire_bolt", "mend"],
    );
}

#[test]
fn references_become_ids() {
    let data = GameData::load(repository_data()).unwrap();
    assert_eq!(data.game.world.start_map, data.maps["town"].id);
    assert_eq!(data.maps["town"].portal[0].target_map, MapId(2));
    assert_eq!(data.maps["town"].npc[0].npc, NpcId(1));
    let pelt = data.monsters["wolf"]
        .loot
        .iter()
        .find(|l| l.item == ItemId(13));
    assert!(pelt.is_some());
    assert!(data.npcs["merchant"].sells.contains(&ItemId(11)));
    let spawners = &data.maps["meadow"].spawner;
    assert!(spawners.iter().any(|s| s.monster == MonsterId(4)));
    let people = &data.people["town"];
    let smith = &people.persons["smith"];
    assert!(smith.day.iter().any(|e| e.spot == Stay::Home));
    let anvil = Stay::Spot(people.spots["anvil"].id);
    assert!(smith.day.iter().any(|e| e.spot == anvil));
}

#[test]
fn things_are_found_by_id_and_by_key() {
    let mut data = GameData::load(repository_data()).unwrap();
    let pelt = data.items.get(ItemId(13)).unwrap();
    assert_eq!(pelt.key, "wolf_pelt");
    assert_eq!(data.items.by_key("wolf_pelt").unwrap().id, ItemId(13));
    assert_eq!(data.items.label(ItemId(13)), "wolf_pelt");
    for unknown in [0, 999, u16::MAX] {
        assert!(data.items.get(ItemId(unknown)).is_none());
    }
    assert_eq!(data.items.label(ItemId(999)), "item 999");
    assert!(data.items.by_key("Wolf_Pelt").is_none());

    let count = data.items.len();
    data.items.retain(|i| i.id != ItemId(13));
    assert!(data.items.get(ItemId(13)).is_none() && data.items.by_key("wolf_pelt").is_none());
    assert_eq!(data.items.get(ItemId(14)).unwrap().key, "boar_tusk");
    let tusk = data.items["boar_tusk"].clone();
    data.items.insert(ItemDef {
        id: ItemId(700),
        key: "new_thing".into(),
        ..tusk
    });
    assert_eq!(data.items.len(), count);
    assert_eq!(data.items["new_thing"].id, ItemId(700));
}

/// What an editor will need: a holder is a value that can be written and read.
#[test]
fn holders_can_be_written_and_read() {
    fn same<T: serde::Serialize + serde::de::DeserializeOwned>(holder: &T) {
        let text = toml::to_string(holder).unwrap();
        let read: T = toml::from_str(&text).unwrap();
        assert_eq!(toml::to_string(&read).unwrap(), text);
    }
    let data = GameData::load(repository_data()).unwrap();
    data.items.iter().for_each(same::<ItemDef>);
    data.monsters.iter().for_each(same::<MonsterDef>);
    data.npcs.iter().for_each(same::<NpcDef>);
    data.skills.iter().for_each(same::<SkillDef>);
    data.maps.iter().for_each(same::<MapDef>);
    data.activities.iter().for_each(same);
    data.people["town"].spots.iter().for_each(same);
    data.people["town"].persons.iter().for_each(same);
}

/// A copy of the repository's data in a folder that is deleted afterwards.
struct Folder(PathBuf);

impl Folder {
    fn new() -> Self {
        let folder = std::env::temp_dir().join(format!("mmo-ids-{}", std::process::id()));
        std::fs::create_dir_all(folder.join("maps")).unwrap();
        for part in ["", "maps"] {
            for entry in std::fs::read_dir(repository_data().join(part)).unwrap() {
                let entry = entry.unwrap();
                if entry.file_type().unwrap().is_file() {
                    std::fs::copy(entry.path(), folder.join(part).join(entry.file_name())).unwrap();
                }
            }
        }
        Self(folder)
    }

    /// What the loader says if one text in a file were another.
    fn error(&self, file: &str, old: &str, new: &str) -> String {
        let path = self.0.join(file);
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(text.contains(old), "{file}: {old}");
        std::fs::write(&path, text.replacen(old, new, 1)).unwrap();
        let error = GameData::load(&self.0).expect_err(new).to_string();
        std::fs::write(&path, text).unwrap();
        error
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[test]
fn mistakes_are_refused_with_file_and_entry() {
    let folder = Folder::new();
    GameData::load(&folder.0).unwrap();
    let boar = "id = 2\nkey = \"boar\"";
    let sword = "id = 2\nkey = \"iron_sword\"";
    for (file, old, new, error) in [
        (
            "items.toml",
            sword,
            "key = \"iron_sword\"",
            "items.toml, item iron_sword: has no id",
        ),
        (
            "items.toml",
            sword,
            "id = 0\nkey = \"iron_sword\"",
            "items.toml, item iron_sword: 0 is not",
        ),
        (
            "items.toml",
            sword,
            "id = -1\nkey = \"iron_sword\"",
            "item iron_sword: -1 is not",
        ),
        (
            "items.toml",
            sword,
            "id = 65536\nkey = \"iron_sword\"",
            "item iron_sword: 65536 is not",
        ),
        (
            "items.toml",
            sword,
            "id = \"2\"\nkey = \"iron_sword\"",
            "item iron_sword: the id",
        ),
        (
            "items.toml",
            sword,
            "id = 1\nkey = \"iron_sword\"",
            "item iron_sword: duplicate item id 1, also of items.toml, item rusty_sword",
        ),
        (
            "items.toml",
            sword,
            "id = 2\nkey = \"rusty_sword\"",
            "duplicate item key \"rusty_sword\"",
        ),
        (
            "items.toml",
            sword,
            "id = 2",
            "items.toml, item number 2: has no key",
        ),
        ("items.toml", sword, "id = 2\nkey = \"Iron\"", "lowercase"),
        (
            "items.toml",
            sword,
            "id = 2\nkey = \"iron_sword\"\natack = 1",
            "item iron_sword: unknown field `atack`",
        ),
        ("items.toml", "[[item]]", "[[itme]]", "unknown field `itme`"),
        (
            "monsters.toml",
            boar,
            "id = 1\nkey = \"boar\"",
            "monster boar: duplicate monster id 1",
        ),
        (
            "monsters.toml",
            "item = \"wolf_pelt\"",
            "item = \"wolf_plet\"",
            "monsters.toml, monster wolf: loot.item: there is no item \"wolf_plet\"",
        ),
        (
            "monsters.toml",
            "item = \"wolf_pelt\"",
            "item = 13",
            "13 is not a key",
        ),
        (
            "npcs.toml",
            "\"health_potion\"",
            "\"health\"",
            "npcs.toml, npc merchant: sells: there is no item \"health\"",
        ),
        (
            "skills.toml",
            "id = 2",
            "id = 1",
            "skill whirlwind: duplicate skill id 1",
        ),
        (
            "activities.toml",
            "id = 2",
            "id = 1",
            "duplicate activity id 1",
        ),
        (
            "game.toml",
            "start_map = \"town\"",
            "start_map = \"twon\"",
            "game.toml: world.start_map: there is no map \"twon\"",
        ),
        (
            "game.toml",
            "walking = \"walk\"",
            "walking = \"wlak\"",
            "no activity \"wlak\"",
        ),
        ("maps/meadow.toml", "id = 2", "id = 1", "duplicate map id 1"),
        (
            "maps/meadow.toml",
            "key = \"meadow\"",
            "key = \"moor\"",
            "in a file named moor.toml",
        ),
        (
            "maps/meadow.toml",
            "monster = \"wolf\"",
            "monster = \"wofl\"",
            "meadow.toml: spawner.monster: there is no monster \"wofl\"",
        ),
        (
            "maps/meadow.toml",
            "target_map = \"town\"",
            "target_map = \"twon\"",
            "no map \"twon\"",
        ),
        (
            "maps/town.toml",
            "npc = \"merchant\"",
            "npc = \"merchnat\"",
            "no npc \"merchnat\"",
        ),
        // Whatever is deleted: its number is not free again.
        (
            "retired.toml",
            "item = []",
            "item = [40, 2]",
            "item iron_sword: id 2 was that of a deleted item",
        ),
        (
            "retired.toml",
            "map = []",
            "map = [2]",
            "meadow.toml: id 2 was that of a deleted map",
        ),
        (
            "retired.toml",
            "monster = []",
            "monster = [4]",
            "id 4 was that",
        ),
        ("retired.toml", "npc = []", "npc = [1]", "id 1 was that"),
        ("retired.toml", "skill = []", "skill = [1]", "id 1 was that"),
        (
            "retired.toml",
            "activity = []",
            "activity = [1]",
            "id 1 was that",
        ),
        (
            "retired.toml",
            "item = []",
            "item = [0]",
            "0 is not a valid item id",
        ),
        (
            "retired.toml",
            "item = []",
            "itme = []",
            "unknown field `itme`",
        ),
    ] {
        let said = folder.error(file, old, new);
        assert!(said.contains(error), "{file}, {new}: {said}");
    }
}
