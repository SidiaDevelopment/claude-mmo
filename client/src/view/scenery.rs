//! Everything of a map that does not move. Obstacles are drawn exactly as
//! large as their collision shape, so what you see is what blocks you; only
//! tree crowns and roofs, high above the characters, are wider.

use std::collections::HashMap;
use std::rc::Rc;

use engine::{Color, Context, Mat4, Mesh, MeshData, ModelError, Ray, Vec3};
use gamedata::{MapDef, Obstacle};

use super::atmosphere::{Look, HORIZON};
use super::dressing::{self, Placed};
use super::layout::{House, Layout, HOUSE_HALF};
use super::props::{Prop, Props};
use super::{forest, ground, masonry, raycast};

/// Ground and forest continue this far outside the playable area.
const SURROUNDINGS: f32 = 70.0;
/// Plants are drawn up to this distance and shrink away from the first on.
/// The ground texture has grass of its own farther out.
const PLANTS_FADE: (f32, f32) = (30.0, 44.0);
/// How far outside the playable area plants grow.
const PLANTS_BEYOND: f32 = 28.0;
/// Closer to the camera they would fill the picture.
const PLANTS_FROM: f32 = 1.2;
/// Side of the squares in which plants are looked up.
const PATCH: f32 = 16.0;
/// Radius of the oak's roots, height of its lowest branches and size of its
/// crown, as modelled.
const OAK_ROOTS: f32 = 1.2;
const OAK_BRANCHES: f32 = 2.3;
const OAK_CROWN: (f32, f32) = (3.0, 6.5);

struct Crown {
    transform: Mat4,
    /// Its extent, to hide it while it covers the player.
    base: Vec3,
    radius: f32,
    height: f32,
}

/// Plants on a square of the ground.
struct Patch {
    middle: Vec3,
    plants: Vec<(Prop, Vec3, Mat4, Color)>,
}

pub struct Scenery {
    look: Look,
    props: Rc<Props>,
    ground: Mesh,
    /// The wall around a town, ruins.
    masonry: Option<Mesh>,
    models: Vec<(Prop, Vec<(Mat4, Color)>)>,
    crowns: Vec<Crown>,
    forest: Vec<(Placed, Mat4, Color)>,
    patches: Vec<Patch>,
}

/// The sceneries of the maps seen so far. Building one takes a moment, so a
/// player who comes back does not wait again.
pub struct Sceneries {
    props: Rc<Props>,
    known: HashMap<String, Rc<Scenery>>,
}

impl Sceneries {
    pub fn new(props: Props) -> Self {
        Self {
            props: Rc::new(props),
            known: HashMap::new(),
        }
    }

    pub fn get(&mut self, ctx: &Context, map: &MapDef) -> Result<Rc<Scenery>, ModelError> {
        if let Some(scenery) = self.known.get(&map.key) {
            return Ok(scenery.clone());
        }
        let start = std::time::Instant::now();
        let scenery = Rc::new(Scenery::new(ctx, &self.props, map)?);
        tracing::info!(map = map.key, took = ?start.elapsed(), "built the scenery");
        self.known.insert(map.key.clone(), scenery.clone());
        Ok(scenery)
    }
}

impl Scenery {
    fn new(ctx: &Context, props: &Rc<Props>, map: &MapDef) -> Result<Self, ModelError> {
        let layout = Layout::new(map);
        let mut models: HashMap<Prop, Vec<(Mat4, Color)>> = HashMap::new();
        let mut add = |prop, at, tint| models.entry(prop).or_default().push((at, tint));
        for house in &layout.houses {
            add(house.model, house_transform(props, house), Color::WHITE);
        }
        let mut stones = MeshData::default();
        let mut random = layout.random(6);
        if map.safe {
            stones.append(&masonry::border(map, &mut random));
        }
        let mut crowns = Vec::new();
        for obstacle in &map.obstacle {
            match obstacle {
                // People live where it is safe; outside are ruins.
                Obstacle::Box {
                    center: [x, z],
                    half_extents: [hx, hz],
                    height,
                } if !map.safe => {
                    let size = Vec3::new(hx * 2.0, *height, hz * 2.0);
                    let at = Mat4::from_translation(Vec3::new(*x, 0.0, *z));
                    stones.append(&masonry::ruin(size, &mut random).transformed(at));
                }
                Obstacle::Box { .. } => {}
                Obstacle::Cylinder {
                    center: [x, z],
                    radius,
                    height,
                } => {
                    let at = Vec3::new(*x, 0.0, *z);
                    let place = |scale: f32| {
                        Mat4::from_translation(at) * Mat4::from_scale(Vec3::splat(scale))
                    };
                    if *height < 2.0 {
                        let width = props.bounds(Prop::Well).1.x.max(0.1);
                        add(Prop::Well, place(radius / width), Color::WHITE);
                        continue;
                    }
                    let scale = radius / OAK_ROOTS;
                    let turned = place(scale) * Mat4::from_rotation_y(random.angle());
                    add(Prop::OakTrunk, turned, Color::WHITE);
                    crowns.push(Crown {
                        transform: turned,
                        base: at + Vec3::Y * OAK_BRANCHES * scale,
                        radius: OAK_CROWN.0 * scale,
                        height: (OAK_CROWN.1 - OAK_BRANCHES) * scale,
                    });
                }
            }
        }
        let mut dressing = dressing::solid(map, &layout);
        if !map.safe {
            dressing.extend(dressing::fence(map, &layout));
        }
        dressing.extend(dressing::rocks_beyond(map, &layout, SURROUNDINGS * 0.6));
        for placed in &dressing {
            let tint = Color::WHITE.scaled(placed.light);
            add(placed.prop, placed.transform(), tint);
        }
        let trees = forest::plant(map, &layout, SURROUNDINGS).into_iter();
        let trees = trees.map(|t| (t, t.transform(), Color::WHITE.scaled(t.light)));
        let masonry = if stones.indices.is_empty() {
            None
        } else {
            let stones = stones.textured(masonry::material(&props.stone));
            Some(ctx.create_mesh(&stones)?)
        };
        Ok(Self {
            look: Look::of(&map.key),
            props: props.clone(),
            ground: ground::create(ctx, props, map, &layout, SURROUNDINGS)?,
            masonry,
            models: models.into_iter().collect(),
            crowns,
            forest: trees.collect(),
            patches: patches(&dressing::plants(map, &layout, PLANTS_BEYOND)),
        })
    }

    /// `subject` is what the camera looks at and must stay visible.
    pub fn draw(&self, ctx: &mut Context, subject: Vec3) {
        // Every frame: this way the login screen gets its own back as well.
        self.look.apply(ctx);
        ctx.draw(&self.ground, Mat4::IDENTITY, Color::WHITE);
        if let Some(masonry) = &self.masonry {
            ctx.draw(masonry, Mat4::IDENTITY, Color::WHITE);
        }
        for (prop, places) in &self.models {
            ctx.draw_instanced(self.props.mesh(*prop), places.iter().copied());
        }
        let eye = ctx.camera().position;
        let to_subject = subject + Vec3::Y - eye;
        let distance = to_subject.length();
        let sight = Ray {
            origin: eye,
            direction: to_subject.normalize_or(Vec3::Y),
        };
        let crowns = self.crowns.iter().filter(|crown| {
            let hit = raycast::cylinder(&sight, crown.base, crown.radius, crown.height);
            hit.is_none_or(|d| d > distance)
        });
        ctx.draw_instanced(
            self.props.mesh(Prop::OakCrown),
            crowns.map(|c| (c.transform, Color::WHITE)),
        );
        self.draw_forest(ctx, &sight, distance);
        self.draw_plants(ctx, eye);
    }

    fn draw_forest(&self, ctx: &mut Context, sight: &Ray, distance: f32) {
        // Without fog one sees to the end of the world.
        let farthest = if ctx.effects().fog {
            HORIZON + 8.0
        } else {
            f32::INFINITY
        };
        for kind in [Prop::Conifer, Prop::Broadleaf, Prop::Oak] {
            let trees = self.forest.iter().filter(|(tree, _, _)| {
                let at = Vec3::new(tree.at.x, 0.0, tree.at.y);
                tree.prop == kind
                    && at.distance(sight.origin) < farthest
                    && !forest::covers(tree, sight, distance)
            });
            ctx.draw_instanced(
                self.props.mesh(kind),
                trees.map(|(_, at, tint)| (*at, *tint)),
            );
        }
    }

    fn draw_plants(&self, ctx: &mut Context, eye: Vec3) {
        let (from, to) = PLANTS_FADE;
        // Half the diagonal of a patch.
        let near = |p: &&Patch| p.middle.distance(eye) < to + PATCH * 0.71;
        let near: Vec<&Patch> = self.patches.iter().filter(near).collect();
        for kind in [
            Prop::GrassTuft,
            Prop::GrassTall,
            Prop::FlowersRed,
            Prop::FlowersBlue,
            Prop::Bush,
        ] {
            let plants = near.iter().flat_map(|p| &p.plants);
            let plants = plants.filter(|(prop, ..)| *prop == kind);
            let visible = plants.filter_map(|(_, at, transform, tint)| {
                let distance = at.distance(eye);
                let size = ((to - distance) / (to - from)).min(1.0);
                (size > 0.05 && distance > PLANTS_FROM)
                    .then(|| (*transform * Mat4::from_scale(Vec3::splat(size)), *tint))
            });
            ctx.draw_instanced(self.props.mesh(kind), visible);
        }
    }
}

/// Stretches a house so that its walls are the obstacle's.
fn house_transform(props: &Props, house: &House) -> Mat4 {
    let height = props.bounds(house.model).1.y.max(0.1);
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

fn patches(plants: &[Placed]) -> Vec<Patch> {
    let mut patches: HashMap<(i32, i32), Vec<_>> = HashMap::new();
    for plant in plants {
        let square = (plant.at / PATCH).floor();
        let square = (square.x as i32, square.y as i32);
        let at = Vec3::new(plant.at.x, 0.0, plant.at.y);
        let tint = Color::WHITE.scaled(plant.light);
        let entry = (plant.prop, at, plant.transform(), tint);
        patches.entry(square).or_default().push(entry);
    }
    let patch = |((x, z), plants): ((i32, i32), Vec<_>)| Patch {
        middle: Vec3::new(x as f32 + 0.5, 0.0, z as f32 + 0.5) * PATCH,
        plants,
    };
    patches.into_iter().map(patch).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::game::testing;

    #[test]
    fn plants_are_all_in_the_patch_that_is_looked_up() {
        let data = testing::data();
        let map = &data.maps["meadow"];
        let plants = dressing::plants(map, &Layout::new(map), PLANTS_BEYOND);
        let patches = patches(&plants);
        let count: usize = patches.iter().map(|p| p.plants.len()).sum();
        assert_eq!(count, plants.len());
        for patch in &patches {
            for (_, at, ..) in &patch.plants {
                let off = (*at - patch.middle).abs();
                assert!(off.x <= PATCH * 0.5 + 1e-3 && off.z <= PATCH * 0.5 + 1e-3);
            }
        }
    }
}
