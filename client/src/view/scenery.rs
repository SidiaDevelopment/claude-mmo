//! Everything of a map that does not move. Obstacles are drawn exactly as
//! large as their collision shape, so what you see is what blocks you; only
//! tree crowns and roofs, high above the characters, are wider.

use protocol::MapId;
use std::cell::Cell;
use std::collections::HashMap;
use std::rc::{Rc, Weak};
use std::sync::Arc;
use std::time::{Duration, Instant};

use engine::{
    Color, Context, Mat4, Mesh, ModelError, Quat, Ray, SurfaceDetail, Surroundings, Vec2, Vec3,
};
use gamedata::{GameData, MapDef};

use super::atmosphere::{Look, HORIZON};
use super::clock::Clock;
use super::coast::Coast;
use super::cobbles::Cobbles;
use super::grass::{Field, GrassOptions};
use super::ground::Floor;
use super::lamps::{self, Lamps, Lantern};
use super::land::Land;
use super::layout::Layout;
use super::plan::{Object, Plan, Role};
use super::props::{Prop, Props};
use super::rain_cover::Things;
use super::scene_options::ViewDistance;
use super::shore::ShoreScene;
use super::smoke::{Chimneys, Rising};
use super::town::{fresh_water, Design, Moment as TownMoment, Seat, TownScene};
use super::weather::Ground;
use super::{beyond, forest, ground, masonry, raycast, townsfolk};
use crate::ambience::heard::{Now, Sources};
use crate::assets::{load, Assets, Changed, Files, Gpu, Loading, Reader};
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
/// The light is worked out up to this far beyond the ground of a map, in metres:
/// as far as one sees shade under trees. And from how
/// deep below its lowest ground to how high above its highest.
const LIT_BEYOND: f32 = 30.0;
const LIT_HEIGHTS: (f32, f32) = (-2.5, 14.0);
/// As far out from the edge of the land as the pier reaches, and a little more.
const LIT_AT_SEA: f32 = 40.0;
/// A designed town is so large that the light around it has to be worked out in a
/// smaller space, or it would be coarse: only over the near ground, from below its lowest
/// to above its highest place, where only a spire is higher.
const LIT_DESIGNED_HEIGHTS: (f32, f32) = (-2.0, 15.0);

const NOON: f32 = 12.0;

struct Crown {
    transform: Mat4,
    look: Color,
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
    map: MapId,
    look: Look,
    /// How high its ground is.
    land: Land,
    /// Mean colour of the ground.
    ground_color: Color,
    props: Arc<Props>,
    /// What takes light away from other things and throws it onto them.
    surroundings: Surroundings,
    /// Flat.
    ground: Vec<Mesh>,
    /// Around both, for those who see far.
    ground_beyond: Option<Mesh>,
    /// What was designed by hand.
    town: Option<TownScene>,
    /// Takes the place of `ground` if stones are to stand out of it.
    cobbles: Option<Cobbles>,
    /// The wall around a town, ruins, and the objects of the map.
    built: Vec<(Mesh, Mat4)>,
    models: Vec<(Prop, Vec<(Mat4, Color)>)>,
    crowns: Vec<Crown>,
    forest: Vec<Object>,
    patches: Vec<Patch>,
    /// Drawn instead of the grass if there is to be none.
    tufts: Vec<Patch>,
    grass: Field,
    /// Where smoke and sparks rise.
    rising: Vec<(Rising, Vec3)>,
    /// The sea and what is at it.
    shore: Option<ShoreScene>,
    /// Where rain falls.
    rained_on: Ground,
    /// Where the light of lanterns comes from.
    lanterns: Vec<Lantern>,
    /// Whether there are to be particles, as of the last time it was drawn.
    particles: Cell<bool>,
    /// How dark it is, from 0 to 1; see [`Moment::lamps`](super::clock::Moment::lamps).
    dark: Cell<f32>,
    /// Of the day that is shown, 0 to 24. Without a sky that can get dark it is noon.
    hour: Cell<f32>,
    /// Where sounds come from.
    sources: Sources,
    /// What all of this was made of.
    files: Reader,
}

/// What goes on from one map to the next.
#[derive(Default)]
pub struct Shared {
    chimneys: Chimneys,
    clock: Clock,
    lamps: Lamps,
}

/// What a thread that loads comes back with: the props, if it had to load
/// them too, and the scenery.
type Built = (Arc<Props>, Scenery);

/// The sceneries of the maps that are in use. One is built on a thread of its
/// own when somebody asks for it, and is gone with its last user: whoever
/// comes back to a map waits again.
pub struct Sceneries {
    files: Arc<Files>,
    /// What all maps are built from; loaded with the first scenery.
    props: Option<Arc<Props>>,
    pub shared: Shared,
    /// By map, where townsfolk sit.
    sitting: HashMap<MapId, Vec<Vec2>>,
    known: HashMap<MapId, Weak<Scenery>>,
    /// The one that is being built, and since when. And whether it is built
    /// again, because its files have changed.
    loading: Option<(MapId, Loading<Built>, Instant, bool)>,
    /// The maps in use whose files have changed: they are built again.
    again: Vec<MapId>,
    /// The files of the props have changed: the next scenery reads them again.
    props_changed: bool,
}

impl Sceneries {
    pub fn new(assets: &Assets, data: &GameData) -> Self {
        let people = data.people.iter();
        Self {
            sitting: people
                .map(|people| (people.id, townsfolk::sitting(people)))
                .collect(),
            files: assets.files(),
            props: None,
            shared: Shared::default(),
            known: HashMap::new(),
            loading: None,
            again: Vec::new(),
            props_changed: false,
        }
    }

    /// The scenery of a map, if somebody uses it.
    pub fn ready(&self, map: MapId) -> Option<Rc<Scenery>> {
        self.known.get(&map).and_then(Weak::upgrade)
    }

    /// The map whose scenery is being built.
    pub fn loading(&self) -> Option<MapId> {
        self.loading.as_ref().map(|(map, ..)| *map)
    }

    /// Begins to build the scenery of a map, on another thread. Only one at a
    /// time: returns whether this one is being built now.
    pub fn begin(&mut self, map: &MapDef) -> bool {
        self.build(map, false)
    }

    /// Files have changed: the sceneries in use that were made of them are to
    /// be built again, see [`Self::begin_again`].
    pub fn reload(&mut self, changed: &Changed) {
        let props = self.props.as_ref();
        let props = props.is_some_and(|props| changed.touches(props.files()));
        self.props_changed |= props;
        for (map, scenery) in &self.known {
            let Some(scenery) = scenery.upgrade() else {
                continue;
            };
            if (props || changed.touches(&scenery.files)) && !self.again.contains(map) {
                self.again.push(*map);
            }
        }
    }

    /// Begins to build a scenery again whose files have changed, if there is
    /// one and no other is being built. Call it in every frame.
    pub fn begin_again(&mut self, data: &GameData) {
        if self.loading.is_some() {
            return;
        }
        while let Some(map) = self.again.pop() {
            // Nobody may use it any more.
            let Some(map) = data
                .maps
                .get(map)
                .filter(|map| self.ready(map.id).is_some())
            else {
                continue;
            };
            self.build(map, true);
            return;
        }
    }

    /// Whether the scenery that is being built takes the place of one that is
    /// in use. If it cannot be built, the old one stays.
    pub fn building_again(&self) -> bool {
        self.loading.as_ref().is_some_and(|(.., again)| *again)
    }

    /// Whether nothing is built, and nothing waits to be built again.
    pub fn idle(&self) -> bool {
        self.loading.is_none() && self.again.is_empty()
    }

    fn build(&mut self, map: &MapDef, again: bool) -> bool {
        if let Some(loading) = self.loading() {
            return loading == map.id;
        }
        // If this fails, the props stay as they are until the next change.
        let props = self.props.clone();
        let props = props.filter(|_| !std::mem::take(&mut self.props_changed));
        let files = self.files.clone();
        let sitting = self.sitting.get(&map.id).cloned().unwrap_or_default();
        let whole = map.clone();
        let loading = load(move |gpu| {
            let props = match props {
                Some(props) => props,
                None => {
                    let mut laps = crate::laps::Laps::of("scenery");
                    let props = Props::load(gpu, Reader::new(&files))?;
                    laps.done("props");
                    Arc::new(props)
                }
            };
            let scenery = Scenery::new(gpu, &props, Reader::new(&files), &whole, &sitting)?;
            Ok((props, scenery))
        });
        self.loading = Some((map.id, loading, Instant::now(), again));
        true
    }

    /// Does for the thread that builds what only this one can: call it in
    /// every frame. `budget`: for how long at most; `None` waits until the
    /// scenery is built. Returns the scenery once, when it is: whoever wants it
    /// has to keep it.
    pub fn serve(
        &mut self,
        ctx: &Context,
        budget: Option<Duration>,
    ) -> Option<anyhow::Result<(MapId, Rc<Scenery>)>> {
        let (map, loading, start, _) = self.loading.as_ref()?;
        let (map, start) = (*map, *start);
        let built = loading.serve(ctx, budget)?;
        self.loading = None;
        Some(built.map(|(props, scenery)| {
            tracing::info!(?map, took = ?start.elapsed(), "built the scenery");
            self.props = Some(props);
            let scenery = Rc::new(scenery);
            self.known.retain(|_, scenery| scenery.strong_count() > 0);
            self.known.insert(map, Rc::downgrade(&scenery));
            (map, scenery)
        }))
    }
}

impl Scenery {
    fn new(
        gpu: &Gpu,
        props: &Arc<Props>,
        files: Reader,
        map: &MapDef,
        sitting: &[Vec2],
    ) -> Result<Self, ModelError> {
        let mut laps = crate::laps::Laps::of("scenery");
        let whole = map;
        let map = &*Coast::land(map);
        let shore = Coast::of(&map.key).map(|coast| ShoreScene::new(gpu, &files, coast));
        let shore = shore.transpose();
        let mut shore = shore.map_err(|e| ModelError::InvalidMesh(format!("the shore: {e:#}")))?;
        laps.done("shore");
        let design = Design::of(map, &files);
        let design = design.map_err(|e| ModelError::InvalidMesh(format!("{e:#}")))?;
        let town = design.as_deref();
        let town = town
            .map(|d| TownScene::new(gpu, &files, d, sitting))
            .transpose()?;
        laps.done("town");
        if let (Some(design), Some(shore)) = (&design, &mut shore) {
            let (water, flat) = fresh_water(design)?;
            shore.add_fresh_water(water, gpu.create_mesh(&flat)?);
        }
        let forges = town.iter().flat_map(TownScene::rising);
        let forges = forges.filter(|(rising, _)| *rising == Rising::Sparks);
        let forges = forges.map(|(_, at)| at).collect();
        let sources = design.clone().map(|design| Sources::new(design, forges));
        let layout = Arc::new(Layout::of(map, design));
        let plan = Plan::new(map, &layout, &props.textures, |prop| props.bounds(prop))?;
        laps.done("plan");
        let things = plan.objects.iter().map(|o| (o.prop, o.transform));
        let things = Things::new(
            whole,
            layout.clone(),
            &props.shelters,
            things,
            town.iter().flat_map(TownScene::shelters),
            &files,
        );
        let rained_on = Ground::new(things, shore.is_some());
        let corners = plan
            .floors
            .first()
            .map(|floor| lit_space(floor, &layout, &layout.land));
        laps.done("rained on");
        let grass = Field::new(gpu, &props.grass, map, &layout, &plan.floors, &plan.objects)?;
        laps.done("grass");
        let look = |object: &Object| Color::WHITE.scaled(object.light);
        let tufts = patches(&plan.tufts);
        let mut models: HashMap<Prop, Vec<(Mat4, Color)>> = HashMap::new();
        let mut crowns = Vec::new();
        let mut rising = town.as_ref().map_or_else(Vec::new, TownScene::rising);
        let mut lanterns = town.as_ref().map_or_else(Vec::new, TownScene::lanterns);
        let (mut forest, mut plants) = (Vec::new(), Vec::new());
        for object in plan.objects {
            let look = look(&object);
            match object.role {
                Role::Crown => crowns.push(Crown {
                    transform: object.transform,
                    look,
                    base: object.transform.w_axis.truncate()
                        + Vec3::Y * (OAK_BRANCHES * object.scale),
                    radius: OAK_CROWN.0 * object.scale,
                    height: (OAK_CROWN.1 - OAK_BRANCHES) * object.scale,
                }),
                Role::Forest => forest.push(object),
                Role::Plant => plants.push(object),
                Role::Building | Role::Trunk | Role::Dressing | Role::Beyond => {
                    let top = props.chimney(object.prop);
                    let top = top.map(|top| object.transform.transform_point3(top));
                    rising.extend(top.map(|top| (Rising::Smoke, top)));
                    let glass = props.glass(object.prop);
                    lanterns.extend(glass.map(|g| g.lantern(&object.transform)));
                    let places = models.entry(object.prop).or_default();
                    places.push((object.transform, look));
                }
            }
        }
        forest.extend(beyond::trees(map, &layout));
        let ground_beyond = match plan.floors.last() {
            Some(floor) => {
                let mut mesh = beyond::ground(&props.textures, map, &layout, floor);
                props.surfaces.apply(&props.textures, &mut mesh);
                Some(gpu.create_mesh(&mesh)?)
            }
            None => None,
        };
        let (mut flat, mut built, mut grounds) = (Vec::new(), Vec::new(), Vec::new());
        let mut floors = plan.floors.into_iter();
        for mut thing in plan.built {
            props.surfaces.apply(&props.textures, &mut thing.mesh);
            let floor = floors.next();
            if floor.is_some() {
                let vertices = thing.mesh.vertices.iter_mut();
                let level = vertices.filter(|v| v.tangent == [0.0; 4]);
                level.for_each(|v| v.tangent = ground::TANGENT);
            }
            if let Some(floor) = floor {
                for piece in ground::pieces(&thing.mesh) {
                    flat.push(gpu.create_mesh(&piece)?);
                }
                grounds.push((thing.mesh, floor));
            } else {
                let mesh = gpu.create_mesh(&thing.mesh)?;
                built.push((mesh, Mat4::from_translation(thing.at)));
            }
        }
        for object in &whole.object {
            let Some(model) = &object.model else {
                continue;
            };
            let mesh = files.shape(model)?;
            let [x, z] = object.position;
            let at = Vec3::new(x, layout.land.height(Vec2::new(x, z)), z);
            let turned = Quat::from_rotation_y(object.yaw_degrees.to_radians());
            let place = Mat4::from_rotation_translation(turned, at);
            built.push((gpu.create_mesh(&mesh)?, place));
        }
        if let Some(shore) = &shore {
            lanterns.extend(shore.lanterns());
        }
        // A designed town has no wall towards the sea.
        if let Some(coast) = layout.coast.filter(|_| layout.design.is_none()) {
            let gate = masonry::gate(coast.edge, coast.opening);
            let textures = &props.textures;
            let mut gate = gate.textured(&textures.stone, &textures.plain_stone);
            props.surfaces.apply(textures, &mut gate);
            built.push((gpu.create_mesh(&gate)?, Mat4::IDENTITY));
        }
        laps.done("ground, built");
        let mut around: Vec<(Mesh, Mat4, Color)> = Vec::new();
        let ground = flat.iter().chain(&ground_beyond);
        around.extend(ground.map(|mesh| (mesh.clone(), Mat4::IDENTITY, Color::WHITE)));
        let walls = built.iter().cloned();
        around.extend(walls.map(|(mesh, at)| (mesh, at, Color::WHITE)));
        around.extend(shore.iter().flat_map(ShoreScene::things));
        around.extend(town.iter().flat_map(TownScene::things));
        for (prop, places) in &models {
            let mesh = props.mesh(*prop);
            around.extend(places.iter().map(|(at, look)| (mesh.clone(), *at, *look)));
        }
        let crown = props.mesh(Prop::OakCrown);
        around.extend(crowns.iter().map(|c| (crown.clone(), c.transform, c.look)));
        // Flowers are as thin as grass.
        let bushes = plants.iter().filter(|plant| plant.prop == Prop::Bush);
        let green = forest.iter().chain(bushes);
        around.extend(green.map(|o| (props.mesh(o.prop).clone(), o.transform, look(o))));
        let (low, high) = corners.unwrap_or((Vec3::ZERO, Vec3::ONE));
        let surroundings = Surroundings::new(low, high, around);
        laps.done("surroundings");
        let cobbles = Cobbles::new(gpu, layout.clone(), grounds)?;
        laps.done("cobbles");
        // Between houses there is more pavement than grass.
        let ground_texture = if map.safe {
            &props.textures.cobble
        } else {
            &props.textures.grass
        };
        Ok(Self {
            map: map.id,
            look: Look::of(&map.key),
            land: layout.land.clone(),
            ground_color: ground::mean_color(ground_texture),
            props: props.clone(),
            ground: flat,
            town,
            ground_beyond,
            cobbles,
            built,
            surroundings,
            models: models.into_iter().collect(),
            crowns,
            forest,
            patches: patches(&plants),
            tufts,
            grass,
            rising,
            shore,
            rained_on,
            lanterns,
            particles: Cell::new(false),
            dark: Cell::new(0.0),
            hour: Cell::new(NOON),
            sources: sources.unwrap_or_default(),
            files,
        })
    }

    pub fn land(&self) -> &Land {
        &self.land
    }

    /// The seats of the townsfolk.
    pub fn seats(&self) -> &[Seat] {
        self.town.as_ref().map_or(&[], |town| &town.seats)
    }

    /// Where things stand that are in the way of feet, but not of eyes.
    pub fn open(&self) -> &[Vec2] {
        self.town.as_ref().map_or(&[], |town| &town.open)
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
    pub fn draw(
        &self,
        ctx: &mut Context,
        shared: &Shared,
        subject: Vec3,
        grass: GrassOptions,
        time: f64,
    ) {
        // Every frame: this way the login screen gets its own back as well.
        let scene = grass.scene;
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
            None => ctx.set_water(None),
        }
        for (mesh, transform) in &self.built {
            ctx.draw(mesh, *transform, Color::WHITE);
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
        if let Some(town) = &self.town {
            let now = TownMoment {
                sight,
                distance,
                farther: scene.view.plants(),
                lit: lamps,
                wind: self.look.wind().max(grass.weather.numbers.wind),
                passed,
            };
            town.draw(ctx, &now);
        }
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

/// The corners of the space in which the light is worked out.
fn lit_space(ground: &Floor, layout: &Layout, land: &Land) -> (Vec3, Vec3) {
    let (low, high) = (ground.corner, ground.corner + ground.size);
    if let (Some(_), Some(coast)) = (&layout.design, layout.coast) {
        let (lowest, highest) = land.extent();
        let (bottom, top) = LIT_DESIGNED_HEIGHTS;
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
        let textures = Textures::load(&testing::reader()).unwrap();
        // The bounds only matter for buildings.
        let plan = Plan::new(map, &testing::layout(map), &textures, |_| {
            (Vec3::ZERO, Vec3::ONE)
        })
        .unwrap();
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
