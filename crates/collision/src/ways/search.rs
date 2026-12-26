//! The cheapest way over cells of a quarter of a metre.

use std::cmp::Ordering;
use std::collections::BinaryHeap;

use gamedata::MapDef;

use super::field::{Field, CLOSED, LEAST};
use super::line::distance;

const SIDE: f64 = 0.25;
/// So many cells around a place are looked at for one where people can walk.
const AROUND: usize = 16;

/// Row and column.
pub type Cell = (usize, usize);

pub struct Cells {
    min: [f64; 2],
    columns: usize,
    rows: usize,
    /// What a metre costs in the middle of each; None where nobody comes with dry feet.
    price: Vec<Option<f64>>,
}

/// One that is still to be looked at; the cheapest is the greatest.
struct Next {
    cost: f64,
    cell: Cell,
}

impl Ord for Next {
    fn cmp(&self, other: &Self) -> Ordering {
        let cost = other.cost.total_cmp(&self.cost);
        // So that it is always the same way, whichever is found first.
        cost.then_with(|| other.cell.cmp(&self.cell))
    }
}

impl PartialOrd for Next {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl PartialEq for Next {
    fn eq(&self, other: &Self) -> bool {
        self.cmp(other) == Ordering::Equal
    }
}

impl Eq for Next {}

impl Cells {
    pub fn new(field: &Field, map: &MapDef) -> Self {
        let min = map.min.map(f64::from);
        let [columns, rows] = [0, 1].map(|i| {
            let metres = f64::from(map.max[i]) - min[i];
            (metres / SIDE).floor().max(0.0) as usize
        });
        let mut cells = Self {
            min,
            columns,
            rows,
            price: Vec::with_capacity(columns * rows),
        };
        for index in 0..columns * rows {
            let at = cells.place((index / columns, index % columns));
            let price = field.price(at);
            let is_open = price < CLOSED / 4.0 && field.room(at) >= LEAST;
            cells.price.push(is_open.then_some(price));
        }
        cells.leave_what_is_reached(map.spawn.map(f64::from));
        cells
    }

    /// Closes all that cannot be reached from a place.
    fn leave_what_is_reached(&mut self, from: [f64; 2]) {
        let mut reached = vec![false; self.price.len()];
        let mut todo: Vec<Cell> = self
            .nearest(from)
            .map(|(cell, _)| cell)
            .into_iter()
            .collect();
        while let Some((row, column)) = todo.pop() {
            let Some(seen) = reached.get_mut(row * self.columns + column) else {
                continue;
            };
            if *seen {
                continue;
            }
            *seen = true;
            let around = [(1, 0), (-1, 0), (0, 1), (0, -1)];
            let around =
                around.map(|(j, i)| (row.wrapping_add_signed(j), column.wrapping_add_signed(i)));
            todo.extend(
                around
                    .into_iter()
                    .filter(|cell| self.price(*cell).is_some()),
            );
        }
        for (price, reached) in self.price.iter_mut().zip(reached) {
            *price = price.filter(|_| reached);
        }
    }

    fn price(&self, (row, column): Cell) -> Option<f64> {
        if row >= self.rows || column >= self.columns {
            return None;
        }
        self.price
            .get(row * self.columns + column)
            .copied()
            .flatten()
    }

    /// The middle of a cell.
    pub fn place(&self, (row, column): Cell) -> [f64; 2] {
        [
            self.min[0] + (column as f64 + 0.5) * SIDE,
            self.min[1] + (row as f64 + 0.5) * SIDE,
        ]
    }

    /// The nearest cell where a way can begin, and how far its middle is.
    pub fn nearest(&self, at: [f64; 2]) -> Option<(Cell, f64)> {
        let middle = [0, 1].map(|i| ((at[i] - self.min[i]) / SIDE).floor().max(0.0) as usize);
        let range = |i: usize| middle[i].saturating_sub(AROUND)..=middle[i] + AROUND;
        let cells = range(1).flat_map(|row| range(0).map(move |column| (row, column)));
        let open = cells.filter(|cell| self.price(*cell).is_some());
        let far = open.map(|cell| (cell, distance(self.place(cell), at)));
        far.min_by(|a, b| a.1.total_cmp(&b.1))
    }

    /// The middles of the cells from one to another.
    pub fn find(&self, from: Cell, to: Cell) -> Option<Vec<[f64; 2]>> {
        let count = self.price.len();
        let index = |(row, column): Cell| row * self.columns + column;
        let mut best = vec![f64::INFINITY; count];
        let mut last: Vec<Option<Cell>> = vec![None; count];
        let left = |(row, column): Cell| {
            let (z, x) = (row.abs_diff(to.0) as f64, column.abs_diff(to.1) as f64);
            (x * x + z * z).sqrt()
        };
        *best.get_mut(index(from))? = 0.0;
        let mut todo = BinaryHeap::from([Next {
            cost: left(from),
            cell: from,
        }]);
        while let Some(Next { cost, cell }) = todo.pop() {
            if cell == to {
                let mut way = vec![self.place(to)];
                let mut at = to;
                while let Some(before) = last.get(index(at)).copied().flatten() {
                    way.push(self.place(before));
                    at = before;
                }
                way.reverse();
                return Some(way);
            }
            let known = best.get(index(cell)).copied().unwrap_or(f64::INFINITY);
            if cost > known + left(cell) + 1e-6 {
                continue; // Reached in a cheaper way since.
            }
            let Some(here) = self.price(cell) else {
                continue;
            };
            for (dj, di) in (-1..=1).flat_map(|j| (-1..=1).map(move |i| (j, i))) {
                let next = (
                    cell.0.wrapping_add_signed(dj),
                    cell.1.wrapping_add_signed(di),
                );
                let Some(there) = self.price(next).filter(|_| (dj, di) != (0, 0)) else {
                    continue;
                };
                // Not around the corner of something.
                if self.price((next.0, cell.1)).is_none() || self.price((cell.0, next.1)).is_none()
                {
                    continue;
                }
                let long = if dj != 0 && di != 0 {
                    std::f64::consts::SQRT_2
                } else {
                    1.0
                };
                let cost = known + long * (here + there) / 2.0;
                let (Some(best), Some(last)) =
                    (best.get_mut(index(next)), last.get_mut(index(next)))
                else {
                    continue;
                };
                if cost < *best - 1e-9 {
                    (*best, *last) = (cost, Some(cell));
                    todo.push(Next {
                        cost: cost + left(next),
                        cell: next,
                    });
                }
            }
        }
        None
    }
}
