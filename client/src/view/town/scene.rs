//! Everything that stands in a designed town, and how much of it is drawn.

use std::cell::Cell;
use std::collections::{HashMap, HashSet};

use engine::{Color, Context, Mat4, Mesh, MeshData, ModelError, Ray, Sway, Vec2, Vec3};

use super::super::lamps::{self, Lantern};
use super::super::props::Props;
use super::super::raycast;
use super::super::smoke::Rising;
use super::models::{self, TownModel};
use super::seats::{self, Seat};
use super::{Design, Thing};

/// The sails of the windmill turn around their Z axis.
const SAILS: &str = "mill_sails";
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
/// Brightness of a lit window next to white, at night.
const PANE: Color = Color::linear(0.72, 0.31, 0.085);
/// Things with these names have a box around them in which nobody can walk, but one sees
/// through them: over the counter of a stall, below its cloth.
const OPEN: [&str; 5] = [
    "stall_",
    "market_stall",
    "market_barrow",
    "net_rack",
    "fish_rack",
];
/// Part of the houses in which somebody is up.
const AWAKE: f32 = 0.75;

struct Placed {
    transform: Mat4,
    /// A ball around it.
    middle: Vec3,
    radius: f32,
    /// Whether light is in its windows.
    awake: bool,
}

struct Kind {
    model: TownModel,
    /// Nothing solid in a crown: it is hidden while it covers the player.
    is_tree: bool,
    is_sails: bool,
    places: Vec<Placed>,
}

pub struct TownScene {
    kinds: Vec<Kind>,
    /// Of the places where somebody sits.
    pub seats: Vec<Seat>,
    /// Where things stand that one sees through.
    pub open: Vec<Vec2>,
    /// Of the sails.
    angle: Cell<f32>,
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
}

impl TownScene {
    /// `sitting`: the places where somebody sits.
    pub fn new(
        ctx: &Context,
        props: &Props,
        design: &Design,
        sitting: &[Vec2],
    ) -> Result<Self, ModelError> {
        let start = std::time::Instant::now();
        let mut placed: HashMap<&str, Vec<&Thing>> = HashMap::new();
        for thing in &design.things {
            placed.entry(thing.model()).or_default().push(thing);
        }
        let mut names: Vec<_> = placed
            .keys()
            .map(|name| (*name, sway(design, name)))
            .collect();
        names.sort_by_key(|(name, _)| *name);
        let folder = props.assets.join("models");
        let near: HashSet<&str> = seats::near(design, sitting).map(Thing::model).collect();
        let mut models = models::load(ctx, &folder, &props.pictures, &names, &near)?;
        let shapes: HashMap<&str, MeshData> = models
            .iter_mut()
            .zip(&names)
            .filter_map(|(model, (name, _))| Some((*name, model.shape.take()?)))
            .collect();
        let seats = seats::measure(design, sitting, |name| shapes.get(name));
        let stands = |thing: &Thing| Vec2::new(thing.place().x, thing.place().z);
        let is_open = |thing: &&Thing| OPEN.iter().any(|name| thing.model().starts_with(name));
        let open = design.things.iter().filter(is_open).map(stands).collect();
        let kinds = models.into_iter().zip(&names).map(|(model, (name, _))| {
            let (low, high) = model.bounds;
            let things = placed.get(name).into_iter().flatten();
            let places = things.map(|thing| {
                let transform = thing.transform();
                let longest = transform.x_axis.length().max(transform.y_axis.length());
                Placed {
                    transform,
                    middle: transform.transform_point3((low + high) * 0.5),
                    radius: (high - low).length() * 0.5 * longest,
                    awake: is_awake(thing.place()),
                }
            });
            Kind {
                is_tree: name.starts_with("tree"),
                is_sails: *name == SAILS,
                places: places.collect(),
                model,
            }
        });
        let kinds: Vec<Kind> = kinds.collect();
        let things = design.things.len();
        tracing::info!(things, models = kinds.len(), took = ?start.elapsed(), "furnished the town");
        Ok(Self {
            kinds,
            seats,
            open,
            angle: Cell::new(AT_REST),
        })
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
        let speed = TURNING.0 + (TURNING.1 - TURNING.0) * now.wind.clamp(0.0, 1.0);
        let angle = (self.angle.get() + speed * now.passed) % std::f32::consts::TAU;
        self.angle.set(angle);
        let turned = Mat4::from_rotation_z(angle);
        let glass_look = lamps::glass_look(ctx, now.lit);
        let night = now.lit.unwrap_or(0.0).abs();
        for kind in &self.kinds {
            let visible = kind.places.iter().filter_map(|placed| {
                let size = shown(placed, now)?;
                if kind.is_tree && covers(placed, now) {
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

fn sway(design: &Design, name: &str) -> Option<Sway> {
    let [strength, flutter, root] = design.sways.get(name)?.sway?;
    Some(Sway {
        strength,
        flutter,
        root: (root > 0.0).then_some(root),
        ..Sway::default()
    })
}

/// How large a thing is drawn, as a part of its size. `None`: not at all.
fn shown(placed: &Placed, now: &Moment) -> Option<f32> {
    if placed.radius > ALWAYS {
        return Some(1.0);
    }
    let reach = (placed.radius * SEEN).clamp(SEEN_METRES.0, SEEN_METRES.1) * now.farther;
    let part = placed.middle.distance(now.sight.origin) / reach;
    let size = (1.0 - part) / (1.0 - SHRINKS);
    (size > 0.05).then_some(size.min(1.0))
}

/// Whether the crown of a tree is between the camera and the player.
fn covers(tree: &Placed, now: &Moment) -> bool {
    let foot = tree.transform.w_axis.truncate();
    let radius = tree.radius * 0.6;
    raycast::cylinder(&now.sight, foot, radius, tree.radius * 1.8).is_some_and(|d| d < now.distance)
}

/// Lanterns on brackets hang close to a wall.
fn is_hung(model: &TownModel) -> bool {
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

    fn placed(radius: f32) -> Placed {
        Placed {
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
        };
        let barrel = placed(0.6);
        assert_eq!(shown(&barrel, &from(20.0)), Some(1.0));
        let far = shown(&barrel, &from(54.0)).unwrap();
        assert!(far > 0.05 && far < 0.8);
        assert_eq!(shown(&barrel, &from(60.0)), None);
        assert_eq!(shown(&placed(6.0), &from(400.0)), Some(1.0));
    }
}
