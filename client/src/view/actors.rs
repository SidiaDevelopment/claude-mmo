//! Players, monsters, merchants, loot, skill effects and the marks on the
//! ground around them.

use protocol::ItemId;
use protocol::MonsterId;
use protocol::NpcId;
use std::collections::{BTreeSet, HashMap, HashSet};
use std::sync::Arc;
use std::time::Duration;

use character::body::{self, standing, PlayerModel, STRIDE};
use character::camera::{visible_part, Build};
use character::fading::{self, Shown};
use character::motion::{turned, Clip, Motion};
use engine::{
    AnimatedModel, Color, Context, Mat4, Mesh, MeshData, ModelError, Quat, Ray, Vec2, Vec3,
};
use gamedata::{GameData, MapDef};
use protocol::{EntityId, MapId, PersonId};
use scenery::land::{self, Land};
use scenery::scene::Scenery;

use super::raycast;
use super::sparks::{Sparks, CHEST};
use super::spell_light::SpellLights;
use super::stock::Stock;
use super::townsfolk::{self, Townsfolk, Villagers};
use super::vfx::{Blade, Carrier, Swing, Vfx};
use crate::game::effects::{Flare, CORPSE_SECONDS};
use crate::game::entities::Kind;
use crate::game::{ground_distance, World};
use assets::{Assets, Changed, Files, Handle, Loading, Maker, Reader};

/// Radius of the ring around players and merchants.
const PLAYER_RING: f32 = 0.75;
/// Joint that holds the weapon.
const HAND: &str = "hand_r";
/// Within which grass gives way.
const LOOT_IN_GRASS: f32 = 0.95;
/// The same for the ring around the target, as a factor on its radius.
const RING_IN_GRASS: f32 = 1.6;
/// How much higher rings are that may lie on grass which has given way.
const ABOVE_GRASS: f32 = 0.05;
/// How bright the light in a portal is while others glow at full strength.
const PORTAL_IN_GLOW: f32 = 0.4;
/// How fast a body lies down along the slope it walks onto, per second.
const TILT_RATE: f32 = 9.0;
/// Of a slope to the side: legs give way to it.
const TILT_ASIDE: f32 = 0.6;
/// What bandits hold: the thing they drop. By the keys of the data files.
const BANDITS_WEAPON: (&str, &str) = ("bandit", "bandit_saber");

/// A model, how large and in which colour it is drawn, and how fast it goes
/// when its feet do not slide.
struct Figure {
    model: Handle<AnimatedModel>,
    scale: f32,
    tint: Color,
    stride: f32,
    /// Lies along a slope instead of standing upright on it.
    four_legged: bool,
}

impl Figure {
    fn height(&self) -> f32 {
        let model = self.model.get();
        model.map_or(STATURE, |model| model.bounds().1.y) * self.scale
    }
}

const LOOT: &str = "models/loot.glb";
const PORTAL: &str = "models/portal.glb";
/// Stands in [`Models::failed`] for the people of the town.
const TOWNSFOLK: &str = "townsfolk";

struct Weapon {
    mesh: Mesh,
    faded: Vec<Mesh>,
    /// Where its blade is, for the trail of a blow. `None`: it has none.
    blade: Option<Blade>,
    files: Reader,
}

/// The body of every player, and what is the same for all of them.
struct Player {
    figure: Figure,
    body: PlayerModel,
}

impl Weapon {
    fn load(gpu: &dyn Maker, files: &Arc<Files>, model: &str) -> Result<Self, ModelError> {
        let files = Reader::new(files);
        let shape = files.shape(model)?;
        let faded = fading::steps(&shape).map(|mesh| gpu.create_mesh(&mesh));
        Ok(Self {
            blade: Blade::of(&shape),
            mesh: gpu.create_mesh(&shape)?,
            faded: faded.collect::<Result<_, _>>()?,
            files,
        })
    }
}

struct Portal {
    arch: Mesh,
    /// The same with a darker light in it, for when the engine makes glowing
    /// surfaces brighter: the swirl would be white.
    in_glow: Mesh,
    files: Reader,
}

impl Portal {
    fn load(gpu: &dyn Maker, files: &Arc<Files>) -> Result<Self, ModelError> {
        let files = Reader::new(files);
        let portal = files.shape(PORTAL)?;
        Ok(Self {
            arch: gpu.create_mesh(&portal)?,
            in_glow: gpu.create_mesh(&dimmed(portal, PORTAL_IN_GLOW))?,
            files,
        })
    }
}

/// Of whom and of what models are needed.
#[derive(Debug, Clone, Default, PartialEq)]
struct Wanted {
    player: bool,
    loot: bool,
    portal: bool,
    monsters: BTreeSet<MonsterId>,
    npcs: BTreeSet<NpcId>,
    weapons: BTreeSet<ItemId>,
    /// Those of a map with people.
    townsfolk: Option<(MapId, Vec<PersonId>)>,
}

impl Wanted {
    /// What they are in the list of what failed.
    fn paths(&self, data: &GameData) -> Vec<String> {
        let monsters = self.monsters.iter().filter_map(|id| data.monsters.get(*id));
        let npcs = self.npcs.iter().filter_map(|id| data.npcs.get(*id));
        let weapons = self.weapons.iter().filter_map(|id| model_of(data, *id));
        let mut paths: Vec<String> = monsters.map(|monster| monster.model.clone()).collect();
        paths.extend(npcs.map(|npc| npc.model.clone()));
        paths.extend(weapons.map(str::to_owned));
        paths.extend(self.townsfolk.is_some().then(|| TOWNSFOLK.to_owned()));
        paths
    }
}

/// Of a thing that somebody can hold.
fn model_of(data: &GameData, item: ItemId) -> Option<&str> {
    data.items.get(item)?.model.as_deref()
}

/// Models that are still to be made, by any thread.
pub struct Order {
    wanted: Wanted,
    data: Arc<GameData>,
    files: Arc<Files>,
    stock: Stock,
}

/// What came of an [`Order`]. Only [`Models`] can do something with it.
pub struct Made {
    wanted: Wanted,
    data: Arc<GameData>,
    stock: Stock,
    player: Option<body::Made>,
    portal: Option<Portal>,
    weapons: Vec<(ItemId, Weapon)>,
    tables: Option<townsfolk::Tables>,
    /// What could not be made, and why.
    problems: Vec<(String, ModelError)>,
}

impl Order {
    /// One that cannot be made does not keep the others from it.
    pub fn make(self, gpu: &dyn Maker) -> Made {
        let mut laps = assets::laps::Laps::of("models");
        let Self {
            wanted,
            data,
            files,
            mut stock,
        } = self;
        let mut problems: Vec<(String, ModelError)> = Vec::new();
        let mut player = None;
        if wanted.player {
            match body::PlayerModel::make(gpu, &files) {
                Ok(made) => player = Some(made),
                Err(error) => problems.push((body::MODEL.to_owned(), error)),
            }
            // Others may look like a player.
            stock.leave_out(body::MODEL);
        }
        let mut portal = None;
        if wanted.portal {
            match Portal::load(gpu, &files) {
                Ok(made) => portal = Some(made),
                Err(error) => problems.push((PORTAL.to_owned(), error)),
            }
        }
        if wanted.loot {
            let made = stock.still(gpu, LOOT);
            problems.extend(made.err().map(|error| (LOOT.to_owned(), error)));
        }
        laps.done("player");
        let monsters = wanted.monsters.iter();
        let monsters = monsters.filter_map(|id| Some(&data.monsters.get(*id)?.model));
        let npcs = wanted.npcs.iter();
        let npcs = npcs.filter_map(|id| Some(&data.npcs.get(*id)?.model));
        for path in monsters.chain(npcs) {
            let made = stock.animated(gpu, path);
            problems.extend(made.err().map(|error| (path.clone(), error)));
        }
        let mut weapons = Vec::new();
        for id in &wanted.weapons {
            let Some(path) = model_of(&data, *id) else {
                continue;
            };
            match Weapon::load(gpu, &files, path) {
                Ok(weapon) => weapons.push((*id, weapon)),
                Err(error) => problems.push((path.to_owned(), error)),
            }
        }
        laps.done("monsters");
        let mut tables = None;
        if let Some((_, persons)) = &wanted.townsfolk {
            let made = townsfolk::Tables::read(&files, &data).and_then(|tables| {
                tables.make(gpu, &mut stock, persons)?;
                Ok(tables)
            });
            match made {
                Ok(made) => tables = Some(made),
                Err(error) => problems.push((TOWNSFOLK.to_owned(), error)),
            }
        }
        laps.done("townsfolk");
        Made {
            wanted,
            data,
            stock,
            player,
            portal,
            weapons,
            tables,
            problems,
        }
    }
}

/// How tall somebody is whose model is not there.
const STATURE: f32 = 1.8;

/// The models of who and what is on the map. Each is loaded when it is first
/// needed: with the map for those who live there, and when they come into
/// view for the others. What the next map does not need is dropped there.
/// Threads do the work, see [`Order`].
pub struct Models {
    assets: Assets,
    /// Loaded when the world is first entered.
    player: Option<Player>,
    build: Build,
    monsters: HashMap<MonsterId, Figure>,
    npcs: HashMap<NpcId, Figure>,
    /// Those of a map with people, and which one.
    townsfolk: Option<(MapId, Townsfolk)>,
    weapons: HashMap<ItemId, Weapon>,
    /// See [`BANDITS_WEAPON`].
    armed: HashMap<MonsterId, ItemId>,
    /// The bandit: walks on two legs.
    two_legged: Option<MonsterId>,
    loot: Option<Handle<Mesh>>,
    portal: Option<Portal>,
    /// Files that could not be loaded: said once, and not tried again.
    failed: HashSet<String>,
    /// Whoever comes into view without a model gets it from a thread, some frames later.
    /// Otherwise at once, for scripts, whose pictures must not depend on how fast that is.
    background: bool,
    /// What a thread makes for those who have come into view.
    coming: Option<(Wanted, Loading<Made>)>,
    /// Who has come into view and is not drawn until their model is there.
    awaited: Wanted,
    /// Outer radius 1.
    ring: Mesh,
    /// The same as a light of its own, for when it is dark.
    glowing_ring: Mesh,
    /// The same, thin and bright, for effects.
    wave: Mesh,
    /// Radius 1.
    ball: Mesh,
}

impl Models {
    /// Loads nothing: only what the client makes itself is there at once.
    pub fn new(
        ctx: &Context,
        assets: &Assets,
        data: &GameData,
        background: bool,
    ) -> Result<Self, ModelError> {
        let bandit = data.monsters.id_of(BANDITS_WEAPON.0);
        let armed = bandit.zip(data.items.id_of(BANDITS_WEAPON.1));
        Ok(Self {
            assets: assets.clone(),
            player: None,
            build: Build::new(STATURE, STATURE * 0.7, STATURE * 0.84),
            monsters: HashMap::new(),
            npcs: HashMap::new(),
            townsfolk: None,
            weapons: HashMap::new(),
            armed: armed.into_iter().collect(),
            two_legged: bandit,
            loot: None,
            portal: None,
            failed: HashSet::new(),
            background,
            coming: None,
            awaited: Wanted::default(),
            ring: ctx.create_mesh(&MeshData::ring(0.86, 1.0, 48))?,
            glowing_ring: ctx.create_mesh(&MeshData::ring(0.86, 1.0, 48).glowing())?,
            wave: ctx.create_mesh(&MeshData::ring(0.95, 1.0, 64).glowing())?,
            ball: ctx.create_mesh(&MeshData::sphere(1.0, 14).colored(Color::WHITE).glowing())?,
        })
    }

    /// What is missing for a map, for a thread to make it: who lives there, and `own`, the
    /// weapon of the player. [`Self::prepare`] takes what comes of it.
    pub fn order(&mut self, data: &Arc<GameData>, map: MapId, own: Option<ItemId>) -> Order {
        // Without these nobody can play, so they are tried every time.
        self.failed.remove(TOWNSFOLK);
        let map = data.maps.get(map);
        let wanted = map.map(|map| self.wanted_on(data, map, own));
        let missing = self.missing(data, wanted.unwrap_or_default());
        self.order_of(data, missing)
    }

    /// Call when a map is entered, before it is shown: takes what was made for it, and
    /// drops what only the last map needed. `made`: of [`Self::order`].
    pub fn prepare(&mut self, ctx: &Context, world: &World, made: Made) -> Result<(), ModelError> {
        // Whoever was awaited was on the map before.
        self.coming = None;
        self.awaited = Wanted::default();
        let (data, map) = (&world.data, &world.map);
        first(self.take(made))?;
        let own = world.inventory.weapon().map(|item| item.template);
        let wanted = self.wanted_on(data, map, own);
        // Nothing, unless a model was let go of since the order.
        let missing = self.missing(data, wanted.clone());
        if missing != Wanted::default() {
            let made = self.order_of(data, missing).make(ctx);
            first(self.take(made))?;
        }
        if wanted.townsfolk.is_none() {
            self.townsfolk = None;
        }
        // After the new ones are there: what both maps have is not read twice.
        self.monsters.retain(|id, _| wanted.monsters.contains(id));
        self.npcs.retain(|id, _| wanted.npcs.contains(id));
        self.weapons.retain(|id, _| wanted.weapons.contains(id));
        self.failed.clear();
        Ok(())
    }

    /// Call in every frame before anything is drawn: whoever is on the map
    /// without having been expected there gets a model, now or soon. One that cannot be
    /// loaded is in the log, and its owner looks like a player.
    pub fn need(&mut self, ctx: &Context, world: &World) {
        let data = &world.data;
        let coming = self.coming.as_ref();
        let made = coming.and_then(|(_, loading)| loading.serve(ctx, Some(Duration::ZERO)));
        if let (Some(made), Some((wanted, _))) = (made, self.coming.as_ref()) {
            let paths = wanted.paths(data);
            self.coming = None;
            match made {
                Ok(made) => report(self.take(made)),
                Err(error) => {
                    // Not tried again, or it would be in every frame.
                    self.failed.extend(paths);
                    tracing::error!("cannot load models: {error:#}");
                }
            }
        }
        let missing = self.missing(data, self.wanted_in(world));
        if !self.background {
            if missing != Wanted::default() {
                let made = self.order_of(data, missing).make(ctx);
                report(self.take(made));
            }
            return;
        }
        if self.coming.is_none() && missing != Wanted::default() {
            let order = self.order_of(data, missing.clone());
            let loading = assets::load(move |gpu| Ok(order.make(gpu)));
            self.coming = Some((missing.clone(), loading));
        }
        self.awaited = missing;
    }

    /// Who lives on a map, and what every map needs.
    fn wanted_on(&self, data: &GameData, map: &MapDef, own: Option<ItemId>) -> Wanted {
        let monsters: BTreeSet<MonsterId> = map.spawner.iter().map(|s| s.monster).collect();
        let held = monsters.iter().filter_map(|m| self.armed.get(m).copied());
        Wanted {
            player: true,
            loot: true,
            portal: true,
            weapons: held.chain(own).collect(),
            npcs: map.npc.iter().map(|placed| placed.npc).collect(),
            townsfolk: living_on(data, map.id),
            monsters,
        }
    }

    /// Who is in view.
    fn wanted_in(&self, world: &World) -> Wanted {
        let mut wanted = Wanted::default();
        let corpses = world.effects.corpses.iter().map(|corpse| corpse.monster);
        wanted.monsters.extend(corpses);
        let own = world.inventory.weapon().map(|item| item.template);
        wanted.weapons.extend(own);
        let mut people = false;
        for entity in world.entities.values() {
            match &entity.kind {
                Kind::Monster { id, .. } => drop(wanted.monsters.insert(*id)),
                Kind::Npc { id, .. } => drop(wanted.npcs.insert(*id)),
                Kind::Player { weapon, .. } => wanted.weapons.extend(*weapon),
                Kind::Townsperson { .. } => people = true,
                Kind::Loot { .. } | Kind::Portal { .. } => {}
            }
        }
        let held = wanted.monsters.iter();
        let held = held.filter_map(|m| self.armed.get(m).copied());
        wanted.weapons.extend(held);
        if people && self.townsfolk.is_none() {
            let nobody = || (world.map.id, Vec::new());
            wanted.townsfolk = living_on(&world.data, world.map.id).or_else(|| Some(nobody()));
        }
        wanted
    }

    /// What of it is not there, and was not tried in vain.
    fn missing(&self, data: &GameData, mut wanted: Wanted) -> Wanted {
        let failed = |path: &str| self.failed.contains(path);
        wanted.player &= self.player.is_none();
        wanted.loot &= self.loot.is_none();
        wanted.portal &= self.portal.is_none();
        wanted.monsters.retain(|id| {
            let model = data.monsters.get(*id).map(|monster| &monster.model);
            !self.monsters.contains_key(id) && model.is_some_and(|model| !failed(model))
        });
        wanted.npcs.retain(|id| {
            let model = data.npcs.get(*id).map(|npc| &npc.model);
            !self.npcs.contains_key(id) && model.is_some_and(|model| !failed(model))
        });
        wanted.weapons.retain(|id| {
            let model = model_of(data, *id);
            !self.weapons.contains_key(id) && model.is_some_and(|model| !failed(model))
        });
        let there = self.townsfolk.as_ref().map(|(map, _)| *map);
        let townsfolk = wanted.townsfolk.take();
        wanted.townsfolk = townsfolk.filter(|(map, _)| there != Some(*map) && !failed(TOWNSFOLK));
        wanted
    }

    fn order_of(&self, data: &Arc<GameData>, wanted: Wanted) -> Order {
        Order {
            wanted,
            data: data.clone(),
            files: self.assets.files(),
            stock: Stock::beside(&self.assets),
        }
    }

    /// Puts what was made where it is drawn from. Returns what could not be made; it is
    /// not tried again.
    fn take(&mut self, made: Made) -> Vec<(String, ModelError)> {
        let Made {
            wanted,
            data,
            stock,
            player,
            portal,
            weapons,
            tables,
            mut problems,
        } = made;
        // First: others may look like a player.
        match player.map(|made| PlayerModel::of(made, &self.assets)) {
            Some(Ok(body)) => self.set_player(body),
            Some(Err(error)) => problems.push((body::MODEL.to_owned(), error)),
            None => {}
        }
        let _held = stock.shelve(&self.assets);
        self.portal = portal.or(self.portal.take());
        if wanted.loot {
            self.loot = self.assets.model_there(LOOT);
        }
        for id in wanted.monsters {
            if let Some(figure) = self.monster(&data, id) {
                self.monsters.insert(id, figure);
            }
        }
        for id in wanted.npcs {
            let npc = data.npcs.get(id);
            let figure = npc.and_then(|npc| self.figure(&npc.model, STRIDE));
            self.npcs.extend(figure.map(|figure| (id, figure)));
        }
        self.weapons.extend(weapons);
        if let (Some((map, persons)), Some(tables)) = (wanted.townsfolk, tables) {
            match Townsfolk::of(tables, &self.assets, &persons) {
                Ok(townsfolk) => self.townsfolk = Some((map, townsfolk)),
                Err(error) => problems.push((TOWNSFOLK.to_owned(), error)),
            }
        }
        let failed = problems.iter().map(|(path, _)| path.clone());
        self.failed.extend(failed);
        problems
    }

    fn set_player(&mut self, body: PlayerModel) {
        self.build = body.build;
        let figure = Figure {
            model: body.whole.clone(),
            scale: 1.0,
            tint: Color::WHITE,
            stride: STRIDE,
            four_legged: false,
        };
        self.player = Some(Player { figure, body });
    }

    /// Files have changed: what was made of them here is made again. What
    /// cannot be made keeps what it was. Returns whether somebody has
    /// another skeleton now, so that whoever animates one begins again.
    pub fn reload(&mut self, ctx: &Context, data: &GameData, changed: &Changed) -> bool {
        // What could not be loaded may be whole now.
        self.failed.clear();
        // Made of the old files, maybe.
        self.coming = None;
        let mut people = changed.figures() > 0;
        let mut problems = Vec::new();
        let touched = |files: &Reader| changed.touches(files);
        if self.player.as_ref().is_some_and(|p| touched(&p.body.files)) {
            match PlayerModel::load(ctx, &self.assets) {
                Ok(body) => {
                    self.set_player(body);
                    people = true;
                }
                Err(error) => problems.push(error),
            }
        }
        if self.portal.as_ref().is_some_and(|p| touched(&p.files)) {
            match Portal::load(ctx, &self.assets.files()) {
                Ok(portal) => self.portal = Some(portal),
                Err(error) => problems.push(error),
            }
        }
        let weapons = self.weapons.iter().filter(|(_, w)| touched(&w.files));
        let weapons: Vec<ItemId> = weapons.map(|(id, _)| *id).collect();
        for id in weapons {
            let Some(model) = model_of(data, id) else {
                continue;
            };
            match Weapon::load(ctx, &self.assets.files(), model) {
                Ok(weapon) => drop(self.weapons.insert(id, weapon)),
                Err(error) => problems.push(error),
            }
        }
        let stale = self.townsfolk.as_ref();
        let stale = stale.filter(|(_, townsfolk)| townsfolk.out_of_date(changed));
        if let Some(map) = stale.map(|(map, _)| *map) {
            let persons = living_on(data, map).map_or(Vec::new(), |(_, persons)| persons);
            match Townsfolk::load(ctx, &self.assets, data, &persons) {
                Ok(townsfolk) => {
                    self.townsfolk = Some((map, townsfolk));
                    people = true;
                }
                Err(error) => problems.push(error),
            }
        }
        for problem in problems {
            tracing::warn!("a file has changed and cannot be loaded, the old one stays: {problem}");
        }
        people
    }

    /// `None`: its model was not made.
    fn figure(&self, path: &str, stride: f32) -> Option<Figure> {
        Some(Figure {
            model: self.assets.animated_there(path)?,
            scale: 1.0,
            tint: Color::WHITE,
            stride,
            four_legged: false,
        })
    }

    fn monster(&self, data: &GameData, id: MonsterId) -> Option<Figure> {
        let monster = data.monsters.get(id)?;
        // The animals' steps are made for about this pace.
        let two_legged = Some(id) == self.two_legged;
        let stride = if two_legged { STRIDE } else { 4.2 };
        let mut one = self.figure(&monster.model, stride * monster.scale)?;
        one.scale = monster.scale;
        one.four_legged = !two_legged;
        if let Some([r, g, b]) = monster.tint {
            one.tint = Color::linear(r, g, b);
        }
        Some(one)
    }

    fn figure_of(&self, kind: &Kind) -> Option<&Figure> {
        let player = self.player.as_ref().map(|player| &player.figure);
        match kind {
            Kind::Player { .. } => player,
            // Nobody is to look like a player for a moment and then like a wolf.
            Kind::Monster { id, .. } if self.awaited.monsters.contains(id) => None,
            Kind::Npc { id, .. } if self.awaited.npcs.contains(id) => None,
            // Whom this client does not know looks like a player.
            Kind::Monster { id, .. } => self.monsters.get(id).or(player),
            Kind::Npc { id, .. } => self.npcs.get(id).or(player),
            // The first are in `townsfolk`.
            Kind::Townsperson { .. } | Kind::Loot { .. } | Kind::Portal { .. } => None,
        }
    }

    fn townsfolk(&self) -> Option<&Townsfolk> {
        self.townsfolk.as_ref().map(|(_, townsfolk)| townsfolk)
    }

    fn loot(&self) -> Option<Mesh> {
        self.loot.as_ref().and_then(Handle::get)
    }

    /// How far from its middle a body reaches, along the ground.
    fn length(&self, monster: MonsterId) -> f32 {
        let model = self.monsters.get(&monster);
        let model = model.and_then(|figure| Some((figure.model.get()?, figure.scale)));
        model.map_or(0.5, |(model, scale)| {
            let (lo, hi) = model.bounds();
            hi.max(-lo).with_y(0.0).max_element() * scale
        })
    }

    /// Within which grass gives way to someone. Blades at the edge of it hardly
    /// move, so it is larger than the body.
    fn radius_in_grass(&self, kind: &Kind) -> f32 {
        match kind {
            Kind::Monster { id, .. } => (self.length(*id) * 1.3).max(body::IN_GRASS),
            _ => body::IN_GRASS,
        }
    }

    /// Height of the visible model, for name plates and clicking.
    pub fn height(&self, kind: &Kind) -> f32 {
        match kind {
            Kind::Loot { .. } => self.loot().map_or(0.5, |loot| loot.bounds().1.y),
            Kind::Portal { .. } => self.portal.as_ref().map_or(3.0, |p| p.arch.bounds().1.y),
            Kind::Townsperson { person, .. } => {
                let townsfolk = self.townsfolk();
                townsfolk.map_or(STATURE, |townsfolk| townsfolk.height(*person))
            }
            _ => self.figure_of(kind).map_or(1.0, Figure::height),
        }
    }

    /// What the camera has to know about the player.
    pub fn build(&self) -> Build {
        self.build
    }

    /// The weapon someone holds, by what they are.
    fn weapon_of(&self, kind: &Kind) -> Option<&Weapon> {
        let item = match kind {
            Kind::Player { weapon, .. } => weapon.as_ref()?,
            Kind::Monster { id, .. } => self.armed.get(id)?,
            _ => return None,
        };
        self.weapons.get(item)
    }
}

/// The people of a map, if it has any.
fn living_on(data: &GameData, map: MapId) -> Option<(MapId, Vec<PersonId>)> {
    let people = data.people.get(map)?;
    Some((map, people.persons.iter().map(|person| person.id).collect()))
}

/// Entering a map fails with the first thing that is wrong.
fn first(problems: Vec<(String, ModelError)>) -> Result<(), ModelError> {
    let first = problems.into_iter().next();
    first.map_or(Ok(()), |(_, error)| Err(error))
}

fn report(problems: Vec<(String, ModelError)>) {
    for (_, problem) in problems {
        tracing::error!("cannot load a model: {problem}");
    }
}

/// Whoever appears or disappears farther away than this comes into view or goes
/// out of it; closer it is something that happens in the game, and at once.
const FAR_AWAY: f32 = 30.0;
/// How long that takes, in seconds: the engine cannot draw anything see-through,
/// so they grow and shrink. At that distance they are small anyway.
const ARRIVING: f64 = 0.6;

/// A character's body from one frame to the next.
struct Body {
    kind: Kind,
    yaw: f32,
    dead: bool,
    /// When it came into view far away.
    arrived: Option<f64>,
    /// How much of it is drawn, less than 1 with the camera at its head.
    seen: f32,
    motion: Motion,
    /// The slope it lies along, smoothed. `None` until it is known.
    tilt: Option<Vec2>,
}

impl Body {
    /// `lying`: it was dead already when it came into view.
    fn new(model: &AnimatedModel, kind: &Kind, at: Vec3, swings: u32, lying: bool) -> Self {
        Self {
            kind: kind.clone(),
            yaw: 0.0,
            dead: lying,
            arrived: None,
            seen: 1.0,
            motion: Motion::new(model, at, swings, lying),
            tilt: None,
        }
    }

    /// Returns whether a blow began.
    fn advance(&mut self, figure: &Figure, pose: &Pose, swings: u32, dt: f32) -> bool {
        self.dead = pose.dead;
        self.motion
            .advance(figure.stride, pose.position, pose.dead, swings, dt)
    }

    fn lie_along(&mut self, figure: &Figure, land: &Land, dt: f32) {
        let slope = land.gradient(Vec2::new(self.motion.last().x, self.motion.last().z));
        let wanted = if self.dead {
            slope
        } else if figure.four_legged {
            let ahead = Vec2::from_angle(std::f32::consts::FRAC_PI_2 - self.yaw);
            let along = ahead * slope.dot(ahead);
            along + (slope - along) * TILT_ASIDE
        } else {
            Vec2::ZERO
        };
        let before = self.tilt.unwrap_or(wanted);
        self.tilt = Some(before + (wanted - before) * (1.0 - (-TILT_RATE * dt).exp()));
    }
}

/// Remembers what drawing needs from one frame to the next.
#[derive(Default)]
pub struct Actors {
    bodies: HashMap<EntityId, Body>,
    /// Those who went out of view, and when.
    leaving: HashMap<EntityId, (Body, f64)>,
    /// Facing of the player's own body.
    own_yaw: Option<f32>,
    villagers: Villagers,
    sparks: Sparks,
    lights: SpellLights,
}

struct Pose {
    position: Vec3,
    yaw: f32,
    dead: bool,
}

impl Actors {
    /// Everybody is set up again in the next frame: their models are others now.
    pub fn forget(&mut self) {
        self.bodies.clear();
        self.leaving.clear();
        self.villagers = Villagers::default();
    }

    /// Where the feet of somebody of the town are drawn. The picture takes the steps
    /// for which they jump on the server. And how much lower the head is of who sits.
    pub fn villager(&self, id: EntityId) -> Option<(Vec3, f32)> {
        self.villagers.place(id)
    }

    /// Where a hammer has struck an anvil in this frame.
    pub fn blows(&self) -> Vec<Vec3> {
        self.villagers.blows().collect()
    }

    /// `own_position` is where the player is drawn in this frame.
    pub fn draw(
        &mut self,
        ctx: &mut Context,
        models: &Models,
        scenery: &Scenery,
        world: &World,
        own_position: Vec3,
        (vfx, now): (&mut Vfx, f64),
    ) {
        let dt = ctx.frame_dt();
        let mut present: HashSet<EntityId> = world.entities.keys().copied().collect();
        present.insert(world.you);
        present.extend(world.effects.corpses.iter().map(|c| c.id));
        let gone = self.bodies.extract_if(|id, _| !present.contains(id));
        let leaving = gone.filter(|(_, body)| {
            !body.dead && ground_distance(body.motion.last(), own_position) > FAR_AWAY
        });
        self.leaving
            .extend(leaving.map(|(id, body)| (id, (body, now))));
        self.leaving
            .retain(|id, (_, start)| !present.contains(id) && now - *start < ARRIVING);
        for (body, start) in self.leaving.values() {
            let size = 1.0 - grown(*start, now);
            draw_body(
                ctx,
                models,
                scenery,
                body,
                size,
                body.motion.last(),
                Color::WHITE,
            );
        }

        let facing = world.me.yaw();
        let turned = turned(self.own_yaw.unwrap_or(facing), facing, dt);
        self.own_yaw = Some(turned);
        let own = Pose {
            position: own_position,
            yaw: turned,
            dead: world.dead,
        };
        let me = Kind::Player {
            weapon: world.inventory.weapon().map(|i| i.template),
            level: world.stats.level,
        };
        self.character(
            ctx,
            models,
            scenery,
            world,
            world.you,
            &me,
            &own,
            (vfx, now),
        );
        // Whoever stands in the grass, and what lies in it, has to be seen.
        let mut in_grass = vec![(own_position, body::IN_GRASS)];

        for (id, entity) in &world.entities {
            let (position, yaw) = world.drawn(entity, now);
            match &entity.kind {
                Kind::Loot { yours, .. } => {
                    draw_loot(ctx, models, scenery, position, yaw, *yours, now);
                    in_grass.push((position, LOOT_IN_GRASS));
                }
                Kind::Portal { .. } => {
                    self.lights
                        .portal(ctx, *id, portal_transform(&world.map, position));
                    let sparks = scenery.particles().then_some(&mut self.sparks);
                    draw_portal(ctx, models, scenery, world, (*id, position), now, sparks);
                }
                Kind::Townsperson { .. } => {}
                kind => {
                    let pose = Pose {
                        position,
                        yaw,
                        dead: entity.dead,
                    };
                    self.character(ctx, models, scenery, world, *id, kind, &pose, (vfx, now));
                    in_grass.push((position, models.radius_in_grass(kind)));
                }
            }
        }
        if let Some(townsfolk) = models.townsfolk() {
            self.villagers
                .draw(ctx, townsfolk, world, scenery.seats(), now);
        }
        let villagers = self.villagers.places();
        in_grass.extend(villagers.map(|at| (at, townsfolk::IN_GRASS)));
        for corpse in &world.effects.corpses {
            let age = ((now - corpse.start) / CORPSE_SECONDS) as f32;
            // Lies there, and sinks into the ground at the end.
            let sink = ((age - 0.75) / 0.25).max(0.0) * 0.8;
            let pose = Pose {
                position: corpse.position - Vec3::Y * sink,
                yaw: corpse.yaw,
                dead: true,
            };
            let kind = Kind::Monster {
                id: corpse.monster,
                elite: false,
            };
            self.character(
                ctx,
                models,
                scenery,
                world,
                corpse.id,
                &kind,
                &pose,
                (vfx, now),
            );
            in_grass.push((corpse.position, models.radius_in_grass(&kind)));
        }
        if let Some((position, radius)) = draw_target_ring(ctx, models, scenery, world, now) {
            in_grass.push((position, radius * RING_IN_GRASS));
        }
        ctx.set_grass_pushers(in_grass);
        for (flare, start) in &world.effects.flares {
            let part = ((now - start) / flare.seconds()).clamp(0.0, 1.0) as f32;
            draw_flare(ctx, models, scenery, flare, part);
        }
        self.lights.show(ctx, world, now);
        let length = |monster: MonsterId| models.length(monster);
        self.sparks.show(ctx, world, now, scenery, length);
    }

    #[allow(clippy::too_many_arguments)] // One call per character and frame.
    fn character(
        &mut self,
        ctx: &mut Context,
        models: &Models,
        scenery: &Scenery,
        world: &World,
        id: EntityId,
        kind: &Kind,
        pose: &Pose,
        (vfx, now): (&mut Vfx, f64),
    ) {
        let Some(figure) = models.figure_of(kind) else {
            return;
        };
        // Not loaded yet: it appears when it is.
        let Some(model) = figure.model.get() else {
            return;
        };
        let swings = world.effects.swing_count(id);
        let body = self.bodies.entry(id).or_insert_with(|| {
            let mut body = Body::new(&model, kind, pose.position, swings, pose.dead);
            let far = ground_distance(pose.position, world.own_drawn) > FAR_AWAY;
            body.arrived = far.then_some(now);
            body
        });
        if body.kind != *kind {
            body.kind = kind.clone();
        }
        body.yaw = pose.yaw;
        let struck = body.advance(figure, pose, swings, ctx.frame_dt());
        body.lie_along(figure, scenery.land(), ctx.frame_dt());
        if id == world.you {
            let eye = ctx.camera().position;
            body.seen = visible_part(eye, pose.position, figure.height());
        }
        let size = body.arrived.map_or(1.0, |start| grown(start, now));
        let flash = flashed(Color::WHITE, world.effects.flash(id, now));
        let drawn = draw_body(ctx, models, scenery, body, size, pose.position, flash);
        let weapon = drawn.and_then(|(_, weapon)| weapon);
        let blade = models.weapon_of(&body.kind).and_then(|weapon| weapon.blade);
        let blade = blade.zip(weapon).map(|(blade, held)| blade.ends(held));
        if let (Some((place, _)), true) = (drawn, vfx.carries(id)) {
            let joint = |name: &str| body.motion.animator().joint(name);
            let carrier = Carrier::of((pose.position, pose.yaw), place, joint, blade);
            vfx.carry(id, &carrier);
        }
        let swing = Swing {
            struck,
            swinging: body.motion.clip() == Clip::Attack,
            blade,
            feet: pose.position,
            yaw: pose.yaw,
        };
        vfx.swing(id, swing, now);
    }
}

/// From 0 to 1 in the time that arriving takes.
fn grown(start: f64, now: f64) -> f32 {
    let part = ((now - start) / ARRIVING).clamp(0.0, 1.0) as f32;
    part * part * (3.0 - 2.0 * part)
}

/// `flash`: a factor on its colours. Returns where the weapon is drawn, if
/// one is.
fn draw_body(
    ctx: &mut Context,
    models: &Models,
    scenery: &Scenery,
    body: &Body,
    size: f32,
    at: Vec3,
    flash: Color,
) -> Option<(Mat4, Option<Mat4>)> {
    let figure = models.figure_of(&body.kind).filter(|_| size > 0.01)?;
    // Only the player's own body ever has less than everything.
    let faded = match fading::step(body.seen) {
        Shown::Whole => None,
        Shown::Faded(step) => Some(step),
        Shown::Nothing => return None,
    };
    let player = models.player.as_ref();
    let model = faded.and_then(|step| player?.body.faded.get(step));
    let whole = figure.model.get();
    let model = model.or(whole.as_ref())?;
    let tilt = body.tilt.unwrap_or_default();
    let transform = standing(scenery.land(), at, body.yaw, tilt)
        * Mat4::from_scale(Vec3::splat(figure.scale * size));
    // Never a colour for each player: the characters have one texture for
    // skin and clothes, so it would change their faces.
    let tint = figure.tint;
    let tint = Color::linear(tint.r * flash.r, tint.g * flash.g, tint.b * flash.b);
    ctx.draw_animated(model, body.motion.animator(), transform, tint);
    if let (Some(weapon), Some(hand)) = (
        models.weapon_of(&body.kind),
        body.motion.animator().joint(HAND),
    ) {
        let mesh = faded.and_then(|step| weapon.faded.get(step));
        let mesh = mesh.unwrap_or(&weapon.mesh);
        ctx.draw(mesh, transform * hand, Color::WHITE);
        return Some((transform, Some(transform * hand)));
    }
    Some((transform, None))
}

/// With darker colours where it glows.
fn dimmed(mut mesh: MeshData, factor: f32) -> MeshData {
    for vertex in mesh.vertices.iter_mut().filter(|v| v.glow > 0.0) {
        for channel in &mut vertex.color[..3] {
            *channel *= factor;
        }
    }
    mesh
}

/// Red for a moment after a hit.
fn flashed(tint: Color, flash: f32) -> Color {
    let less = 1.0 - 0.6 * flash;
    Color::linear(tint.r + 1.4 * flash, tint.g * less, tint.b * less)
}

/// Returns where the ring is and its radius.
fn draw_target_ring(
    ctx: &mut Context,
    models: &Models,
    scenery: &Scenery,
    world: &World,
    now: f64,
) -> Option<(Vec3, f32)> {
    let target = world.target_entity()?;
    let (radius, color) = match &target.kind {
        Kind::Monster { id, .. } => {
            // Around the whole body, which is longer than it is wide.
            let color = if world.attacking() {
                0xff3020
            } else {
                0xffa020
            };
            (models.length(*id) + 0.2, color)
        }
        Kind::Npc { .. } => (PLAYER_RING, 0xffd84a),
        _ => (PLAYER_RING, 0x40a0ff),
    };
    let (position, _) = world.drawn(target, now);
    let above = position + Vec3::Y * ABOVE_GRASS;
    let color = Color::hex(color).scaled(1.3);
    marker(ctx, models, scenery, above, radius, color);
    Some((position, radius))
}

fn draw_loot(
    ctx: &mut Context,
    models: &Models,
    scenery: &Scenery,
    at: Vec3,
    yaw: f32,
    yours: bool,
    now: f64,
) {
    let Some(loot) = models.loot() else {
        return;
    };
    let slope = scenery.land().gradient(Vec2::new(at.x, at.z));
    let transform = Mat4::from_translation(at)
        * Mat4::from_quat(Quat::from_rotation_arc(Vec3::Y, land::normal(slope)))
        * Mat4::from_rotation_y(yaw);
    if yours {
        ctx.draw(&loot, transform, Color::WHITE.scaled(1.2));
        let pulse = 0.62 + 0.08 * (now * 4.0).sin() as f32;
        let above = at + Vec3::Y * ABOVE_GRASS;
        let color = Color::hex(0xffd84a).scaled(1.4);
        marker(ctx, models, scenery, above, pulse, color);
    } else {
        let size = Mat4::from_scale(Vec3::splat(0.8));
        let grey = Color::linear(0.45, 0.5, 0.6);
        ctx.draw(&loot, transform * size, grey);
    }
}

/// Whether a portal is not drawn because it stands between the camera and the
/// player, as it does right after coming through.
pub fn portal_covers_player(ctx: &Context, models: &Models, world: &World, at: Vec3) -> bool {
    let eye = ctx.camera().position;
    let to_player = world.own_drawn + Vec3::Y - eye;
    let sight = Ray {
        origin: eye,
        direction: to_player.normalize_or(Vec3::Y),
    };
    let Some(portal) = &models.portal else {
        return false;
    };
    let (lo, hi) = portal.arch.bounds();
    let hit = raycast::cylinder(&sight, at, hi.x.max(-lo.x) + 0.3, hi.y + 0.5);
    hit.is_some_and(|d| d < to_player.length())
}

/// The arch faces the middle of the map.
pub fn portal_transform(map: &MapDef, at: Vec3) -> Mat4 {
    let middle = Vec3::new(map.spawn[0], 0.0, map.spawn[1]);
    let yaw = crate::game::yaw_towards(at, middle).unwrap_or(0.0);
    Mat4::from_translation(at) * Mat4::from_rotation_y(yaw)
}

/// The arch, and light around it; the ring on the ground is where one
/// has to step. `sparks`: `None` without particles.
#[allow(clippy::too_many_arguments)] // One call, for the map's few portals.
fn draw_portal(
    ctx: &mut Context,
    models: &Models,
    scenery: &Scenery,
    world: &World,
    (id, at): (EntityId, Vec3),
    now: f64,
    sparks: Option<&mut Sparks>,
) {
    let map = &world.map;
    let transform = portal_transform(map, at);
    let covers = portal_covers_player(ctx, models, world, at);
    if let Some(portal) = models.portal.as_ref().filter(|_| !covers) {
        let arch = if ctx.emissive_strength() > 1.0 {
            &portal.in_glow
        } else {
            &portal.arch
        };
        ctx.draw(arch, transform, Color::WHITE);
    }
    let radius = map
        .portal
        .iter()
        .find(|p| Vec2::from(p.center).distance(Vec2::new(at.x, at.z)) < 0.5)
        .map_or(2.0, |p| p.radius);
    let blue = Color::hex(0x6ab8ff);
    ring(ctx, models, scenery.land(), at, radius, blue.scaled(1.4));
    let wave = (now * 0.6).rem_euclid(1.0) as f32;
    let fading = blue.scaled(1.4 * (1.0 - wave) + 0.2);
    let shrunk = radius * (1.0 - wave * 0.9);
    ring(ctx, models, scenery.land(), at, shrunk, fading);
    if let Some(sparks) = sparks {
        sparks.portal(ctx, id, transform, !covers);
        return;
    }
    // Sparks rising through the arch.
    for i in 0..if covers { 0 } else { 10 } {
        let i = i as f32;
        let rise = (now as f32 * 0.35 + i * 0.137).rem_euclid(1.0);
        let turn = i * 2.4 + now as f32 * 0.8;
        let out = 0.95 * (1.0 - rise * 0.6);
        let spark = at + Vec3::new(turn.sin() * out, 0.2 + rise * 2.6, turn.cos() * out);
        ball(
            ctx,
            models,
            spark,
            0.06 * (1.0 - rise) + 0.02,
            blue.scaled(1.6),
        );
    }
}

fn draw_flare(ctx: &mut Context, models: &Models, scenery: &Scenery, flare: &Flare, part: f32) {
    // Then there is a trail of fire as well.
    let particles = scenery.particles();
    let land = scenery.land();
    match *flare {
        Flare::Burst { center, radius } => {
            let grown = radius * (1.0 - (1.0 - part).powi(2));
            let color = Color::hex(0xffb347).scaled(1.8 * (1.0 - part) + 0.3);
            // No higher: rings in the air throw odd shadows.
            for size in [1.0, 0.86, 0.7] {
                wave(
                    ctx,
                    models,
                    land,
                    center + Vec3::Y * (ABOVE_GRASS + 0.02),
                    grown * size,
                    color,
                );
            }
        }
        Flare::Bolt { from, to } => {
            let at = from.lerp(to, part) + Vec3::Y * CHEST;
            // The heart of the fire around it, or all there is.
            let size = if particles { 0.15 } else { 0.24 };
            ball(ctx, models, at, size, Color::hex(0xff7a1f).scaled(2.0));
            if particles {
                return;
            }
            let behind = (from - to).normalize_or_zero();
            for i in 1..5 {
                let i = i as f32;
                let size = 0.2 - 0.035 * i;
                let color = Color::hex(0xffc04a).scaled(1.8 - 0.25 * i);
                ball(ctx, models, at + behind * 0.28 * i, size, color);
            }
        }
        Flare::Glow { center } => {
            let color = Color::hex(0x8dff9a).scaled(1.6 * (1.0 - part) + 0.2);
            for i in 0..3 {
                let up = part * 1.9 - i as f32 * 0.35;
                if up > 0.0 {
                    let radius = 0.75 - 0.15 * part;
                    wave(ctx, models, land, center + Vec3::Y * up, radius, color);
                }
            }
        }
    }
}

fn ring(ctx: &mut Context, models: &Models, land: &Land, at: Vec3, radius: f32, color: Color) {
    ctx.draw(&models.ring, ring_transform(land, at, radius), color);
}

/// Follows the slope, and lies as high above it as the ground below the ring
/// is uneven: no part of it is covered.
fn ring_transform(land: &Land, at: Vec3, radius: f32) -> Mat4 {
    let (slope, uneven) = land.plane(Vec2::new(at.x, at.z), radius);
    Mat4::from_translation(at + Vec3::Y * (0.04 + uneven))
        * land::sheared(slope)
        * Mat4::from_scale(Vec3::new(radius, 1.0, radius))
}

/// A ring that has to be seen at night as well.
fn marker(
    ctx: &mut Context,
    models: &Models,
    scenery: &Scenery,
    at: Vec3,
    radius: f32,
    color: Color,
) {
    let (land, dark) = (scenery.land(), scenery.dark());
    if dark <= 0.0 {
        ring(ctx, models, land, at, radius, color);
        return;
    }
    // From about as bright as in daylight down to what does not dazzle.
    let color = toned(ctx, color, 0.75 - 0.35 * dark);
    ctx.draw(
        &models.glowing_ring,
        ring_transform(land, at, radius),
        color,
    );
}

/// For meshes that glow by themselves. While the engine makes glowing surfaces
/// brighter, for lamps, these are to be this much brighter than without: more
/// would turn their colour into white.
fn toned(ctx: &Context, color: Color, brighter: f32) -> Color {
    let strength = ctx.emissive_strength();
    color.scaled(brighter.min(strength) / strength.max(f32::MIN_POSITIVE))
}

fn wave(ctx: &mut Context, models: &Models, land: &Land, at: Vec3, radius: f32, color: Color) {
    let color = toned(ctx, color, 1.5);
    ctx.draw(&models.wave, ring_transform(land, at, radius), color);
}

fn ball(ctx: &mut Context, models: &Models, at: Vec3, radius: f32, color: Color) {
    let color = toned(ctx, color, 2.0);
    let transform = Mat4::from_translation(at) * Mat4::from_scale(Vec3::splat(radius));
    ctx.draw(&models.ball, transform, color);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::game::testing;
    use crate::view::stock::Refusing;

    #[test]
    fn one_model_that_cannot_be_made_does_not_stop_the_others() {
        let data = Arc::new(testing::data());
        let (wolf, merchant) = (data.monsters["wolf"].id, data.npcs["merchant"].id);
        let sword = testing::item_id("rusty_sword");
        let wanted = Wanted {
            player: true,
            loot: true,
            monsters: BTreeSet::from([wolf]),
            npcs: BTreeSet::from([merchant]),
            weapons: BTreeSet::from([sword]),
            ..Wanted::default()
        };
        let assets = Assets::new(testing::assets());
        let order = Order {
            wanted: wanted.clone(),
            data: data.clone(),
            files: assets.files(),
            stock: Stock::beside(&assets),
        };
        let made = order.make(&Refusing::default());
        assert!(made.player.is_none() && made.weapons.is_empty());
        let mut failed: Vec<String> = made.problems.into_iter().map(|(path, _)| path).collect();
        let mut expected = wanted.paths(&data);
        assert_eq!(expected.len(), 3);
        expected.extend([body::MODEL, LOOT].map(str::to_owned));
        failed.sort();
        expected.sort();
        assert_eq!(failed, expected);
    }

    #[test]
    fn an_order_and_what_is_made_of_it_can_go_to_another_thread() {
        fn goes<T: Send + 'static>() {}
        goes::<Order>();
        goes::<Made>();
    }
}
