//! The ground of a map that is not flat: its heights and the rule that says
//! where one can walk.
//!
//! Core, bots and client must get identical answers from identical files, on
//! every platform. Everything here therefore uses only `+ - * /`, `sqrt` and
//! `floor`, which IEEE 754 defines exactly. Functions such as `tan` are not:
//! they differ in the last digit between platforms.

use std::fmt;

use serde::{Deserialize, Serialize};

use crate::strips::Strips;

/// Samples along each side of a height field, at most: 2048 m with one each half metre.
const MAX_SAMPLES: usize = 4097;

/// The rules for all maps, `[terrain]` in game.toml.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TerrainConfig {
    /// Ground steeper than this cannot be entered.
    pub max_slope_degrees: f32,
    /// How deep one can walk into the water, in metres.
    pub wading_depth: f32,
}

impl Default for TerrainConfig {
    fn default() -> Self {
        Self {
            max_slope_degrees: 40.0,
            wading_depth: 0.5,
        }
    }
}

impl TerrainConfig {
    pub(crate) fn is_valid(&self) -> bool {
        (1.0..=85.0).contains(&self.max_slope_degrees)
            && (0.0..=1000.0).contains(&self.wading_depth)
    }
}

/// Heights at the points of a regular grid; smooth (bilinear) in between.
/// Beyond its rectangle the ground is as high as at the edge.
#[derive(Clone, PartialEq)]
pub struct Heightfield {
    min: [f32; 2],
    max: [f32; 2],
    /// Metres between two samples along x and z.
    cell: [f32; 2],
    /// Samples along x and z, at least 2 each.
    size: [usize; 2],
    /// Rows along x, the first one at the smallest z.
    heights: Strips<f32>,
}

/// A place in the grid: the cell and where in it, 0..=1.
struct Spot {
    cell: [usize; 2],
    part: [f32; 2],
}

impl Heightfield {
    /// `heights`: `size[1]` rows of `size[0]` samples. The first sample lies
    /// at `min` and the last one at `max`, both [x, z]; the distance between
    /// samples has to be the same along both.
    pub fn new(
        min: [f32; 2],
        max: [f32; 2],
        size: [usize; 2],
        heights: Vec<f32>,
    ) -> Result<Self, String> {
        if !size.iter().all(|s| (2..=MAX_SAMPLES).contains(s)) {
            return Err(format!(
                "{}x{} samples; there must be 2 to {MAX_SAMPLES} along each side",
                size[0], size[1]
            ));
        }
        let finite = |list: &[f32]| list.iter().all(|v| v.is_finite());
        if heights.len() != size[0] * size[1] || !finite(&heights) {
            return Err("there must be one finite height for each sample".into());
        }
        if !finite(&min) || !finite(&max) || min[0] >= max[0] || min[1] >= max[1] {
            return Err("min must be below max".into());
        }
        let cell = [0, 1].map(|i| (max[i] - min[i]) / (size[i] - 1) as f32);
        // The same tolerance as for the shore of the client's water.
        if !finite(&cell) || (cell[0] - cell[1]).abs() > 0.01 * cell[0] {
            return Err(format!(
                "samples are {} m apart along x but {} m along z",
                cell[0], cell[1]
            ));
        }
        Ok(Self {
            min,
            max,
            cell,
            size,
            heights: Strips::new(size[0], &heights),
        })
    }

    /// From a grey picture with 16 bits whose black is at the first height of
    /// `range` and white at the second. The first row is at the smallest z.
    pub fn from_png(
        png: &[u8],
        min: [f32; 2],
        max: [f32; 2],
        range: [f32; 2],
    ) -> Result<Self, String> {
        let mut reader = png::Decoder::new(std::io::Cursor::new(png))
            .read_info()
            .map_err(|e| e.to_string())?;
        let info = reader.info();
        let size = [info.width as usize, info.height as usize];
        if (info.color_type, info.bit_depth) != (png::ColorType::Grayscale, png::BitDepth::Sixteen)
        {
            return Err("it must be a grey picture with 16 bits and no transparency".into());
        }
        if size.iter().any(|s| *s > MAX_SAMPLES) {
            return Err(format!("it is larger than {MAX_SAMPLES} pixels"));
        }
        let mut bytes = vec![0; reader.output_buffer_size().ok_or("it is too large")?];
        reader.next_frame(&mut bytes).map_err(|e| e.to_string())?;
        let heights = bytes
            .as_chunks::<2>()
            .0
            .iter()
            .map(|b| height_of(u16::from_be_bytes(*b), range))
            .collect();
        Self::new(min, max, size, heights)
    }

    /// As [`Self::from_png`] reads it. Heights beyond the range are at its end.
    pub fn to_png(&self, range: [f32; 2]) -> Result<Vec<u8>, String> {
        let steps = self.heights.iter().map(|height| step(*height, range));
        let bytes: Vec<u8> = steps.flat_map(u16::to_be_bytes).collect();
        crate::map::painted::png(
            self.size,
            png::ColorType::Grayscale,
            png::BitDepth::Sixteen,
            &bytes,
        )
    }

    /// Another height for one of the samples, as a picture with this range can hold it.
    pub fn set(&mut self, index: usize, height: f32, range: [f32; 2]) {
        self.heights[index] = rounded(height, range);
    }

    pub(crate) fn samples_mut(&mut self) -> &mut Strips<f32> {
        &mut self.heights
    }

    /// Only what is needed for this rectangle, on the same places of the grid, and which
    /// of the columns and rows those are: the first and the last.
    pub(crate) fn part(&self, min: [f32; 2], max: [f32; 2]) -> (Self, [[usize; 2]; 2]) {
        let place = |at: f32, i: usize| ((at - self.min[i]) / self.cell[i]).max(0.0);
        let first = [0, 1].map(|i| (place(min[i], i).floor() as usize).min(self.size[i] - 2));
        let last = [0, 1].map(|i| {
            let last = place(max[i], i).ceil() as usize;
            last.clamp(first[i] + 1, self.size[i] - 1)
        });
        let rows = (first[1]..=last[1]).flat_map(|j| &self.heights.row(j)[first[0]..=last[0]]);
        let heights: Vec<f32> = rows.copied().collect();
        let part = Self {
            min: self.position(first[0], first[1]),
            max: self.position(last[0], last[1]),
            cell: self.cell,
            size: [0, 1].map(|i| last[i] + 1 - first[i]),
            heights: Strips::new(last[0] + 1 - first[0], &heights),
        };
        (part, [first, last])
    }

    /// The rectangle with samples: [x, z] of its corners.
    pub fn bounds(&self) -> ([f32; 2], [f32; 2]) {
        (self.min, self.max)
    }

    /// Samples along x and z.
    pub fn size(&self) -> [usize; 2] {
        self.size
    }

    /// All heights, rows along x, the first one at the smallest z.
    pub fn samples(&self) -> &Strips<f32> {
        &self.heights
    }

    /// The height of one sample; beyond the last one that of the last.
    pub fn sample(&self, i: usize, j: usize) -> f32 {
        let (i, j) = (i.min(self.size[0] - 1), j.min(self.size[1] - 1));
        *self.heights.at(i, j)
    }

    /// Where a sample lies, [x, z].
    pub fn position(&self, i: usize, j: usize) -> [f32; 2] {
        [
            self.min[0] + i as f32 * self.cell[0],
            self.min[1] + j as f32 * self.cell[1],
        ]
    }

    /// The height of the ground.
    pub fn height_at(&self, x: f32, z: f32) -> f32 {
        self.height_by(x, z, |i, j| self.sample(i, j))
    }

    /// The same with the samples that somebody else has for this grid.
    pub fn height_by(&self, x: f32, z: f32, sample: impl Fn(usize, usize) -> f32) -> f32 {
        let Spot { cell, part } = self.spot([x, z]);
        let [i, j] = cell;
        let [a, b, c, d] =
            [[i, j], [i + 1, j], [i, j + 1], [i + 1, j + 1]].map(|[i, j]| sample(i, j));
        let (near, far) = (mix(a, b, part[0]), mix(c, d, part[0]));
        mix(near, far, part[1])
    }

    /// The direction away from the ground, [x, y, z] with length 1.
    pub fn normal_at(&self, x: f32, z: f32) -> [f32; 3] {
        let [gx, gz] = self.gradient_at(x, z);
        let length = (gx * gx + 1.0 + gz * gz).sqrt();
        [-gx / length, 1.0 / length, -gz / length]
    }

    /// How steep the ground is: metres up per metre forward, the tangent of
    /// the angle (1 is 45 degrees).
    pub fn slope_at(&self, x: f32, z: f32) -> f32 {
        let [gx, gz] = self.gradient_at(x, z);
        (gx * gx + gz * gz).sqrt()
    }

    fn gradient_at(&self, x: f32, z: f32) -> [f32; 2] {
        let Spot { cell, part } = self.spot([x, z]);
        let ([near, far], [left, right]) = self.edges(cell);
        // Level beyond the edge, as the height does not change there.
        let within = |v: f32, i: usize| v >= self.min[i] && v <= self.max[i];
        [
            if within(x, 0) {
                mix(near, far, part[1])
            } else {
                0.0
            },
            if within(z, 1) {
                mix(left, right, part[0])
            } else {
                0.0
            },
        ]
    }

    /// The steepest place in a cell, squared.
    fn steepest_squared(&self, cell: [usize; 2]) -> f32 {
        // The slope changes evenly between the edges, so that the steepest
        // place is always a corner.
        let ([near, far], [left, right]) = self.edges(cell);
        (near * near).max(far * far) + (left * left).max(right * right)
    }

    /// Slopes along x at the two edges in that direction, and along z.
    fn edges(&self, cell: [usize; 2]) -> ([f32; 2], [f32; 2]) {
        let [a, b, c, d] = self.corners(cell);
        let [dx, dz] = self.cell;
        ([(b - a) / dx, (d - c) / dx], [(c - a) / dz, (d - b) / dz])
    }

    /// Heights at (x, z), (x + 1, z), (x, z + 1) and (x + 1, z + 1).
    fn corners(&self, [i, j]: [usize; 2]) -> [f32; 4] {
        [
            self.sample(i, j),
            self.sample(i + 1, j),
            self.sample(i, j + 1),
            self.sample(i + 1, j + 1),
        ]
    }

    /// The cell at a place, the nearest one beyond the edge.
    pub fn cell_at(&self, at: [f32; 2]) -> [usize; 2] {
        self.spot(at).cell
    }

    fn spot(&self, at: [f32; 2]) -> Spot {
        let place = [0, 1].map(|i| {
            let last = (self.size[i] - 1) as f32;
            let place = ((at[i] - self.min[i]) / self.cell[i]).clamp(0.0, last);
            let place = if place.is_nan() { 0.0 } else { place };
            let cell = (place as usize).min(self.size[i] - 2);
            (cell, place - cell as f32)
        });
        Spot {
            cell: place.map(|p| p.0),
            part: place.map(|p| p.1),
        }
    }
}

/// What a number in a picture means.
fn height_of(step: u16, range: [f32; 2]) -> f32 {
    range[0] + f32::from(step) / 65535.0 * (range[1] - range[0])
}

/// The number that comes closest.
fn step(height: f32, range: [f32; 2]) -> u16 {
    ((height - range[0]) / (range[1] - range[0]) * 65535.0).round() as u16
}

/// The height that a picture with this range has for it.
pub(crate) fn rounded(height: f32, range: [f32; 2]) -> f32 {
    height_of(step(height, range), range)
}

/// Without the samples: there can be millions.
impl fmt::Debug for Heightfield {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Heightfield")
            .field("min", &self.min)
            .field("max", &self.max)
            .field("size", &self.size)
            .finish_non_exhaustive()
    }
}

/// Heights, water and the limits for walking.
///
/// Whether one can walk is decided for whole cells (the squares between four
/// samples): nowhere in the cell may the ground be too steep or too deep
/// under water. The collision crate makes walls of the other cells.
#[derive(Debug, Clone, PartialEq)]
pub struct Terrain {
    heights: Heightfield,
    water_level: Option<f32>,
    max_slope: f32,
    wading_depth: f32,
}

impl Terrain {
    pub fn new(heights: Heightfield, water_level: Option<f32>, rules: &TerrainConfig) -> Self {
        Self {
            heights,
            water_level,
            max_slope: tangent(rules.max_slope_degrees),
            wading_depth: rules.wading_depth,
        }
    }

    /// Only what is needed for this rectangle.
    pub(crate) fn part(&self, min: [f32; 2], max: [f32; 2]) -> Self {
        Self {
            heights: self.heights.part(min, max).0,
            water_level: self.water_level,
            max_slope: self.max_slope,
            wading_depth: self.wading_depth,
        }
    }

    pub fn heights(&self) -> &Heightfield {
        &self.heights
    }

    pub fn heights_mut(&mut self) -> &mut Heightfield {
        &mut self.heights
    }

    pub fn water_level(&self) -> Option<f32> {
        self.water_level
    }

    /// How deep one can walk into the water, in metres.
    pub fn wading_depth(&self) -> f32 {
        self.wading_depth
    }

    /// The steepest ground one can walk on, as in [`Heightfield::slope_at`].
    pub fn max_slope(&self) -> f32 {
        self.max_slope
    }

    /// Cells along x and z.
    pub fn cells(&self) -> [usize; 2] {
        self.heights.size.map(|s| s - 1)
    }

    /// Whether the cell between the samples (i, j) and (i + 1, j + 1) can be
    /// entered. Streams and ponds are not known here: [`crate::MapDef::is_cell_walkable`].
    pub fn is_cell_walkable(&self, i: usize, j: usize) -> bool {
        !self.is_cell_too_deep([i, j])
            && self.heights.steepest_squared([i, j]) <= self.max_slope * self.max_slope
    }

    fn is_cell_too_deep(&self, cell: [usize; 2]) -> bool {
        let deepest = self.water_level.map(|level| level - self.wading_depth);
        let lowest = self.heights.corners(cell).into_iter().reduce(f32::min);
        deepest.is_some_and(|deepest| lowest.is_some_and(|l| l < deepest))
    }

    /// Whether water is why the cell at this place cannot be entered.
    pub fn is_too_deep(&self, x: f32, z: f32) -> bool {
        self.is_cell_too_deep(self.heights.spot([x, z]).cell)
    }

    /// Whether the cell at this place can be entered. Obstacles, and the room
    /// that a character needs, are up to the collision crate, and streams and ponds to
    /// [`crate::MapDef::is_walkable`].
    pub fn is_walkable(&self, x: f32, z: f32) -> bool {
        let [i, j] = self.heights.spot([x, z]).cell;
        self.is_cell_walkable(i, j)
    }
}

fn mix(a: f32, b: f32, part: f32) -> f32 {
    a + (b - a) * part
}

/// The tangent of an angle in degrees, the same on every platform.
fn tangent(degrees: f32) -> f32 {
    let (sin, cos) = series(f64::from(degrees));
    (sin / cos) as f32
}

/// Sine and cosine of an angle in degrees, the same on every platform and
/// exact for quarter turns. The angle must be finite.
pub fn sin_cos_degrees(degrees: f32) -> (f32, f32) {
    let turned = f64::from(degrees).rem_euclid(360.0);
    let quarters = (turned / 90.0).floor();
    let (sin, cos) = series(turned - quarters * 90.0);
    let (sin, cos) = (sin as f32, cos as f32);
    match quarters as u8 {
        1 => (cos, -sin),
        2 => (-sin, -cos),
        3 => (-cos, sin),
        _ => (sin, cos), // 4 only by rounding: a full turn.
    }
}

/// Sine and cosine of an angle of 0 to 90 degrees.
fn series(degrees: f64) -> (f64, f64) {
    let x = degrees * (std::f64::consts::PI / 180.0);
    let (mut sin, mut cos, mut term) = (0.0, 0.0, 1.0);
    for n in 0..15 {
        // The series of both: term = x^k / k! with its sign.
        let k = f64::from(2 * n);
        cos += term;
        term *= x / (k + 1.0);
        sin += term;
        term *= -x / (k + 2.0);
    }
    (sin, cos)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tangents_are_right() {
        for degrees in [1.0f32, 30.0, 40.0, 45.0, 60.0, 85.0] {
            let expected = f64::from(degrees).to_radians().tan();
            let found = f64::from(tangent(degrees));
            assert!((found / expected - 1.0).abs() < 1e-7, "{degrees}: {found}");
        }
        assert_eq!(tangent(40.0).to_bits(), 0.839_099_63_f32.to_bits());
    }

    #[test]
    fn sines_and_cosines_are_right() {
        for degrees in -720..=720 {
            let degrees = degrees as f32 * 0.75;
            let (sin, cos) = sin_cos_degrees(degrees);
            let expected = f64::from(degrees).to_radians().sin_cos();
            assert!((f64::from(sin) - expected.0).abs() < 1e-7, "{degrees}");
            assert!((f64::from(cos) - expected.1).abs() < 1e-7, "{degrees}");
        }
        for (degrees, expected) in [
            (0.0, (0.0, 1.0)),
            (90.0, (1.0, 0.0)),
            (-180.0, (0.0, -1.0)),
            (270.0, (-1.0, 0.0)),
        ] {
            assert_eq!(sin_cos_degrees(degrees), expected, "{degrees}");
        }
    }
}
