//! From things to where all of it stands: the one place that works out obstacles, marks
//! and heights, for server, client, bots, tools and the editor.
//!
//! Everybody has to get identical numbers from identical files, on every platform:
//! only `+ - * /` and [`sin_cos_degrees`] are used here, as in [`crate::terrain`].

use std::sync::Arc;

use super::component::{Behaviour, Component, Components, Mark, Solid, Sway};
use super::file::Thing;
use crate::{sin_cos_degrees, Obstacle, Terrain};

/// A component where it stands, with what its instance changes. A thing with parts is
/// several of these.
#[derive(Debug, Clone)]
pub struct Placed {
    /// The number of the thing.
    pub n: u32,
    pub component: Arc<Component>,
    /// x, height, z.
    pub at: [f32; 3],
    /// Degrees; +z turns towards +x.
    pub yaw: f32,
    pub scale: f32,
    pub slope: f32,
    pub stretch: f32,
    /// Path under `assets/`.
    pub model: Option<Arc<str>>,
    pub sway: Option<Sway>,
    pub behaviour: Option<Behaviour>,
    pub solid: Vec<Solid>,
}

/// A place and a direction on the map.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Spot {
    pub at: [f32; 2],
    pub yaw: f32,
}

/// Something in the way, and what it belongs to.
#[derive(Debug, Clone)]
pub struct Blocker {
    pub obstacle: Obstacle,
    /// Only in the way of the people of the map.
    pub soft: bool,
    /// The number of the thing; None for a wall.
    pub thing: Option<u32>,
}

/// The height of the ground for feet.
pub fn ground(terrain: Option<&Terrain>, [x, z]: [f32; 2]) -> f32 {
    terrain.map_or(0.0, |t| t.heights().height_at(x, z))
}

/// Of a turn, so that equal directions are equal numbers: above -180 up to 180.
fn whole_turns_off(degrees: f32) -> f32 {
    let rest = degrees % 360.0;
    if rest > 180.0 {
        rest - 360.0
    } else if rest <= -180.0 {
        rest + 360.0
    } else {
        rest
    }
}

impl Placed {
    /// From the axes of the model to the map.
    pub fn to_map(&self, [x, z]: [f32; 2]) -> [f32; 2] {
        let (sin, cos) = sin_cos_degrees(self.yaw);
        let (x, z) = (x * self.scale * self.stretch, z * self.scale);
        [
            self.at[0] + x * cos + z * sin,
            self.at[2] - x * sin + z * cos,
        ]
    }

    /// The way back.
    pub fn from_map(&self, [x, z]: [f32; 2]) -> [f32; 2] {
        let (sin, cos) = sin_cos_degrees(self.yaw);
        let (x, z) = (x - self.at[0], z - self.at[2]);
        [
            (x * cos - z * sin) / (self.scale * self.stretch),
            (x * sin + z * cos) / self.scale,
        ]
    }

    /// What it blocks. A thing that is larger blocks more; `stretch` counts along its x.
    pub fn obstacles(&self) -> impl Iterator<Item = Blocker> + '_ {
        let scale = self.scale;
        self.solid.iter().map(move |solid| {
            let place = self.to_map(solid.center());
            let obstacle = match solid {
                Solid::Box {
                    half,
                    height,
                    yaw,
                    rigid,
                    ..
                } => {
                    let stretch = if *rigid { 1.0 } else { self.stretch };
                    // Along the axis that the box lies on; at others it is only about right.
                    let along = half[0] * scale;
                    let across = half[1] * scale;
                    let turned = (yaw % 180.0).abs();
                    let half = if (45.0..135.0).contains(&turned) {
                        [along, across * stretch]
                    } else {
                        [along * stretch, across]
                    };
                    Obstacle::Box {
                        center: place,
                        half_extents: half,
                        height: height * scale,
                        rotation: whole_turns_off(self.yaw + yaw),
                    }
                }
                Solid::Cylinder { radius, height, .. } => Obstacle::Cylinder {
                    center: place,
                    radius: radius * scale,
                    height: height * scale,
                },
            };
            Blocker {
                obstacle,
                soft: solid.is_soft(),
                thing: Some(self.n),
            }
        })
    }

    /// The places of a mark, the main one first.
    pub fn spots(&self, mark: &Mark) -> Vec<Spot> {
        let places = [mark.at].into_iter().chain(mark.beside.iter().copied());
        let yaw = whole_turns_off(self.yaw + mark.yaw);
        let spots = places.map(|at| Spot {
            at: self.to_map(at),
            yaw,
        });
        spots.collect()
    }
}

/// What a thing consists of, the thing itself first. Empty if there is no such component.
pub fn place(thing: &Thing, components: &Components, terrain: Option<&Terrain>) -> Vec<Placed> {
    let Some(component) = components.get(thing.is) else {
        return Vec::new();
    };
    let [x, z] = thing.at;
    let set = &thing.set;
    let whole = Placed {
        n: thing.n,
        component: component.clone(),
        at: [x, ground(terrain, thing.at) + thing.lift, z],
        yaw: thing.yaw,
        scale: thing.scale,
        slope: thing.slope,
        stretch: thing.stretch,
        model: match &set.model {
            Some(model) => Some(Arc::from(model.as_str())),
            None => component.model.clone(),
        },
        sway: set.sway.or(component.sway),
        behaviour: set.behaviour.or(component.behaviour),
        solid: set.solid.as_ref().unwrap_or(&component.solid).clone(),
    };
    let mut all = vec![whole];
    // Parts of parts come after them. `Components` has checked that this ends.
    let mut next = 0;
    while let Some(outer) = all.get(next).cloned() {
        for part in &outer.component.parts {
            let Some(component) = components.get(part.is) else {
                continue;
            };
            let [x, z] = outer.to_map(part.at);
            let climb = part.at[0] * outer.scale * outer.stretch * outer.slope;
            all.push(Placed {
                n: thing.n,
                component: component.clone(),
                at: [x, outer.at[1] + part.lift * outer.scale + climb, z],
                yaw: outer.yaw + part.yaw,
                scale: outer.scale * part.scale,
                slope: 0.0,
                stretch: 1.0,
                model: component.model.clone(),
                sway: component.sway,
                behaviour: component.behaviour,
                solid: component.solid.clone(),
            });
        }
        next += 1;
    }
    all
}

/// Everything in the way on a map: the solids of its things and its walls. What has its
/// middle outside of the map is left out, for nobody gets there.
pub fn blockers<'a>(
    placed: impl IntoIterator<Item = &'a Placed>,
    walls: &[Solid],
    min: [f32; 2],
    max: [f32; 2],
) -> Vec<Blocker> {
    let walls = walls.iter().map(|wall| Blocker {
        obstacle: match wall.clone() {
            Solid::Box {
                center,
                half,
                height,
                yaw,
                ..
            } => Obstacle::Box {
                center,
                half_extents: half,
                height,
                rotation: yaw,
            },
            Solid::Cylinder {
                center,
                radius,
                height,
                ..
            } => Obstacle::Cylinder {
                center,
                radius,
                height,
            },
        },
        soft: wall.is_soft(),
        thing: None,
    });
    let inside = |blocker: &Blocker| {
        let (Obstacle::Box { center, .. } | Obstacle::Cylinder { center, .. }) = &blocker.obstacle;
        (0..2).all(|i| center[i] > min[i] && center[i] < max[i])
    };
    let of_things = placed.into_iter().flat_map(Placed::obstacles);
    of_things.chain(walls).filter(inside).collect()
}
