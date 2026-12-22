//! Everything of a map that does not move. Obstacles are drawn exactly as
//! large as their collision shape, so what you see is what blocks you; only
//! tree crowns and roofs, high above the characters, are wider.

use std::collections::HashMap;
use std::rc::Rc;

use engine::{Color, Context, Mat4, Mesh, ModelError, Ray, Vec3};
use gamedata::MapDef;

use super::atmosphere::{Look, HORIZON};
use super::plan::{Object, Plan, Role};
use super::props::{Prop, Props};
use super::{forest, raycast};

/// Plants are drawn up to this distance and shrink away from the first on.
/// The ground texture has grass of its own farther out.
const PLANTS_FADE: (f32, f32) = (30.0, 44.0);
/// Closer to the camera they would fill the picture.
const PLANTS_FROM: f32 = 1.2;
/// Side of the squares in which plants are looked up.
const PATCH: f32 = 16.0;
/// Height of the oak's lowest branches and size of its crown, as modelled.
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
    /// Ground, the wall around a town, ruins.
    built: Vec<(Mesh, Mat4)>,
    models: Vec<(Prop, Vec<(Mat4, Color)>)>,
    crowns: Vec<Crown>,
    forest: Vec<Object>,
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
        let plan = Plan::new(map, &props.textures, |prop| props.bounds(prop))?;
        let mut models: HashMap<Prop, Vec<(Mat4, Color)>> = HashMap::new();
        let mut crowns = Vec::new();
        let (mut forest, mut plants) = (Vec::new(), Vec::new());
        for object in plan.objects {
            match object.role {
                Role::Crown => crowns.push(Crown {
                    transform: object.transform,
                    base: Vec3::new(object.at.x, OAK_BRANCHES * object.scale, object.at.y),
                    radius: OAK_CROWN.0 * object.scale,
                    height: (OAK_CROWN.1 - OAK_BRANCHES) * object.scale,
                }),
                Role::Forest => forest.push(object),
                Role::Plant => plants.push(object),
                Role::Building | Role::Trunk | Role::Dressing | Role::Beyond => {
                    let tint = Color::WHITE.scaled(object.light);
                    let places = models.entry(object.prop).or_default();
                    places.push((object.transform, tint));
                }
            }
        }
        let built = plan.built.iter();
        let built = built.map(|b| Ok((ctx.create_mesh(&b.mesh)?, Mat4::from_translation(b.at))));
        Ok(Self {
            look: Look::of(&map.key),
            props: props.clone(),
            built: built.collect::<Result<_, ModelError>>()?,
            models: models.into_iter().collect(),
            crowns,
            forest,
            patches: patches(&plants),
        })
    }

    /// `subject` is what the camera looks at and must stay visible.
    pub fn draw(&self, ctx: &mut Context, subject: Vec3) {
        // Every frame: this way the login screen gets its own back as well.
        self.look.apply(ctx);
        for (mesh, transform) in &self.built {
            ctx.draw(mesh, *transform, Color::WHITE);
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
            let trees = self.forest.iter().filter(|tree| {
                let at = Vec3::new(tree.at.x, 0.0, tree.at.y);
                tree.prop == kind
                    && at.distance(sight.origin) < farthest
                    && !forest::covers(tree, sight, distance)
            });
            ctx.draw_instanced(
                self.props.mesh(kind),
                trees.map(|t| (t.transform, Color::WHITE.scaled(t.light))),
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

fn patches(plants: &[Object]) -> Vec<Patch> {
    let mut patches: HashMap<(i32, i32), Vec<_>> = HashMap::new();
    for plant in plants {
        let square = (plant.at / PATCH).floor();
        let square = (square.x as i32, square.y as i32);
        let at = Vec3::new(plant.at.x, 0.0, plant.at.y);
        let tint = Color::WHITE.scaled(plant.light);
        let entry = (plant.prop, at, plant.transform, tint);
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
    use super::super::props::Textures;
    use super::*;
    use crate::game::testing;

    #[test]
    fn plants_are_all_in_the_patch_that_is_looked_up() {
        let data = testing::data();
        let map = &data.maps["meadow"];
        let textures = Textures::load(&testing::assets()).unwrap();
        // The bounds only matter for buildings.
        let plan = Plan::new(map, &textures, |_| (Vec3::ZERO, Vec3::ONE)).unwrap();
        let mut plants = plan.objects;
        plants.retain(|o| o.role == Role::Plant);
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
