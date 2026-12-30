//! Turns ground that cannot be entered into solids, so that it stops and
//! deflects like any other wall.

use gamedata::{MapDef, Terrain};
use parry2d::math::Vector;

use crate::world::{Contact, Solid};

/// The solids for all cells in the map's rectangle that cannot be walked on.
///
/// Cells are squares, so the edge of a slope that runs diagonally over the
/// grid would be a staircase, in whose steps a character gets caught instead
/// of sliding along. Each inner corner of it is therefore filled with half a
/// cell.
pub(crate) fn blocked_cells(map: &MapDef, terrain: &Terrain) -> Vec<Solid> {
    let (min, max) = (map.min, map.max);
    let [columns, rows] = terrain.cells();
    let heights = terrain.heights();
    let corner = |i: usize, j: usize| Vector::from(heights.position(i, j));
    // Cells that lie entirely outside can never be reached.
    let blocked: Vec<bool> = (0..rows)
        .flat_map(|j| (0..columns).map(move |i| (i, j)))
        .map(|(i, j)| {
            let (low, high) = (corner(i, j), corner(i + 1, j + 1));
            let reachable =
                high.x >= min[0] && low.x <= max[0] && high.y >= min[1] && low.y <= max[1];
            reachable && !map.is_cell_walkable(i, j)
        })
        .collect();
    let is_blocked = |i: usize, j: usize| i < columns && j < rows && blocked[j * columns + i];

    let mut solids = Vec::new();
    // As few and as large rectangles as a simple search finds.
    let mut done = vec![false; blocked.len()];
    for j in 0..rows {
        for i in 0..columns {
            let open =
                |i: usize, j: usize, done: &[bool]| is_blocked(i, j) && !done[j * columns + i];
            if !open(i, j, &done) {
                continue;
            }
            let mut right = i + 1;
            while open(right, j, &done) {
                right += 1;
            }
            let mut below = j + 1;
            while (i..right).all(|i| open(i, below, &done)) {
                below += 1;
            }
            for row in j..below {
                done[row * columns + i..row * columns + right].fill(true);
            }
            solids.push(Solid::cuboid(corner(i, j), corner(right, below)));
        }
    }
    for j in 0..rows {
        for i in 0..columns {
            if is_blocked(i, j) {
                continue;
            }
            // `wrapping_sub`: before the first cell there is none.
            for (beside, x) in [(i.wrapping_sub(1), i), (i + 1, i + 1)] {
                for (above, z) in [(j.wrapping_sub(1), j), (j + 1, j + 1)] {
                    if is_blocked(beside, j) && is_blocked(i, above) {
                        let opposite = corner(2 * i + 1 - x, 2 * j + 1 - z);
                        solids.push(Solid::wedge(corner(x, z), opposite));
                    }
                }
            }
        }
    }
    solids
}

/// Half of a rectangle around the origin, cut along a diagonal.
pub(crate) struct Wedge {
    corners: [Vector; 3],
    /// Pointing out of the edge from each corner to the next one.
    normals: [Vector; 3],
}

impl Wedge {
    /// `corner`: the one with the right angle.
    pub fn new(corner: Vector) -> Self {
        let corners = [
            corner,
            Vector::new(-corner.x, corner.y),
            Vector::new(corner.x, -corner.y),
        ];
        let normals = [0, 1, 2].map(|i| {
            let edge = corners[(i + 1) % 3] - corners[i];
            let normal = Vector::new(edge.y, -edge.x) / edge.length();
            let inside = corners[(i + 2) % 3] - corners[i];
            if normal.dot(inside) > 0.0 {
                -normal
            } else {
                normal
            }
        });
        Self { corners, normals }
    }

    pub fn half_size(&self) -> Vector {
        self.corners[0].abs()
    }

    pub fn contact(&self, p: Vector) -> Contact {
        let edges = || self.corners.iter().zip(&self.normals).enumerate();
        // Inside, or straight on the surface: the nearest edge.
        let (distance, normal) = edges()
            .map(|(_, (corner, normal))| ((p - *corner).dot(*normal), *normal))
            .fold(
                (f32::MIN, Vector::ZERO),
                |a, b| if b.0 > a.0 { b } else { a },
            );
        if distance <= 0.0 {
            return Contact { distance, normal };
        }
        let mut nearest = Contact {
            distance: f32::MAX,
            normal,
        };
        for (i, (corner, _)) in edges() {
            let edge = self.corners[(i + 1) % 3] - *corner;
            let along = (p - *corner).dot(edge) / edge.length_squared();
            let away = p - (*corner + edge * along.clamp(0.0, 1.0));
            let distance = away.length();
            if distance < nearest.distance {
                let normal = if distance > 1e-9 {
                    away / distance
                } else {
                    normal
                };
                nearest = Contact { distance, normal };
            }
        }
        nearest
    }
}
