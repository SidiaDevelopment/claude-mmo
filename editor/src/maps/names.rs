//! What the entries of a map are called in lists and sentences.

use gamedata::map::component::Solid;
use gamedata::map::edit::Entry;
use gamedata::map::file::{MapFile, Water};
use gamedata::map::problem::At;
use gamedata::Shape;

use super::doc::Item;
use super::store::{Base, Store};
use crate::stories::facts::Thing;

/// The sorts of what is on a map besides instances, in the order of the lists.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Sort {
    Area,
    Spawner,
    Portal,
    Npc,
    Object,
    Spot,
    Person,
    Wall,
    Water,
    Bridge,
}

impl Sort {
    pub const ALL: [Self; 10] = [
        Self::Area,
        Self::Spawner,
        Self::Portal,
        Self::Npc,
        Self::Object,
        Self::Spot,
        Self::Person,
        Self::Wall,
        Self::Water,
        Self::Bridge,
    ];

    pub fn plural(self) -> &'static str {
        match self {
            Self::Area => "Areas",
            Self::Spawner => "Monsters",
            Self::Portal => "Portals",
            Self::Npc => "NPCs",
            Self::Object => "Objects of stories",
            Self::Spot => "Spots",
            Self::Person => "People",
            Self::Wall => "Invisible walls",
            Self::Water => "Water",
            Self::Bridge => "Bridges",
        }
    }

    pub fn of(at: At) -> Option<Self> {
        Some(match at {
            At::Area(_) => Self::Area,
            At::Spawner(_) => Self::Spawner,
            At::Portal(_) => Self::Portal,
            At::Npc(_) => Self::Npc,
            At::Object(_) => Self::Object,
            At::Spot(_) => Self::Spot,
            At::Person(_) => Self::Person,
            At::Wall(_) => Self::Wall,
            At::Water(_) => Self::Water,
            At::Bridge(_) => Self::Bridge,
            At::Map | At::Thing(_) => return None,
        })
    }

    pub fn items(self, map: &MapFile) -> Vec<At> {
        match self {
            Self::Area => map.areas.iter().map(|a| At::Area(a.id)).collect(),
            Self::Spawner => (0..map.spawners.len()).map(At::Spawner).collect(),
            Self::Portal => (0..map.portals.len()).map(At::Portal).collect(),
            Self::Npc => (0..map.npcs.len()).map(At::Npc).collect(),
            Self::Object => map.objects.iter().map(|o| At::Object(o.id)).collect(),
            Self::Spot => map.spots.iter().map(|s| At::Spot(s.id)).collect(),
            Self::Person => map.people.iter().map(|p| At::Person(p.id)).collect(),
            Self::Wall => (0..map.walls.len()).map(At::Wall).collect(),
            Self::Water => (0..map.waters.len()).map(At::Water).collect(),
            Self::Bridge => (0..map.bridges.len()).map(At::Bridge).collect(),
        }
    }
}

/// "old_mill" is written "Old mill".
pub fn words(key: &str) -> String {
    let mut words = key.replace('_', " ");
    if let Some(first) = words.get(..1) {
        let first = first.to_uppercase();
        words.replace_range(..1, &first);
    }
    words
}

/// What an instance is called: the title of its component.
pub fn component(base: &Base, id: ids::AssetId, label: &str) -> String {
    let known = base.components.get(id);
    known.map_or_else(
        || format!("{} (missing)", words(label)),
        |component| words(component.shown()),
    )
}

pub fn item(store: &Store, map: &MapFile, item: Item) -> String {
    match item {
        Item::Spawn => "Where players appear".to_owned(),
        Item::Of(At::Map) => map.name.clone(),
        Item::Of(at) => map
            .entry(at)
            .map_or_else(String::new, |found| entry(store, at, &found)),
    }
}

pub fn entry(store: &Store, at: At, entry: &Entry) -> String {
    let base = &store.base;
    let numbered = |name: &str| match at {
        At::Wall(i) | At::Water(i) | At::Bridge(i) => format!("{name} {}", i + 1),
        _ => name.to_owned(),
    };
    match entry {
        Entry::Thing(e) => component(base, e.is, &e.name),
        Entry::Wall(Solid::Box { .. }) => numbered("Box"),
        Entry::Wall(Solid::Cylinder { .. }) => numbered("Cylinder"),
        Entry::Spawner(e) => {
            let known = base.data.monsters.by_key(&e.monster);
            let name = known.map_or(e.monster.as_str(), |monster| monster.name.as_str());
            format!("{} x {name}", e.count)
        }
        Entry::Portal(e) => e.name.clone(),
        Entry::Npc(e) => {
            let known = base.data.npcs.by_key(&e.npc);
            known.map_or_else(|| e.npc.clone(), |npc| npc.name.clone())
        }
        Entry::Area(e) => named(&e.name, &e.key),
        Entry::Object(e) => named(&e.name, &e.key),
        Entry::Spot(e) => named(&e.name, &e.key),
        Entry::Person(e) => format!("{}, {}", e.name, e.role),
        Entry::Water(Water::Stream { .. }) => numbered("Stream"),
        Entry::Water(Water::Pond { .. }) => numbered("Pond"),
        Entry::Bridge(_) if store.bench.is_some() => "Ground without grass".to_owned(),
        Entry::Bridge(_) => numbered("Bridge"),
    }
}

fn named(name: &str, key: &str) -> String {
    if name.trim().is_empty() {
        words(key)
    } else {
        words(name)
    }
}

/// What kind of entry it is, for the title of the side.
pub fn kind(entry: &Entry) -> &'static str {
    match entry {
        Entry::Thing(_) => "Instance",
        Entry::Wall(_) => "Invisible wall",
        Entry::Spawner(_) => "Monsters",
        Entry::Portal(_) => "Portal",
        Entry::Npc(_) => "NPC",
        Entry::Area(area) => match area.shape {
            Shape::Circle { .. } => "Area, a circle",
            Shape::Polygon(_) => "Area, an outline",
        },
        Entry::Object(_) => "Object of stories",
        Entry::Spot(_) => "Spot",
        Entry::Person(_) => "Person",
        Entry::Water(Water::Stream { .. }) => "Stream",
        Entry::Water(Water::Pond { .. }) => "Pond",
        Entry::Bridge(_) => "Bridge",
    }
}

/// What can be chosen from lists: with name and key.
#[derive(Clone, Default)]
pub struct Lists {
    pub monsters: Vec<Thing>,
    pub npcs: Vec<Thing>,
    pub maps: Vec<Thing>,
    pub models: Vec<Thing>,
    pub activities: Vec<Thing>,
}

fn thing(key: &str, label: &str, about: String) -> Thing {
    Thing {
        key: key.to_owned(),
        label: label.to_owned(),
        about,
    }
}

impl Lists {
    pub fn of(store: &Store, assets: Option<&std::path::Path>) -> Self {
        let data = &store.base.data;
        let monsters = data.monsters.iter().map(|m| {
            let about = format!("{} health", m.max_hp);
            thing(&m.key, &m.name, about)
        });
        let npcs = data
            .npcs
            .iter()
            .map(|n| thing(&n.key, &n.name, String::new()));
        let maps = store.docs.iter().map(|doc| {
            let map = &doc.map;
            thing(&map.key, &map.name, String::new())
        });
        let activities = data.activities.iter();
        let activities = activities.map(|a| thing(&a.key, &words(&a.key), String::new()));
        let mut models = Vec::new();
        if let Some(assets) = assets {
            let folder = assets.join("models");
            for path in ids::asset::files(&folder, "glb").unwrap_or_default() {
                let Ok(file) = path.strip_prefix(assets) else {
                    continue;
                };
                let file = file.to_string_lossy().replace('\\', "/");
                let name = path.file_stem().unwrap_or_default().to_string_lossy();
                models.push(thing(&file, &words(&name), String::new()));
            }
        }
        Self {
            monsters: monsters.collect(),
            npcs: npcs.collect(),
            maps: maps.collect(),
            activities: activities.collect(),
            models,
        }
    }
}
