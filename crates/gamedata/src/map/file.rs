//! `maps/<key>.map` as it is written, with the text keys that people use. The game goes by
//! what [`super::resolve`] makes of it.

use ids::asset::refresh_label;
use ids::{AreaId, AssetId, MapId, ObjectId, PersonId, SpotId};
use serde::{Deserialize, Serialize};

use super::component::{Behaviour, Components, Solid, Sway};
use super::groups::Group;
use super::look::Look;
use super::text::{is_false, is_one, is_zero, one, Fields, Page};
use crate::{PersonKind, Pose, Shape};

pub const VERSION: u64 = 1;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Spawn {
    pub at: [f32; 2],
    pub radius: f32,
}

/// The rectangle of the height picture and what it means. The pictures are files of their
/// own, named after the map.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Ground {
    /// Where the first and the last pixel lie, [x, z].
    pub min: [f32; 2],
    pub max: [f32; 2],
    /// The heights of black and white, in metres.
    pub low: f32,
    pub high: f32,
    /// The height of calm water; none if there is no water to wade into.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub water: Option<f32>,
}

/// Values of the component that are different for one instance.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Changes {
    /// Path under `assets/`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sway: Option<Sway>,
    /// All of them; an empty list blocks nothing.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub solid: Option<Vec<Solid>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub behaviour: Option<Behaviour>,
}

impl Changes {
    pub fn is_empty(&self) -> bool {
        *self == Self::default()
    }
}

/// An instance of a component.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Thing {
    /// Its number on this map.
    pub n: u32,
    /// The id of the component, which decides, and its name for whoever reads the file.
    pub is: AssetId,
    #[serde(default)]
    pub name: String,
    /// [x, z]
    pub at: [f32; 2],
    #[serde(default, skip_serializing_if = "is_zero")]
    pub yaw: f32,
    /// Metres above the ground for feet.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub lift: f32,
    #[serde(default = "one", skip_serializing_if = "is_one")]
    pub scale: f32,
    /// Metres up for each metre along its own x, with all that is upright still upright.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub slope: f32,
    /// Factor along its own x.
    #[serde(default = "one", skip_serializing_if = "is_one")]
    pub stretch: f32,
    /// Things with the same number are selected and moved together. More about a group is in
    /// [`MapFile::groups`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub group: Option<u32>,
    #[serde(default, skip_serializing_if = "Changes::is_empty")]
    pub set: Changes,
}

impl Thing {
    /// `name`: that of the component.
    pub fn new(n: u32, is: AssetId, name: impl Into<String>, at: [f32; 2]) -> Self {
        Self {
            n,
            is,
            name: name.into(),
            at,
            yaw: 0.0,
            lift: 0.0,
            scale: 1.0,
            slope: 0.0,
            stretch: 1.0,
            group: None,
            set: Changes::default(),
        }
    }

    /// Whether another one looks the same at the same place, in whatever group.
    pub fn stands_like(&self, other: &Self) -> bool {
        let group = self.group;
        *self
            == Self {
                group,
                ..other.clone()
            }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Spawner {
    /// Key of a monster.
    pub monster: String,
    pub at: [f32; 2],
    pub radius: f32,
    pub count: u32,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Portal {
    pub name: String,
    pub at: [f32; 2],
    pub radius: f32,
    /// Key of the map it leads to, and where one appears there.
    pub map: String,
    pub to: [f32; 2],
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Npc {
    /// Key of an NPC.
    pub npc: String,
    pub at: [f32; 2],
    #[serde(default, skip_serializing_if = "is_zero")]
    pub yaw: f32,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Area {
    pub id: AreaId,
    pub key: String,
    pub name: String,
    pub shape: Shape,
    /// No fighting in it.
    #[serde(default, skip_serializing_if = "is_false")]
    pub safe: bool,
}

/// Something that players can use. It stands at a place of its own or is a thing.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Object {
    pub id: ObjectId,
    pub key: String,
    pub name: String,
    /// Path under `assets/`. None: something that stands there anyway.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub at: Option<[f32; 2]>,
    #[serde(default, skip_serializing_if = "is_zero")]
    pub yaw: f32,
    /// The number of the thing, instead of `at`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub of: Option<u32>,
}

/// A place where people do something: free (`at`, `yaw`, `beside`) or at a mark of a thing.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Spot {
    pub id: SpotId,
    pub key: String,
    /// As it stands in a sentence: "the gate post".
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub at: Option<[f32; 2]>,
    #[serde(default, skip_serializing_if = "is_zero")]
    pub yaw: f32,
    /// Further places there, one for each more who fits.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub beside: Vec<[f32; 2]>,
    /// The number of a thing and the key of its mark.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub of: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mark: Option<String>,
    /// A free one moves with the things of this group.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub group: Option<u32>,
    pub pose: Pose,
    /// Dry in the rain.
    #[serde(default, skip_serializing_if = "is_false")]
    pub roof: bool,
    /// Key of an activity.
    pub doing: String,
}

/// The own door: a place, or a mark of a thing.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Home {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub at: Option<[f32; 2]>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub of: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mark: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Hour {
    /// Hour of the day, 0 to below 24.
    pub from: f64,
    /// Key of a spot, or "home".
    pub spot: String,
    /// Key of an activity.
    pub doing: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Person {
    pub id: PersonId,
    pub key: String,
    pub name: String,
    pub role: String,
    pub kind: PersonKind,
    /// None: always on the map.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub home: Option<Home>,
    pub day: Vec<Hour>,
    /// Spots to go round again and again.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub round: Vec<String>,
    /// Where to go in the rain. None: goes on as always.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rain: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub storm_at_night: Option<String>,
    /// In words, what they have with them on their ways.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub carries: Option<String>,
}

/// Fresh water that players may wade through. People go around it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum Water {
    Stream {
        /// Its middle from the spring on: x, z, and the height of its bed.
        line: Vec<[f32; 3]>,
        width: f32,
        depth: f32,
    },
    Pond {
        at: [f32; 2],
        /// Half its size along x and z.
        half: [f32; 2],
        /// The height of its water.
        level: f32,
    },
}

/// A dry deck over water, along the axes.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Bridge {
    pub min: [f32; 2],
    pub max: [f32; 2],
}

/// Numbers that were used once and must not be used again.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct Retired {
    pub things: Vec<u32>,
    pub spots: Vec<SpotId>,
    pub people: Vec<PersonId>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct MapFile {
    pub id: MapId,
    pub key: String,
    pub name: String,
    /// No fighting here.
    pub safe: bool,
    /// Playable rectangle, [x, z].
    pub min: [f32; 2],
    pub max: [f32; 2],
    pub spawn: Spawn,
    pub look: Look,
    /// None: flat at height 0.
    pub terrain: Option<Ground>,
    /// The next free number for a thing.
    pub next: u32,
    pub things: Vec<Thing>,
    /// Only those of which there is more to say than their number.
    pub groups: Vec<Group>,
    /// Obstacles that nobody sees.
    pub walls: Vec<Solid>,
    pub spawners: Vec<Spawner>,
    pub portals: Vec<Portal>,
    pub npcs: Vec<Npc>,
    pub areas: Vec<Area>,
    pub objects: Vec<Object>,
    pub spots: Vec<Spot>,
    pub people: Vec<Person>,
    pub waters: Vec<Water>,
    pub bridges: Vec<Bridge>,
    pub retired: Retired,
}

impl MapFile {
    /// A flat, empty square of land that loads at once.
    pub fn new(id: MapId, key: impl Into<String>, name: impl Into<String>, side: f32) -> Self {
        let half = side / 2.0;
        let key = key.into();
        Self {
            id,
            name: name.into(),
            safe: false,
            min: [-half; 2],
            max: [half; 2],
            spawn: Spawn {
                at: [0.0; 2],
                radius: 3.0,
            },
            look: Look {
                // Not the same meadow for every new map.
                seed: u32::from(id.0).wrapping_mul(0x9e37_79b1) | 1,
                weather: key.clone(),
                ..Look::default()
            },
            terrain: None,
            next: 1,
            things: Vec::new(),
            groups: Vec::new(),
            walls: Vec::new(),
            spawners: Vec::new(),
            portals: Vec::new(),
            npcs: Vec::new(),
            areas: Vec::new(),
            objects: Vec::new(),
            spots: Vec::new(),
            people: Vec::new(),
            waters: Vec::new(),
            bridges: Vec::new(),
            retired: Retired::default(),
            key,
        }
    }

    /// `file`: its name, `<key>.map`, for messages. Checks only that all can be read; what
    /// it says is checked by [`super::check`] and when the map is loaded.
    pub fn parse(file: &str, text: &str) -> Result<Self, String> {
        let mut fields = Fields::read(file, text, "map", VERSION)?;
        let map = Self {
            id: fields.required("id")?,
            key: fields.required("key")?,
            name: fields.required("name")?,
            safe: fields.optional("safe")?.unwrap_or_default(),
            min: fields.required("min")?,
            max: fields.required("max")?,
            spawn: fields.required("spawn")?,
            look: fields.optional("look")?.unwrap_or_default(),
            terrain: fields.optional("terrain")?,
            next: fields.required("next")?,
            things: fields.list("things", "thing")?,
            groups: fields.list("groups", "group")?,
            walls: fields.list("walls", "wall")?,
            spawners: fields.list("spawners", "spawner")?,
            portals: fields.list("portals", "portal")?,
            npcs: fields.list("npcs", "npc")?,
            areas: fields.list("areas", "area")?,
            objects: fields.list("objects", "object")?,
            spots: fields.list("spots", "spot")?,
            people: fields.list("people", "person")?,
            waters: fields.list("waters", "water")?,
            bridges: fields.list("bridges", "bridge")?,
            retired: fields.optional("retired")?.unwrap_or_default(),
        };
        fields.finish()?;
        Ok(map)
    }

    /// The text of the file, always the same for the same map.
    pub fn to_text(&self) -> String {
        let mut page = Page::new();
        page.field("map", &VERSION);
        page.field("id", &self.id);
        page.field("key", &self.key);
        page.field("name", &self.name);
        page.field("safe", &self.safe);
        page.field("min", &self.min);
        page.field("max", &self.max);
        page.field("spawn", &self.spawn);
        page.field("look", &self.look);
        if let Some(terrain) = &self.terrain {
            page.field("terrain", terrain);
        }
        page.field("next", &self.next);
        page.list("things", &self.things);
        page.list("groups", &self.groups);
        page.list("walls", &self.walls);
        page.list("spawners", &self.spawners);
        page.list("portals", &self.portals);
        page.list("npcs", &self.npcs);
        page.list("areas", &self.areas);
        page.list("objects", &self.objects);
        page.list("spots", &self.spots);
        page.list("people", &self.people);
        page.list("waters", &self.waters);
        page.list("bridges", &self.bridges);
        page.field("retired", &self.retired);
        page.finish()
    }

    /// Brings the names beside the ids of components up to date: for whoever writes the
    /// file. Says whether one has changed.
    pub fn refresh_labels(&mut self, components: &Components) -> bool {
        let mut changed = false;
        for thing in &mut self.things {
            changed |= refresh_label(&mut thing.name, components.name(thing.is));
        }
        changed
    }

    pub fn thing(&self, n: u32) -> Option<&Thing> {
        Some(&self.things[self.place_of(n)?])
    }

    /// Where a thing is in the list. They mostly stand in the order of their numbers.
    pub fn place_of(&self, n: u32) -> Option<usize> {
        let quick = self.things.binary_search_by_key(&n, |thing| thing.n);
        let search = || self.things.iter().position(|thing| thing.n == n);
        quick.ok().or_else(search)
    }
}
