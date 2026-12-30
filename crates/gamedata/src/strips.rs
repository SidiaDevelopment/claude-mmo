//! A large picture in strips of some rows, each of which is copied only when it is written
//! into while somebody else has a share in it. So another state of a picture costs what
//! differs, not all of it.

use std::ops::{Index, IndexMut};
use std::sync::Arc;

/// Rows of a strip: a power of two. Few, because a brush copies whole strips.
const ROWS: usize = 16;

#[derive(Clone)]
pub struct Strips<T> {
    columns: usize,
    strips: Vec<Arc<Vec<T>>>,
}

impl<T: Clone> Strips<T> {
    /// `all`: row by row.
    pub(crate) fn new(columns: usize, all: &[T]) -> Self {
        let strips = all.chunks((columns * ROWS).max(1));
        Self {
            columns,
            strips: strips.map(|strip| Arc::new(strip.to_vec())).collect(),
        }
    }

    pub(crate) fn row_mut(&mut self, row: usize) -> &mut [T] {
        let strip = Arc::make_mut(&mut self.strips[row / ROWS]);
        &mut strip[row % ROWS * self.columns..][..self.columns]
    }

    pub(crate) fn to_vec(&self) -> Vec<T> {
        let mut all = Vec::with_capacity(self.len());
        self.strips.iter().for_each(|s| all.extend_from_slice(s));
        all
    }
}

impl<T> Strips<T> {
    pub fn len(&self) -> usize {
        self.strips.iter().map(|strip| strip.len()).sum()
    }

    pub fn is_empty(&self) -> bool {
        self.strips.is_empty()
    }

    pub fn row(&self, row: usize) -> &[T] {
        &self.strips[row / ROWS][row % ROWS * self.columns..][..self.columns]
    }

    pub(crate) fn at(&self, column: usize, row: usize) -> &T {
        &self.strips[row / ROWS][row % ROWS * self.columns + column]
    }

    /// Row by row.
    pub fn iter(&self) -> impl Iterator<Item = &T> {
        self.strips.iter().flat_map(|strip| strip.iter())
    }

    /// Whether both have the very same strip there: nothing can differ in the row then.
    pub(crate) fn shares_row(&self, other: &Self, row: usize) -> bool {
        Arc::ptr_eq(&self.strips[row / ROWS], &other.strips[row / ROWS])
    }

    pub(crate) fn rows(&self) -> usize {
        self.len().checked_div(self.columns).unwrap_or(0)
    }
}

/// By the number of the place, counted row by row.
impl<T> Index<usize> for Strips<T> {
    type Output = T;

    fn index(&self, place: usize) -> &T {
        let strip = self.columns * ROWS;
        &self.strips[place / strip][place % strip]
    }
}

impl<T: Clone> IndexMut<usize> for Strips<T> {
    fn index_mut(&mut self, place: usize) -> &mut T {
        let strip = self.columns * ROWS;
        &mut Arc::make_mut(&mut self.strips[place / strip])[place % strip]
    }
}

impl<T: PartialEq> PartialEq for Strips<T> {
    fn eq(&self, other: &Self) -> bool {
        let mut pairs = self.strips.iter().zip(&other.strips);
        self.columns == other.columns
            && self.strips.len() == other.strips.len()
            && pairs.all(|(a, b)| Arc::ptr_eq(a, b) || a == b)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_what_is_written_is_copied() {
        let all: Vec<u32> = (0..7 * 50).collect();
        let old = Strips::new(7, &all);
        assert_eq!((old.len(), old.rows()), (all.len(), 50));
        assert_eq!(old.to_vec(), all);
        assert!(old.iter().eq(&all));
        assert_eq!((*old.at(3, 40), old[7 * 40 + 3]), (283, 283));
        assert_eq!(old.row(49), &all[7 * 49..]);
        let mut new = old.clone();
        assert!(old == new);
        new[7 * 20 + 1] = 0;
        new.row_mut(49)[6] = 1;
        assert_eq!((old[7 * 20 + 1], new[7 * 20 + 1]), (141, 0));
        assert_eq!((*new.at(6, 49), *old.at(6, 49)), (1, 349));
        assert!(old != new);
        let shared = (0..50).filter(|row| old.shares_row(&new, *row));
        assert!(shared.eq((0..16).chain(32..48)));
    }
}
