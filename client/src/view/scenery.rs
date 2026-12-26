//! Everything of a map that does not move: its things, and what follows from rules around
//! them.

use protocol::MapId;
use std::cell::Cell;
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::Arc;

use engine::{
    load_gltf_sharing, Color, Context, InlandWater, Mat4, Mesh, ModelError, Quat, Ray,
    SurfaceDetail, Surroundings, Vec2, Vec3, Water, WaterQuality,
};
use gamedata::{GameData, MapDef};

use super::atmosphere::{Look, HORIZON};
use super::clock::Clock;
use super::coast::Coast;
use super::cobbles::Cobbles;
use super::fresh_water::fresh_water;
use super::grass::{Field, GrassOptions};
use super::ground::Floor;
use super::lamps::{Lamps, Lantern};
use super::land::Land;
use super::layout::Layout;
use super::plan::{Object, Plan, Role};
use super::props::{Prop, Props};
use super::rain_cover::Things;
use super::scene_options::ViewDistance;
use super::shore::ShoreScene;
use super::smoke::{Chimneys, Rising};
use super::things::{Moment as ThingsMoment, Seat, ThingScene};
use super::weather::Ground;
use super::{beyond, forest, ground, townsfolk};
use crate::ambience::heard::{Now, Sources};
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
/// The light is worked out up to this far beyond the ground of a map, in metres:
/// as far as one sees shade under trees. And from how
/// deep below its lowest ground to how high above its highest.
const LIT_BEYOND: f32 = 30.0;
const LIT_HEIGHTS: (f32, f32) = (-2.5, 14.0);
/// As far out from the edge of the land as the pier reaches, and a little more.
const LIT_AT_SEA: f32 = 40.0;
/// A town at the sea is so large that the light around it has to be worked out in a
/// smaller space, or it would be coarse: only over the near ground, from below its lowest
/// to above its highest place, where only a spire is higher.
const LIT_TOWN_HEIGHTS: (f32, f32) = (-2.0, 15.0);

const NOON: f32 = 12.0;

/// Plants on a square of the ground.
struct Patch {
    middle: Vec3,
    plants: Vec<Plant>,
}

pub struct Scenery {
    /// The key of its map.
    map: MapId,
    look: Look,
    /// How high its ground is.
    land: Land,
    /// Mean colour of the ground.
    ground_color: Color,
    props: Rc<Props>,
    /// What takes light away from other things and throws it onto them.
    surroundings: Surroundings,
    /// Flat.
    ground: Vec<Mesh>,
    /// Around both, for those who see far.
    ground_beyond: Option<Mesh>,
    things: ThingScene,
    /// Takes the place of `ground` if stones are to stand out of it.
    cobbles: Option<Cobbles>,
    /// The objects that stories use, and the portals.
    objects: Vec<(Mesh, Mat4)>,
    /// Fences and rocks.
    around: Vec<(Prop, Vec<(Mat4, Color)>)>,
    forest: Vec<Object>,
    patches: Vec<Patch>,
    /// Drawn instead of the grass if there is to be none.
    tufts: Vec<Patch>,
    grass: Field,
    /// Where smoke and sparks rise.
    rising: Vec<(Rising, Vec3)>,
    /// The sea and what is at it.
    shore: Option<ShoreScene>,
    /// Streams and ponds of a map without a sea, and what is seen of them without water.
    inland: Option<(Water, Mesh)>,
    /// Where rain falls.
    rained_on: Ground,
    /// Where the light of lanterns comes from.
    lanterns: Vec<Lantern>,
    shared: Rc<Shared>,
    /// Whether there are to be particles, as of the last time it was drawn.
    particles: Cell<bool>,
    /// How dark it is, from 0 to 1; see [`Moment::lamps`](super::clock::Moment::lamps).
    dark: Cell<f32>,
    /// Of the day that is shown, 0 to 24. Without a sky that can get dark it is noon.
    hour: Cell<f32>,
    /// Where sounds come from.
    sources: Sources,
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
    /// By map, where townsfolk sit.
    sitting: HashMap<MapId, Vec<Vec2>>,
    known: HashMap<MapId, Rc<Scenery>>,
}

impl Sceneries {
    pub fn new(props: Props, data: &GameData) -> Self {
        let people = data.people.iter();
        Self {
            sitting: people
                .map(|people| (people.id, townsfolk::sitting(people)))
                .collect(),
            props: Rc::new(props),
            shared: Rc::default(),
            known: HashMap::new(),
        }
    }

    pub fn get(&mut self, ctx: &Context, map: &MapDef) -> Result<Rc<Scenery>, ModelError> {
        if let Some(scenery) = self.known.get(&map.id) {
            return Ok(scenery.clone());
        }
        let start = std::time::Instant::now();
        let scenery = Rc::new(Scenery::new(
            ctx,
            &self.props,
            &self.shared,
            map,
            self.sitting.get(&map.id).map_or(&[], Vec::as_slice),
        )?);
        tracing::info!(map = map.key, took = ?start.elapsed(), "built the scenery");
        self.known.insert(map.id, scenery.clone());
        Ok(scenery)
    }
}

impl Scenery {
    fn new(
        ctx: &Context,
        props: &Rc<Props>,
        shared: &Rc<Shared>,
        map: &MapDef,
        sitting: &[Vec2],
    ) -> Result<Self, ModelError> {
        let whole = map;
        let map = &*Coast::land(map);
        let things = &whole.scene.things;
        let shore = Coast::of(map).map(|coast| ShoreScene::new(ctx, props, &coast, things));
        let shore = shore.transpose();
        let mut shore = shore.map_err(|e| ModelError::InvalidMesh(format!("the shore: {e:#}")))?;
        let mut inland = None;
        if let Some((water, flat)) = fresh_water(&whole.scene.waters)? {
            let flat = ctx.create_mesh(&flat)?;
            match &mut shore {
                Some(shore) => shore.add_fresh_water(water, flat),
                None => inland = Some((without_sea(water), flat)),
            }
        }
        let layout = Rc::new(Layout::of(map));
        let drawn = things.iter();
        let drawn = drawn.filter(|thing| !shore.as_ref().is_some_and(|shore| shore.draws(thing)));
        let drawn: Vec<_> = drawn.collect();
        let things = ThingScene::new(ctx, props, &drawn, &layout.land, sitting)?;
        let rising = things.rising();
        let forges = rising
            .iter()
            .filter(|(rising, _)| *rising == Rising::Sparks);
        let forges = forges.map(|(_, at)| *at).collect();
        let sources = Sources::new(whole, forges);
        let plan = Plan::new(map, &layout, &props.textures);
        let pier = shore.iter().filter_map(ShoreScene::roof);
        let roofs = Things::new(whole, layout.clone(), things.shelters().chain(pier));
        let rained_on = Ground::new(roofs, shore.is_some());
        let floor = plan.floors.first();
        let corners = floor.map(|floor| lit_space(floor, &layout, &layout.land));
        let grass = Field::new(ctx, &props.grass, map, &layout, &plan.floors, &plan.objects)?;
        let look = |object: &Object| Color::WHITE.scaled(object.light);
        let tufts = patches(&plan.tufts);
        let mut around: HashMap<Prop, Vec<(Mat4, Color)>> = HashMap::new();
        let mut lanterns = things.lanterns();
        let (mut forest, mut plants) = (Vec::new(), Vec::new());
        for object in plan.objects {
            match object.role {
                Role::Forest => forest.push(object),
                Role::Plant => plants.push(object),
                Role::Fence | Role::Beyond => {
                    let places = around.entry(object.prop).or_default();
                    places.push((object.transform, look(&object)));
                }
            }
        }
        forest.extend(beyond::trees(map, &layout));
        let ground_beyond = match plan.floors.last() {
            Some(floor) => {
                let mut mesh = beyond::ground(&props.textures, map, &layout, floor);
                props.surfaces.apply(&props.textures, &mut mesh);
                Some(ctx.create_mesh(&mesh)?)
            }
            None => None,
        };
        let (mut flat, mut objects, mut grounds) = (Vec::new(), Vec::new(), Vec::new());
        for (mut mesh, floor) in plan.grounds.into_iter().zip(plan.floors) {
            props.surfaces.apply(&props.textures, &mut mesh);
            let vertices = mesh.vertices.iter_mut();
            let level = vertices.filter(|v| v.tangent == [0.0; 4]);
            level.for_each(|v| v.tangent = ground::TANGENT);
            for piece in ground::pieces(&mesh) {
                flat.push(ctx.create_mesh(&piece)?);
            }
            grounds.push((mesh, floor));
        }
        for object in &whole.object {
            let Some(model) = &object.model else {
                continue;
            };
            let mesh = load_gltf_sharing(props.assets.join(model), &props.pictures)?;
            let [x, z] = object.position;
            let at = Vec3::new(x, layout.land.height(Vec2::new(x, z)), z);
            let turned = Quat::from_rotation_y(object.yaw_degrees.to_radians());
            let place = Mat4::from_rotation_translation(turned, at);
            objects.push((ctx.create_mesh(&mesh)?, place));
        }
        if let Some(shore) = &shore {
            lanterns.extend(shore.lanterns());
        }
        let mut casting: Vec<(Mesh, Mat4, Color)> = Vec::new();
        let ground = flat.iter().chain(&ground_beyond);
        casting.extend(ground.map(|mesh| (mesh.clone(), Mat4::IDENTITY, Color::WHITE)));
        let standing = objects.iter().cloned();
        casting.extend(standing.map(|(mesh, at)| (mesh, at, Color::WHITE)));
        casting.extend(shore.iter().flat_map(ShoreScene::things));
        casting.extend(things.things());
        for (prop, places) in &around {
            let mesh = props.mesh(*prop);
            casting.extend(places.iter().map(|(at, look)| (mesh.clone(), *at, *look)));
        }
        // Flowers are as thin as grass.
        let bushes = plants.iter().filter(|plant| plant.prop == Prop::Bush);
        let green = forest.iter().chain(bushes);
        casting.extend(green.map(|o| (props.mesh(o.prop).clone(), o.transform, look(o))));
        let (low, high) = corners.unwrap_or((Vec3::ZERO, Vec3::ONE));
        let surroundings = Surroundings::new(low, high, casting);
        let cobbles = Cobbles::new(ctx, layout.clone(), grounds)?;
        // Between houses there is more pavement than grass.
        let ground_texture = if map.safe {
            &props.textures.cobble
        } else {
            &props.textures.grass
        };
        Ok(Self {
            map: map.id,
            look: Look::of(&map.scene.look),
            land: layout.land.clone(),
            ground_color: ground::mean_color(ground_texture),
            props: props.clone(),
            ground: flat,
            things,
            ground_beyond,
            cobbles,
            surroundings,
            objects,
            around: around.into_iter().collect(),
            forest,
            patches: patches(&plants),
            tufts,
            grass,
            rising,
            shore,
            inland,
            rained_on,
            lanterns,
            shared: shared.clone(),
            particles: Cell::new(false),
            dark: Cell::new(0.0),
            hour: Cell::new(NOON),
            sources,
        })
    }

    pub fn land(&self) -> &Land {
        &self.land
    }

    /// The seats of the townsfolk.
    pub fn seats(&self) -> &[Seat] {
        &self.things.seats
    }

    /// Where things stand that are in the way of feet, but not of eyes.
    pub fn open(&self) -> &[Vec2] {
        &self.things.open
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

    /// The hour and the weather that are shown, for the sounds of [`Self::sources`].
    pub fn now(&self, shown: &Shown, sea: Option<&AtSea>) -> Now {
        Now {
            hour: self.hour.get(),
            rain: shown.numbers.rain,
            wind: shown.numbers.wind,
            sea: sea.map_or(0.0, |sea| sea.heard.sea),
        }
    }

    pub fn sources(&self) -> &Sources {
        &self.sources
    }

    /// `subject` is what the camera looks at and must stay visible. `time`: that
    /// of the server in seconds, from which the sea follows.
    pub fn draw(&self, ctx: &mut Context, subject: Vec3, grass: GrassOptions, time: f64) {
        // Every frame: this way the login screen gets its own back as well.
        let scene = grass.scene;
        let shared = &self.shared;
        // Scripts stand still in time.
        let passed = grass.wind_time.map_or(ctx.frame_dt(), |_| 0.0);
        let moment = shared
            .clock
            .show(scene.time, scene.day_minutes, passed, grass.world_time);
        let moment = moment
            .filter(|_| scene.calculated_sky(ctx))
            .map(|m| m.with_night_brightness(scene.night_brightness));
        self.hour.set(moment.map_or(NOON, |_| shared.clock.hour()));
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
        let daylight = moment.map_or(1.0, |m| m.daylight());
        let light = (self.dark(), daylight);
        shared.lamps.show(ctx, self.map, &self.lanterns, light);
        self.particles.set(scene.particles);
        shared
            .chimneys
            .show(ctx, self.map, &self.rising, scene.particles);
        ctx.set_grass_pushers([]);
        ctx.set_surroundings(Some(&self.surroundings));
        let raised = ctx.effects().surface_detail == SurfaceDetail::Displacement;
        match &self.cobbles {
            Some(cobbles) if raised => cobbles.draw(ctx),
            cobbles => {
                if let Some(cobbles) = cobbles {
                    cobbles.clear();
                }
                for mesh in &self.ground {
                    ctx.draw(mesh, Mat4::IDENTITY, Color::WHITE);
                }
            }
        }
        if let Some(mesh) = &self.ground_beyond {
            ctx.draw(mesh, Mat4::IDENTITY, Color::WHITE);
        }
        match &self.shore {
            Some(shore) => {
                let frozen = grass.wind_time.is_some();
                let time = grass.wind_time.unwrap_or(time);
                shore.draw(ctx, scene.water, time, frozen, lamps);
            }
            None => {
                let wet = scene.water != WaterQuality::Off;
                let inland = self.inland.as_ref();
                ctx.set_water(inland.filter(|_| wet).map(|(water, _)| Water {
                    quality: scene.water,
                    time: Some(grass.wind_time.unwrap_or(time)),
                    ..water.clone()
                }));
                if let Some((_, flat)) = inland.filter(|_| !wet) {
                    ctx.draw(flat, Mat4::IDENTITY, Color::WHITE);
                }
            }
        }
        for (mesh, transform) in &self.objects {
            ctx.draw(mesh, *transform, Color::WHITE);
        }
        for (prop, places) in &self.around {
            ctx.draw_instanced(self.props.mesh(*prop), places.iter().copied());
        }
        let eye = ctx.camera().position;
        let to_subject = subject + Vec3::Y - eye;
        let distance = to_subject.length();
        let sight = Ray {
            origin: eye,
            direction: to_subject.normalize_or(Vec3::Y),
        };
        let now = ThingsMoment {
            sight,
            distance,
            farther: scene.view.plants(),
            lit: lamps,
            wind: self.look.wind().max(grass.weather.numbers.wind),
            passed,
        };
        self.things.draw(ctx, &now);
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
            let trees = self.forest.iter().filter(|tree| {
                let at = tree.transform.w_axis.truncate();
                tree.prop == kind
                    && at.distance(sight.origin) < farthest
                    && !forest::covers(tree, sight, distance)
            });
            ctx.draw_instanced(
                self.props.mesh(kind),
                trees.map(|tree| (tree.transform, Color::WHITE.scaled(tree.light))),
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

/// Water of streams and ponds on a map that does not lie at the sea.
fn without_sea(inland: InlandWater) -> Water {
    /// So far below the ground nobody sees the sea that the engine always draws.
    const DEEP: f32 = -500.0;
    Water {
        level: DEEP,
        inland: Some(Arc::new(inland)),
        ..Water::default()
    }
}

/// The corners of the space in which the light is worked out.
fn lit_space(ground: &Floor, layout: &Layout, land: &Land) -> (Vec3, Vec3) {
    let (low, high) = (ground.corner, ground.corner + ground.size);
    if let (Some(_), Some(coast)) = (&layout.painted, layout.coast) {
        let (lowest, highest) = land.extent();
        let (bottom, top) = LIT_TOWN_HEIGHTS;
        return (
            Vec3::new(low.x, lowest + bottom, low.y),
            Vec3::new(high.x, highest + top, coast.edge + LIT_AT_SEA),
        );
    }
    let mut south = high.y + LIT_BEYOND;
    if let Some(coast) = layout.coast {
        south = south.max(coast.edge + LIT_AT_SEA);
    }
    let (lowest, highest) = land.extent();
    let (bottom, top) = (lowest + LIT_HEIGHTS.0, highest + LIT_HEIGHTS.1);
    (
        Vec3::new(low.x - LIT_BEYOND, bottom, low.y - LIT_BEYOND),
        Vec3::new(high.x + LIT_BEYOND, top, south),
    )
}

/// One plant of a patch: where it stands, and how it is drawn.
type Plant = (Prop, Vec3, Mat4, Color);

fn patches(plants: &[Object]) -> Vec<Patch> {
    let mut patches: HashMap<(i32, i32), Vec<_>> = HashMap::new();
    for plant in plants {
        let square = (plant.at / PATCH).floor();
        let square = (square.x as i32, square.y as i32);
        let at = plant.transform.w_axis.truncate();
        let look = Color::WHITE.scaled(plant.light);
        let entry = (plant.prop, at, plant.transform, look);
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
        let plan = Plan::new(map, &Layout::of(map), &textures);
        let mut plants = plan.objects;
        plants.retain(|o| o.role == Role::Plant);
        plants.extend(plan.tufts);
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
