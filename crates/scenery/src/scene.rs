//! Everything of a map that does not move: its things, and what follows from rules around
//! them.

use ids::MapId;
use std::cell::Cell;
use std::collections::{BTreeMap, HashMap};
use std::rc::Rc;
use std::sync::Arc;

use engine::{
    load_gltf_sharing, Color, Context, InlandWater, Mat4, Mesh, MeshData, ModelError, Quat, Ray,
    SurfaceDetail, Surroundings, Vec2, Vec3, Water, WaterQuality,
};
use gamedata::map::place::Placed;
use gamedata::MapDef;

use super::atmosphere::{Look, HORIZON};
use super::clock::Clock;
use super::coast::Coast;
use super::cobbles::Cobbles;
use super::fresh_water::fresh_water;
use super::grass::{Field, GrassOptions};
use super::ground::{Block, Floor};
use super::lamps::{Lamps, Lantern};
use super::land::Land;
use super::layout::Layout;
use super::plan::{Object, Plan, Role};
use super::props::{Prop, Props};
use super::rain_cover::Things;
use super::scene_options::ViewDistance;
use super::shore::{Seaside, ShoreScene};
use super::skies::Ground;
use super::smoke::{Chimneys, Rising};
use super::things::{Moment as ThingsMoment, Seat, ThingScene};
use super::{beyond, forest, ground};
use crate::weather::lamps_at;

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

/// Something that takes light away.
type Cast = (Mesh, Mat4, Color);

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
    /// The part of that which belongs to the ground, and the corners of the space.
    casting: (Vec<Cast>, Vec3, Vec3),
    layout: Rc<Layout>,
    /// Flat. By the number of the ground and the place of the piece in it.
    ground: BTreeMap<(usize, Block), Mesh>,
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
    /// The ground around the playable area, and around that.
    floors: Vec<Floor>,
    /// What stands and grows by rules is still that of another ground.
    undressed: bool,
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
}

/// What goes on from one map to the next.
#[derive(Default)]
struct Shared {
    chimneys: Chimneys,
    clock: Clock,
    lamps: Lamps,
}

/// Whose eyes a map is drawn for.
#[derive(Debug, Clone, Copy)]
pub struct Eyes {
    /// What must stay visible: trees in front of it are left out.
    pub subject: Option<Vec3>,
    /// 1: one sees as far as on foot. For an eye that is far away, small things and the end
    /// of the fog are so many times farther out.
    pub reach: f32,
}

/// Where the ground of a map was changed: the corners of areas on it.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Touched {
    /// How high it is.
    pub heights: Option<(Vec2, Vec2)>,
    /// Cobbles and earth.
    pub cover: Option<(Vec2, Vec2)>,
    /// Where grass grows, or what stands in it.
    pub grass: Vec<(Vec2, Vec2)>,
}

/// What stands and grows on the ground by rules.
struct Dress {
    around: Vec<(Prop, Vec<(Mat4, Color)>)>,
    forest: Vec<Object>,
    patches: Vec<Patch>,
    tufts: Vec<Patch>,
}

impl Dress {
    fn new(map: &MapDef, layout: &Layout, objects: Vec<Object>, tufts: &[Object]) -> Self {
        let mut around: HashMap<Prop, Vec<(Mat4, Color)>> = HashMap::new();
        let (mut forest, mut plants) = (Vec::new(), Vec::new());
        for object in objects {
            match object.role {
                Role::Forest => forest.push(object),
                Role::Plant => plants.push(object),
                Role::Fence | Role::Beyond => {
                    let places = around.entry(object.prop).or_default();
                    places.push((object.transform, light_of(&object)));
                }
            }
        }
        forest.extend(beyond::trees(map, layout));
        Self {
            around: around.into_iter().collect(),
            forest,
            patches: patches(&plants),
            tufts: patches(tufts),
        }
    }
}

fn light_of(object: &Object) -> Color {
    Color::WHITE.scaled(object.light)
}

/// Gives a ground what it looks like from close by.
fn finish(props: &Props, mesh: &mut MeshData) {
    props.surfaces.apply(&props.textures, mesh);
    let level = mesh.vertices.iter_mut().filter(|v| v.tangent == [0.0; 4]);
    level.for_each(|v| v.tangent = ground::TANGENT);
}

/// What it takes to make a scenery, for whoever makes them singly and changes them.
pub struct Workshop {
    props: Rc<Props>,
    shared: Rc<Shared>,
}

impl Workshop {
    pub fn new(props: Props) -> Self {
        Self {
            props: Rc::new(props),
            shared: Rc::default(),
        }
    }

    pub fn props(&self) -> &Props {
        &self.props
    }

    pub fn build(&self, ctx: &Context, map: &MapDef) -> Result<Scenery, ModelError> {
        Scenery::new(ctx, &self.props, &self.shared, map, &[])
    }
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
    /// `sitting`: where townsfolk sit, by map.
    pub fn new(props: Props, sitting: HashMap<MapId, Vec<Vec2>>) -> Self {
        Self {
            sitting,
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
        let mut shore = new_shore(ctx, props, whole)?;
        let mut inland = None;
        if let Some((water, flat)) = fresh_water(&whole.scene.waters)? {
            let flat = ctx.create_mesh(&flat)?;
            match &mut shore {
                Some(shore) => shore.add_fresh_water(water, flat),
                None => inland = Some((without_sea(water), flat)),
            }
        }
        let layout = Rc::new(Layout::of(map));
        let things = stand(ctx, props, whole, shore.as_ref(), &layout.land, sitting)?;
        let plan = Plan::new(map, &layout, &props.textures);
        let floor = plan.floors.first();
        let corners = floor.map(|floor| lit_space(floor, &layout, &layout.land));
        let grass = Field::new(ctx, &props.grass, map, &layout, &plan.floors, &plan.objects)?;
        let dress = Dress::new(map, &layout, plan.objects, &plan.tufts);
        let ground_beyond = beyond_ground(ctx, props, map, &layout, plan.floors.last())?;
        let floors = plan.floors.clone();
        let (mut flat, mut grounds) = (BTreeMap::new(), Vec::new());
        for (i, (mut mesh, floor)) in plan.grounds.into_iter().zip(plan.floors).enumerate() {
            finish(props, &mut mesh);
            for (at, piece) in ground::pieces(&mesh) {
                flat.insert((i, at), ctx.create_mesh(&piece)?);
            }
            grounds.push((mesh, floor));
        }
        let (low, high) = corners.unwrap_or((Vec3::ZERO, Vec3::ONE));
        let cobbles = Cobbles::new(ctx, layout.clone(), grounds)?;
        // Between houses there is more pavement than grass.
        let ground_texture = if map.safe {
            &props.textures.cobble
        } else {
            &props.textures.grass
        };
        let roofs = Things::new(whole, layout.clone(), std::iter::empty());
        let mut scenery = Self {
            map: map.id,
            look: Look::of(&map.scene.look),
            land: layout.land.clone(),
            ground_color: ground::mean_color(ground_texture),
            props: props.clone(),
            ground: flat,
            things,
            ground_beyond,
            cobbles,
            surroundings: Surroundings::new(low, high, []),
            casting: (Vec::new(), low, high),
            layout,
            objects: Vec::new(),
            around: dress.around,
            forest: dress.forest,
            patches: dress.patches,
            tufts: dress.tufts,
            grass,
            floors,
            undressed: false,
            rising: Vec::new(),
            rained_on: Ground::new(roofs, shore.is_some()),
            shore,
            inland,
            lanterns: Vec::new(),
            shared: shared.clone(),
            particles: Cell::new(false),
            dark: Cell::new(0.0),
            hour: Cell::new(NOON),
        };
        scenery.casting.0 = scenery.cast();
        scenery.set_objects(ctx, whole)?;
        scenery.follow_things(whole);
        Ok(scenery)
    }

    /// What takes light away and belongs to the ground.
    fn cast(&self) -> Vec<Cast> {
        let mut casting: Vec<Cast> = Vec::new();
        let ground = self.ground.values().chain(&self.ground_beyond);
        casting.extend(ground.map(|mesh| (mesh.clone(), Mat4::IDENTITY, Color::WHITE)));
        for (prop, places) in &self.around {
            let mesh = self.props.mesh(*prop);
            casting.extend(places.iter().map(|(at, look)| (mesh.clone(), *at, *look)));
        }
        let trees = self.forest.iter();
        casting.extend(trees.map(|o| {
            let mesh = self.props.mesh(o.prop).clone();
            (mesh, o.transform, light_of(o))
        }));
        // Flowers are as thin as grass.
        let plants = self.patches.iter().flat_map(|patch| &patch.plants);
        let bushes = plants.filter(|(prop, ..)| *prop == Prop::Bush);
        casting.extend(bushes.map(|(prop, _, at, look)| {
            let mesh = self.props.mesh(*prop).clone();
            (mesh, *at, *look)
        }));
        casting
    }

    /// The ground of the map was changed there. Only these parts of it are made again, so
    /// that it can follow a brush; the plants, the forest and the light wait for
    /// [`Self::settle`].
    pub fn set_ground(
        &mut self,
        ctx: &Context,
        map: &MapDef,
        touched: &Touched,
    ) -> Result<(), ModelError> {
        /// So much farther a change is seen in the grass.
        const MORE: f32 = 1.0;
        let map = &*Coast::land(map);
        self.layout = Rc::new(Layout::of(map));
        self.land = self.layout.land.clone();
        let areas: Vec<_> = touched.heights.into_iter().chain(touched.cover).collect();
        let mut squares: Vec<Block> = Vec::new();
        for (low, high) in &areas {
            squares.extend(ground::pieces_around(*low, *high));
        }
        squares.sort_unstable();
        squares.dedup();
        let pieces = self.lay(map, &squares);
        for (at, grounds) in &pieces {
            for (i, ground) in grounds.iter().enumerate() {
                if ground.mesh.indices.is_empty() {
                    self.ground.remove(&(i, *at));
                } else {
                    let mesh = ctx.create_mesh(&ground.mesh)?;
                    self.ground.insert((i, *at), mesh);
                }
                if let Some(floor) = self.floors.get_mut(i) {
                    floor.repave(*at, &ground.floor.paved);
                }
            }
        }
        if let Some(cobbles) = &mut self.cobbles {
            cobbles.replace(ctx, self.layout.clone(), &pieces, &areas)?;
        }
        self.undressed |= !areas.is_empty() || self.layout.painted.is_none();
        let mut grass = touched.grass.clone();
        grass.extend(areas.iter().map(|(low, high)| (*low - MORE, *high + MORE)));
        let kind = &self.props.grass;
        self.grass.regrow(ctx, kind, map, &self.layout, &grass)
    }

    /// Some pieces of the ground, on several processor cores.
    fn lay(&self, map: &MapDef, squares: &[Block]) -> Vec<(Block, [super::ground::Ground; 2])> {
        let (props, layout) = (&*self.props, &*self.layout);
        let (textures, surroundings) = (&props.textures, super::plan::SURROUNDINGS);
        let laid = std::thread::scope(|scope| {
            let lay = |at: Block| ground::lay_piece(textures, map, layout, surroundings, at);
            let threads: Vec<_> = squares
                .iter()
                .map(|at| (*at, scope.spawn(move || lay(*at))))
                .collect();
            let laid = threads.into_iter().map(|(at, thread)| {
                let grounds = thread.join();
                // A panic goes on here.
                (at, grounds.unwrap_or_else(|p| std::panic::resume_unwind(p)))
            });
            laid.collect::<Vec<_>>()
        });
        let finished = laid.into_iter().map(|(at, mut grounds)| {
            for ground in &mut grounds {
                finish(props, &mut ground.mesh);
            }
            (at, grounds)
        });
        finished.collect()
    }

    /// Everything that follows from the ground by rules.
    fn dress(&mut self, ctx: &Context, map: &MapDef) -> Result<(), ModelError> {
        let map = &*Coast::land(map);
        let (objects, tufts) = Plan::objects(map, &self.layout);
        let roots = self.grass.root(&objects);
        if !roots.is_empty() {
            let kind = &self.props.grass;
            self.grass.regrow(ctx, kind, map, &self.layout, &roots)?;
        }
        let dress = Dress::new(map, &self.layout, objects, &tufts);
        self.around = dress.around;
        self.forest = dress.forest;
        self.patches = dress.patches;
        self.tufts = dress.tufts;
        let floor = self.floors.last();
        self.ground_beyond = beyond_ground(ctx, &self.props, map, &self.layout, floor)?;
        if let Some(near) = self.floors.first() {
            (self.casting.1, self.casting.2) = lit_space(near, &self.layout, &self.land);
        }
        self.casting.0 = self.cast();
        self.undressed = false;
        Ok(())
    }

    /// The things of the map were changed. Cheap enough for every picture of a drag: light,
    /// shade, smoke and the shore stay as they were until [`Self::settle`].
    pub fn set_things(&mut self, ctx: &Context, map: &MapDef) -> Result<(), ModelError> {
        let shore = self.shore.as_ref();
        let things = stand(ctx, &self.props, map, shore, &self.layout.land, &[])?;
        things.go_on_from(&self.things);
        self.things = things;
        Ok(())
    }

    /// What follows from the things that [`Self::set_things`] was given last.
    pub fn settle(&mut self, ctx: &Context, map: &MapDef) -> Result<(), ModelError> {
        let old = self.shore.as_ref();
        if old.is_some_and(|shore| !shore.is_made_of(&map.scene.things)) {
            let mut shore = new_shore(ctx, &self.props, map)?;
            if let (Some(shore), Some(old)) = (&mut shore, old) {
                shore.take_fresh_water(old);
            }
            self.shore = shore;
            self.set_things(ctx, map)?;
        }
        if self.undressed {
            self.dress(ctx, map)?;
        }
        let (lanterns, rising) = (self.lanterns.clone(), self.rising.clone());
        self.follow_things(map);
        if lanterns != self.lanterns {
            self.shared.lamps.forget();
        }
        if rising != self.rising {
            self.shared.chimneys.forget();
        }
        Ok(())
    }

    /// The objects that stories use are others now, or elsewhere.
    pub fn set_objects(&mut self, ctx: &Context, map: &MapDef) -> Result<(), ModelError> {
        self.objects.clear();
        for object in &map.object {
            let Some(model) = &object.model else {
                continue;
            };
            let mesh = load_gltf_sharing(self.props.assets.join(model), &self.props.pictures)?;
            let [x, z] = object.position;
            let at = Vec3::new(x, self.land.height(Vec2::new(x, z)), z);
            let turned = Quat::from_rotation_y(object.yaw_degrees.to_radians());
            let place = Mat4::from_rotation_translation(turned, at);
            self.objects.push((ctx.create_mesh(&mesh)?, place));
        }
        Ok(())
    }

    /// The sky, the light and the air only: for the seed, the edge and what lies beyond it
    /// a scenery has to be built again.
    pub fn set_look(&mut self, look: &gamedata::map::look::Look) {
        self.look = Look::of(look);
    }

    fn follow_things(&mut self, map: &MapDef) {
        let shore = self.shore.as_ref();
        self.rising = self.things.rising();
        let pier = shore.iter().copied().filter_map(ShoreScene::roof);
        let roofs = self.things.shelters().chain(pier);
        let roofs = Things::new(map, self.layout.clone(), roofs);
        self.rained_on = Ground::new(roofs, shore.is_some());
        self.lanterns = self.things.lanterns();
        self.lanterns
            .extend(shore.iter().flat_map(|shore| shore.lanterns()));
        let (ground, low, high) = &self.casting;
        let mut casting = ground.clone();
        let standing = self.objects.iter().cloned();
        casting.extend(standing.map(|(mesh, at)| (mesh, at, Color::WHITE)));
        casting.extend(shore.into_iter().flat_map(ShoreScene::things));
        casting.extend(self.things.things());
        self.surroundings = Surroundings::new(*low, *high, casting);
    }

    /// The things that stand there.
    pub fn things(&self) -> &ThingScene {
        &self.things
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

    /// `None` on a map without a sea.
    pub fn seaside(&self) -> Option<&Seaside> {
        self.shore.as_ref().map(ShoreScene::seaside)
    }

    /// Strength of the wind in good weather, 0 to 1.
    pub fn wind(&self) -> f32 {
        self.look.wind()
    }

    /// Of the day that was last shown, 0 to 24.
    pub fn hour(&self) -> f32 {
        self.hour.get()
    }

    /// Whether there is a roof over somebody with ears here.
    pub fn has_roof(&self, ears: Vec3) -> bool {
        self.rained_on.has_roof(ears)
    }

    /// Where the fires of forges burn.
    pub fn forges(&self) -> Vec<Vec3> {
        let sparks = self.rising.iter().filter(|(r, _)| *r == Rising::Sparks);
        sparks.map(|(_, at)| *at).collect()
    }

    /// `subject` is what the camera looks at and must stay visible. `time`: that
    /// of the server in seconds, from which the sea follows.
    pub fn draw(&self, ctx: &mut Context, subject: Vec3, grass: GrassOptions, time: f64) {
        let eyes = Eyes {
            subject: Some(subject),
            reach: 1.0,
        };
        self.draw_for(ctx, eyes, grass, time);
    }

    /// The same for other eyes than those of a player.
    pub fn draw_for(&self, ctx: &mut Context, eyes: Eyes, grass: GrassOptions, time: f64) {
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
            .apply(ctx, self.ground_color, &grass, moment.as_ref(), eyes.reach);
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
                for mesh in self.ground.values() {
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
        let to_subject = eyes.subject.map_or(Vec3::ZERO, |at| at + Vec3::Y - eye);
        let distance = to_subject.length();
        let sight = Ray {
            origin: eye,
            direction: to_subject.normalize_or(Vec3::Y),
        };
        let now = ThingsMoment {
            sight,
            distance,
            farther: scene.view.plants() * eyes.reach,
            lit: lamps,
            wind: self.look.wind().max(grass.weather.numbers.wind),
            passed,
        };
        self.things.draw(ctx, &now);
        let horizon = HORIZON * scene.view.fog() * eyes.reach + 8.0;
        self.draw_forest(ctx, &sight, distance, horizon);
        self.draw_plants(ctx, eye, &self.patches, scene.view);
        if !self.grass.draw(ctx, &grass) {
            self.draw_plants(ctx, eye, &self.tufts, scene.view);
        }
    }

    fn draw_forest(&self, ctx: &mut Context, sight: &Ray, distance: f32, horizon: f32) {
        // Without fog one sees to the end of the world.
        let farthest = if ctx.effects().fog {
            horizon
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

/// The ground around that of the plan.
fn beyond_ground(
    ctx: &Context,
    props: &Props,
    map: &MapDef,
    layout: &Layout,
    floor: Option<&Floor>,
) -> Result<Option<Mesh>, ModelError> {
    let made = floor.map(|floor| {
        let mut mesh = beyond::ground(&props.textures, map, layout, floor);
        props.surfaces.apply(&props.textures, &mut mesh);
        ctx.create_mesh(&mesh)
    });
    made.transpose()
}

/// The sea of a map with a coast.
fn new_shore(ctx: &Context, props: &Props, map: &MapDef) -> Result<Option<ShoreScene>, ModelError> {
    let coast = Coast::of(map);
    let shore = coast.map(|coast| ShoreScene::new(ctx, props, &coast, &map.scene.things));
    let wrong = |e: anyhow::Error| ModelError::InvalidMesh(format!("the shore: {e:#}"));
    shore.transpose().map_err(wrong)
}

/// The things of a map, without what the shore draws.
fn stand(
    ctx: &Context,
    props: &Props,
    map: &MapDef,
    shore: Option<&ShoreScene>,
    land: &Land,
    sitting: &[Vec2],
) -> Result<ThingScene, ModelError> {
    let things = map.scene.things.iter();
    let at_shore = |thing: &&Placed| shore.is_some_and(|shore| shore.draws(thing));
    let (elsewhere, drawn): (Vec<_>, Vec<_>) = things.partition(at_shore);
    ThingScene::new(ctx, props, &drawn, land, sitting, &elsewhere)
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
    use crate::testing;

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
