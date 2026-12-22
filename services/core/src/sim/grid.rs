//! Uniform grid over one map, used to find what is near a position without
//! looking at every entity.
//!
//! Cells hold copies of what interest management needs from an entity (its
//! position, facing and when it last moved), so a scan touches only the grid.

use protocol::{EntityId, Vec3};

/// Bound on cells per axis, for huge maps with a tiny cell size.
const MAX_CELLS_PER_AXIS: f32 = 256.0;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct GridEntry {
    pub id: EntityId,
    /// Whether it is a player (and so a possible victim for monsters).
    pub is_player: bool,
    pub position: Vec3,
    pub yaw: f32,
    /// Tick in which position or facing last changed.
    pub moved_tick: u32,
}

pub struct Grid {
    min: [f32; 2],
    cell: f32,
    columns: usize,
    rows: usize,
    cells: Vec<Vec<GridEntry>>,
}

impl Grid {
    pub fn new(min: [f32; 2], max: [f32; 2], cell: f32) -> Self {
        let size = [max[0] - min[0], max[1] - min[1]];
        let cell = cell.max(size[0].max(size[1]) / MAX_CELLS_PER_AXIS);
        let count = |s: f32| (s / cell).ceil().max(1.0) as usize;
        let (columns, rows) = (count(size[0]), count(size[1]));
        Self {
            min,
            cell,
            columns,
            rows,
            cells: vec![Vec::new(); columns * rows],
        }
    }

    pub fn insert(&mut self, entry: GridEntry) {
        if let Some(cell) = self.cell_mut(entry.position) {
            cell.push(entry);
        }
    }

    /// `position` must be the one the entity was last stored with.
    pub fn remove(&mut self, id: EntityId, position: Vec3) {
        if let Some(cell) = self.cell_mut(position) {
            if let Some(at) = cell.iter().position(|e| e.id == id) {
                cell.swap_remove(at);
            }
        }
    }

    pub fn update(&mut self, previous: Vec3, entry: GridEntry) {
        self.remove(entry.id, previous);
        self.insert(entry);
    }

    /// Calls `visit` for every entity within `range` of `center`.
    pub fn for_each_within(&self, center: Vec3, range: f32, mut visit: impl FnMut(&GridEntry)) {
        let (x0, z0) = self.coords(center.x - range, center.z - range);
        let (x1, z1) = self.coords(center.x + range, center.z + range);
        for z in z0..=z1 {
            let row = z * self.columns;
            for entry in self
                .cells
                .get(row + x0..=row + x1)
                .into_iter()
                .flatten()
                .flatten()
            {
                if collision::distance_squared(center, entry.position) <= range * range {
                    visit(entry);
                }
            }
        }
    }

    fn cell_mut(&mut self, p: Vec3) -> Option<&mut Vec<GridEntry>> {
        let (x, z) = self.coords(p.x, p.z);
        self.cells.get_mut(z * self.columns + x)
    }

    fn coords(&self, x: f32, z: f32) -> (usize, usize) {
        // Float to integer casts saturate, so nothing here can overflow.
        let axis = |v: f32, min: f32, count: usize| {
            (((v - min) / self.cell).max(0.0) as usize).min(count - 1)
        };
        (
            axis(x, self.min[0], self.columns),
            axis(z, self.min[1], self.rows),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    fn entry(id: u32, x: f32, z: f32) -> GridEntry {
        GridEntry {
            id: EntityId(id),
            is_player: true,
            position: Vec3::new(x, 0.0, z),
            yaw: 0.0,
            moved_tick: 0,
        }
    }

    proptest! {
        /// Same answer as looking at every entity, after any moves.
        #[test]
        fn matches_brute_force(
            points in prop::collection::vec((-70f32..70.0, -40f32..40.0, -70f32..70.0, -40f32..40.0), 1..60),
            center in (-70f32..70.0, -40f32..40.0), range in 1f32..90.0, cell in 3f32..60.0,
        ) {
            let mut grid = Grid::new([-64.0, -32.0], [64.0, 32.0], cell);
            for (i, p) in points.iter().enumerate() {
                grid.insert(entry(i as u32, p.0, p.1));
            }
            for (i, p) in points.iter().enumerate() {
                grid.update(Vec3::new(p.0, 0.0, p.1), entry(i as u32, p.2, p.3));
            }
            grid.remove(EntityId(0), Vec3::new(points[0].2, 0.0, points[0].3));
            let center = Vec3::new(center.0, 0.0, center.1);
            let mut found = Vec::new();
            grid.for_each_within(center, range, |e| found.push(e.id.0));
            found.sort();
            let expected: Vec<u32> = points.iter().enumerate().skip(1)
                .filter(|(_, p)| collision::distance_squared(center, Vec3::new(p.2, 0.0, p.3)) <= range * range)
                .map(|(i, _)| i as u32).collect();
            prop_assert_eq!(found, expected);
        }
    }
}
