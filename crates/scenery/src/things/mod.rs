//! The things of a map, instances of components: what each of them does, and how much of
//! it is drawn.

mod models;
mod seats;

use std::cell::Cell;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::Arc;

use assets::{Maker, Reader};
use engine::{Color, Context, Mat4, Mesh, MeshData, ModelError, Ray, Sway, Vec2, Vec3};

use gamedata::map::component::Behaviour;
use gamedata::map::place::Placed;

use super::lamps::{self, Lantern};
use super::land::Land;
use super::props::Props;
use super::raycast;
use super::smoke::Rising;
pub use models::Models;
use models::{ThingModel, Wanted};
pub use seats::{near as near_seats, Seat};

/// Radians in a second without and with the strongest wind.
const TURNING: (f32, f32) = (0.22, 1.5);
/// Where they stand in pictures of scripts: not like a cross.
const AT_REST: f32 = 0.35;
/// A thing is drawn up to this many times its size away, but at least and at most so
/// many metres. From the first part of that on it shrinks.
const SEEN: f32 = 95.0;
const SEEN_METRES: (f32, f32) = (28.0, 170.0);
const SHRINKS: f32 = 0.88;
/// What is larger than this in metres is always drawn: houses, walls, trees.
const ALWAYS: f32 = 2.4;
/// Lights: on posts, at houses, fires, and what falls out of a window.
const POST: f32 = 1.0;
const AT_WALL: f32 = 0.45;
const FIRE: f32 = 1.3;
const WINDOW: f32 = 0.3;
/// How far in front of a window its light is, so that it does not shine on its frame.
const BEFORE_WINDOW: f32 = 0.55;
/// Metres: what is not larger is found under the mouse by the box around it.
const SMALL: f32 = 0.9;
/// Brightness of a lit window next to white, at night.
const PANE: Color = Color::linear(0.72, 0.31, 0.085);
/// Part of the houses in which somebody is up.
const AWAKE: f32 = 0.75;

/// Where one of a kind stands.
struct Stands {
    /// The number of the thing.
    n: u32,
    transform: Mat4,
    /// A ball around it.
    middle: Vec3,
    radius: f32,
    /// Whether light is in its windows.
    awake: bool,
}

struct Kind {
    model: Arc<ThingModel>,
    /// Nothing solid in a crown: it is hidden while it covers the player.
    is_tree: bool,
    is_sails: bool,
    places: Vec<Stands>,
}

/// The default has none.
#[derive(Default)]
pub struct ThingScene {
    kinds: Vec<Kind>,
    /// Of the places where somebody sits.
    pub seats: Vec<Seat>,
    /// Where things stand that one sees through.
    pub open: Vec<Vec2>,
    /// Of the sails.
    angle: Cell<f32>,
    /// What is drawn by others, only to be found under the mouse.
    elsewhere: Vec<Kind>,
    /// By the number of a thing, where it is in the kinds and then in `elsewhere`.
    numbers: HashMap<u32, Vec<(usize, usize)>>,
}

/// How the things are to be drawn now.
pub struct Moment {
    /// From the camera to the player, and how far that is.
    pub sight: Ray,
    pub distance: f32,
    /// Factor on how far small things are drawn.
    pub farther: f32,
    /// How far the lanterns are lit, as for [`lamps::glass_look`].
    pub lit: Option<f32>,
    /// 0 to 1.
    pub wind: f32,
    /// Seconds since the last picture; 0 while time stands still.
    pub passed: f32,
    /// Metres from which on not even houses are seen.
    pub horizon: f32,
}

/// What makes things look the same: a model, how it moves in the wind, and what it does.
type Look = (Arc<str>, Option<[u32; 3]>, Option<Behaviour>);

/// `None`: nothing is drawn of it.
fn look(thing: &Placed) -> Option<Look> {
    let sway = thing.sway.map(|sway| sway.map(f32::to_bits));
    Some((thing.model.clone()?, sway, thing.behaviour))
}

/// From the axes of the model to the map. Fences climb: every metre along them they are
/// higher by the slope, with their posts still upright, and a little longer.
pub fn transform(thing: &Placed) -> Mat4 {
    let mut climb = Mat4::IDENTITY;
    climb.x_axis.y = thing.slope;
    let scale = thing.scale;
    Mat4::from_translation(thing.at.into())
        * Mat4::from_rotation_y(thing.yaw.to_radians())
        * climb
        * Mat4::from_scale(Vec3::new(scale * thing.stretch, scale, scale))
}

/// Where things stand that one sees through: over the counter of a stall, below its cloth.
pub fn open_ones<'a>(things: impl Iterator<Item = &'a Placed>) -> Vec<Vec2> {
    let open = things.filter(|thing| {
        let does = thing.behaviour;
        matches!(does, Some(Behaviour::Stall | Behaviour::MarketStall))
    });
    open.map(stands_at).collect()
}

pub fn stands_at(thing: &Placed) -> Vec2 {
    Vec2::new(thing.at[0], thing.at[2])
}

impl Stands {
    fn new(thing: &Placed, model: &ThingModel) -> Self {
        let (low, high) = model.bounds;
        let transform = transform(thing);
        let longest = transform.x_axis.length().max(transform.y_axis.length());
        Self {
            n: thing.n,
            transform,
            middle: transform.transform_point3((low + high) * 0.5),
            radius: (high - low).length() * 0.5 * longest,
            awake: is_awake(thing.at.into()),
        }
    }
}

impl ThingScene {
    /// `sitting`: the places where somebody sits. `elsewhere`: things that are drawn by
    /// others.
    pub fn new(
        gpu: &dyn Maker,
        (props, files): (&Props, &Reader),
        things: &[&Placed],
        land: &Land,
        sitting: &[Vec2],
        elsewhere: &[&Placed],
    ) -> Result<Self, ModelError> {
        let start = std::time::Instant::now();
        let mut placed: BTreeMap<Look, Vec<&Placed>> = BTreeMap::new();
        for thing in things {
            if let Some(look) = look(thing) {
                placed.entry(look).or_default().push(thing);
            }
        }
        let near: Vec<&Placed> = seats::near(things, sitting).collect();
        let shapes: HashSet<&str> = near.iter().filter_map(|t| t.model.as_deref()).collect();
        let mut wanted: Vec<Wanted> = placed
            .keys()
            .map(|(model, moves, _)| Wanted {
                model,
                sway: moves.map(sway),
                shape: shapes.contains(&**model),
            })
            .collect();
        let kinds_of = wanted.len();
        // What others draw is only to be found under the mouse.
        let elsewhere = elsewhere.iter().filter(|_| props.models.shapes);
        let elsewhere = elsewhere.filter_map(|thing| Some((*thing, thing.model.as_ref()?)));
        let elsewhere: Vec<(&Placed, &Arc<str>)> = elsewhere.collect();
        wanted.extend(elsewhere.iter().map(|(_, model)| Wanted {
            model,
            sway: None,
            shape: true,
        }));
        let mut models = props.models.get(gpu, files, &wanted)?;
        let others = models.split_off(kinds_of);
        let shape = |name: &str| {
            let mut known = models.iter().zip(&wanted);
            known.find_map(|(model, w)| model.shape.as_ref().filter(|_| **w.model == *name))
        };
        let seats = seats::measure(&near, land, sitting, shape);
        let open = open_ones(things.iter().copied());
        let kinds = models.into_iter().zip(&placed);
        let kinds = kinds.map(|(model, ((_, _, does), things))| {
            let places = things.iter().map(|thing| Stands::new(thing, &model));
            Kind {
                is_tree: *does == Some(Behaviour::Tree),
                is_sails: *does == Some(Behaviour::Sails),
                places: places.collect(),
                model,
            }
        });
        let kinds: Vec<Kind> = kinds.collect();
        let others = others.into_iter().zip(&elsewhere);
        let others = others.map(|(model, (thing, _))| Kind {
            is_tree: false,
            is_sails: false,
            places: vec![Stands::new(thing, &model)],
            model,
        });
        let others: Vec<Kind> = others.collect();
        let mut numbers: HashMap<u32, Vec<(usize, usize)>> = HashMap::new();
        for (k, kind) in kinds.iter().chain(&others).enumerate() {
            for (i, placed) in kind.places.iter().enumerate() {
                numbers.entry(placed.n).or_default().push((k, i));
            }
        }
        tracing::info!(things = things.len(), models = kinds.len(), took = ?start.elapsed(), "placed the things");
        Ok(Self {
            kinds,
            seats,
            open,
            angle: Cell::new(AT_REST),
            elsewhere: others,
            numbers,
        })
    }

    /// Whether nothing stands there.
    pub fn is_empty(&self) -> bool {
        self.numbers.is_empty()
    }

    /// Goes on turning where the scene before it was.
    pub fn go_on_from(&self, before: &Self) {
        self.angle.set(before.angle.get());
    }

    fn parts(&self, n: u32) -> impl Iterator<Item = (&Kind, &Stands)> {
        let parts = self.numbers.get(&n).into_iter().flatten();
        parts.filter_map(|(k, i)| {
            let elsewhere = k.checked_sub(self.kinds.len());
            let kind = match elsewhere {
                Some(k) => self.elsewhere.get(k),
                None => self.kinds.get(*k),
            }?;
            Some((kind, kind.places.get(*i)?))
        })
    }

    /// The boxes around the parts of a thing: from the axes of each to the map, and its
    /// smallest and largest corner there.
    pub fn boxes(&self, n: u32) -> impl Iterator<Item = (Mat4, Vec3, Vec3)> + '_ {
        let parts = self.parts(n);
        parts.map(|(kind, placed)| (placed.transform, kind.model.bounds.0, kind.model.bounds.1))
    }

    /// A ball around every part of every thing: its number, the middle and the radius.
    pub fn balls(&self) -> impl Iterator<Item = (u32, Vec3, f32)> + '_ {
        let kinds = self.kinds.iter().chain(&self.elsewhere);
        kinds.flat_map(|kind| kind.places.iter().map(|p| (p.n, p.middle, p.radius)))
    }

    /// The first thing that a ray meets, and how far away it is. Needs the shapes of the
    /// models, see [`Models::shapes`]. What is small counts with the box around it.
    pub fn first_on(&self, ray: &Ray) -> Option<(u32, f32)> {
        let mut first: Option<(u32, f32)> = None;
        for kind in self.kinds.iter().chain(&self.elsewhere) {
            let (low, high) = kind.model.bounds;
            for placed in &kind.places {
                if ray.intersect_sphere(placed.middle, placed.radius).is_none() {
                    continue;
                }
                let nearest = first.map_or(f32::INFINITY, |(_, distance)| distance);
                // Not made one metre long again: so the distances are those of the map.
                let back = placed.transform.inverse();
                let inside = Ray {
                    origin: back.transform_point3(ray.origin),
                    direction: back.transform_vector3(ray.direction),
                };
                let Some(near) = raycast::cuboid(&inside, low, high) else {
                    continue;
                };
                if near >= nearest {
                    continue;
                }
                let hit = match &kind.model.shape {
                    Some(shape) if placed.radius > SMALL => raycast::first_face(&inside, shape),
                    _ => Some(near),
                };
                if let Some(hit) = hit.filter(|hit| *hit < nearest) {
                    first = Some((placed.n, hit));
                }
            }
        }
        first
    }

    /// Everything that takes or throws light, if it does not turn.
    pub fn things(&self) -> impl Iterator<Item = (Mesh, Mat4, Color)> + '_ {
        // Flowers are as thin as grass.
        let kinds = self.kinds.iter();
        let solid = kinds.filter(|k| !k.is_sails && (!k.model.sways || k.is_tree));
        solid.flat_map(|kind| {
            let mesh = &kind.model.mesh;
            let places = kind.places.iter();
            places.map(move |p| (mesh.clone(), p.transform, Color::WHITE))
        })
    }

    /// The shapes of all roofs.
    pub fn shelters(&self) -> impl Iterator<Item = (std::sync::Arc<MeshData>, Mat4)> + '_ {
        self.kinds.iter().filter(|k| !k.is_sails).flat_map(|kind| {
            let shape = kind.model.shelter.iter();
            shape.flat_map(|shape| kind.places.iter().map(|p| (shape.clone(), p.transform)))
        })
    }

    pub fn lanterns(&self) -> Vec<Lantern> {
        let mut lanterns = Vec::new();
        for kind in &self.kinds {
            let model = &kind.model;
            let at_wall = if model.marked("window").next().is_some() || is_hung(model) {
                AT_WALL
            } else {
                POST
            };
            for placed in &kind.places {
                let mut add = |places: &mut dyn Iterator<Item = Vec3>, strength: f32, fire| {
                    lanterns.extend(places.map(|at| Lantern {
                        place: placed.transform.transform_point3(at),
                        strength,
                        fire,
                    }));
                };
                add(&mut model.marked("lantern"), at_wall, false);
                add(&mut model.marked("fire"), FIRE, true);
                if placed.awake {
                    // One for a house: the panes show the others.
                    let mut before = model.marked("window").take(1).map(|at| {
                        let out = if at.x.abs() > at.z.abs() * 1.6 {
                            Vec3::X * at.x.signum()
                        } else {
                            Vec3::Z * at.z.signum()
                        };
                        at + out * BEFORE_WINDOW
                    });
                    add(&mut before, WINDOW, false);
                }
            }
        }
        lanterns
    }

    /// Where smoke, flames and sparks rise.
    pub fn rising(&self) -> Vec<(Rising, Vec3)> {
        let kinds = [
            ("smoke", Rising::Smoke),
            ("fire", Rising::Flames),
            ("sparks", Rising::Sparks),
        ];
        let mut all = Vec::new();
        for (mark, rising) in kinds {
            for kind in &self.kinds {
                for placed in &kind.places {
                    let marked = kind.model.marked(mark);
                    all.extend(marked.map(|at| (rising, placed.transform.transform_point3(at))));
                }
            }
        }
        all
    }

    pub fn draw(&self, ctx: &mut Context, now: &Moment) {
        let angle = turned_on(self.angle.get(), now);
        self.angle.set(angle);
        self.draw_turned(ctx, now, angle);
    }

    /// `angle`: of the sails, see [`turned_on`].
    pub fn draw_turned(&self, ctx: &mut Context, now: &Moment, angle: f32) {
        let turned = Mat4::from_rotation_z(angle);
        let glass_look = lamps::glass_look(ctx, now.lit);
        let night = now.lit.unwrap_or(0.0).abs();
        for kind in &self.kinds {
            let visible = kind.places.iter().filter_map(|placed| {
                let size = shown(placed, now)?;
                if kind.is_tree && covers(&kind.model, placed, now) {
                    return None;
                }
                Some(if kind.is_sails {
                    placed.transform * turned
                } else if size < 1.0 {
                    placed.transform * Mat4::from_scale(Vec3::splat(size))
                } else {
                    placed.transform
                })
            });
            let model = &kind.model;
            ctx.draw_instanced(&model.mesh, visible.clone().map(|at| (at, Color::WHITE)));
            if let Some(glass) = &model.glass {
                ctx.draw_instanced(glass, visible.map(|at| (at, glass_look)));
            }
            if let Some(panes) = model.panes.as_ref().filter(|_| night > 0.05) {
                let awake = kind.places.iter().filter(|p| p.awake);
                let look = PANE.scaled(night / ctx.emissive_strength().max(1.0));
                ctx.draw_instanced(panes, awake.map(|p| (p.transform, look)));
            }
        }
    }
}

/// How far sails are turned that were at this angle in the picture before.
pub fn turned_on(angle: f32, now: &Moment) -> f32 {
    let speed = TURNING.0 + (TURNING.1 - TURNING.0) * now.wind.clamp(0.0, 1.0);
    (angle + speed * now.passed) % std::f32::consts::TAU
}

/// The models of all these things, loaded at once and kept as long as somebody has the
/// list: what stands there later has not to wait for them.
pub fn all_models(
    gpu: &dyn Maker,
    (props, files): (&Props, &Reader),
    things: &[Placed],
) -> Result<AllModels, ModelError> {
    let mut looks: BTreeMap<Look, Vec<usize>> = BTreeMap::new();
    for (i, thing) in things.iter().enumerate() {
        if let Some(look) = look(thing) {
            looks.entry(look).or_default().push(i);
        }
    }
    let wanted = looks.keys().map(|(model, moves, _)| Wanted {
        model,
        sway: moves.map(sway),
        shape: false,
    });
    let wanted: Vec<Wanted> = wanted.collect();
    let models = props.models.get(gpu, files, &wanted)?;
    let mut forges = Vec::new();
    for (model, places) in models.iter().zip(looks.values()) {
        for at in model.marked("sparks") {
            let places = places.iter().map(|i| transform(&things[*i]));
            forges.extend(places.map(|place| place.transform_point3(at)));
        }
    }
    Ok(AllModels {
        forges,
        _models: models,
    })
}

pub struct AllModels {
    /// Where sparks rise.
    pub forges: Vec<Vec3>,
    _models: Vec<Arc<ThingModel>>,
}

fn sway(numbers: [u32; 3]) -> Sway {
    let [strength, flutter, root] = numbers.map(f32::from_bits);
    Sway {
        strength,
        flutter,
        root: (root > 0.0).then_some(root),
        ..Sway::default()
    }
}

/// How large a thing is drawn, as a part of its size. `None`: not at all.
fn shown(placed: &Stands, now: &Moment) -> Option<f32> {
    let distance = placed.middle.distance(now.sight.origin);
    if placed.radius > ALWAYS {
        return (distance < now.horizon + placed.radius).then_some(1.0);
    }
    let reach = (placed.radius * SEEN).clamp(SEEN_METRES.0, SEEN_METRES.1) * now.farther;
    let part = distance / reach;
    let size = (1.0 - part) / (1.0 - SHRINKS);
    (size > 0.05).then_some(size.min(1.0))
}

/// Whether the crown of a tree is between the camera and the player.
fn covers(model: &ThingModel, tree: &Stands, now: &Moment) -> bool {
    // A crown without its trunk begins higher up.
    let low = Vec3::Y * model.bounds.0.y.max(0.0);
    let foot = tree.transform.transform_point3(low);
    let radius = tree.radius * 0.6;
    raycast::cylinder(&now.sight, foot, radius, tree.radius * 1.8).is_some_and(|d| d < now.distance)
}

/// Lanterns on brackets hang close to a wall.
fn is_hung(model: &ThingModel) -> bool {
    // Nothing of it stands on the ground in front of its wall.
    model.bounds.0.y > 0.3 || model.bounds.1.y < 0.3
}

/// The same houses for everybody: by where they stand.
fn is_awake(at: Vec3) -> bool {
    let mixed = (at.x * 12.9898 + at.z * 78.233).sin() * 43758.547;
    mixed - mixed.floor() < AWAKE
}

#[cfg(test)]
mod tests {
    use super::*;

    fn placed(radius: f32) -> Stands {
        Stands {
            n: 1,
            transform: Mat4::IDENTITY,
            middle: Vec3::ZERO,
            radius,
            awake: false,
        }
    }

    #[test]
    fn small_things_shrink_away_and_houses_stay() {
        let from = |distance: f32| Moment {
            sight: Ray {
                origin: Vec3::X * distance,
                direction: Vec3::NEG_X,
            },
            distance: 1.0,
            farther: 1.0,
            lit: None,
            wind: 0.0,
            passed: 0.0,
            horizon: f32::INFINITY,
        };
        let barrel = placed(0.6);
        assert_eq!(shown(&barrel, &from(20.0)), Some(1.0));
        let far = shown(&barrel, &from(54.0)).unwrap();
        assert!(far > 0.05 && far < 0.8);
        assert_eq!(shown(&barrel, &from(60.0)), None);
        assert_eq!(shown(&placed(6.0), &from(400.0)), Some(1.0));
    }
}
