//! The numbers and keys in the data files, and what the loader makes of them.

use std::path::{Path, PathBuf};

use gamedata::{GameData, ItemDef, MapDef, MonsterDef, NpcDef, Shape, SkillDef, Stay, Thing};
use ids::{AreaId, ItemId, MapId, MonsterId, NpcId, ObjectId};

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
            "flour_sack",
            "broken_trap",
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
    fn new(test: &str) -> Self {
        let name = format!("mmo-{test}-{}", std::process::id());
        let folder = std::env::temp_dir().join(name);
        std::fs::create_dir_all(folder.join("maps")).unwrap();
        std::fs::create_dir_all(folder.join("stories/pieces")).unwrap();
        for part in ["", "maps", "stories", "stories/pieces"] {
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
    let folder = Folder::new("ids");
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
        (
            "retired.toml",
            "story = []",
            "story = [4]",
            "merchant_shop.json: id 4 was that of a deleted story",
        ),
        (
            "retired.toml",
            "story = []",
            "story = [0]",
            "retired.toml: story: 0 is not a valid story id",
        ),
        (
            "stories/merchant_shop.json",
            "\"key\": \"merchant_shop\"",
            "\"key\": \"shop\"",
            "merchant_shop.json: this must be in a file named shop.json",
        ),
        (
            "stories/merchant_shop.json",
            "\"id\": 4",
            "\"id\": 1",
            "merchant_shop.json: the story \"baker_greetings\" has the same id 1",
        ),
        (
            "maps/meadow.toml",
            "id = 2\nkey = \"crew_camp\"",
            "id = 1\nkey = \"crew_camp\"",
            "area quay: duplicate area id 1, also of meadow.toml",
        ),
        (
            "maps/meadow.toml",
            "\"signal_fire\"",
            "\"notice_board\"",
            "duplicate object key \"notice_board\"",
        ),
        (
            "maps/meadow.toml",
            "radius = 13.0",
            "radius = 0.0",
            "area crew_camp needs",
        ),
        (
            "maps/town.toml",
            "[24.0, 28.0], [24.0, 38.5], ",
            "",
            "area quay needs",
        ),
        (
            "maps/meadow.toml",
            "name = \"the signal fire\"",
            "name = \"\"",
            "object signal_fire needs a name",
        ),
        (
            "maps/meadow.toml",
            "position = [9.0, -43.0]",
            "position = [9.0, -430.0]",
            "object signal_fire needs a name, a place inside",
        ),
        (
            "retired.toml",
            "area = []",
            "area = [3]",
            "id 3 was that of a deleted area",
        ),
        (
            "retired.toml",
            "object = []",
            "object = [2]",
            "id 2 was that of a deleted object",
        ),
        (
            "retired.toml",
            "piece = []",
            "piece = [1]",
            "pieces/pay_for_it.json: id 1 was that of a deleted piece",
        ),
        (
            "stories/pieces/pay_for_it.json",
            "\"key\": \"pay_for_it\"",
            "\"key\": \"pay\"",
            "pieces/pay_for_it.json: this must be in a file named pay.json",
        ),
        (
            "stories/pieces/pay_for_it.json",
            "\"health_potion\"",
            "\"health_portion\"",
            "pieces/pay_for_it.json: input \"reward\": there is no item \"health_portion\"",
        ),
        // Things that a story names.
        (
            "maps/meadow.toml",
            "key = \"greyfangs_den\"",
            "key = \"den\"",
            "the_men_behind_the_wolves.json: node 81: there is no area \"greyfangs_den\"",
        ),
        (
            "npcs.toml",
            "\"merchant\"",
            "\"trader\"",
            "no npc \"merchant\"",
        ),
    ] {
        let said = folder.error(file, old, new);
        assert!(said.contains(error), "{file}, {new}: {said}");
    }
}

#[test]
fn stories_are_loaded() {
    let data = GameData::load(repository_data()).unwrap();
    let keys: Vec<_> = data.stories.iter().map(|s| (s.id.0, &*s.key)).collect();
    // Permanent, like all ids.
    let known = [
        (1, "baker_greetings"),
        (2, "flour_for_the_baker"),
        (3, "wolves_at_the_gate"),
        (4, "merchant_shop"),
        (5, "the_scarred_pelt"),
        (6, "the_men_behind_the_wolves"),
    ];
    assert_eq!(keys[..known.len()], known);
    let flour = data.stories.get(ids::StoryId(2)).unwrap();
    assert!(flour.quest.is_some() && flour.stages().count() == 2);
    assert!(data.stories.get(ids::StoryId(999)).is_none());
    let (_, files) = GameData::load_with_story_files(repository_data()).unwrap();
    assert_eq!(files.problems(), []);
    assert_eq!(files.names.pieces["pay_for_it"].id, ids::PieceId(1));
    // Wolves drop it, the merchant sells it, and only a story gives it.
    let world = |item: &str| files.world.items.contains(&data.items[item].id);
    assert!(world("wolf_pelt") && world("mana_potion") && !world("flour_sack"));
}

#[test]
fn areas_and_objects_are_on_their_maps() {
    let data = GameData::load(repository_data()).unwrap();
    // Permanent, like all ids.
    let areas = ["quay", "crew_camp", "greyfangs_den"];
    for (id, key) in (1..).zip(areas) {
        assert_eq!(data.area(AreaId(id)).unwrap().1.key, key);
    }
    for (id, key) in (1..).zip(["notice_board", "signal_fire"]) {
        assert_eq!(data.object(ObjectId(id)).unwrap().1.key, key);
    }
    assert!(data.area(AreaId(99)).is_none() && data.object(ObjectId(99)).is_none());

    let (map, quay) = data.area(AreaId(1)).unwrap();
    assert_eq!(map.key, "town");
    assert!(quay.contains([9.25, 36.75]) && !quay.contains([9.25, 40.0]));
    let (map, camp) = data.area(AreaId(2)).unwrap();
    assert_eq!(map.key, "meadow");
    assert!(camp.contains([0.0, -62.9]) && !camp.contains([0.0, -63.1]));
    // Whoever is at the fire is in the camp, and the fire is the only one with
    // a model of its own.
    let fire = data.object(ObjectId(2)).unwrap().1;
    assert!(camp.contains(fire.position) && fire.model.is_some());
    assert_eq!(data.object(ObjectId(1)).unwrap().1.model, None);
    let models = repository_data().join("../assets");
    assert!(models.join(fire.model.as_ref().unwrap()).is_file());
}

#[test]
fn a_polygon_can_have_a_bay() {
    let shape = Shape::Polygon(vec![
        [0.0, 0.0],
        [4.0, 0.0],
        [4.0, 4.0],
        [2.0, 1.0],
        [0.0, 4.0],
    ]);
    for (point, inside) in [
        ([2.0, 0.5], true),
        ([2.0, 2.0], false),
        ([0.5, 2.0], true),
        ([3.5, 2.0], true),
        ([-0.5, 2.0], false),
        ([4.5, 2.0], false),
        ([2.0, 5.0], false),
    ] {
        assert_eq!(shape.contains(point), inside, "{point:?}");
    }
}

/// Every error of every story, with its file and node.
#[test]
fn all_errors_in_stories_are_listed() {
    let folder = Folder::new("stories");
    let stories = folder.0.join("stories");
    let change = |file: &str, old: &str, new: &str| {
        let text = std::fs::read_to_string(stories.join(file)).unwrap();
        assert!(text.contains(old), "{file}: {old}");
        std::fs::write(stories.join(file), text.replace(old, new)).unwrap();
    };
    change("baker_greetings.json", "\"baker\"", "\"bakre\"");
    change("flour_for_the_baker.json", "\"miller\"", "\"milelr\"");
    change("flour_for_the_baker.json", "\"outcome\"", "\"otucome\"");
    std::fs::write(stories.join("new.json"), "{").unwrap();
    std::fs::write(stories.join("notes.txt"), "no story").unwrap();
    let error = GameData::load(&folder.0).unwrap_err().to_string();
    let lines: Vec<&str> = error.lines().map(str::trim).collect();
    for (line, expected) in lines.iter().zip([
        "invalid stories:",
        "baker_greetings.json: node 1: there is no person or npc \"bakre\"",
        "flour_for_the_baker.json: node 9: there is no person or npc \"milelr\"",
        "flour_for_the_baker.json: node 20: a `finish` has no field `otucome`",
        "flour_for_the_baker.json: node 20: missing field `outcome`",
        "new.json: this is not valid JSON",
    ]) {
        assert!(line.starts_with(expected), "{expected}: {error}");
    }
    assert_eq!(lines.len(), 6, "{error}");

    // The editor and the check get the same, and the stories as they are.
    let (data, files) = GameData::load_with_story_files(&folder.0).unwrap();
    assert!(data.stories.is_empty());
    assert_eq!((files.files.len(), files.problems().len()), (7, 5));
    let titles = &files.titles;
    assert_eq!(titles.who["guard"], "Berta Pike");
    assert_eq!(titles.spots["gate_post"], "the gate post");
    assert_eq!(titles.areas["quay"], "the quay");
    assert_eq!(titles.objects["signal_fire"], "the signal fire");
    assert_eq!(titles.pieces["pay_for_it"].name, "Take it and pay");
    assert_eq!(titles.stories["merchant_shop"].name, "Marla's shop");

    std::fs::remove_dir_all(&stories).unwrap();
    assert!(GameData::load(&folder.0).unwrap().stories.is_empty());
}
