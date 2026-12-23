//! Everything of a map that does not move. Obstacles are drawn exactly as
//! large as their collision shape, so what you see is what blocks you; only
//! tree crowns and roofs, high above the characters, are wider.

use std::cell::Cell;
use std::collections::HashMap;
use std::rc::Rc;

use engine::{
    AmbientLight, Appearance, Color, Context, Mat4, Mesh, ModelError, Ray, SurfaceDetail, Vec2,
    Vec3,
};
use gamedata::MapDef;

use super::atmosphere::{Look, HORIZON};
use super::baked::{Baked, Loading, Problem};
use super::clock::Clock;
use super::coast::Coast;
use super::cobbles::Cobbles;
use super::grass::{Field, GrassOptions};
use super::lamps::{self, Lamps, Lantern};
use super::land::Land;
use super::layout::Layout;
use super::plan::{Class, Object, Plan, Role, OAK_ROOTS};
use super::props::{Prop, Props};
use super::rain_cover::Things;
use super::scene_options::ViewDistance;
use super::shore::ShoreScene;
use super::smoke::Chimneys;
use super::weather::Ground;
use super::{beyond, forest, ground, masonry, raycast};
use crate::sea_sound::AtSea;
use crate::weather::sound::Heard;
use crate::weather::{lamps_at, Shown};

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
/// Where trees get their ambient light: the upper probes. Higher up it hardly
/// changes.
const CROWN_LIGHT: f32 = 2.0;

struct Crown {
    transform: Mat4,
    look: Appearance,
    /// Its extent, to hide it while it covers the player.
    base: Vec3,
    radius: f32,
    height: f32,
}

/// Plants on a square of the ground.
struct Patch {
    middle: Vec3,
    plants: Vec<Plant>,
}

pub struct Scenery {
    /// The key of its map.
    map: String,
    look: Look,
    /// How high its ground is.
    land: Land,
    /// Mean colour of the ground.
    ground_color: Color,
    props: Rc<Props>,
    baked: Result<Baked, Problem>,
    /// Flat, and how its parts are lit.
    ground: Vec<Mesh>,
    ground_looks: Vec<Appearance>,
    /// Around both, for those who see far.
    ground_beyond: Option<(Mesh, Appearance)>,
    /// Takes the place of `ground` if stones are to stand out of it.
    cobbles: Option<Cobbles>,
    /// The wall around a town, ruins.
    built: Vec<(Mesh, Mat4, Appearance)>,
    models: Vec<(Prop, Vec<(Mat4, Appearance)>)>,
    crowns: Vec<Crown>,
    forest: Vec<(Object, Appearance)>,
    patches: Vec<Patch>,
    /// Drawn instead of the grass if there is to be none.
    tufts: Vec<Patch>,
    grass: Field,
    /// Where smoke rises.
    chimney_tops: Vec<Vec3>,
    /// The sea and what is at it.
    shore: Option<ShoreScene>,
    /// Where rain falls.
    rained_on: Ground,
    /// Where the light of lanterns comes from.
    lanterns: Vec<Lantern>,
    shared: Rc<Shared>,
    /// Whether there are to be particles, as of the last time it was drawn.
    particles: Cell<bool>,
    /// How dark it is, from 0 to 1; see [`Moment::lamps`](super::clock::Moment::lamps).
    dark: Cell<f32>,
}

/// What goes on from one map to the next.
#[derive(Default)]
struct Shared {
    chimneys: Chimneys,
    clock: Clock,
    lamps: Lamps,
}

/// The sceneries of the maps seen so far. Building one takes a moment, so a
/// player who comes back does not wait again.
pub struct Sceneries {
    props: Rc<Props>,
    shared: Rc<Shared>,
    baked: Loading,
    known: HashMap<String, Rc<Scenery>>,
}

impl Sceneries {
    pub fn new(props: Props, baked: Loading) -> Self {
        Self {
            props: Rc::new(props),
            shared: Rc::default(),
            baked,
            known: HashMap::new(),
        }
    }

    pub fn get(&mut self, ctx: &Context, map: &MapDef) -> Result<Rc<Scenery>, ModelError> {
        if let Some(scenery) = self.known.get(&map.key) {
            return Ok(scenery.clone());
        }
        let start = std::time::Instant::now();
        let scenery = Rc::new(Scenery::new(
            ctx,
            &self.props,
            &self.shared,
            &mut self.baked,
            map,
        )?);
        tracing::info!(map = map.key, took = ?start.elapsed(), "built the scenery");
        self.known.insert(map.key.clone(), scenery.clone());
        Ok(scenery)
    }
}

impl Scenery {
    fn new(
        ctx: &Context,
        props: &Rc<Props>,
        shared: &Rc<Shared>,
        baked: &mut Loading,
        map: &MapDef,
    ) -> Result<Self, ModelError> {
        let whole = map;
        let map = &*Coast::land(map);
        let shore = Coast::of(&map.key).map(|coast| ShoreScene::new(ctx, props, coast));
        let shore = shore.transpose();
        let shore = shore.map_err(|e| ModelError::InvalidMesh(format!("the shore: {e:#}")))?;
        let plan = Plan::new(map, &props.textures, |prop| props.bounds(prop))?;
        let things = plan.objects.iter().map(|o| (o.prop, o.transform));
        let things = Things::new(whole, &props.shelters, things, &props.assets);
        let rained_on = Ground::new(things, shore.is_some());
        let baked = baked.finish(ctx, &map.key, &plan.lightmapped(map));
        if let Err(problem) = &baked {
            tracing::warn!(map = map.key, "no baked light: {problem}");
        }
        let baked_light = baked.as_ref().ok();
        let lit = |object: &Object| {
            let light = baked_light.map_or(AmbientLight::Scene, |b| light_of(b, object));
            Color::WHITE.scaled(object.light).lit_by(light)
        };
        let place = |name: &str| baked_light.map_or(AmbientLight::Scene, |l| l.place(name));
        let grounds = plan.built.iter().zip(&plan.floors);
        let ambient: Vec<AmbientLight> = grounds.map(|(b, _)| place(&b.name)).collect();
        let grass = Field::new(
            ctx,
            &props.grass,
            map,
            &plan.floors,
            &plan.objects,
            &ambient,
        )?;
        let tufts = plan.tufts.into_iter().map(|t| {
            let look = lit(&t);
            (t, look)
        });
        let tufts = patches(&tufts.collect::<Vec<_>>());
        let mut models: HashMap<Prop, Vec<(Mat4, Appearance)>> = HashMap::new();
        let mut crowns = Vec::new();
        let (mut chimney_tops, mut lanterns) = (Vec::new(), Vec::new());
        let (mut forest, mut plants) = (Vec::new(), Vec::new());
        for object in plan.objects {
            let look = lit(&object);
            match object.role {
                Role::Crown => crowns.push(Crown {
                    transform: object.transform,
                    look,
                    base: object.transform.w_axis.truncate()
                        + Vec3::Y * (OAK_BRANCHES * object.scale),
                    radius: OAK_CROWN.0 * object.scale,
                    height: (OAK_CROWN.1 - OAK_BRANCHES) * object.scale,
                }),
                Role::Forest => forest.push((object, look)),
                Role::Plant => plants.push((object, look)),
                Role::Building | Role::Trunk | Role::Dressing | Role::Beyond => {
                    let top = props.chimney(object.prop);
                    chimney_tops.extend(top.map(|top| object.transform.transform_point3(top)));
                    let glass = props.glass(object.prop);
                    lanterns.extend(glass.map(|g| g.lantern(&object.transform)));
                    let places = models.entry(object.prop).or_default();
                    places.push((object.transform, look));
                }
            }
        }
        let layout = Layout::new(map);
        forest.extend(beyond::trees(map, &layout).into_iter().map(|tree| {
            let look = lit(&tree);
            (tree, look)
        }));
        let ground_beyond = match (plan.floors.last(), ambient.last()) {
            (Some(floor), Some(ambient)) => {
                let mut mesh = beyond::ground(&props.textures, map, &layout, floor);
                props.surfaces.apply(&props.textures, &mut mesh);
                Some((ctx.create_mesh(&mesh)?, Color::WHITE.lit_by(*ambient)))
            }
            _ => None,
        };
        let (mut flat, mut ground_looks) = (Vec::new(), Vec::new());
        let (mut built, mut grounds) = (Vec::new(), Vec::new());
        let mut floors = plan.floors.into_iter();
        for mut thing in plan.built {
            props.surfaces.apply(&props.textures, &mut thing.mesh);
            let look = Color::WHITE.lit_by(place(&thing.name));
            let floor = floors.next();
            if floor.is_some() {
                let vertices = thing.mesh.vertices.iter_mut();
                let level = vertices.filter(|v| v.tangent == [0.0; 4]);
                level.for_each(|v| v.tangent = ground::TANGENT);
            }
            let mesh = ctx.create_mesh(&thing.mesh)?;
            if let Some(floor) = floor {
                flat.push(mesh);
                ground_looks.push(look);
                grounds.push((thing.mesh, floor));
            } else {
                built.push((mesh, Mat4::from_translation(thing.at), look));
            }
        }
        if let (Some(coast), Some(shore)) = (layout.coast, &shore) {
            lanterns.extend(shore.lanterns());
            let gate = masonry::gate(coast.edge, coast.opening);
            let textures = &props.textures;
            let mut gate = gate.textured(&textures.stone, &textures.plain_stone);
            props.surfaces.apply(textures, &mut gate);
            built.push((ctx.create_mesh(&gate)?, Mat4::IDENTITY, Color::WHITE.into()));
        }
        let cobbles = Cobbles::new(ctx, map, grounds)?;
        // Between houses there is more pavement than grass.
        let ground_texture = if map.safe {
            &props.textures.cobble
        } else {
            &props.textures.grass
        };
        Ok(Self {
            map: map.key.clone(),
            look: Look::of(&map.key),
            land: layout.land.clone(),
            ground_color: ground::mean_color(ground_texture),
            props: props.clone(),
            ground: flat,
            ground_looks,
            ground_beyond,
            cobbles,
            built,
            baked,
            models: models.into_iter().collect(),
            crowns,
            forest,
            patches: patches(&plants),
            tufts,
            grass,
            chimney_tops,
            shore,
            rained_on,
            lanterns,
            shared: shared.clone(),
            particles: Cell::new(false),
            dark: Cell::new(0.0),
        })
    }

    /// The ambient light for something that is not part of the scenery.
    pub fn light_at(&self, place: Vec3) -> AmbientLight {
        let baked = self.baked.as_ref();
        // The probes count from the ground, not from height 0.
        let ground = self.land.height(Vec2::new(place.x, place.z));
        let place = place - Vec3::Y * ground;
        baked.map_or(AmbientLight::Scene, |b| b.probes.at(place))
    }

    pub fn land(&self) -> &Land {
        &self.land
    }

    /// Whether this map has baked light, in a word.
    pub fn baked_light(&self) -> &'static str {
        match self.baked {
            Ok(_) => "ok",
            Err(Problem::Missing) => "none",
            Err(Problem::Stale(_)) => "stale",
            Err(Problem::Broken(_)) => "broken",
        }
    }

    /// See [`Self::particles`](field@Self::particles).
    pub fn particles(&self) -> bool {
        self.particles.get()
    }

    /// See [`Self::dark`](field@Self::dark).
    pub fn dark(&self) -> f32 {
        self.dark.get()
    }

    /// What of the sea is heard at a place; `None` on a map without one.
    pub fn at_sea(&self, ears: Vec3, shown: &Shown) -> Option<AtSea> {
        let sea = self.shore.as_ref()?.heard(ears);
        Some(sea.in_weather(shown.numbers.sea))
    }

    pub fn weather_at(&self, ears: Vec3, shown: &Shown) -> Heard {
        self.rained_on.heard(shown, self.look.wind(), ears)
    }

    /// `subject` is what the camera looks at and must stay visible. `time`: that
    /// of the server in seconds, from which the sea follows.
    pub fn draw(&self, ctx: &mut Context, subject: Vec3, grass: GrassOptions, time: f64) {
        // Every frame: this way the login screen gets its own back as well.
        let scene = grass.scene;
        let shared = &self.shared;
        // Scripts stand still in time.
        let passed = grass.wind_time.map_or(ctx.frame_dt(), |_| 0.0);
        let moment = shared.clock.show(scene.time, scene.day_minutes, passed);
        let moment = moment
            .filter(|_| scene.calculated_sky(ctx))
            .map(|m| m.with_night_brightness(scene.night_brightness));
        self.look
            .apply(ctx, self.ground_color, &grass, moment.as_ref());
        scene.apply(ctx);
        let night = moment.map_or(0.0, |m| m.lamps());
        self.rained_on.show(ctx, &grass, night);
        // Under dark clouds lanterns are lit as well.
        let clouded = if scene.calculated_sky(ctx) {
            lamps_at(grass.weather.numbers.gloom)
        } else {
            0.0
        };
        let lamps = match moment.map(|m| m.lamps()) {
            Some(lit) => Some(lit.max(clouded)),
            None => (clouded > 0.0).then_some(-clouded),
        };
        ctx.set_light_time(grass.wind_time);
        self.dark.set(lamps.unwrap_or(0.0).abs());
        shared
            .lamps
            .show(ctx, &self.map, &self.lanterns, self.dark());
        self.particles.set(scene.particles);
        shared
            .chimneys
            .show(ctx, &self.map, &self.chimney_tops, scene.particles);
        ctx.set_grass_pushers([]);
        ctx.set_lightmap(self.baked.as_ref().ok().map(|b| &b.lightmap));
        let raised = ctx.effects().surface_detail == SurfaceDetail::Displacement;
        match &self.cobbles {
            Some(cobbles) if raised => cobbles.draw(ctx, &self.ground_looks),
            cobbles => {
                if let Some(cobbles) = cobbles {
                    cobbles.clear();
                }
                for (mesh, look) in self.ground.iter().zip(&self.ground_looks) {
                    ctx.draw(mesh, Mat4::IDENTITY, *look);
                }
            }
        }
        if let Some((mesh, look)) = &self.ground_beyond {
            ctx.draw(mesh, Mat4::IDENTITY, *look);
        }
        match &self.shore {
            Some(shore) => {
                let frozen = grass.wind_time.is_some();
                let time = grass.wind_time.unwrap_or(time);
                shore.draw(ctx, scene.water, time, frozen, lamps);
            }
            None => ctx.set_water(None),
        }
        for (mesh, transform, look) in &self.built {
            ctx.draw(mesh, *transform, *look);
        }
        for (prop, places) in &self.models {
            ctx.draw_instanced(self.props.mesh(*prop), places.iter().copied());
            if let Some(glass) = self.props.glass(*prop) {
                let look = lamps::glass_look(ctx, lamps);
                ctx.draw_instanced(&glass.mesh, places.iter().map(|(at, _)| (*at, look)));
            }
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
            crowns.map(|c| (c.transform, c.look)),
        );
        self.draw_forest(ctx, &sight, distance, scene.view);
        self.draw_plants(ctx, eye, &self.patches, scene.view);
        if !self.grass.draw(ctx, &grass) {
            self.draw_plants(ctx, eye, &self.tufts, scene.view);
        }
    }

    fn draw_forest(&self, ctx: &mut Context, sight: &Ray, distance: f32, view: ViewDistance) {
        // Without fog one sees to the end of the world.
        let farthest = if ctx.effects().fog {
            HORIZON * view.fog() + 8.0
        } else {
            f32::INFINITY
        };
        for kind in [Prop::Conifer, Prop::Broadleaf, Prop::Oak] {
            let trees = self.forest.iter().filter(|(tree, _)| {
                let at = tree.transform.w_axis.truncate();
                tree.prop == kind
                    && at.distance(sight.origin) < farthest
                    && !forest::covers(tree, sight, distance)
            });
            ctx.draw_instanced(
                self.props.mesh(kind),
                trees.map(|(tree, look)| (tree.transform, *look)),
            );
        }
    }

    fn draw_plants(&self, ctx: &mut Context, eye: Vec3, patches: &[Patch], view: ViewDistance) {
        let (from, to) = PLANTS_FADE;
        let (from, to) = (from * view.plants(), to * view.plants());
        // Half the diagonal of a patch.
        let near = |p: &&Patch| p.middle.distance(eye) < to + PATCH * 0.71;
        let near: Vec<&Patch> = patches.iter().filter(near).collect();
        for kind in [
            Prop::GrassTuft,
            Prop::GrassTall,
            Prop::FlowersRed,
            Prop::FlowersBlue,
            Prop::Bush,
        ] {
            let plants = near.iter().flat_map(|p| &p.plants);
            let plants = plants.filter(|(prop, ..)| *prop == kind);
            let visible = plants.filter_map(|(_, at, transform, look)| {
                let distance = at.distance(eye);
                let size = ((to - distance) / (to - from)).min(1.0);
                (size > 0.05 && distance > PLANTS_FROM)
                    .then(|| (*transform * Mat4::from_scale(Vec3::splat(size)), *look))
            });
            ctx.draw_instanced(self.props.mesh(kind), visible);
        }
    }
}

fn light_of(baked: &Baked, object: &Object) -> AmbientLight {
    // The probes count from the ground.
    let at = Vec3::new(object.at.x, object.lift, object.at.y);
    match object.role {
        _ if object.class() == Class::Lightmapped => baked.place(&object.id),
        // Trees take away the light from the probes that are in them.
        Role::Trunk => {
            let radius = OAK_ROOTS * object.scale + 0.5;
            baked.probes.beside(at + Vec3::Y, radius)
        }
        Role::Crown | Role::Forest => {
            let radius = forest::extent(object.prop).0 * object.scale + 0.5;
            baked.probes.beside(at + Vec3::Y * CROWN_LIGHT, radius)
        }
        _ => baked.probes.at(at + Vec3::Y * 0.5),
    }
}

/// One plant of a patch: where it stands, and how it is drawn.
type Plant = (Prop, Vec3, Mat4, Appearance);

fn patches(plants: &[(Object, Appearance)]) -> Vec<Patch> {
    let mut patches: HashMap<(i32, i32), Vec<_>> = HashMap::new();
    for (plant, look) in plants {
        let square = (plant.at / PATCH).floor();
        let square = (square.x as i32, square.y as i32);
        let at = plant.transform.w_axis.truncate();
        let entry = (plant.prop, at, plant.transform, *look);
        patches.entry(square).or_default().push(entry);
    }
    let patch = |((x, z), plants): ((i32, i32), Vec<Plant>)| {
        let sum: f32 = plants.iter().map(|(_, at, ..)| at.y).sum();
        let height = sum / plants.len().max(1) as f32;
        let middle = Vec2::new(x as f32 + 0.5, z as f32 + 0.5) * PATCH;
        Patch {
            middle: Vec3::new(middle.x, height, middle.y),
            plants,
        }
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
        let data = testing::lands();
        let map = &data.maps["meadow"];
        let textures = Textures::load(&testing::assets()).unwrap();
        // The bounds only matter for buildings.
        let plan = Plan::new(map, &textures, |_| (Vec3::ZERO, Vec3::ONE)).unwrap();
        let mut plants = plan.objects;
        plants.retain(|o| o.role == Role::Plant);
        plants.extend(plan.tufts);
        let look = Appearance::from(Color::WHITE);
        let plants: Vec<_> = plants.into_iter().map(|o| (o, look)).collect();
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
