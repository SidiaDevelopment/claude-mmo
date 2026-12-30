//! How high the water of streams and ponds stands, so that nobody walks where it is too deep.
//!
//! As in [`crate::terrain`] only `+ - * /` and `sqrt`: server and client must agree.

use std::collections::HashMap;

use super::file::Water;
use crate::{MapDef, Terrain};

/// Metres along the squares in which water is looked up.
const SQUARE: f32 = 16.0;
/// A stream has at least the height of a pond that is so near, in parts of the pond's size:
/// see `fresh_water.rs` of the crate `scenery`, which draws both.
const NEAR_POND: f32 = 4.0;

#[derive(Debug, Clone, Copy)]
enum Piece {
    /// A leg of a stream: its ends, [x, z, height of the water], and half its width.
    Leg([[f32; 3]; 2], f32),
    Pond {
        at: [f32; 2],
        half: [f32; 2],
        level: f32,
    },
}

impl Piece {
    /// The height of its water, if there is some at this place.
    fn level_at(&self, [x, z]: [f32; 2]) -> Option<f32> {
        match self {
            Self::Leg([a, b], half) => {
                let along = [b[0] - a[0], b[1] - a[1]];
                let square = along[0] * along[0] + along[1] * along[1];
                let part = (x - a[0]) * along[0] + (z - a[1]) * along[1];
                let part = if square > 0.0 { part / square } else { 0.0 };
                let part = part.clamp(0.0, 1.0);
                let off = [a[0] + along[0] * part - x, a[1] + along[1] * part - z];
                let is_in = off[0] * off[0] + off[1] * off[1] <= half * half;
                is_in.then(|| a[2] + (b[2] - a[2]) * part)
            }
            Self::Pond { at, half, level } => (off(*at, *half, [x, z]) <= 1.0).then_some(*level),
        }
    }

    fn bounds(&self) -> [[f32; 2]; 2] {
        match self {
            Self::Leg([a, b], half) => [
                [0, 1].map(|i| a[i].min(b[i]) - half),
                [0, 1].map(|i| a[i].max(b[i]) + half),
            ],
            Self::Pond { at, half, .. } => [
                [0, 1].map(|i| at[i] - half[i]),
                [0, 1].map(|i| at[i] + half[i]),
            ],
        }
    }
}

/// How far a place is from the middle of a pond, 1 at its edge.
fn off(at: [f32; 2], half: [f32; 2], [x, z]: [f32; 2]) -> f32 {
    let [x, z] = [(x - at[0]) / half[0], (z - at[1]) / half[1]];
    (x * x + z * z).sqrt()
}

/// The streams and ponds of a map, made for asking about single places.
#[derive(Debug, Clone, Default)]
pub struct Inland {
    squares: HashMap<[i32; 2], Vec<Piece>>,
}

fn square(at: [f32; 2]) -> [i32; 2] {
    at.map(|v| (v / SQUARE).floor() as i32)
}

impl Inland {
    pub fn of(waters: &[Water]) -> Self {
        let mut found = Self::default();
        for water in waters {
            match water {
                Water::Stream { line, width, depth } => {
                    let surface = |[x, z, bed]: [f32; 3]| {
                        let near = waters.iter().filter_map(|water| match water {
                            Water::Pond { at, half, level } => {
                                (off(*at, *half, [x, z]) < NEAR_POND).then_some(*level)
                            }
                            Water::Stream { .. } => None,
                        });
                        [x, z, near.fold(bed + depth, f32::max)]
                    };
                    for ends in line.windows(2) {
                        let ends = [surface(ends[0]), surface(ends[1])];
                        found.add(Piece::Leg(ends, width / 2.0));
                    }
                }
                Water::Pond { at, half, level } => found.add(Piece::Pond {
                    at: *at,
                    half: *half,
                    level: *level,
                }),
            }
        }
        found
    }

    fn add(&mut self, piece: Piece) {
        let [min, max] = piece.bounds();
        // Maps are checked only after this was made: nonsense must not take all memory.
        let far = |v: &f32| !v.is_finite() || v.abs() > super::FARTHEST * 2.0;
        if min.iter().chain(&max).any(far) {
            return;
        }
        let (from, to) = (square(min), square(max));
        for i in from[0]..=to[0] {
            for j in from[1]..=to[1] {
                self.squares.entry([i, j]).or_default().push(piece);
            }
        }
    }

    /// The height of the water at a place, whether or not the ground is higher.
    pub fn level_at(&self, at: [f32; 2]) -> Option<f32> {
        let pieces = self.squares.get(&square(at))?;
        let levels = pieces.iter().filter_map(|piece| piece.level_at(at));
        levels.reduce(f32::max)
    }

    /// Whether somewhere in a cell of the ground there is more water than one can wade
    /// through. Bridges are part of the ground and above the water.
    pub fn is_cell_too_deep(&self, terrain: &Terrain, i: usize, j: usize) -> bool {
        if self.squares.is_empty() {
            return false;
        }
        let heights = terrain.heights();
        [[i, j], [i + 1, j], [i, j + 1], [i + 1, j + 1]]
            .into_iter()
            .any(|[i, j]| {
                let level = self.level_at(heights.position(i, j));
                level.is_some_and(|level| heights.sample(i, j) < level - terrain.wading_depth())
            })
    }
}

impl MapDef {
    /// Whether a cell of the ground can be entered: not too steep, and neither the sea nor a
    /// stream or a pond too deep there. Obstacles are up to the collision crate.
    pub fn is_cell_walkable(&self, i: usize, j: usize) -> bool {
        self.terrain.as_deref().is_none_or(|terrain| {
            terrain.is_cell_walkable(i, j) && !self.scene.inland.is_cell_too_deep(terrain, i, j)
        })
    }

    /// The same for the cell at a place.
    pub fn is_walkable(&self, x: f32, z: f32) -> bool {
        self.terrain.as_deref().is_none_or(|terrain| {
            let [i, j] = terrain.heights().cell_at([x, z]);
            self.is_cell_walkable(i, j)
        })
    }
}
