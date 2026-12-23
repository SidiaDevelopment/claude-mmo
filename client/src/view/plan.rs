//! What stands where on a map, and the shapes the client builds itself: all
//! that [`super::scenery`] draws and [`super::dump`] writes to files. Needs no
//! window. The same on every client.

use std::collections::HashMap;

use engine::{Mat4, MeshData, ModelError, Vec2, Vec3};
use gamedata::{MapDef, Obstacle};
use serde::Serialize;

use super::dressing::{self, Placed};
use super::ground::Floor;
use super::land::Land;
use super::layout::{House, Layout, HOUSE_HALF};
use super::masonry::Stones;
use super::props::{Prop, Textures};
use super::{forest, ground, masonry, unwrap};

/// Ground and forest continue this far outside the playable area.
pub const SURROUNDINGS: f32 = 70.0;
/// How far outside the playable area plants grow.
const PLANTS_BEYOND: f32 = 28.0;
/// Radius of the oak's roots, as modelled.
pub const OAK_ROOTS: f32 = 1.2;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Role {
    /// Houses and wells.
    Building,
    /// Trunks of trees that block.
    Trunk,
    /// Their crowns, which are hidden while they cover the player.
    Crown,
    /// Solid things near walls, and fences.
    Dressing,
    /// Rocks outside the playable area.
    Beyond,
    Forest,
    Plant,
}

/// A model from a file and where it stands.
#[derive(Debug, Clone, PartialEq)]
pub struct Object {
    /// Unique on the map: the model's name and a number.
    pub id: String,
    pub prop: Prop,
    pub role: Role,
    pub transform: Mat4,
    /// Position on the ground.
    pub at: Vec2,
    /// How far above the ground it stands on something else.
    pub lift: f32,
    pub scale: f32,
    /// Factor on the model's colours.
    pub light: f32,
}

/// What the light computation does with a thing.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Class {
    /// Gets a light map; blocks and reflects light.
    Lightmapped,
    /// Only blocks and reflects light.
    Caster,
    /// Left out.
    Ignore,
}

impl Object {
    pub fn class(&self) -> Class {
        match (self.role, self.prop) {
            (Role::Building, _) => Class::Lightmapped,
            (Role::Plant | Role::Dressing, Prop::Bush) => Class::Caster,
            (Role::Dressing, _) => Class::Lightmapped,
            (Role::Trunk | Role::Crown | Role::Forest | Role::Beyond, _) => Class::Caster,
            (Role::Plant, _) => Class::Ignore,
        }
    }
}

/// A mesh that the client builds.
pub struct Built {
    /// Unique on the map.
    pub name: String,
    /// With a light map set of texture coordinates in which nothing overlaps.
    pub mesh: MeshData,
    pub at: Vec3,
    /// How many metres of surface 0..1 of the light map covers.
    pub lightmap_metres: Vec2,
}

/// Something with a place in the light map, as the bake knows it.
#[derive(Debug, Clone, PartialEq)]
pub struct Lightmapped {
    pub id: String,
    /// Name of its file.
    pub model: String,
    pub at: Vec3,
    /// Height of the ground there.
    pub ground: f32,
}

pub struct Plan {
    pub objects: Vec<Object>,
    /// Where the grounds are, which come first in `built`.
    pub floors: Vec<Floor>,
    /// Drawn while the player has switched off the grass. Not in the dump: they
    /// are as thin as grass, and light does not notice them either.
    pub tufts: Vec<Object>,
    pub built: Vec<Built>,
}

#[derive(Default)]
struct Objects {
    all: Vec<Object>,
    counts: HashMap<Prop, u32>,
}

impl Objects {
    fn add(&mut self, prop: Prop, role: Role, at: Vec2, scale: f32, transform: Mat4, light: f32) {
        let count = self.counts.entry(prop).or_default();
        self.all.push(Object {
            id: format!("{}-{count}", prop.name()),
            prop,
            role,
            transform,
            at,
            lift: 0.0,
            scale,
            light,
        });
        *count += 1;
    }

    fn add_placed(&mut self, land: &Land, role: Role, placed: &[Placed]) {
        for p in placed {
            let transform = p.transform(land);
            self.add(p.prop, role, p.at, p.scale, transform, p.light);
            if let Some(added) = self.all.last_mut() {
                added.lift = p.lift;
            }
        }
    }
}

impl Plan {
    /// `bounds`: smallest and largest corner of a model.
    pub fn new(
        map: &MapDef,
        textures: &Textures,
        bounds: impl Fn(Prop) -> (Vec3, Vec3),
    ) -> Result<Self, ModelError> {
        let layout = Layout::new(map);
        let mut objects = Objects::default();
        let (mut built, mut floors) = (Vec::new(), Vec::new());
        for (name, part) in ["ground", "ground_outer"].into_iter().zip(ground::create(
            textures,
            map,
            &layout,
            SURROUNDINGS,
        )) {
            built.push(Built {
                name: name.into(),
                mesh: part.mesh,
                at: Vec3::ZERO,
                lightmap_metres: part.floor.size,
            });
            floors.push(part.floor);
        }
        let mut build_stones = |name: String, stones: Stones, at: Vec3| {
            let mut mesh = stones.textured(&textures.stone, &textures.plain_stone);
            let metres = unwrap::unwrap(&mut mesh);
            if let (Some(coast), "town_wall") = (layout.coast, &name[..]) {
                masonry::open(&mut mesh, coast.edge, coast.opening);
            }
            built.push(Built {
                name,
                mesh,
                at,
                lightmap_metres: Vec2::splat(metres),
            });
        };
        for house in &layout.houses {
            let transform = house_transform(bounds(house.model), house);
            objects.add(
                house.model,
                Role::Building,
                house.center,
                1.0,
                transform,
                1.0,
            );
        }
        let mut random = layout.random(6);
        if map.safe {
            let wall = masonry::border(map, &mut random);
            build_stones("town_wall".into(), wall, Vec3::ZERO);
        }
        let mut ruins = 0;
        for obstacle in &map.obstacle {
            match obstacle {
                // People live where it is safe; outside are ruins.
                Obstacle::Box {
                    center: [x, z],
                    half_extents: [hx, hz],
                    height,
                } if !map.safe => {
                    let size = Vec3::new(hx * 2.0, *height, hz * 2.0);
                    let ruin = masonry::ruin(size, &mut random);
                    let ground = layout.land.lowest(Vec2::new(*x, *z), hx.min(*hz));
                    build_stones(format!("ruin_{ruins}"), ruin, Vec3::new(*x, ground, *z));
                    ruins += 1;
                }
                Obstacle::Box { .. } => {}
                Obstacle::Cylinder {
                    center: [x, z],
                    radius,
                    height,
                } => {
                    let at = Vec2::new(*x, *z);
                    let ground = layout.land.lowest(at, *radius);
                    let place = |scale: f32| {
                        Mat4::from_translation(Vec3::new(*x, ground, *z))
                            * Mat4::from_scale(Vec3::splat(scale))
                    };
                    if *height < 2.0 {
                        let scale = radius / bounds(Prop::Well).1.x.max(0.1);
                        objects.add(Prop::Well, Role::Building, at, scale, place(scale), 1.0);
                        continue;
                    }
                    let scale = radius / OAK_ROOTS;
                    let turned = place(scale) * Mat4::from_rotation_y(random.angle());
                    objects.add(Prop::OakTrunk, Role::Trunk, at, scale, turned, 1.0);
                    objects.add(Prop::OakCrown, Role::Crown, at, scale, turned, 1.0);
                }
            }
        }
        objects.add_placed(&layout.land, Role::Dressing, &dressing::solid(map, &layout));
        if !map.safe {
            objects.add_placed(&layout.land, Role::Dressing, &dressing::fence(map, &layout));
        }
        let rocks = dressing::rocks_beyond(map, &layout, SURROUNDINGS * 0.6);
        objects.add_placed(&layout.land, Role::Beyond, &rocks);
        objects.add_placed(
            &layout.land,
            Role::Forest,
            &forest::plant(map, &layout, SURROUNDINGS),
        );
        let plants = dressing::plants(map, &layout, PLANTS_BEYOND);
        objects.add_placed(&layout.land, Role::Plant, &plants.green);
        let mut tufts = Objects::default();
        tufts.add_placed(&layout.land, Role::Plant, &plants.tufts);
        // Only now: what is left keeps its number.
        objects.all.retain(|o| layout.keeps(o));
        tufts.all.retain(|o| layout.keeps(o));
        Ok(Self {
            objects: objects.all,
            floors,
            tufts: tufts.all,
            built,
        })
    }

    /// All that is [`Class::Lightmapped`], with the names of the dump.
    pub fn lightmapped(&self, map: &MapDef) -> Vec<Lightmapped> {
        let objects = self.objects.iter();
        let objects = objects.filter(|o| o.class() == Class::Lightmapped);
        let objects = objects.map(|o| Lightmapped {
            id: o.id.clone(),
            model: format!("{}.gltf", o.prop.name()),
            at: o.transform.w_axis.truncate(),
            ground: o.transform.w_axis.y - o.lift,
        });
        let built = self.built.iter().map(|b| Lightmapped {
            id: b.name.clone(),
            model: format!("{}.{}.gltf", map.key, b.name),
            at: b.at,
            ground: b.at.y,
        });
        objects.chain(built).collect()
    }
}

/// Stretches a house so that its walls are the obstacle's.
fn house_transform(bounds: (Vec3, Vec3), house: &House) -> Mat4 {
    let height = bounds.1.y.max(0.1);
    let half = house.half_as_built();
    Mat4::from_translation(Vec3::new(house.center.x, 0.0, house.center.y))
        * Mat4::from_rotation_y(f32::from(house.turns) * std::f32::consts::FRAC_PI_2)
        * Mat4::from_scale(Vec3::new(
            half.x / HOUSE_HALF.x,
            // A door must stay higher than a person.
            house.height.max(height * 0.75) / height,
            half.y / HOUSE_HALF.y,
        ))
}
