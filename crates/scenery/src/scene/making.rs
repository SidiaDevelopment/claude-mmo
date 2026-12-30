//! How a scenery comes to be, and what follows after it was changed. Both take long, so both
//! can be done on another thread: a scenery is handed over part by part, the ground first,
//! and what follows from a change is worked out from a copy of what it depends on.

use std::sync::mpsc::{channel, Receiver};
use std::sync::Arc;
use std::time::Duration;

use anyhow::Context as _;
use assets::{load, Files, Loading, Progress};
use engine::Shore;

use super::super::grass::{Grown, Roots, Sown};
use super::super::parallel::joined;
use super::super::plan;
use super::super::rain_cover::Things;
use super::*;

/// Tells what time it is at sea, in seconds: boats lie there as the waves have moved them
/// until now.
pub type SeaClock = Arc<dyn Fn() -> f64 + Send + Sync>;

/// What the sky is reflected from while the ground is not known.
const SOIL: Color = Color::linear(0.13, 0.15, 0.07);

/// A part of a scenery that is being made.
pub struct Part(What);

/// In this order.
enum What {
    /// The ground and the water. Nothing stands or grows there yet.
    Ground(Box<Scenery>),
    Things {
        things: ThingScene,
        objects: Vec<(Mesh, Mat4)>,
        files: Reader,
    },
    Grown {
        dress: Dress,
        grass: Field,
    },
    Lit(Lit),
}

/// What the things of a map mean for the light, the rain and the air around them.
struct Standing {
    rising: Vec<(Rising, Vec3)>,
    shelters: Vec<(Arc<MeshData>, Mat4)>,
    lanterns: Vec<Lantern>,
    casting: Vec<Cast>,
}

impl Standing {
    fn of(things: &ThingScene) -> Self {
        Self {
            rising: things.rising(),
            shelters: things.shelters().collect(),
            lanterns: things.lanterns(),
            casting: things.things().collect(),
        }
    }
}

/// The same of what is at the sea.
pub(super) struct AtSea {
    pub roof: Option<(Arc<MeshData>, Mat4)>,
    pub lanterns: Vec<Lantern>,
    pub casting: Vec<Cast>,
    pub shore: Arc<Shore>,
}

impl AtSea {
    fn of(shore: &ShoreScene) -> Self {
        Self {
            roof: shore.roof(),
            lanterns: shore.lanterns().to_vec(),
            casting: shore.things().collect(),
            shore: shore.seaside().shore.clone(),
        }
    }
}

/// What follows from where everything is.
struct Lit {
    casting: (Vec<Cast>, Vec3, Vec3),
    rising: Vec<(Rising, Vec3)>,
    lanterns: Vec<Lantern>,
    rained_on: Ground,
    surroundings: Surroundings,
}

impl Lit {
    /// `casting`: what belongs to the ground.
    fn new(
        map: &MapDef,
        layout: &Arc<Layout>,
        casting: (Vec<Cast>, Vec3, Vec3),
        objects: &[(Mesh, Mat4)],
        standing: Standing,
        at_sea: Option<AtSea>,
    ) -> Self {
        let (ground, low, high) = &casting;
        let mut all = ground.clone();
        let objects = objects.iter().cloned();
        all.extend(objects.map(|(mesh, at)| (mesh, at, Color::WHITE)));
        let mut lanterns = standing.lanterns;
        let mut roofs = standing.shelters;
        let mut shore = None;
        if let Some(sea) = at_sea {
            all.extend(sea.casting);
            lanterns.extend(sea.lanterns);
            roofs.extend(sea.roof);
            shore = Some(sea.shore);
        }
        all.extend(standing.casting);
        let things = Things::new(map, layout.clone(), roofs.into_iter());
        Self {
            surroundings: Surroundings::new(*low, *high, all),
            casting,
            rising: standing.rising,
            lanterns,
            rained_on: Ground::new(&things, shore.as_deref()),
        }
    }
}

fn say(gpu: &dyn Maker, what: &'static str) {
    gpu.tell(Progress {
        what,
        done: 0,
        of: 0,
    });
}

/// What takes light away and belongs to the ground.
pub(super) fn cast<'a>(
    props: &Props,
    ground: impl Iterator<Item = &'a Mesh>,
    around: &[(Prop, Vec<(Mat4, Color)>)],
    forest: &[Object],
    patches: &[Patch],
) -> Vec<Cast> {
    let mut casting: Vec<Cast> = Vec::new();
    casting.extend(ground.map(|mesh| (mesh.clone(), Mat4::IDENTITY, Color::WHITE)));
    for (prop, places) in around {
        let mesh = props.mesh(*prop);
        casting.extend(places.iter().map(|(at, look)| (mesh.clone(), *at, *look)));
    }
    casting.extend(forest.iter().map(|o| {
        let mesh = props.mesh(o.prop);
        (mesh, o.transform, light_of(o))
    }));
    // Flowers are as thin as grass.
    let plants = patches.iter().flat_map(|patch| &patch.plants);
    let bushes = plants.filter(|(prop, ..)| *prop == Prop::Bush);
    casting.extend(bushes.map(|(prop, _, at, look)| {
        let mesh = props.mesh(*prop);
        (mesh, *at, *look)
    }));
    casting
}

/// The ground of a whole map before any of it is on the graphics card.
struct Laid {
    floors: Vec<Floor>,
    beyond: Option<MeshData>,
    /// As [`Scenery::ground`].
    pieces: Vec<((usize, Block), MeshData)>,
    sunk: Option<Sunk>,
}

impl Laid {
    fn new(props: &Props, map: &MapDef, layout: &Layout) -> Self {
        let grounds = ground::create(&props.textures, map, layout, plan::SURROUNDINGS);
        let mut laid = Vec::new();
        let mut pieces = Vec::new();
        for (i, ground) in grounds.into_iter().enumerate() {
            let (mut mesh, floor) = (ground.mesh, ground.floor);
            finish(props, &mut mesh);
            let cut = ground::pieces(&mesh).into_iter();
            pieces.extend(cut.map(|(at, piece)| ((i, at), piece)));
            laid.push((mesh, floor));
        }
        let floors: Vec<Floor> = laid.iter().map(|(_, floor)| floor.clone()).collect();
        let (beyond, sunk) = std::thread::scope(|scope| {
            let beyond = scope.spawn(|| beyond_ground(props, map, layout, floors.last()));
            let sunk = Sunk::new(laid);
            (joined(beyond), sunk)
        });
        Self {
            floors,
            beyond,
            pieces,
            sunk,
        }
    }
}

/// Makes a scenery and hands over its parts. `clock`: None if nobody can tell the time yet.
pub(super) fn make(
    gpu: &dyn Maker,
    props: &Arc<Props>,
    shared: &Arc<Shared>,
    map: &MapDef,
    sitting: &[Vec2],
    clock: Option<&SeaClock>,
    tell: &mut dyn FnMut(Part),
) -> Result<(), ModelError> {
    let mut laps = Laps::of("scenery");
    let whole = map;
    let map = &*Coast::land(map);
    let layout = Arc::new(Layout::of(map));
    if crate::is_large(whole) {
        return begin_streamed(
            gpu,
            props,
            shared,
            (whole, map),
            &layout,
            sitting,
            clock,
            tell,
        );
    }
    std::thread::scope(|scope| {
        // What needs the graphics card for nothing does not have to wait for what does.
        let plants = scope.spawn(|| plan::objects(map, &layout));
        let laid = scope.spawn(|| Laid::new(props, map, &layout));

        say(gpu, "Water");
        let shore_files = props.reader();
        let mut shore = new_shore(gpu, &shore_files, whole)?;
        let mut inland = None;
        if let Some((water, flat)) = fresh_water(&whole.scene.waters)? {
            let flat = gpu.create_mesh(&flat)?;
            match &mut shore {
                Some(shore) => shore.add_fresh_water(water, flat),
                None => inland = Some((without_sea(water), flat)),
            }
        }
        laps.done("shore");

        say(gpu, "Ground");
        let laid = joined(laid);
        laps.done("lay");
        let (floors, pieces) = (laid.floors, laid.pieces);
        let grown = scope.spawn({
            let (floors, layout) = (floors.clone(), &layout);
            move || {
                let (plants, tufts) = joined(plants);
                let sown = Sown::new(map, layout, &floors, &plants);
                (Dress::new(map, layout, plants, &tufts), sown)
            }
        });
        let mut flat = BTreeMap::new();
        for (done, (at, piece)) in pieces.iter().enumerate() {
            gpu.tell(Progress {
                what: "Ground",
                done,
                of: pieces.len(),
            });
            flat.insert(*at, gpu.create_mesh(piece)?);
        }
        let cobbles = Cobbles::new(gpu, layout.clone(), laid.sunk)?;
        let ground_beyond = laid.beyond.map(|mesh| gpu.create_mesh(&mesh));
        let ground_beyond = ground_beyond.transpose()?;
        laps.done("ground");
        // Between houses there is more pavement than grass.
        let ground_texture = if map.safe {
            &props.textures.cobble
        } else {
            &props.textures.grass
        };
        let space = floors
            .first()
            .map(|floor| lit_space(floor, &layout, &layout.land));
        let (low, high) = space.unwrap_or((Vec3::ZERO, Vec3::ONE));
        let meshes: Vec<Mesh> = flat.values().chain(&ground_beyond).cloned().collect();
        let at_sea = shore.as_ref().map(AtSea::of);
        let sorted = sort(whole, shore.as_ref());
        if let (Some(shore), Some(clock)) = (&shore, clock) {
            shore.catch_up(clock());
        }
        laps.done("boats");
        tell(Part(What::Ground(Box::new(Scenery {
            map: map.id,
            look: Look::of(&map.scene.look),
            land: layout.land.clone(),
            ground_color: ground::mean_color(ground_texture),
            props: props.clone(),
            ground: flat,
            things: ThingScene::default(),
            streamed: None,
            ground_beyond,
            cobbles,
            surroundings: None,
            casting: (Vec::new(), low, high),
            layout: layout.clone(),
            objects: Vec::new(),
            around: Vec::new(),
            forest: Vec::new(),
            patches: Vec::new(),
            tufts: Vec::new(),
            grass: Field::default(),
            floors,
            undressed: false,
            rising: Vec::new(),
            rained_on: Ground::default(),
            shore,
            inland,
            lanterns: Vec::new(),
            shared: shared.clone(),
            files: props.reader(),
            shore_files,
            sitting: sitting.to_vec(),
            particles: Cell::new(false),
            dark: Cell::new(0.0),
            hour: Cell::new(NOON),
        }))));

        say(gpu, "Models");
        let files = props.reader();
        let things = stand(gpu, (props, &files), &sorted, &layout.land, sitting)?;
        let objects = objects_of(gpu, &files, &layout.land, whole)?;
        let standing = Standing::of(&things);
        tell(Part(What::Things {
            things,
            objects: objects.clone(),
            files,
        }));
        laps.done("things");

        say(gpu, "Plants");
        let (dress, sown) = joined(grown);
        laps.done("plan");
        let grass = Field::new(gpu, &props.grass, sown)?;
        laps.done("grass");
        let (around, forest) = (&dress.around, &dress.forest);
        let casting = cast(props, meshes.iter(), around, forest, &dress.patches);
        tell(Part(What::Grown { dress, grass }));

        say(gpu, "Light");
        let casting = (casting, low, high);
        let lit = Lit::new(whole, &layout, casting, &objects, standing, at_sea);
        tell(Part(What::Lit(lit)));
        laps.done("light");
        Ok(())
    })
}

/// The same for a map that is built in pieces: only what there is one of. The pieces come
/// when somebody looks.
#[allow(clippy::too_many_arguments)]
fn begin_streamed(
    gpu: &dyn Maker,
    props: &Arc<Props>,
    shared: &Arc<Shared>,
    (whole, map): (&MapDef, &MapDef),
    layout: &Arc<Layout>,
    sitting: &[Vec2],
    clock: Option<&SeaClock>,
    tell: &mut dyn FnMut(Part),
) -> Result<(), ModelError> {
    let mut laps = Laps::of("scenery");
    say(gpu, "Water");
    let shore_files = props.reader();
    let mut shore = new_shore(gpu, &shore_files, whole)?;
    let mut inland = None;
    if let Some((water, flat)) = fresh_water(&whole.scene.waters)? {
        let flat = gpu.create_mesh(&flat)?;
        match &mut shore {
            Some(shore) => shore.add_fresh_water(water, flat),
            None => inland = Some((without_sea(water), flat)),
        }
    }
    if let (Some(shore), Some(clock)) = (&shore, clock) {
        shore.catch_up(clock());
    }
    laps.done("water");
    say(gpu, "Models");
    let files = props.reader();
    // Whoever sits somewhere does so for as long as the map is there.
    let all: Vec<&Placed> = whole.scene.things.iter().collect();
    let near: Vec<&Placed> = things::near_seats(&all, sitting).collect();
    let seats = ThingScene::new(gpu, (props, &files), &near, &layout.land, sitting, &[])?.seats;
    let mut things = ThingScene::default();
    things.open = things::open_ones(all.iter().copied());
    things.seats = seats;
    let objects = objects_of(gpu, &files, &layout.land, whole)?;
    let at_shore = |thing: &Placed| shore.as_ref().is_some_and(|shore| shore.draws(thing));
    let at_sea = shore.as_ref().map(AtSea::of);
    let uploads = gpu.for_threads()?;
    let streamed = Streamed::new(&uploads, props, whole, layout, &at_shore, at_sea)?;
    laps.done("models, map in pieces");
    let ground_texture = if map.safe {
        &props.textures.cobble
    } else {
        &props.textures.grass
    };
    tell(Part(What::Ground(Box::new(Scenery {
        map: map.id,
        look: Look::of(&map.scene.look),
        land: layout.land.clone(),
        ground_color: ground::mean_color(ground_texture),
        props: props.clone(),
        ground: BTreeMap::new(),
        things,
        streamed: Some(streamed),
        ground_beyond: None,
        cobbles: None,
        surroundings: None,
        casting: (Vec::new(), Vec3::ZERO, Vec3::ONE),
        layout: layout.clone(),
        objects,
        around: Vec::new(),
        forest: Vec::new(),
        patches: Vec::new(),
        tufts: Vec::new(),
        grass: Field::default(),
        floors: Vec::new(),
        undressed: false,
        rising: Vec::new(),
        rained_on: Ground::default(),
        shore,
        inland,
        lanterns: Vec::new(),
        shared: shared.clone(),
        files,
        shore_files,
        sitting: sitting.to_vec(),
        particles: Cell::new(false),
        dark: Cell::new(0.0),
        hour: Cell::new(NOON),
    }))));
    Ok(())
}

/// Adds a part to those that were there before it.
pub(super) fn add(scenery: &mut Option<Scenery>, Part(part): Part) {
    if let What::Ground(ground) = part {
        *scenery = Some(*ground);
        return;
    }
    let Some(scenery) = scenery else {
        return;
    };
    match part {
        What::Ground(_) => {}
        What::Things {
            things,
            objects,
            files,
        } => {
            (scenery.things, scenery.objects) = (things, objects);
            scenery.files = files;
        }
        What::Grown { dress, grass } => {
            scenery.wear(dress);
            scenery.grass = grass;
        }
        What::Lit(lit) => scenery.light(lit),
    }
}

/// The ground as it was changed, for what follows from it by rules.
struct Bare {
    ground: Vec<Mesh>,
    near: Option<Floor>,
    beyond: Option<Floor>,
    roots: Roots,
}

/// What follows from that.
struct Dressed {
    dress: Dress,
    grown: Grown,
    ground_beyond: Option<Mesh>,
}

/// All that is needed to work out what follows from changes of a scenery.
pub struct Settling {
    map: MapDef,
    props: Arc<Props>,
    layout: Arc<Layout>,
    sitting: Vec<Vec2>,
    clock: Option<SeaClock>,
    /// The sea is another one now.
    new_shore: bool,
    /// None: no other than before.
    bare: Option<Bare>,
    casting: (Vec<Cast>, Vec3, Vec3),
    objects: Vec<(Mesh, Mat4)>,
    standing: Standing,
    at_sea: Option<AtSea>,
    /// The map is built in pieces: everything follows there.
    in_pieces: bool,
}

/// What [`Settling`] came to, for [`Scenery::settled`].
pub struct Settled {
    shore: Option<(ShoreScene, Reader)>,
    things: Option<(ThingScene, Reader)>,
    dressed: Option<Dressed>,
    /// None: of a map in pieces.
    lit: Option<Lit>,
}

impl Settling {
    /// Works it out on a thread of its own.
    pub fn begin(self) -> Loading<Settled> {
        load(move |gpu| Ok(self.run(gpu)?))
    }

    pub(super) fn run(mut self, gpu: &dyn Maker) -> Result<Settled, ModelError> {
        if self.in_pieces {
            return Ok(Settled {
                shore: None,
                things: None,
                dressed: None,
                lit: None,
            });
        }
        let whole = &self.map;
        let map = &*Coast::land(whole);
        let (mut shore, mut things) = (None, None);
        if self.new_shore {
            let files = self.props.reader();
            if let Some(new) = new_shore(gpu, &files, whole)? {
                if let Some(clock) = &self.clock {
                    new.catch_up(clock());
                }
                self.at_sea = Some(AtSea::of(&new));
                // It draws other things than the one before.
                let sorted = sort(whole, Some(&new));
                let from = self.props.reader();
                let land = &self.layout.land;
                let new_things = stand(gpu, (&self.props, &from), &sorted, land, &self.sitting)?;
                // The objects of stories were made with the same files.
                let models = whole.object.iter().filter_map(|o| o.model.as_deref());
                models.for_each(|model| from.uses(model));
                self.standing = Standing::of(&new_things);
                things = Some((new_things, from));
                shore = Some((new, files));
            }
        }
        let mut dressed = None;
        if let Some(bare) = self.bare {
            let (props, layout) = (&*self.props, &*self.layout);
            let (objects, tufts) = plan::objects(map, layout);
            let mut roots = bare.roots;
            let areas = roots.root(&objects);
            let grown = roots.grow(gpu, &props.grass, map, layout, &areas)?;
            let dress = Dress::new(map, layout, objects, &tufts);
            let beyond = beyond_ground(props, map, layout, bare.beyond.as_ref());
            let ground_beyond = beyond.map(|mesh| gpu.create_mesh(&mesh)).transpose()?;
            if let Some(near) = &bare.near {
                (self.casting.1, self.casting.2) = lit_space(near, layout, &layout.land);
            }
            let ground = bare.ground.iter().chain(&ground_beyond);
            let (around, forest) = (&dress.around, &dress.forest);
            self.casting.0 = cast(props, ground, around, forest, &dress.patches);
            dressed = Some(Dressed {
                dress,
                grown,
                ground_beyond,
            });
        }
        Ok(Settled {
            shore,
            things,
            dressed,
            lit: Some(Lit::new(
                whole,
                &self.layout,
                self.casting,
                &self.objects,
                self.standing,
                self.at_sea,
            )),
        })
    }
}

impl Scenery {
    /// What follows from the things and the ground that it was given last: light and shade,
    /// smoke, the shore, what grows and stands by rules. Work it out, on whatever thread, and
    /// give it to [`Self::settled`], unless something was changed meanwhile.
    pub fn settling(&self, map: &MapDef, clock: Option<SeaClock>) -> Settling {
        let shore = self.shore.as_ref();
        Settling {
            map: map.clone(),
            props: self.props.clone(),
            layout: self.layout.clone(),
            sitting: self.sitting.clone(),
            clock,
            new_shore: shore.is_some_and(|shore| !shore.is_made_of(&map.scene.things)),
            bare: self.undressed.then(|| Bare {
                ground: self.ground.values().cloned().collect(),
                near: self.floors.first().cloned(),
                beyond: self.floors.last().cloned(),
                roots: self.grass.roots(),
            }),
            casting: self.casting.clone(),
            objects: self.objects.clone(),
            standing: Standing::of(&self.things),
            at_sea: shore.map(AtSea::of),
            in_pieces: self.streamed.is_some(),
        }
    }

    pub fn settled(&mut self, settled: Settled) {
        if let Some((mut shore, files)) = settled.shore {
            if let Some(old) = &self.shore {
                shore.take_fresh_water(old);
            }
            (self.shore, self.shore_files) = (Some(shore), files);
        }
        if let Some((things, files)) = settled.things {
            things.go_on_from(&self.things);
            (self.things, self.files) = (things, files);
        }
        if let Some(dressed) = settled.dressed {
            self.wear(dressed.dress);
            self.grass.replace(dressed.grown);
            self.ground_beyond = dressed.ground_beyond;
            self.undressed = false;
        }
        if let Some(lit) = settled.lit {
            self.light(lit);
        }
        if let Some(streamed) = &mut self.streamed {
            streamed.settle();
        }
    }

    fn wear(&mut self, dress: Dress) {
        self.around = dress.around;
        self.forest = dress.forest;
        self.patches = dress.patches;
        self.tufts = dress.tufts;
    }

    fn light(&mut self, lit: Lit) {
        if lit.lanterns != self.lanterns {
            self.shared.lamps.forget();
        }
        if lit.rising != self.rising {
            self.shared.chimneys.forget();
        }
        self.casting = lit.casting;
        self.lanterns = lit.lanterns;
        self.rising = lit.rising;
        self.rained_on = lit.rained_on;
        self.surroundings = Some(lit.surroundings);
    }
}

/// What it takes to make a scenery, for whoever makes them singly and changes them.
pub struct Workshop {
    files: Arc<Files>,
    /// Loaded with the first scenery.
    props: Option<Arc<Props>>,
    shared: Arc<Shared>,
}

/// A scenery that a thread is making. Whoever drops it gives it up.
pub struct Making {
    loading: Loading<Arc<Props>>,
    parts: Receiver<Part>,
    scenery: Option<Scenery>,
}

impl Workshop {
    pub fn new(files: Arc<Files>) -> Self {
        Self {
            files,
            props: None,
            shared: Arc::default(),
        }
    }

    /// Draws only the sky, for a map of which nothing else is there yet.
    pub fn draw_sky(&self, ctx: &mut Context, map: &MapDef, reach: f32, grass: &GrassOptions) {
        let moment = self.shared.moment(ctx, grass);
        let look = Look::of(&map.scene.look);
        look.apply(ctx, SOIL, grass, moment.as_ref(), reach);
        grass.scene.apply(ctx);
        ctx.set_light_time(grass.wind_time);
    }

    /// The next scenery reads the models of its things again.
    pub fn forget_models(&self) {
        if let Some(props) = &self.props {
            props.models.forget();
        }
    }

    /// Begins to make the scenery of a map on a thread of its own.
    pub fn begin(&self, map: MapDef, clock: SeaClock) -> Making {
        let (props, files, shared) = (self.props.clone(), self.files.clone(), self.shared.clone());
        let (give, parts) = channel();
        let loading = load(move |gpu| {
            say(gpu, "Textures");
            let props = match props {
                Some(props) => props,
                None => {
                    let mut laps = Laps::of("scenery");
                    let mut props = Props::load(gpu, &files)?;
                    // To find under the mouse what is there.
                    props.models.shapes = true;
                    laps.done("props");
                    Arc::new(props)
                }
            };
            make(gpu, &props, &shared, &map, &[], Some(&clock), &mut |part| {
                // Nobody waits for it any more if it was given up.
                let _ = give.send(part);
            })?;
            Ok(props)
        });
        Making {
            loading,
            parts,
            scenery: None,
        }
    }

    /// Does for a scenery that is being made what only the thread of the window can, for
    /// about as long as `budget`. Returns the scenery when all of it is there.
    pub fn serve(
        &mut self,
        ctx: &Context,
        making: &mut Making,
        budget: Duration,
    ) -> Option<anyhow::Result<Scenery>> {
        let done = making.loading.serve(ctx, Some(budget));
        while let Ok(part) = making.parts.try_recv() {
            add(&mut making.scenery, part);
        }
        Some(done?.and_then(|props| {
            self.props = Some(props);
            making.scenery.take().context("nothing was made")
        }))
    }
}

impl Making {
    pub fn progress(&self) -> Progress {
        self.loading.progress()
    }

    /// As much of it as there is.
    pub fn so_far(&self) -> Option<&Scenery> {
        self.scenery.as_ref()
    }
}
