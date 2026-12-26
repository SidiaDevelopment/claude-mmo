//! Where no grass grows because of a thing: under what blocks, and on the ground that a
//! component says it covers. When things are moved, the painted ground follows: grass grows
//! again where one was, and goes where one is. What a person has painted stays.

use super::file::Water;
use super::painted::{of_free, Painted, REACH};
use super::place::Placed;
use crate::{sin_cos_degrees, Heightfield, Obstacle};

/// So close to the distance from a thing a value has to be to come from that thing, in
/// steps of the picture.
const CLOSE: u8 = 3;

impl Placed {
    /// The shapes in which nothing grows.
    pub fn bare(&self) -> impl Iterator<Item = Obstacle> + '_ {
        let covered = self.component.bare.map(|[low, high]| {
            let middle = [0, 1].map(|i| (low[i] + high[i]) / 2.0);
            let half = [0, 1].map(|i| (high[i] - low[i]) / 2.0 * self.scale);
            Obstacle::Box {
                center: self.to_map(middle),
                half_extents: [half[0] * self.stretch, half[1]],
                height: 0.0,
                rotation: self.yaw,
            }
        });
        let solid = self.obstacles().map(|blocker| blocker.obstacle);
        solid.chain(covered)
    }
}

/// A shape, ready to be asked many times.
struct Shape {
    middle: [f32; 2],
    /// None: round.
    half: Option<[f32; 2]>,
    radius: f32,
    turn: (f32, f32),
}

impl Shape {
    fn of(obstacle: &Obstacle) -> Self {
        match obstacle {
            Obstacle::Box {
                center,
                half_extents: [x, z],
                rotation,
                ..
            } => Self {
                middle: *center,
                half: Some([*x, *z]),
                radius: (x * x + z * z).sqrt(),
                turn: sin_cos_degrees(*rotation),
            },
            Obstacle::Cylinder { center, radius, .. } => Self {
                middle: *center,
                half: None,
                radius: *radius,
                turn: (0.0, 1.0),
            },
        }
    }

    /// Metres to it, 0 in it.
    fn away(&self, at: [f32; 2]) -> f32 {
        let [x, z] = [at[0] - self.middle[0], at[1] - self.middle[1]];
        let Some(half) = self.half else {
            return ((x * x + z * z).sqrt() - self.radius).max(0.0);
        };
        let (sin, cos) = self.turn;
        let (along, across) = (x * cos - z * sin, x * sin + z * cos);
        let (dx, dz) = (
            (along.abs() - half[0]).max(0.0),
            (across.abs() - half[1]).max(0.0),
        );
        (dx * dx + dz * dz).sqrt()
    }
}

/// Every place of a grid in a rectangle: its number, and where it is.
fn places(
    grid: &Heightfield,
    low: [f32; 2],
    high: [f32; 2],
) -> impl Iterator<Item = (usize, [f32; 2])> + '_ {
    let size = grid.size();
    let (min, _) = grid.bounds();
    let next = grid.position(1, 1);
    let cell = [next[0] - min[0], next[1] - min[1]];
    let first = [0, 1].map(|i| ((low[i] - min[i]) / cell[i]).ceil().max(0.0) as usize);
    let end = [0, 1].map(|i| {
        let last = ((high[i] - min[i]) / cell[i]).floor();
        if last < 0.0 {
            0
        } else {
            (last as usize + 1).min(size[i])
        }
    });
    (first[1]..end[1]).flat_map(move |j| {
        (first[0]..end[0]).map(move |i| (j * size[0] + i, grid.position(i, j)))
    })
}

fn around(grid: &Heightfield, shape: &Shape) -> impl Iterator<Item = (usize, [f32; 2])> {
    let far = shape.radius + REACH;
    let low = shape.middle.map(|v| v - far);
    let high = shape.middle.map(|v| v + far);
    places(grid, low, high).collect::<Vec<_>>().into_iter()
}

/// Metres to a stream or a pond, 0 in it.
fn to_water(water: &Water, at: [f32; 2]) -> f32 {
    match water {
        Water::Stream { line, width, .. } => {
            let pieces = line.windows(2).map(|ends| {
                let ([ax, az, ..], [bx, bz, ..]) = (ends[0], ends[1]);
                let (dx, dz) = (bx - ax, bz - az);
                let along = (at[0] - ax) * dx + (at[1] - az) * dz;
                let part = (along / (dx * dx + dz * dz).max(1e-6)).clamp(0.0, 1.0);
                let (x, z) = (at[0] - ax - part * dx, at[1] - az - part * dz);
                (x * x + z * z).sqrt()
            });
            (pieces.fold(f32::INFINITY, f32::min) - width / 2.0).max(0.0)
        }
        Water::Pond {
            at: middle, half, ..
        } => {
            let part = [0, 1].map(|i| (at[i] - middle[i]) / half[i]);
            let out = (part[0] * part[0] + part[1] * part[1]).sqrt() - 1.0;
            // Not a circle: about right near its edge, which is all that counts.
            (out * half[0].min(half[1])).max(0.0)
        }
    }
}

/// The painted ground after things were changed. `old` and `new`: only those that are
/// others now, as they were and as they are. `all`: every thing as it is now. None: nothing
/// has to be painted.
pub fn follow<'a>(
    painted: &Painted,
    old: impl IntoIterator<Item = &'a Placed>,
    new: impl IntoIterator<Item = &'a Placed>,
    all: impl IntoIterator<Item = &'a Placed>,
    waters: &[Water],
) -> Option<Painted> {
    let grid = &painted.ground;
    let mut pixels: Option<Vec<[u8; 3]>> = None;
    let shapes = |placed: &Placed| placed.bare().map(|o| Shape::of(&o)).collect::<Vec<_>>();
    // Where it was the nearest: that is worked out from all of them.
    let mut again = std::collections::BTreeMap::new();
    for shape in old.into_iter().flat_map(shapes) {
        for (index, at) in around(grid, &shape) {
            let away = shape.away(at);
            if away < REACH && painted.surface.pixels[index][2].abs_diff(of_free(away)) <= CLOSE {
                again.insert(index, at);
            }
        }
    }
    if !again.is_empty() {
        let none = [f32::INFINITY, f32::NEG_INFINITY];
        let [mut x, mut z] = [none, none];
        for at in again.values() {
            x = [x[0].min(at[0]), x[1].max(at[0])];
            z = [z[0].min(at[1]), z[1].max(at[1])];
        }
        let mut free: std::collections::HashMap<usize, f32> = again
            .iter()
            .map(|(index, at)| {
                let waters = waters.iter().map(|water| to_water(water, *at));
                (*index, waters.fold(REACH, f32::min))
            })
            .collect();
        for shape in all.into_iter().flat_map(shapes) {
            let far = shape.radius + REACH;
            let [mx, mz] = shape.middle;
            if mx + far < x[0] || mx - far > x[1] || mz + far < z[0] || mz - far > z[1] {
                continue;
            }
            for (index, at) in around(grid, &shape) {
                if let Some(free) = free.get_mut(&index) {
                    *free = free.min(shape.away(at));
                }
            }
        }
        let pixels = pixels.get_or_insert_with(|| painted.surface.pixels.clone());
        for (index, free) in free {
            pixels[index][2] = of_free(free);
        }
    }
    for shape in new.into_iter().flat_map(shapes) {
        let pixels = pixels.get_or_insert_with(|| painted.surface.pixels.clone());
        for (index, at) in around(grid, &shape) {
            let away = of_free(shape.away(at));
            pixels[index][2] = pixels[index][2].min(away);
        }
    }
    let pixels = pixels.filter(|pixels| *pixels != painted.surface.pixels)?;
    let mut after = painted.clone();
    after.surface.pixels = pixels;
    Some(after)
}
