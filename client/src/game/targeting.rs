//! Which enemy the Tab key selects.

use protocol::EntityId;

/// Tab reaches this far (metres).
pub const TAB_RANGE: f32 = 35.0;
/// After this many seconds without Tab, it starts again at the nearest.
const CYCLE_MEMORY: f64 = 4.0;

/// Goes through the candidates nearest first, without returning to one before
/// all others had their turn, although distances change all the time.
#[derive(Debug, Default)]
pub struct TabCycle {
    visited: Vec<EntityId>,
    last_press: f64,
}

impl TabCycle {
    /// `candidates` are living monsters with their distance, in any order.
    pub fn next(
        &mut self,
        candidates: &[(EntityId, f32)],
        current: Option<EntityId>,
        now: f64,
    ) -> Option<EntityId> {
        let mut near: Vec<_> = candidates
            .iter()
            .filter(|(_, d)| *d <= TAB_RANGE)
            .copied()
            .collect();
        near.sort_by(|a, b| a.1.total_cmp(&b.1).then(a.0.cmp(&b.0)));

        if now - self.last_press > CYCLE_MEMORY {
            self.visited.clear();
        }
        self.last_press = now;
        if let Some(current) = current {
            if !self.visited.contains(&current) {
                self.visited.push(current);
            }
        }
        let unvisited = |visited: &[EntityId]| {
            near.iter()
                .map(|(id, _)| *id)
                .find(|id| !visited.contains(id))
        };
        let next = unvisited(&self.visited).or_else(|| {
            self.visited.clear();
            self.visited.extend(current);
            // With a single candidate it stays selected.
            unvisited(&self.visited).or_else(|| near.first().map(|(id, _)| *id))
        })?;
        self.visited.push(next);
        Some(next)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const A: EntityId = EntityId(1);
    const B: EntityId = EntityId(2);
    const C: EntityId = EntityId(3);

    #[test]
    fn nearest_first_then_around() {
        let mut tab = TabCycle::default();
        let list = [(A, 9.0), (B, 3.0), (C, 6.0)];
        let mut current = None;
        let mut order = Vec::new();
        for i in 0..5 {
            current = tab.next(&list, current, 10.0 + f64::from(i));
            order.push(current.unwrap());
        }
        assert_eq!(order, [B, C, A, B, C]);
    }

    #[test]
    fn changing_distances_do_not_trap_the_cycle() {
        let mut tab = TabCycle::default();
        let first = tab.next(&[(A, 3.0), (B, 4.0), (C, 5.0)], None, 1.0);
        let second = tab.next(&[(A, 4.0), (B, 3.0), (C, 5.0)], first, 1.5);
        let third = tab.next(&[(A, 3.0), (B, 4.0), (C, 5.0)], second, 2.0);
        assert_eq!((first, second, third), (Some(A), Some(B), Some(C)));
    }

    #[test]
    fn after_a_pause_the_nearest_other_one_is_chosen() {
        let mut tab = TabCycle::default();
        let list = [(A, 3.0), (B, 4.0), (C, 5.0)];
        let first = tab.next(&list, None, 1.0);
        let second = tab.next(&list, first, 1.5);
        assert_eq!(second, Some(B));
        assert_eq!(tab.next(&list, second, 60.0), Some(A));
        assert_eq!(tab.next(&list, None, 120.0), Some(A));
    }

    #[test]
    fn far_ones_are_skipped_and_nothing_is_fine() {
        let mut tab = TabCycle::default();
        assert_eq!(tab.next(&[(A, TAB_RANGE + 1.0)], None, 0.0), None);
        assert_eq!(tab.next(&[], Some(A), 0.0), None);
        assert_eq!(tab.next(&[(A, 2.0)], Some(A), 0.0), Some(A));
    }
}
