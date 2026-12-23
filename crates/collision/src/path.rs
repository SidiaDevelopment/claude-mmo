//! Path finding for monsters and bots: A* over a coarse grid of walkable cells.
//! Used only when the straight way is blocked.

use std::cmp::Reverse;
use std::collections::BinaryHeap;

use gamedata::MapDef;
use protocol::Vec3;

use crate::{distance_squared, CollisionWorld, GROUND_Y};

const CELL: f32 = 1.0;
/// Bound on cells per axis; huge maps get larger cells.
const MAX_CELLS_PER_AXIS: f32 = 1024.0;
/// Bound on the work of one search, unless another is asked for.
const MAX_VISITED: usize = 8192;

/// Neighbours in x, z; the index is the bit in `NavGrid::links`.
const NEIGHBOURS: [(i32, i32); 8] = [
    (1, 0),
    (-1, 0),
    (0, 1),
    (0, -1),
    (1, 1),
    (1, -1),
    (-1, 1),
    (-1, -1),
];
const STRAIGHT: u32 = 10;
const DIAGONAL: u32 = 14;

/// Where a circle of one radius can walk on one map. Computed once.
pub struct NavGrid {
    min: [f32; 2],
    cell: f32,
    columns: i32,
    rows: i32,
    radius: f32,
    /// For each cell, which neighbours can be reached in a straight line.
    links: Vec<u8>,
}

impl NavGrid {
    pub fn new(map: &MapDef, collision: &CollisionWorld, radius: f32) -> Self {
        Self::with_cell(map, collision, radius, CELL)
    }

    fn with_cell(map: &MapDef, collision: &CollisionWorld, radius: f32, cell: f32) -> Self {
        let size = [map.max[0] - map.min[0], map.max[1] - map.min[1]];
        let cell = cell.max(size[0].max(size[1]) / MAX_CELLS_PER_AXIS);
        let count = |s: f32| (s / cell).ceil().max(1.0) as i32;
        let (columns, rows) = (count(size[0]), count(size[1]));
        let mut grid = Self {
            min: map.min,
            cell,
            columns,
            rows,
            radius,
            links: Vec::new(),
        };
        let links = |index: i32| {
            let (x, z) = (index % columns, index / columns);
            let from = grid.center(x, z);
            if !collision.is_free(from, radius) {
                return 0;
            }
            let reachable = |(dx, dz): (i32, i32)| {
                grid.index(x + dx, z + dz).is_some()
                    && collision.is_path_free(from, grid.center(x + dx, z + dz), radius)
            };
            NEIGHBOURS
                .iter()
                .enumerate()
                .fold(0, |bits, (n, d)| bits | u8::from(reachable(*d)) << n)
        };
        grid.links = (0..columns * rows).map(links).collect();
        grid
    }

    fn center(&self, x: i32, z: i32) -> Vec3 {
        Vec3::new(
            self.min[0] + (x as f32 + 0.5) * self.cell,
            GROUND_Y,
            self.min[1] + (z as f32 + 0.5) * self.cell,
        )
    }

    fn index(&self, x: i32, z: i32) -> Option<usize> {
        let inside = (0..self.columns).contains(&x) && (0..self.rows).contains(&z);
        inside.then(|| (z * self.columns + x) as usize)
    }

    fn coords(&self, index: usize) -> (i32, i32) {
        (index as i32 % self.columns, index as i32 / self.columns)
    }

    /// The walkable cell closest to `p` whose centre a circle of `radius` can
    /// reach from there in a straight line.
    fn cell_near(&self, p: Vec3, collision: &CollisionWorld, radius: f32) -> Option<usize> {
        let x = ((p.x - self.min[0]) / self.cell).floor() as i32;
        let z = ((p.z - self.min[1]) / self.cell).floor() as i32;
        let around = (-2..=2).flat_map(|dz| (-2..=2).map(move |dx| (dx, dz)));
        let mut cells: Vec<(f32, usize, Vec3)> = around
            .filter_map(|(dx, dz)| {
                let index = self.index(x.saturating_add(dx), z.saturating_add(dz))?;
                let center = self.center(x + dx, z + dz);
                (self.links[index] != 0).then(|| (distance_squared(p, center), index, center))
            })
            .collect();
        cells.sort_by(|a, b| a.0.total_cmp(&b.0));
        cells
            .into_iter()
            .find(|(_, _, c)| collision.is_path_free(p, *c, radius))
            .map(|(_, index, _)| index)
    }
}

/// All places that can be reached from one place on foot.
pub struct Region {
    grid: NavGrid,
    reached: Vec<bool>,
}

impl Region {
    /// Fine enough for the gaps in fences and between buildings.
    const CELL: f32 = 0.25;

    /// What a circle of `radius` can reach from `start`. Nothing, if it cannot
    /// move from there.
    pub fn around(map: &MapDef, collision: &CollisionWorld, radius: f32, start: Vec3) -> Self {
        let grid = NavGrid::with_cell(map, collision, radius, Self::CELL);
        let mut reached = vec![false; grid.links.len()];
        let mut next: Vec<usize> = grid
            .cell_near(start, collision, radius)
            .into_iter()
            .collect();
        while let Some(cell) = next.pop() {
            if std::mem::replace(&mut reached[cell], true) {
                continue;
            }
            let (x, z) = grid.coords(cell);
            let beside = NEIGHBOURS.iter().enumerate();
            let linked = beside.filter(|(n, _)| grid.links[cell] & (1 << n) != 0);
            next.extend(linked.filter_map(|(_, (dx, dz))| grid.index(x + dx, z + dz)));
        }
        Self { grid, reached }
    }

    /// Whether a free position belongs to it.
    pub fn contains(&self, collision: &CollisionWorld, position: Vec3) -> bool {
        self.grid
            .cell_near(position, collision, self.grid.radius)
            .is_some_and(|cell| self.reached[cell])
    }
}

/// Runs searches; keeps its memory between them.
pub struct PathFinder {
    /// Per cell: the search it was last touched in, cost so far, predecessor.
    cells: Vec<(u32, u32, u32)>,
    open: BinaryHeap<Reverse<(u32, u32)>>,
    search: u32,
    max_visited: usize,
}

impl Default for PathFinder {
    fn default() -> Self {
        Self::with_limit(MAX_VISITED)
    }
}

impl PathFinder {
    /// Gives up after looking at `max_visited` cells in one search.
    pub fn with_limit(max_visited: usize) -> Self {
        Self {
            cells: Vec::new(),
            open: BinaryHeap::new(),
            search: 0,
            max_visited,
        }
    }

    /// Way points from `from` to a place next to `to`, without `from`.
    /// None if there is no way or it is too long.
    pub fn find(
        &mut self,
        grid: &NavGrid,
        collision: &CollisionWorld,
        from: Vec3,
        to: Vec3,
    ) -> Option<Vec<Vec3>> {
        self.find_through(grid, collision, from, to, |_, _| true)
    }

    /// Like [`find`](Self::find), but only over those steps from one cell to
    /// the next that `open` allows.
    pub fn find_through(
        &mut self,
        grid: &NavGrid,
        collision: &CollisionWorld,
        from: Vec3,
        to: Vec3,
        open: impl Fn(Vec3, Vec3) -> bool,
    ) -> Option<Vec<Vec3>> {
        let start = grid.cell_near(from, collision, grid.radius)?;
        // The target may stand closer to a wall than this circle can go.
        let goal = grid.cell_near(to, collision, 0.05)?;
        self.cells
            .resize(self.cells.len().max(grid.links.len()), (0, 0, 0));
        self.search = self.search.wrapping_add(1);
        if self.search == 0 {
            self.cells.fill((0, 0, 0));
            self.search = 1;
        }
        self.open.clear();
        let (goal_x, goal_z) = grid.coords(goal);
        let estimate = |x: i32, z: i32| {
            let (dx, dz) = (x.abs_diff(goal_x), z.abs_diff(goal_z));
            STRAIGHT * dx.max(dz) + (DIAGONAL - STRAIGHT) * dx.min(dz)
        };
        self.cells[start] = (self.search, 0, start as u32);
        self.open.push(Reverse((0, start as u32)));
        for _ in 0..self.max_visited {
            let Reverse((_, current)) = self.open.pop()?;
            let current = current as usize;
            if current == goal {
                return Some(self.trace(grid, start, goal));
            }
            let cost = self.cells[current].1;
            let (x, z) = grid.coords(current);
            for (n, (dx, dz)) in NEIGHBOURS.iter().enumerate() {
                if grid.links[current] & (1 << n) == 0 {
                    continue;
                }
                let Some(next) = grid.index(x + dx, z + dz) else {
                    continue;
                };
                let next_cost = cost + if n < 4 { STRAIGHT } else { DIAGONAL };
                let known = self.cells[next];
                if (known.0 != self.search || next_cost < known.1)
                    && open(grid.center(x, z), grid.center(x + dx, z + dz))
                {
                    self.cells[next] = (self.search, next_cost, current as u32);
                    self.open
                        .push(Reverse((next_cost + estimate(x + dx, z + dz), next as u32)));
                }
            }
        }
        None
    }

    fn trace(&self, grid: &NavGrid, start: usize, goal: usize) -> Vec<Vec3> {
        let mut path = Vec::new();
        let mut cell = goal;
        loop {
            let (x, z) = grid.coords(cell);
            path.push(grid.center(x, z));
            if cell == start {
                break;
            }
            cell = self.cells[cell].2 as usize;
        }
        path.reverse();
        path
    }
}
