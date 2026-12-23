//! Where the land is, for the [`Water`](super::Water): how deep the sea is at each
//! place, and how long a wave takes from there to the beach. That time is what
//! turns waves towards the land and makes them shorter in shallow water, as in
//! reality: they are slower there.

use std::collections::BinaryHeap;

use glam::{Mat4, Vec2, Vec3};

use super::waves::noise;
use crate::{MeshData, ModelError};

/// Waves in water that is shallower or deeper than this are as fast as here.
const SLOWEST_DEPTH: f32 = 0.15;
const FASTEST_DEPTH: f32 = 8.0;
/// Seconds by which a wave arrives earlier or later along the beach, and over how
/// many metres that changes.
const UNEVEN: f32 = 2.0;
const UNEVEN_LENGTH: f32 = 70.0;
/// The slowness along X on the land around a pool on the beach, where waves get less and
/// less, and in the pool itself, where there are none. Elsewhere it is less than 1, as no
/// wave is slower than a metre a second.
const STILL: (f32, f32) = (2.0, 6.0);
/// Metres around a pool over which they do.
const AROUND_POOLS: f32 = 1.5;
/// Smaller or shallower hollows hold no water: square metres, metres.
const POOL: (f32, f32) = (1.0, 0.05);
/// By how much water has to rise further for each metre that it flows on in a hollow of
/// the beach: so it comes into a hollow from the side of the sea, and not from below.
const FLOWS: f32 = 0.03;
/// Cells along each side, at most.
const MOST: usize = 4096;
/// Cells along one side of the tiles for [`Shore::has_sea`].
const TILE: usize = 16;

/// The ground of the sea and the beach in a rectangle of the map. What is beyond
/// it is like its edge. Make it once for each map; that takes some milliseconds.
#[derive(Debug, Clone, PartialEq)]
pub struct Shore {
    corner: Vec2,
    cell: f32,
    size: (usize, usize),
    level: f32,
    cells: Vec<Coast>,
    /// The deepest place of each tile.
    tiles: Vec<f32>,
}

/// What is known of one place.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Coast {
    /// From the calm surface down to the ground; negative on land. There it is how
    /// high the sea would have to rise to get to it: behind a dune as much as on
    /// the dune.
    pub depth: f32,
    /// Seconds that a wave takes from here to the beach.
    pub arrival: f32,
    /// By how much that grows for each metre along X and Z; [`STILL`] at a pool.
    pub slowness: Vec2,
}

impl Coast {
    pub const OPEN: Self = Self {
        depth: 1000.0,
        arrival: 0.0,
        slowness: Vec2::ZERO,
    };

    /// The slowness without the mark of a pool: no wave is slower than a metre a second,
    /// so what is above that along X is none.
    pub fn slowness_of_waves(&self) -> Vec2 {
        self.slowness * (1.0 - super::waves::smoothstep(1.0, 1.6, self.slowness.x))
    }

    /// 1 in a pool that has no way to the sea, 0 elsewhere.
    pub fn still(&self) -> f32 {
        ((self.slowness.x - STILL.0) / (STILL.1 - STILL.0)).clamp(0.0, 1.0)
    }
}

impl Shore {
    /// From a function of X and Z that says how high the ground is. The rectangle
    /// begins at `corner` and has this many cells along X and Z, each `cell`
    /// metres wide: half a metre to a metre. `level`: that of the
    /// [`Water`](super::Water).
    pub fn from_heights(
        corner: Vec2,
        cell: f32,
        cells: (usize, usize),
        level: f32,
        ground: impl Fn(f32, f32) -> f32,
    ) -> Result<Self, ModelError> {
        check(corner, cell, cells, level)?;
        let mut heights = Vec::with_capacity(cells.0 * cells.1);
        for z in 0..cells.1 {
            for x in 0..cells.0 {
                let at = corner + (Vec2::new(x as f32, z as f32) + 0.5) * cell;
                heights.push(ground(at.x, at.y));
            }
        }
        Self::new(corner, cell, cells, level, &heights)
    }

    /// From heights in rows along X, each in the middle of its cell; otherwise as
    /// [`from_heights`](Self::from_heights).
    pub fn new(
        corner: Vec2,
        cell: f32,
        cells: (usize, usize),
        level: f32,
        heights: &[f32],
    ) -> Result<Self, ModelError> {
        check(corner, cell, cells, level)?;
        if heights.len() != cells.0 * cells.1 || !heights.iter().all(|h| h.is_finite()) {
            return Err(ModelError::InvalidMesh(format!(
                "a shore of {}x{} cells needs as many finite heights",
                cells.0, cells.1
            )));
        }
        let mut depth: Vec<f32> = heights.iter().map(|h| level - h).collect();
        let pools = pools(&mut depth, cells.0, cell);
        dam(&mut depth, cells.0, &pools, cell * FLOWS);
        let mut arrival = arrival(&depth, cells, cell);
        soften(&mut arrival, cells.0);
        for (i, seconds) in arrival.iter_mut().enumerate() {
            let at = corner + (Vec2::new((i % cells.0) as f32, (i / cells.0) as f32) + 0.5) * cell;
            *seconds += UNEVEN * noise(at / UNEVEN_LENGTH, 0);
        }
        let (width, height) = cells;
        let slope = |i: usize, step: usize, first: bool, last: bool| {
            let before = if first { i } else { i - step };
            let after = if last { i } else { i + step };
            let distance = if first || last { cell } else { 2.0 * cell };
            (arrival[after] - arrival[before]) / distance
        };
        let place = |i: usize| (i % width, i / width);
        let cells: Vec<Coast> = depth
            .iter()
            .enumerate()
            .map(|(i, depth)| {
                let (x, z) = place(i);
                if pools[i] > 0.0 {
                    return Coast {
                        depth: *depth,
                        arrival: arrival[i],
                        slowness: Vec2::X * (STILL.0 + (STILL.1 - STILL.0) * pools[i]),
                    };
                }
                Coast {
                    depth: *depth,
                    arrival: arrival[i],
                    slowness: Vec2::new(
                        slope(i, 1, x == 0, x + 1 == width),
                        slope(i, width, z == 0, z + 1 == height),
                    ),
                }
            })
            .collect();
        let (across, down) = (width.div_ceil(TILE), height.div_ceil(TILE));
        let mut tiles = vec![f32::MIN; across * down];
        for (i, coast) in cells.iter().enumerate() {
            let (x, z) = place(i);
            let deepest = &mut tiles[z / TILE * across + x / TILE];
            *deepest = deepest.max(coast.depth);
        }
        Ok(Self {
            corner,
            cell,
            size: (width, height),
            level,
            cells,
            tiles,
        })
    }

    /// From a grey picture (PNG, 8 or 16 bits) of the ground, whose pixels lie on
    /// the corners and edges of the rectangle from `min` to `max` (X and Z): the
    /// first row at the smallest Z, the first column at the smallest X. Black is
    /// at the first of `heights`, white at the second. The pixels have to be as far
    /// apart along X as along Z.
    pub fn from_height_map(
        png: &[u8],
        (min, max): (Vec2, Vec2),
        heights: (f32, f32),
        level: f32,
    ) -> Result<Self, ModelError> {
        let invalid = |reason: String| ModelError::InvalidMesh(format!("height map: {reason}"));
        let mut reader = png::Decoder::new(std::io::Cursor::new(png))
            .read_info()
            .map_err(|e| invalid(e.to_string()))?;
        let mut bytes = vec![0; reader.output_buffer_size().unwrap_or(0)];
        let info = reader
            .next_frame(&mut bytes)
            .map_err(|e| invalid(e.to_string()))?;
        if info.color_type != png::ColorType::Grayscale {
            return Err(invalid("it is not grey".into()));
        }
        bytes.truncate(info.buffer_size());
        let part: Vec<f32> = match info.bit_depth {
            png::BitDepth::Sixteen => {
                let values = bytes.as_chunks::<2>().0.iter();
                values
                    .map(|b| f32::from(u16::from_be_bytes(*b)) / 65535.0)
                    .collect()
            }
            png::BitDepth::Eight => bytes.iter().map(|b| f32::from(*b) / 255.0).collect(),
            other => return Err(invalid(format!("{other:?} bits are not supported"))),
        };
        let cells = (info.width as usize, info.height as usize);
        let steps = Vec2::new(cells.0 as f32 - 1.0, cells.1 as f32 - 1.0);
        let cell = (max - min) / steps;
        if (cell.x - cell.y).abs() > 0.01 * cell.x.abs() {
            return Err(invalid(format!("its pixels are {cell} metres apart")));
        }
        let ground: Vec<f32> = part
            .iter()
            .map(|p| heights.0 + p * (heights.1 - heights.0))
            .collect();
        Self::new(min - cell * 0.5, cell.x, cells, level, &ground)
    }

    /// From the meshes that the ground consists of, with where they are: at each
    /// place the highest of them counts, so leave out piers and boats. Where
    /// there is none, the ground is at `elsewhere`; make that at least 8 metres
    /// below `level`.
    pub fn from_meshes<'a>(
        corner: Vec2,
        cell: f32,
        cells: (usize, usize),
        level: f32,
        elsewhere: f32,
        meshes: impl IntoIterator<Item = (&'a MeshData, Mat4)>,
    ) -> Result<Self, ModelError> {
        check(corner, cell, cells, level)?;
        let mut heights = vec![f32::MIN; cells.0 * cells.1];
        for (mesh, place) in meshes {
            for triangle in mesh.indices.as_chunks::<3>().0 {
                let corners = triangle.map(|i| {
                    let vertex = mesh.vertices.get(i as usize);
                    let at = Vec3::from(vertex.map_or([0.0; 3], |v| v.position));
                    let world = place.transform_point3(at);
                    let on_map = (Vec2::new(world.x, world.z) - corner) / cell - 0.5;
                    on_map.extend(world.y)
                });
                raise(&mut heights, cells, corners);
            }
        }
        for height in &mut heights {
            if *height == f32::MIN {
                *height = elsewhere;
            }
        }
        Self::new(corner, cell, cells, level, &heights)
    }

    /// The height of the water that it was made for.
    pub fn level(&self) -> f32 {
        self.level
    }

    /// How deep the calm water is at a place; negative on land.
    pub fn depth_at(&self, x: f32, z: f32) -> f32 {
        self.coast(Vec2::new(x, z)).depth
    }

    /// Between the four cells around a place, as the graphics card does it.
    pub(crate) fn coast(&self, at: Vec2) -> Coast {
        let last = Vec2::new((self.size.0 - 1) as f32, (self.size.1 - 1) as f32);
        let place = ((at - self.corner) / self.cell - 0.5).clamp(Vec2::ZERO, last);
        let place = if place.is_nan() { Vec2::ZERO } else { place };
        let (x, z) = (place.x as usize, place.y as usize);
        let part = place - Vec2::new(x as f32, z as f32);
        let (right, down) = ((x + 1).min(self.size.0 - 1), (z + 1).min(self.size.1 - 1));
        let get = |x: usize, z: usize| self.cells[z * self.size.0 + x];
        let mix = |a: Coast, b: Coast, t: f32| Coast {
            depth: a.depth + (b.depth - a.depth) * t,
            arrival: a.arrival + (b.arrival - a.arrival) * t,
            slowness: a.slowness.lerp(b.slowness, t),
        };
        mix(
            mix(get(x, z), get(right, z), part.x),
            mix(get(x, down), get(right, down), part.x),
            part.y,
        )
    }

    /// Whether any place in this rectangle can be under water that rises by
    /// `more`. May be wrong, but only by saying yes.
    pub(crate) fn has_sea(&self, low: Vec2, high: Vec2, more: f32) -> bool {
        let across = self.size.0.div_ceil(TILE);
        let last = Vec2::new((across - 1) as f32, (self.size.1.div_ceil(TILE) - 1) as f32);
        let tile = |at: Vec2, round: f32| {
            let place = (at - self.corner) / self.cell + round;
            (place / TILE as f32).floor().clamp(Vec2::ZERO, last)
        };
        let (from, to) = (tile(low, -1.0), tile(high, 1.0));
        (from.y as usize..=to.y as usize)
            .any(|z| (from.x as usize..=to.x as usize).any(|x| self.tiles[z * across + x] > -more))
    }

    pub(crate) fn cells(&self) -> (&[Coast], (usize, usize)) {
        (&self.cells, self.size)
    }

    /// Its corner, and 1 / its size.
    pub(crate) fn place(&self) -> [f32; 4] {
        let size = Vec2::new(self.size.0 as f32, self.size.1 as f32) * self.cell;
        [self.corner.x, self.corner.y, 1.0 / size.x, 1.0 / size.y]
    }
}

fn check(corner: Vec2, cell: f32, cells: (usize, usize), level: f32) -> Result<(), ModelError> {
    let sizes = 2..=MOST;
    if corner.is_finite()
        && level.is_finite()
        && cell.is_finite()
        && cell > 0.0
        && sizes.contains(&cells.0)
        && sizes.contains(&cells.1)
    {
        return Ok(());
    }
    Err(ModelError::InvalidMesh(format!(
        "a shore needs finite numbers and 2 to {MOST} cells along each side, not {}x{}",
        cells.0, cells.1
    )))
}

/// Raises the heights to a triangle where it is higher. Its corners are in cells,
/// with the height last.
fn raise(heights: &mut [f32], (width, height): (usize, usize), corners: [Vec3; 3]) {
    let [a, b, c] = corners;
    if !corners.iter().all(|c| c.is_finite()) {
        return;
    }
    let (low, high) = (a.min(b).min(c), a.max(b).max(c));
    let (to_b, to_c) = ((b - a).truncate(), (c - a).truncate());
    let area = to_b.perp_dot(to_c);
    if area.abs() < 1e-9 || high.x < 0.0 || high.y < 0.0 {
        return;
    }
    let first = |value: f32| value.ceil().max(0.0) as usize;
    for z in first(low.y)..=(high.y as usize).min(height - 1) {
        for x in first(low.x)..=(high.x as usize).min(width - 1) {
            let at = Vec2::new(x as f32, z as f32) - a.truncate();
            let v = at.perp_dot(to_c) / area;
            let w = to_b.perp_dot(at) / area;
            // A little more, so that nothing is missed between two triangles.
            if v >= -1e-4 && w >= -1e-4 && v + w <= 1.0 + 1e-4 {
                let y = a.z + (b.z - a.z) * v + (c.z - a.z) * w;
                let slot = &mut heights[z * width + x];
                *slot = slot.max(y);
            }
        }
    }
}

/// How still it is in each cell: 1 in water without a way to the sea, and on the land
/// around it less and less, down to 0. The sea is the largest water, and all that goes
/// on beyond the edge. Hollows that are too small to be a pool become land.
fn pools(depth: &mut [f32], width: usize, cell: f32) -> Vec<f32> {
    let height = depth.len() / width;
    let mut seen = vec![false; depth.len()];
    let mut found: Vec<(bool, Vec<usize>)> = Vec::new();
    for first in 0..depth.len() {
        if depth[first] <= 0.0 || seen[first] {
            continue;
        }
        seen[first] = true;
        let (mut cells, mut at_edge, mut next) = (vec![first], false, 0);
        while let Some(&i) = cells.get(next) {
            next += 1;
            let (x, z) = (i % width, i / width);
            at_edge |= x == 0 || z == 0 || x + 1 == width || z + 1 == height;
            let beside = [
                (x > 0).then(|| i - 1),
                (x + 1 < width).then_some(i + 1),
                i.checked_sub(width),
                Some(i + width).filter(|i| *i < depth.len()),
            ];
            for other in beside.into_iter().flatten() {
                if depth[other] > 0.0 && !std::mem::replace(&mut seen[other], true) {
                    cells.push(other);
                }
            }
        }
        found.push((at_edge, cells));
    }
    let largest = found.iter().map(|f| f.1.len()).max().unwrap_or(0);
    let mut pools = vec![0.0f32; depth.len()];
    let reach = (AROUND_POOLS / cell).ceil() as usize;
    let mut closed: Vec<usize> = Vec::new();
    for (_, cells) in found.iter().filter(|f| !f.0 && f.1.len() < largest) {
        let deepest = cells.iter().map(|i| depth[*i]).fold(0.0, f32::max);
        if cells.len() as f32 * cell * cell < POOL.0 || deepest < POOL.1 {
            cells.iter().for_each(|i| depth[*i] = -1e-4);
        } else {
            closed.extend(cells);
        }
    }
    for i in &closed {
        let (x, z) = (i % width, i / width);
        let around = |at: usize, end: usize| at.saturating_sub(reach)..(at + reach + 1).min(end);
        for row in around(z, height) {
            for column in around(x, width) {
                let other = row * width + column;
                // Never a part of the sea on the other side of a thin ridge.
                if depth[other] <= 0.0 || other == *i {
                    let away = (row.abs_diff(z) as f32).hypot(column.abs_diff(x) as f32) * cell;
                    pools[other] = pools[other].max(1.0 - away / AROUND_POOLS);
                }
            }
        }
    }
    pools
}

/// Land that lies lower than what is between it and the sea becomes as high as
/// that: no wave gets there. From the sea on, always over the lowest place next.
///
/// `more`: how much higher each further cell of a hollow is.
fn dam(depth: &mut [f32], width: usize, pools: &[f32], more: f32) {
    /// Depths can be compared as whole numbers of a tenth of a millimetre.
    fn key(depth: f32) -> i64 {
        (f64::from(depth) * 10_000.0) as i64
    }
    let is_sea = |i: &usize| depth[*i] > 0.0 && pools[*i] == 0.0;
    let sea: Vec<usize> = (0..depth.len()).filter(is_sea).collect();
    if sea.is_empty() {
        return;
    }
    // Pools keep their depth, but the way to them leads over what is around them.
    let mut seen: Vec<bool> = depth.iter().map(|d| *d > 0.0).collect();
    let mut next: BinaryHeap<(i64, usize)> = sea.into_iter().map(|i| (0, i)).collect();
    while let Some((_, i)) = next.pop() {
        let (x, reach) = (i % width, depth[i].min(0.0));
        let beside = [
            (x > 0).then(|| i - 1),
            (x + 1 < width).then_some(i + 1),
            i.checked_sub(width),
            Some(i + width).filter(|i| *i < depth.len()),
        ];
        for other in beside.into_iter().flatten() {
            if !std::mem::replace(&mut seen[other], true) {
                if depth[other] > reach {
                    depth[other] = reach - more;
                }
                next.push((key(depth[other]), other));
            }
        }
    }
}

/// How many seconds a wave takes from each cell to the land: the shortest way
/// where every cell has its own speed (fast sweeping method, Zhao 2005).
fn arrival(depth: &[f32], (width, height): (usize, usize), cell: f32) -> Vec<f32> {
    let speed = |depth: f32| (9.81 * depth.clamp(SLOWEST_DEPTH, FASTEST_DEPTH)).sqrt();
    let mut times: Vec<f32> = depth
        .iter()
        .map(|d| if *d <= 0.0 { 0.0 } else { f32::INFINITY })
        .collect();
    // Beside the land: from where exactly the ground reaches the surface.
    // Otherwise the waves would have the steps of the cells.
    let mut fixed = vec![false; depth.len()];
    for z in 0..height {
        for x in 0..width {
            let i = z * width + x;
            if depth[i] <= 0.0 {
                fixed[i] = true;
                continue;
            }
            let way = |exists: bool, other: usize| {
                let land = if exists { depth[other] } else { 1.0 };
                if land > 0.0 {
                    return f32::INFINITY;
                }
                cell * depth[i] / (depth[i] - land)
            };
            let sideways = way(x > 0, i.wrapping_sub(1)).min(way(x + 1 < width, i + 1));
            let down = way(z > 0, i.wrapping_sub(width)).min(way(z + 1 < height, i + width));
            let distance = match (sideways.is_finite(), down.is_finite()) {
                (true, true) => sideways * down / sideways.hypot(down).max(1e-6),
                (true, false) => sideways,
                (false, true) => down,
                (false, false) => continue,
            };
            times[i] = distance / speed(depth[i]);
            fixed[i] = true;
        }
    }
    for round in 0..8 {
        let mut changed = false;
        for row in 0..height {
            let z = if round & 1 == 0 {
                row
            } else {
                height - 1 - row
            };
            for column in 0..width {
                let x = if round & 2 == 0 {
                    column
                } else {
                    width - 1 - column
                };
                let i = z * width + x;
                if fixed[i] {
                    continue;
                }
                let get = |exists: bool, other: usize| {
                    if exists {
                        times[other]
                    } else {
                        f32::INFINITY
                    }
                };
                let a = get(x > 0, i.wrapping_sub(1)).min(get(x + 1 < width, i + 1));
                let b = get(z > 0, i.wrapping_sub(width)).min(get(z + 1 < height, i + width));
                if a.is_infinite() && b.is_infinite() {
                    continue;
                }
                let step = cell / speed(depth[i]);
                let time = if (a - b).abs() >= step {
                    a.min(b) + step
                } else {
                    0.5 * (a + b + (2.0 * step * step - (a - b) * (a - b)).sqrt())
                };
                if time < times[i] - 1e-4 {
                    times[i] = time;
                    changed = true;
                }
            }
        }
        if !changed && round >= 3 {
            break;
        }
    }
    // Without any land.
    for time in &mut times {
        if time.is_infinite() {
            *time = 0.0;
        }
    }
    times
}

/// The mean of each cell and those around it.
fn soften(values: &mut [f32], width: usize) {
    let height = values.len() / width;
    let old = values.to_vec();
    for (i, value) in values.iter_mut().enumerate() {
        let (x, z) = (i % width, i / width);
        let (mut sum, mut weights) = (0.0, 0.0);
        for row in z.saturating_sub(1)..=(z + 1).min(height - 1) {
            for column in x.saturating_sub(1)..=(x + 1).min(width - 1) {
                let middle = |yes: bool| if yes { 2.0 } else { 1.0 };
                let weight = middle(column == x) * middle(row == z);
                sum += old[row * width + column] * weight;
                weights += weight;
            }
        }
        *value = sum / weights;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_wave_takes_as_long_as_its_speed_says() {
        // 4 metres deep from 10 m on, all along X.
        let ground = |_: f32, z: f32| if z > 10.0 { -4.0 } else { 1.0 };
        let shore = Shore::from_heights(Vec2::ZERO, 0.5, (60, 200), 0.0, ground).unwrap();
        let at = |z: f32| shore.coast(Vec2::new(15.0, z));
        let speed = (9.81f32 * 4.0).sqrt();
        let took = at(90.0).arrival - at(50.0).arrival;
        // The beach is uneven on purpose.
        assert!((took - 40.0 / speed).abs() < UNEVEN, "{took}");
        assert!(at(90.0).slowness.y > 0.3 / speed);
        assert_eq!(at(5.0).depth, -1.0);
        assert_eq!(at(500.0).depth, 4.0, "like its edge");
        assert!((shore.depth_at(15.0, 50.0) - 4.0).abs() < 1e-5);
    }

    #[test]
    fn it_can_be_made_from_a_mesh() {
        // A slope of 45 degrees around Z.
        let slope = MeshData::plane(40.0);
        let place = Mat4::from_rotation_z(std::f32::consts::FRAC_PI_4);
        let corner = Vec2::splat(-10.0);
        let shore =
            Shore::from_meshes(corner, 0.5, (40, 40), 1.0, -20.0, [(&slope, place)]).unwrap();
        for x in [-7.3f32, 0.0, 4.4] {
            assert!((shore.depth_at(x, 2.0) - (1.0 - x)).abs() < 1e-3, "{x}");
        }
        let nothing: [(&MeshData, Mat4); 0] = [];
        let open = Shore::from_meshes(corner, 0.5, (40, 40), 1.0, -20.0, nothing).unwrap();
        assert_eq!(open.coast(Vec2::ZERO).depth, 21.0);
    }

    #[test]
    fn it_can_be_made_from_a_picture() {
        // Two metres of land, then down to -3: 5 pixels along X, 9 along Z.
        let height = |z: usize| if z < 2 { 1.0 } else { -3.0 * z as f32 / 8.0 };
        let mut pixels = Vec::new();
        for i in 0..5 * 9 {
            let value = (height(i / 5) + 3.0) / 4.0 * 65535.0;
            pixels.extend((value.round() as u16).to_be_bytes());
        }
        let mut file = Vec::new();
        let mut encoder = png::Encoder::new(&mut file, 5, 9);
        encoder.set_color(png::ColorType::Grayscale);
        encoder.set_depth(png::BitDepth::Sixteen);
        let mut writer = encoder.write_header().unwrap();
        writer.write_image_data(&pixels).unwrap();
        writer.finish().unwrap();
        let (min, max) = (Vec2::new(10.0, 20.0), Vec2::new(14.0, 28.0));
        let shore = Shore::from_height_map(&file, (min, max), (-3.0, 1.0), -0.5).unwrap();
        for z in 0..9 {
            let depth = shore.depth_at(12.0, 20.0 + z as f32);
            assert!((depth - (-0.5 - height(z))).abs() < 1e-3, "{z}: {depth}");
        }
        let wide = (min, Vec2::new(18.0, 28.0));
        assert!(Shore::from_height_map(&file, wide, (-3.0, 1.0), 0.0).is_err());
        assert!(Shore::from_height_map(&file[..40], (min, max), (0.0, 1.0), 0.0).is_err());
        assert!(Shore::from_height_map(b"no", (min, max), (0.0, 1.0), 0.0).is_err());
    }

    #[test]
    fn behind_a_dune_it_stays_dry() {
        // Sea, a dune of 2 metres at 20 m, a town that is as low as the beach.
        let ground = |x: f32, _: f32| {
            let dune = 2.0 - (x - 20.0).abs();
            dune.max(if x < 5.0 { -4.0 } else { 0.3 })
        };
        let shore = Shore::from_heights(Vec2::ZERO, 1.0, (60, 20), 0.0, ground).unwrap();
        assert!((shore.depth_at(10.0, 9.0) + 0.3).abs() < 1e-5);
        let behind = [24.0, 40.0].map(|x| -shore.depth_at(x, 9.0));
        assert!(behind[0] > 1.5 && behind[1] < 2.5, "the dune: {behind:?}");
        assert!(
            behind[0] < behind[1],
            "it is filled from the side of the sea"
        );
        assert_eq!(shore.depth_at(2.0, 9.0), 4.0);
    }

    #[test]
    fn a_pool_on_the_beach_lies_still() {
        // Sea, a ridge, a hollow that is 0.2 deep, and the beach.
        let ground = |x: f32, z: f32| {
            let hollow = Vec2::new(x - 20.0, z - 20.0).length() < 4.0;
            if hollow {
                -0.2
            } else {
                (x - 10.0) * 0.1
            }
        };
        let shore = Shore::from_heights(Vec2::ZERO, 0.5, (80, 80), 0.0, ground).unwrap();
        let pool = shore.coast(Vec2::new(20.0, 20.0));
        assert!((pool.depth - 0.2).abs() < 1e-5 && pool.still() == 1.0);
        assert_eq!(shore.coast(Vec2::new(2.0, 20.0)).still(), 0.0);
        assert!(shore.depth_at(26.0, 20.0) < -1.0, "still dry behind it");
        let water = crate::Water {
            shore: Some(std::sync::Arc::new(shore)),
            sea_state: 0.5,
            ..crate::Water::default()
        };
        let waves = water.waves(Vec2::NEG_X);
        for i in 0..40 {
            let height = waves.height_at(20.0, 20.0, f64::from(i) * 0.3);
            assert!(height.abs() < 0.03, "{height}");
        }
    }

    #[test]
    fn it_knows_where_there_is_no_sea() {
        let ground = |x: f32, _: f32| x * 0.1;
        let shore = Shore::from_heights(Vec2::splat(-50.0), 1.0, (100, 100), 0.0, ground).unwrap();
        let has = |x: f32| shore.has_sea(Vec2::new(x, 0.0), Vec2::new(x + 5.0, 5.0), 0.3);
        assert!(has(-20.0) && has(-2.0) && !has(35.0));
        assert!(!has(400.0), "goes on as at its edge");
    }

    #[test]
    fn nonsense_is_refused() {
        let flat = |_: f32, _: f32| 0.0;
        let new = |cell, cells| Shore::from_heights(Vec2::ZERO, cell, cells, 0.0, flat);
        assert!(new(1.0, (10, 10)).is_ok());
        assert!(new(0.0, (10, 10)).is_err() && new(1.0, (1, 10)).is_err());
        assert!(new(f32::NAN, (10, 10)).is_err() && new(1.0, (10, 9999)).is_err());
        assert!(Shore::new(Vec2::ZERO, 1.0, (2, 2), 0.0, &[0.0; 3]).is_err());
        assert!(Shore::new(Vec2::ZERO, 1.0, (2, 2), 0.0, &[f32::NAN; 4]).is_err());
        let shore = new(1.0, (10, 10)).unwrap();
        assert_eq!(shore.depth_at(f32::NAN, f32::NAN), 0.0);
    }
}
