//! A small world for tests.

use super::*;
use protocol::{EntityKind, EntitySpawn, GameEvent, ItemLocation, ItemView};
use uuid::Uuid;

pub fn data() -> GameData {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../data");
    GameData::load(dir).expect("data/ must load")
}

/// For looking up ids.
pub fn shared() -> &'static GameData {
    static DATA: std::sync::OnceLock<GameData> = std::sync::OnceLock::new();
    DATA.get_or_init(data)
}

/// With the maps as [`crate::view`] plans them: without what lies beyond a coast.
/// `town` is a flat town that nobody designed, whose houses and stalls follow
/// from its obstacles; for the one of the game see [`designed`].
pub fn lands() -> GameData {
    let mut data = data();
    let plain = serde_json::from_str(include_str!("plain_town.json")).expect("must parse");
    data.maps.insert(plain);
    for map in data.maps.iter_mut() {
        *map = crate::view::coast::Coast::land(map).into_owned();
    }
    data
}

/// The land of the town of the game.
pub fn designed() -> gamedata::MapDef {
    crate::view::coast::Coast::land(&data().maps["town"]).into_owned()
}

pub fn layout(map: &gamedata::MapDef) -> crate::view::layout::Layout {
    let design = crate::view::town::Design::of(map, &reader()).expect("the design must load");
    crate::view::layout::Layout::of(map, design)
}

pub fn assets() -> std::path::PathBuf {
    std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../assets")
}

/// Reads the assets of the game.
pub fn reader() -> crate::assets::Reader {
    crate::assets::Reader::new(&crate::assets::Files::new(assets()))
}

pub fn item_id(key: &str) -> ItemId {
    shared().items[key].id
}

pub fn item(template: &str, slot: u16) -> ItemView {
    stack(template, slot, 1)
}

pub fn stack(template: &str, slot: u16, quantity: u16) -> ItemView {
    ItemView {
        id: Uuid::new_v4(),
        template: item_id(template),
        location: ItemLocation::Bag,
        slot,
        quantity,
    }
}

pub fn stats() -> SelfStats {
    SelfStats {
        hp: 100,
        max_hp: 100,
        mana: 50,
        max_mana: 50,
        attack: 5,
        defense: 0,
        level: 1,
        xp: 0,
        xp_next: 100,
        gold: 0,
    }
}

pub const YOU: EntityId = EntityId(1);

pub fn world() -> World {
    world_on("meadow")
}

pub fn world_on(map: &str) -> World {
    World::new(Arc::new(data()), "Hero".into(), entered(map)).unwrap()
}

pub fn entered(map: &str) -> EnteredWorld {
    EnteredWorld {
        character_id: Uuid::nil(),
        map: shared().maps[map].id,
        you: YOU,
        position: protocol::Vec3::default(),
        yaw: 0.0,
        stats: stats(),
        dead: false,
        items: Vec::new(),
        next_input_seq: 1,
        world_time_at_tick_zero: 0.0,
    }
}

pub fn player(id: u32, x: f32, name: &str) -> GameEvent {
    let kind = EntityKind::Player {
        name: name.into(),
        hp: 50,
        max_hp: 100,
        dead: false,
        weapon: None,
        level: 3,
    };
    spawn(id, x, kind)
}

pub fn merchant(id: u32, x: f32) -> GameEvent {
    let npc = shared().npcs["merchant"].id;
    spawn(id, x, EntityKind::Npc { npc })
}

pub fn spawn(id: u32, x: f32, kind: EntityKind) -> GameEvent {
    GameEvent::Spawn(EntitySpawn {
        id: EntityId(id),
        position: protocol::Vec3::new(x, 0.0, 0.0),
        yaw: 0.0,
        kind,
    })
}

pub fn wolf(id: u32, x: f32) -> GameEvent {
    spawn(
        id,
        x,
        EntityKind::Monster {
            monster: shared().monsters["wolf"].id,
            hp: 40,
            max_hp: 40,
        },
    )
}

pub fn loot(id: u32, x: f32, yours: bool) -> GameEvent {
    spawn(
        id,
        x,
        EntityKind::Loot {
            item: item_id("rusty_sword"),
            yours,
        },
    )
}
