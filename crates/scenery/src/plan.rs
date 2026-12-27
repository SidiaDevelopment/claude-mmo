//! The ground of a map and what grows and lies on it without being a thing of the map: all
//! that follows from rules. Needs no window. The same on every client.

use engine::{Mat4, MeshData, Vec2};
use gamedata::map::look::{Beyond, Border};
use gamedata::MapDef;

use super::dressing::{self, Placed};
use super::ground::Floor;
use super::land::Land;
use super::layout::Layout;
use super::parallel::joined;
use super::props::{Prop, Textures};
use super::{forest, ground};

/// Ground and forest continue this far outside the playable area.
pub const SURROUNDINGS: f32 = 70.0;
/// How far outside the playable area plants grow.
const PLANTS_BEYOND: f32 = 28.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Role {
    Fence,
    /// Rocks outside the playable area.
    Beyond,
    Forest,
    Plant,
}

/// A model from a file and where it stands.
#[derive(Debug, Clone, PartialEq)]
pub struct Object {
    pub prop: Prop,
    pub role: Role,
    pub transform: Mat4,
    /// Position on the ground.
    pub at: Vec2,
    pub scale: f32,
    /// Factor on the model's colours.
    pub light: f32,
}

pub struct Plan {
    pub objects: Vec<Object>,
    /// The near ground and the one around it.
    pub grounds: Vec<MeshData>,
    /// Where they are.
    pub floors: Vec<Floor>,
    /// Drawn while the player has switched off the grass.
    pub tufts: Vec<Object>,
}

impl Plan {
    pub fn new(map: &MapDef, layout: &Layout, textures: &Textures) -> Self {
        let (grounds, (objects, tufts)) = std::thread::scope(|scope| {
            let objects = scope.spawn(|| Self::objects(map, layout));
            let grounds = ground::create(textures, map, layout, SURROUNDINGS);
            (grounds, joined(objects))
        });
        let (grounds, floors) = grounds.into_iter().map(|g| (g.mesh, g.floor)).unzip();
        Self {
            objects,
            grounds,
            floors,
            tufts,
        }
    }

    /// What stands and grows there, and the tufts.
    pub fn objects(map: &MapDef, layout: &Layout) -> (Vec<Object>, Vec<Object>) {
        let mut objects = Vec::new();
        let mut add = |role: Role, placed: &[Placed]| {
            let there = placed.iter().map(|p| object(&layout.land, role, p));
            objects.extend(there.filter(|o| layout.keeps(o)));
        };
        let look = &map.scene.look;
        if look.border == Border::Fence {
            add(Role::Fence, &dressing::fence(map, layout));
        }
        if look.beyond == Beyond::Forest {
            let rocks = dressing::rocks_beyond(map, layout, SURROUNDINGS * 0.6);
            add(Role::Beyond, &rocks);
            add(Role::Forest, &forest::plant(map, layout, SURROUNDINGS));
        }
        let plants = dressing::plants(map, layout, PLANTS_BEYOND);
        add(Role::Plant, &plants.green);
        let tufts = plants.tufts.iter();
        let tufts = tufts.map(|p| object(&layout.land, Role::Plant, p));
        let tufts = tufts.filter(|o| layout.keeps(o)).collect();
        (objects, tufts)
    }
}

pub fn object(land: &Land, role: Role, placed: &Placed) -> Object {
    Object {
        prop: placed.prop,
        role,
        transform: placed.transform(land),
        at: placed.at,
        scale: placed.scale,
        light: placed.light,
    }
}
