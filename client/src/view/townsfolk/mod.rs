//! The people of a town, and their cat: how they walk, what they do, and how they
//! come out of their doors. Where they are and what they do says the server; which
//! model and which animation shows it, [`Looks`].

mod carrying;
mod looks;

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use engine::{AnimatedModel, Animator, Color, Context, Mat4, Mesh, ModelError, PlayMode, Rig};
use engine::{Vec2, Vec3};
use gamedata::{GameData, MapDef, Obstacle, People, Pose};
use protocol::{ActivityId, EntityId, PersonId};
use scenery::land;
use scenery::things::Seat;

use crate::game::entities::{Entity, Kind};
use crate::game::interpolation::lerp_angle;
use crate::game::{ground_distance, yaw_towards, World};
use crate::view::stock::Stock;
use assets::{Assets, Changed, Files, Handle, Maker, Reader};
use carrying::{Load, Standing};
use looks::{Hold, Looks};

/// Metres per second through a door: as they walk on the server.
const PACE: f32 = 1.3;
/// Slower than this is standing.
const STANDING: f32 = 0.25;
/// On their way they may stop this long, in seconds, without the walk ending: the
/// server says that they go a moment before they are seen to. If it is longer, somebody is
/// in their way, and they stand; with what they carry.
const PAUSE: f32 = 0.35;
/// How fast they turn towards where they face, per second.
const TURN_RATE: f32 = 7.0;
/// Seconds from one clip to another.
const FADE: f32 = 0.35;
/// The step from the way to the place itself (a bench, an anvil) is a jump for the
/// server. They take it at this speed, and catch up faster what is farther.
const STEP: f32 = 2.0;
const STEP_LENGTH: f32 = 1.2;
/// Farther than this is no step: they are there at once.
const JUMP: f32 = 4.0;
/// Appearing or vanishing somewhere else than at a door, in seconds: the engine
/// cannot draw anything see-through, so they grow and shrink.
const GROWING: f64 = 0.35;
/// Whoever is this near to the place before their own door goes through it.
const AT_HOME: f32 = 0.8;
/// Up to this far from there is the wall, and houses are higher than this.
const TO_WALL: f32 = 1.6;
const HOUSE: f32 = 4.0;
/// Behind the wall nothing of them is seen any more.
const INSIDE: f32 = 0.5;
/// How near one is to a seat that one sits on.
const ON_SEAT: f32 = 0.4;
/// Metres above the ground of the seat that the clips are made for, at scale 1; and how
/// much lower than standing the head is then.
const SEAT: f32 = 0.45;
const HEAD_LOWER: f32 = 0.42;
/// How fast they get onto a seat of another height, per second.
const SETTLING: f32 = 6.0;
/// The clip of a smith at the anvil, and when in the clip, in seconds,
/// the hammer strikes: see `hammer` in `tools/blender/humanoids/chores.py`.
const HAMMER: &str = "hammer";
const STRIKES: f32 = 0.45;
/// Joint for tools.
const HAND: &str = "hand_r";
/// Half the distance between two feet, as for players.
const STANCE: f32 = 0.13;
/// Within which grass gives way.
pub const IN_GRASS: f32 = 0.6;
/// How high and how far apart the hops of a model without clips are.
const HOP: (f32, f32) = (0.05, 0.45);

enum Shape {
    Animated(Handle<AnimatedModel>),
    /// Without joints.
    Still(Handle<Mesh>),
    /// Tests have no graphics card.
    #[cfg(test)]
    Unseen(Arc<Rig>, f32),
}

impl Shape {
    fn rig(&self) -> Option<Arc<Rig>> {
        match self {
            Self::Animated(model) => model.get().map(|model| model.rig().clone()),
            Self::Still(_) => None,
            #[cfg(test)]
            Self::Unseen(rig, _) => Some(rig.clone()),
        }
    }

    fn height(&self) -> f32 {
        match self {
            Self::Animated(model) => model.get().map_or(1.8, |model| model.bounds().1.y),
            Self::Still(mesh) => mesh.get().map_or(0.5, |mesh| mesh.bounds().1.y),
            #[cfg(test)]
            Self::Unseen(_, height) => *height,
        }
    }
}

struct Figure {
    shape: Shape,
    scale: f32,
    /// See [`looks::Chosen`].
    pace: f32,
    tools: f32,
    hold: Hold,
}

impl Figure {
    fn has(&self, clip: &str) -> bool {
        let rig = self.shape.rig();
        rig.is_some_and(|rig| rig.clip_duration(clip).is_some())
    }

    fn height(&self) -> f32 {
        self.shape.height() * self.scale
    }
}

/// Nobody has this number.
const STRANGER: PersonId = PersonId(0);

/// What the files say about the people of all towns. A thread can read them, and make the
/// models that they name.
pub struct Tables {
    files: Reader,
    looks: Looks,
}

impl Tables {
    pub fn read(files: &Arc<Files>, data: &GameData) -> Result<Self, ModelError> {
        let files = Reader::new(files);
        let looks = Looks::load(&files, data);
        let looks = looks.map_err(|e| ModelError::InvalidMesh(format!("{e:#}")))?;
        Ok(Self { files, looks })
    }

    /// Makes all that [`Townsfolk::of`] needs for these people.
    pub fn make(
        &self,
        gpu: &dyn Maker,
        stock: &mut Stock,
        persons: &[PersonId],
    ) -> Result<(), ModelError> {
        let exists = |path: &str| self.files.exists(path);
        for person in persons.iter().chain([&STRANGER]) {
            let model = self.looks.model(*person, exists).model;
            match stock.animated(gpu, &model) {
                // A thing without a skeleton will do. What is no model at all
                // fails here as well.
                Err(ModelError::Unsupported { .. }) => stock.still(gpu, &model)?,
                made => made?,
            }
        }
        for path in self.looks.things(exists) {
            stock.still(gpu, &path)?;
        }
        Ok(())
    }
}

/// The models of the people of one map, and the tables.
pub struct Townsfolk {
    /// Read the tables.
    files: Reader,
    looks: Looks,
    figures: HashMap<PersonId, Figure>,
    stranger: Figure,
    /// What is held in a hand, and what is carried in both arms.
    things: HashMap<String, Handle<Mesh>>,
}

impl Townsfolk {
    /// Whether the tables are not what was read any more. The models
    /// themselves are loaded again behind their handles.
    pub fn out_of_date(&self, changed: &Changed) -> bool {
        changed.touches(&self.files)
    }

    /// `persons`: who lives on the map.
    pub fn load(
        ctx: &Context,
        assets: &Assets,
        data: &GameData,
        persons: &[PersonId],
    ) -> Result<Self, ModelError> {
        let tables = Tables::read(&assets.files(), data)?;
        let mut stock = Stock::beside(assets);
        tables.make(ctx, &mut stock, persons)?;
        // Until there are handles in the figures.
        let _held = stock.shelve(assets);
        Self::of(tables, assets, persons)
    }

    /// Of models that [`Tables::make`] has made, and that are on the shelf now.
    pub fn of(tables: Tables, assets: &Assets, persons: &[PersonId]) -> Result<Self, ModelError> {
        let Tables { files, looks } = tables;
        let exists = |path: &str| assets.exists(path);
        let gone = |path: &str| ModelError::InvalidMesh(format!("{path} was not made"));
        let figure = |person: PersonId| {
            let chosen = looks.model(person, exists);
            let animated = assets.animated_there(&chosen.model).map(Shape::Animated);
            let still = || assets.model_there(&chosen.model).map(Shape::Still);
            let shape = animated.or_else(still);
            let shape = shape.ok_or_else(|| gone(&chosen.model))?;
            Ok(Figure {
                shape,
                scale: chosen.scale,
                pace: chosen.pace,
                tools: chosen.tools,
                hold: chosen.hold,
            })
        };
        let mut figures = HashMap::new();
        for person in persons {
            figures.insert(*person, figure(*person)?);
        }
        let stranger = figure(STRANGER)?;
        let mut things = HashMap::new();
        for path in looks.things(exists) {
            let thing = assets.model_there(&path).ok_or_else(|| gone(&path))?;
            things.insert(path, thing);
        }
        Ok(Self {
            files,
            looks,
            figures,
            stranger,
            things,
        })
    }

    fn figure(&self, person: PersonId) -> &Figure {
        self.figures.get(&person).unwrap_or(&self.stranger)
    }

    /// Of the visible model.
    pub fn height(&self, person: PersonId) -> f32 {
        self.figure(person).height()
    }
}

/// Through the wall of a house.
#[derive(Debug, Clone, Copy)]
struct Door {
    /// Level, of length 1.
    into_house: Vec3,
    /// From the place before the door until nothing of them is seen.
    length: f32,
}

impl Door {
    /// The one of a person who is at `at`, if that is before their own door.
    fn of(world: &World, person: PersonId, at: Vec3) -> Option<Self> {
        let people = world.data.people.get(world.map.id)?;
        let home = Vec2::from(people.persons.get(person)?.home?);
        let at = Vec2::new(at.x, at.z);
        if at.distance(home) > AT_HOME {
            return None;
        }
        let to_wall = to_house(&world.map, at)?;
        let into = to_wall.normalize_or_zero();
        (into != Vec2::ZERO).then(|| Self {
            into_house: Vec3::new(into.x, 0.0, into.y),
            length: to_wall.length() + INSIDE,
        })
    }

    /// How far inside they are this long after they came to the door.
    fn going_in(&self, seconds: f64) -> f32 {
        (seconds as f32 * PACE).min(self.length)
    }

    fn seconds(&self) -> f64 {
        f64::from(self.length / PACE)
    }
}

/// From a place to the nearest wall of a house, if there is one close by.
fn to_house(map: &MapDef, at: Vec2) -> Option<Vec2> {
    let to_wall = |obstacle: &Obstacle| {
        let Obstacle::Box {
            center,
            half_extents,
            height,
            rotation,
        } = obstacle
        else {
            return None;
        };
        // As a character's yaw: +z turns towards +x.
        let (sin, cos) = rotation.to_radians().sin_cos();
        let off = at - Vec2::from(*center);
        let own = Vec2::new(off.x * cos - off.y * sin, off.x * sin + off.y * cos);
        let half = Vec2::from(*half_extents);
        let way = own.clamp(-half, half) - own;
        let way = Vec2::new(way.x * cos + way.y * sin, way.y * cos - way.x * sin);
        (*height >= HOUSE && way.length() <= TO_WALL).then_some(way)
    };
    let ways = map.obstacle.iter().filter_map(to_wall);
    ways.min_by(|a, b| a.length().total_cmp(&b.length()))
}

/// All places where somebody sits.
pub fn sitting(people: &People) -> Vec<Vec2> {
    let seats = people.spots.iter().filter(|s| s.pose == Pose::Seat);
    seats
        .flat_map(|spot| spot.places.iter().copied().map(Vec2::from))
        .collect()
}

fn on_seat(people: Option<&People>, at: Vec3) -> bool {
    let at = Vec2::new(at.x, at.z);
    let mut seats = people
        .into_iter()
        .flat_map(|p| p.spots.iter())
        .filter(|spot| spot.pose == Pose::Seat)
        .flat_map(|spot| &spot.places);
    seats.any(|place| at.distance(Vec2::from(*place)) < ON_SEAT)
}

/// How somebody came to be seen, or is no longer.
#[derive(Debug, Clone, Copy)]
enum Passing {
    Door(Door),
    /// Grows or shrinks.
    Size,
}

impl Passing {
    fn seconds(&self) -> f64 {
        match self {
            Self::Door(door) => door.seconds(),
            Self::Size => GROWING,
        }
    }
}

/// One of them from frame to frame.
struct Villager {
    person: PersonId,
    doing: ActivityId,
    /// Where they are drawn, but for a door they are in.
    at: Vec3,
    yaw: f32,
    /// Smoothed, metres per second.
    speed: f32,
    /// Seconds since they last moved.
    still: f32,
    /// How far they sit, from 0 to 1.
    seated: f32,
    /// Metres that they are lifted up for the seat below them, or down.
    raised: f32,
    /// Metres walked, for hops.
    walked: f32,
    clip: String,
    animator: Option<Animator>,
    load: Load,
    /// Only while they stand with a load.
    standing: Option<Standing>,
    /// The hammer has struck in this frame.
    struck: bool,
    /// On the way in, or out; and since when.
    passing: Option<(Passing, f64)>,
}

impl Villager {
    fn new(
        models: &Townsfolk,
        id: EntityId,
        (person, doing): (PersonId, ActivityId),
        at: Vec3,
        yaw: f32,
    ) -> Self {
        let animator = models.figure(person).shape.rig().map(|rig| {
            let mut animator = Animator::new(&rig);
            animator.play(looks::IDLE, PlayMode::Loop, 0.0);
            animator
        });
        let mut new = Self {
            person,
            doing,
            at,
            yaw,
            speed: 0.0,
            still: PAUSE,
            seated: 0.0,
            raised: 0.0,
            walked: 0.0,
            clip: looks::IDLE.to_owned(),
            animator,
            load: Load::default(),
            standing: None,
            struck: false,
            passing: None,
        };
        new.start_somewhere(id);
        new
    }

    /// Not everybody moves in step.
    fn start_somewhere(&mut self, id: EntityId) {
        if let Some(animator) = &mut self.animator {
            let length = animator.rig().clip_duration(&self.clip).unwrap_or(0.0);
            animator.seek((id.0 as f32 * 0.618).fract() * length);
        }
    }

    /// Seen for the first time they do not begin to lift it.
    fn has_a_load_already(&mut self, models: &Townsfolk) {
        let load = models.looks.carried(self.person, self.doing, &self.clip);
        self.load = Load::of(load);
        if let Some(animator) = &mut self.animator {
            if self.clip == looks::CARRY && self.doing != models.looks.walking {
                self.standing = Some(Standing::at_rest(animator));
            }
        }
    }

    /// Goes to where the server has them now.
    fn follow(&mut self, wanted: Vec3, yaw: f32, dt: f32) {
        if dt <= 0.0 {
            return;
        }
        let from = self.at;
        let way = (wanted - from).with_y(0.0);
        let far = way.length();
        let speed = STEP + (far - STEP_LENGTH).max(0.0) * 6.0;
        self.at = if far > JUMP || far <= speed * dt {
            wanted
        } else {
            from + way / far * speed * dt
        };
        let walked = if far > JUMP {
            0.0
        } else {
            ground_distance(from, self.at)
        };
        self.move_on(walked, yaw, dt);
    }

    fn move_on(&mut self, walked: f32, yaw: f32, dt: f32) {
        self.walked += walked;
        self.speed += (walked / dt - self.speed) * (1.0 - (-12.0 * dt).exp());
        self.yaw = lerp_angle(self.yaw, yaw, 1.0 - (-TURN_RATE * dt).exp());
        if self.speed > STANDING {
            self.still = 0.0;
        } else {
            self.still += dt;
        }
    }

    /// Which clip is to be played now.
    fn wanted<'a>(&self, models: &'a Townsfolk, people: Option<&People>) -> Option<&'a str> {
        let figure = models.figure(self.person);
        let has = |clip: &str| figure.has(clip);
        if self.speed > STANDING || self.doing == models.looks.walking {
            let person = people.and_then(|p| p.persons.get(self.person));
            let carries = person.is_some_and(|p| p.carries.is_some());
            let clip = models.looks.walk(self.person, carries, has);
            if self.speed > STANDING || clip == looks::CARRY {
                return Some(clip);
            }
            if self.still < PAUSE {
                return None;
            }
        }
        let seated = on_seat(people, self.at);
        Some(models.looks.doing(self.doing, seated, has))
    }

    fn animate(&mut self, models: &Townsfolk, people: Option<&People>, dt: f32) {
        self.struck = false;
        let wanted = self.wanted(models, people);
        let walks = self.speed > STANDING;
        let Some(animator) = &mut self.animator else {
            return;
        };
        if let Some(clip) = wanted.filter(|clip| *clip != self.clip) {
            animator.play(clip, PlayMode::Loop, FADE);
            clip.clone_into(&mut self.clip);
            self.standing = None;
        }
        let load = models.looks.carried(self.person, self.doing, &self.clip);
        self.load.change(load.as_deref(), dt);
        // On their way they may stop for a moment, see `PAUSE`.
        let stands = self.doing != models.looks.walking || self.still >= PAUSE;
        if self.clip == looks::CARRY && !walks && stands {
            let standing = self.standing.get_or_insert(Standing::Step);
            standing.update(animator, dt);
            return;
        }
        if self.standing.take().is_some() {
            animator.play(&self.clip, PlayMode::Loop, FADE);
        }
        let pace = models.figure(self.person).pace;
        animator.set_speed(if walks {
            (self.speed / pace).min(2.5)
        } else {
            1.0
        });
        let before = animator.time();
        animator.update(dt);
        // Wood is chopped with the same clip, but not on an anvil.
        self.struck = Some(self.doing) == models.looks.anvil
            && self.clip == HAMMER
            && has_passed(STRIKES, before, animator.time());
    }

    /// Onto the seat that is there. `part`: of the way to it, from 0 to 1.
    fn settle(&mut self, models: &Townsfolk, seats: &[Seat], part: f32) {
        let sits = looks::is_seated(&self.clip);
        let away = |seat: &&Seat| seat.at.distance(Vec2::new(self.at.x, self.at.z));
        let seat = seats.iter().filter(|seat| sits && away(seat) < ON_SEAT);
        let seat = seat.min_by(|a, b| away(a).total_cmp(&away(b)));
        let made_for = SEAT * models.figure(self.person).scale;
        let raised = seat.map_or(0.0, |seat| seat.height - self.at.y - made_for);
        self.raised += (raised - self.raised) * part;
        self.seated += (f32::from(u8::from(sits)) - self.seated) * part;
    }

    /// Where the feet are and how much of the full size there is.
    fn seen(&self, leaving: bool, now: f64) -> (Vec3, f32) {
        let Some((passing, start)) = self.passing else {
            return (self.at, 1.0);
        };
        let age = (now - start).max(0.0);
        match passing {
            Passing::Door(door) => {
                let inside = door.going_in(age);
                let inside = if leaving {
                    inside
                } else {
                    door.length - inside
                };
                (self.at + door.into_house * inside, 1.0)
            }
            Passing::Size => {
                let part = (age / GROWING).min(1.0) as f32;
                (self.at, if leaving { 1.0 - part } else { part })
            }
        }
    }
}

/// Everybody who is seen.
#[derive(Default)]
pub struct Villagers {
    here: HashMap<EntityId, Villager>,
    leaving: Vec<Villager>,
    /// Whether this is not the first frame on the map.
    begun: bool,
}

impl Villagers {
    /// Where somebody is drawn, and how much lower the head is than standing.
    pub fn place(&self, id: EntityId) -> Option<(Vec3, f32)> {
        let villager = self.here.get(&id)?;
        let at = villager.at + Vec3::Y * villager.raised;
        Some((at, villager.seated * HEAD_LOWER))
    }

    pub fn places(&self) -> impl Iterator<Item = Vec3> + '_ {
        self.here.values().map(|v| v.at)
    }

    /// Where a hammer has struck in this frame.
    pub fn blows(&self) -> impl Iterator<Item = Vec3> + '_ {
        self.here.values().filter(|v| v.struck).map(|v| v.at)
    }

    pub fn draw(
        &mut self,
        ctx: &mut Context,
        models: &Townsfolk,
        world: &World,
        seats: &[Seat],
        now: f64,
    ) {
        self.advance(models, world, seats, now, ctx.frame_dt());
        for (villager, leaving) in (self.here.values().map(|v| (v, false)))
            .chain(self.leaving.iter().map(|villager| (villager, true)))
        {
            draw(ctx, models, world, villager, villager.seen(leaving, now));
        }
    }

    fn advance(&mut self, models: &Townsfolk, world: &World, seats: &[Seat], now: f64, dt: f32) {
        let people = world.data.people.get(world.map.id);
        let townsfolk = world.entities.iter().filter_map(|(id, entity)| {
            let Kind::Townsperson { person, doing } = entity.kind else {
                return None;
            };
            Some((*id, entity, person, doing))
        });
        let mut present = HashSet::new();
        for (id, entity, person, doing) in townsfolk {
            present.insert(id);
            let (wanted, yaw) = world.drawn(entity, now);
            let begun = self.begun;
            // Who is seen for the first time sits already.
            let settling = if self.here.contains_key(&id) {
                1.0 - (-SETTLING * dt).exp()
            } else {
                1.0
            };
            let villager = self.here.entry(id).or_insert_with(|| {
                let mut new = Villager::new(models, id, (person, doing), wanted, yaw);
                if begun {
                    // Somebody who does something there was there before.
                    let door =
                        (doing == models.looks.walking).then(|| Door::of(world, person, wanted));
                    let passing = door.flatten().map_or(Passing::Size, Passing::Door);
                    if let Passing::Door(door) = passing {
                        new.yaw = facing(-door.into_house);
                    }
                    new.passing = Some((passing, now));
                }
                if let Some(clip) = new.wanted(models, people) {
                    if let Some(animator) = &mut new.animator {
                        animator.play(clip, PlayMode::Loop, 0.0);
                    }
                    clip.clone_into(&mut new.clip);
                    new.start_somewhere(id);
                }
                new.has_a_load_already(models);
                new
            });
            villager.doing = doing;
            let over = |(passing, start): &(Passing, f64)| now - start >= passing.seconds();
            if villager.passing.as_ref().is_some_and(over) {
                villager.passing = None;
            }
            villager.follow(wanted, yaw, dt);
            villager.at = world.on_ground(villager.at);
            if matches!(villager.passing, Some((Passing::Door(_), _))) {
                villager.speed = villager.speed.max(PACE);
            }
            villager.animate(models, people, dt);
            villager.settle(models, seats, settling);
        }
        for (_, mut gone) in self.here.extract_if(|id, _| !present.contains(id)) {
            let door = Door::of(world, gone.person, gone.at);
            gone.passing = Some((door.map_or(Passing::Size, Passing::Door), now));
            self.leaving.push(gone);
        }
        self.leaving.retain(|v| {
            v.passing
                .is_some_and(|(p, start)| now - start < p.seconds())
        });
        for gone in &mut self.leaving {
            if let Some((Passing::Door(door), _)) = gone.passing {
                if dt > 0.0 {
                    gone.move_on(PACE * dt, facing(door.into_house), dt);
                }
            }
            gone.animate(models, people, dt);
        }
        self.begun = true;
    }
}

/// Whether a clip that repeats has come past a moment between two others.
fn has_passed(moment: f32, before: f32, now: f32) -> bool {
    if now >= before {
        before < moment && moment <= now
    } else {
        before < moment || moment <= now
    }
}

fn facing(direction: Vec3) -> f32 {
    yaw_towards(Vec3::ZERO, direction).unwrap_or(0.0)
}

fn draw(
    ctx: &mut Context,
    models: &Townsfolk,
    world: &World,
    villager: &Villager,
    (feet, size): (Vec3, f32),
) {
    if size <= 0.01 {
        return;
    }
    let figure = models.figure(villager.person);
    // On a slope both feet are on the ground, which is also that of bridges.
    let ground = |x: f32, z: f32| world.collision.height_at(feet.x + x, feet.z + z);
    let reach = 0.3;
    let slope = Vec2::new(
        ground(reach, 0.0) - ground(-reach, 0.0),
        ground(0.0, reach) - ground(0.0, -reach),
    ) / (2.0 * reach);
    // Beside a wall or the edge of a pier it is no slope.
    let deeper = slope.length().min(1.0) * STANCE * (1.0 - villager.seated);
    let feet = feet + Vec3::Y * villager.raised;
    let turned = Mat4::from_rotation_y(villager.yaw);
    let scaled = Mat4::from_scale(Vec3::splat(figure.scale * size));
    match (&figure.shape, &villager.animator) {
        (Shape::Animated(model), Some(animator)) => {
            let Some(model) = model.get() else {
                return;
            };
            let transform = Mat4::from_translation(feet - Vec3::Y * deeper) * turned * scaled;
            ctx.draw_animated(&model, animator, transform, Color::WHITE);
            let tool = models.looks.tool(villager.doing, &villager.clip);
            let thing = |path: &String| models.things.get(path).and_then(Handle::get);
            let tool = tool.as_ref().and_then(thing);
            if let (Some(tool), Some(hand)) = (tool, animator.joint(HAND)) {
                let size = Mat4::from_scale(Vec3::splat(figure.tools));
                ctx.draw(&tool, transform * hand * size, Color::WHITE);
            }
            let load = villager.load.model.as_ref();
            let load = load.and_then(thing);
            let part = villager.load.part;
            let place = carrying::between_hands(animator, figure.hold, part);
            if let (Some(load), Some(place), true) = (load, place, part > 0.01) {
                ctx.draw(&load, transform * place, Color::WHITE);
            }
        }
        (Shape::Still(mesh), _) => {
            let Some(mesh) = mesh.get() else {
                return;
            };
            let (high, far) = HOP;
            let hop = if villager.speed > STANDING {
                (villager.walked / far * std::f32::consts::PI).sin().abs() * high
            } else {
                0.0
            };
            // Four feet: it lies along the slope.
            let transform = Mat4::from_translation(feet + Vec3::Y * hop)
                * land::sheared(slope.clamp_length_max(0.6))
                * turned
                * scaled;
            ctx.draw(&mesh, transform, Color::WHITE);
        }
        _ => {}
    }
}

/// What they are, as it is written under their name.
pub fn role<'a>(world: &'a World, entity: &Entity) -> Option<&'a str> {
    let Kind::Townsperson { person, .. } = &entity.kind else {
        return None;
    };
    let people = world.data.people.get(world.map.id)?;
    people.persons.get(*person).map(|p| p.role.as_str())
}

#[cfg(test)]
mod tests;
