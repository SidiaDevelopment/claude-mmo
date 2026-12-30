//! `maps/<key>.ways`: how the people of a map walk. Derived from the map by the route finder
//! of the crate `collision`; nobody writes it by hand.

use ids::{PersonId, SpotId};
use serde::{Deserialize, Serialize};
use std::borrow::Cow;
use std::sync::Arc;

use super::text::{Fields, Page};
use super::Scene;
use crate::{MapDef, Obstacle, People, Stay};

const VERSION: u64 = 1;
/// To be raised whenever the route finder finds other ways than before for the same map.
const FINDER: u32 = 1;

/// The walkable place in front of a spot, where all ways to it begin and end.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Step {
    pub spot: SpotId,
    pub at: [f32; 2],
}

/// The same before somebody's own door.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Doorstep {
    pub person: PersonId,
    pub at: [f32; 2],
}

/// The number of a spot; 0 is the own home.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct End(u16);

impl From<Stay> for End {
    fn from(stay: Stay) -> Self {
        Self(stay.spot().map_or(0, |id| id.0))
    }
}

impl From<End> for Stay {
    fn from(end: End) -> Self {
        if end.0 == 0 {
            Self::Home
        } else {
            Self::Spot(SpotId(end.0))
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Line {
    pub person: PersonId,
    pub from: End,
    pub to: End,
    /// Points [x, z].
    pub line: Vec<[f32; 2]>,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Ways {
    /// [`fingerprint`] of what they were found for.
    pub fingerprint: String,
    pub steps: Vec<Step>,
    pub homes: Vec<Doorstep>,
    pub lines: Vec<Line>,
}

impl Ways {
    /// `file`: its name, `<map>.ways`, for messages.
    pub fn parse(file: &str, text: &str) -> Result<Self, String> {
        let mut fields = Fields::read(file, text, "ways", VERSION)?;
        let ways = Self {
            fingerprint: fields.required("fingerprint")?,
            steps: fields.list("steps", "step")?,
            homes: fields.list("homes", "home")?,
            lines: fields.list("lines", "line")?,
        };
        fields.finish()?;
        Ok(ways)
    }

    pub fn to_text(&self) -> String {
        let mut page = Page::new();
        page.field("ways", &VERSION);
        page.field("fingerprint", &self.fingerprint);
        page.list("steps", &self.steps);
        page.list("homes", &self.homes);
        page.list("lines", &self.lines);
        page.finish()
    }
}

/// Mixes numbers into one. Not against anybody who wants to cheat, only against forgetting.
struct Mixer(u64);

impl Mixer {
    fn add(&mut self, value: u32) {
        self.0 = (self.0 ^ u64::from(value))
            .wrapping_mul(0x0000_0100_0000_01b3)
            .rotate_left(23);
    }

    fn number(&mut self, value: f32) {
        // 0 and -0 are the same place.
        self.add((value + 0.0).to_bits());
    }

    fn numbers<'a>(&mut self, values: impl IntoIterator<Item = &'a f32>) {
        values.into_iter().for_each(|v| self.number(*v));
    }

    /// Between two lists: a number of the first must not look like one of the second.
    fn list(&mut self, length: usize) {
        self.add(0x5bd1_e995);
        self.add(length as u32);
    }
}

/// A map that is longer than this is large: its people live on a part of it.
const LARGE: f32 = 450.0;
/// So far from the places of people their ways may lead, in metres.
const AROUND: f32 = 40.0;

/// The part of a large map on which its people walk, as a map of its own; a small map as it
/// is. All that has to do with ways looks only at this: otherwise each tree at the other end
/// of the world would make them out of date, and finding them would take gigabytes.
pub fn around_people<'a>(map: &'a MapDef, people: &People) -> Cow<'a, MapDef> {
    if (0..2).all(|i| map.max[i] - map.min[i] <= LARGE) {
        return Cow::Borrowed(map);
    }
    let places = people.spots.iter().flat_map(|spot| spot.places.iter());
    let homes = people.persons.iter().filter_map(|p| p.home.as_ref());
    let (mut min, mut max) = ([f32::INFINITY; 2], [f32::NEG_INFINITY; 2]);
    for at in places.chain(homes) {
        for i in 0..2 {
            min[i] = min[i].min(at[i]);
            max[i] = max[i].max(at[i]);
        }
    }
    if min[0] > max[0] {
        return Cow::Borrowed(map);
    }
    for i in 0..2 {
        min[i] = (min[i] - AROUND).floor().max(map.min[i]);
        max[i] = (max[i] + AROUND).ceil().min(map.max[i]);
    }
    let near = |obstacle: &Obstacle| {
        let (center, far) = match obstacle {
            Obstacle::Box {
                center,
                half_extents: [x, z],
                ..
            } => (center, x + z),
            Obstacle::Cylinder { center, radius, .. } => (center, *radius),
        };
        // What stands beyond the edge is in the way as well if it reaches over it.
        (0..2).all(|i| center[i] + far > min[i] - 2.0 && center[i] - far < max[i] + 2.0)
    };
    let scene = &map.scene;
    let part = Scene {
        look: scene.look.clone(),
        things: Vec::new(),
        hard_of: Vec::new(),
        soft: scene.soft.iter().filter(|o| near(o)).cloned().collect(),
        waters: scene.waters.clone(),
        inland: scene.inland.clone(),
        bridges: scene.bridges.clone(),
        painted: scene.painted.as_ref().map(|p| Arc::new(p.part(min, max))),
    };
    let terrain = map.terrain.as_ref().map(|t| Arc::new(t.part(min, max)));
    Cow::Owned(MapDef {
        id: map.id,
        key: map.key.clone(),
        name: map.name.clone(),
        safe: map.safe,
        min,
        max,
        spawn: map.spawn,
        spawn_radius: map.spawn_radius,
        obstacle: map.obstacle.iter().filter(|o| near(o)).cloned().collect(),
        spawner: Vec::new(),
        portal: Vec::new(),
        npc: map.npc.clone(),
        area: Vec::new(),
        object: Vec::new(),
        terrain,
        scene: Arc::new(part),
    })
}

/// A number for all that the ways on a map depend on: what is in the way, the ground, where
/// people do something, and who has to get from where to where.
pub fn fingerprint(map: &MapDef, people: &People) -> String {
    let map = &*around_people(map, people);
    let mut mixer = Mixer(0xcbf2_9ce4_8422_2325);
    let m = &mut mixer;
    m.add(FINDER);
    m.numbers(map.min.iter().chain(&map.max).chain(&map.spawn));
    m.number(map.spawn_radius);
    let scene = &map.scene;
    for obstacles in [&map.obstacle, &scene.soft] {
        m.list(obstacles.len());
        for obstacle in obstacles {
            match obstacle {
                Obstacle::Box {
                    center,
                    half_extents,
                    rotation,
                    ..
                } => m.numbers(center.iter().chain(half_extents).chain([rotation])),
                Obstacle::Cylinder { center, radius, .. } => {
                    m.numbers(center.iter().chain([radius]));
                }
            }
        }
    }
    if let Some(terrain) = &map.terrain {
        m.numbers([
            &terrain.max_slope(),
            &terrain.water_level().unwrap_or(f32::NAN),
            &terrain.wading_depth(),
        ]);
        m.numbers(terrain.heights().samples().iter());
    }
    if let Some(painted) = &scene.painted {
        m.numbers(painted.ground.samples().iter());
        for pixel in painted.surface.pixels().iter() {
            // The third colour is for grass.
            m.add(u32::from(pixel[0]) << 8 | u32::from(pixel[1]));
        }
    }
    people.add_to(&mut |value| m.add(value));
    format!("{:016x}", mixer.0)
}
