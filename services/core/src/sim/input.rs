//! Movement inputs of one player: ordering, duplicates and the speed limit.

use protocol::MoveInput;
use serde::{Deserialize, Serialize};

/// Inputs a player may bank while none arrive, to absorb network jitter
/// (400 ms). Also the most that are applied in one tick.
pub const MAX_BURST: u32 = 8;

/// How far ahead of the expected sequence number an input may be, beyond one
/// for every tick since the last accepted one. A client that sends one input
/// per step can never be further ahead, however many datagrams were lost; a
/// bogus far-future number would make all its real inputs look old.
const SEQ_SLACK: u32 = 128;

/// How many ticks a queue that has come from another core waits for inputs that are missing in
/// between: the newest reach this core directly, the ones before still go through the other.
const DETOUR: u8 = 4;

/// Bound on the inputs kept between two ticks.
const MAX_PENDING: usize = 64;

#[derive(Debug, Serialize, Deserialize)]
pub struct InputQueue {
    /// Last sequence number consumed (applied or dropped).
    last_seq: u32,
    /// Received since the last tick; sorted by `seq`, no duplicates, all
    /// newer than `last_seq`.
    pending: Vec<MoveInput>,
    budget: u32,
    ticks_since_input: u32,
    /// So many ticks more it waits for missing inputs.
    patience: u8,
}

impl Default for InputQueue {
    fn default() -> Self {
        Self {
            last_seq: 0,
            pending: Vec::new(),
            budget: MAX_BURST,
            ticks_since_input: 0,
            patience: 0,
        }
    }
}

impl InputQueue {
    pub fn last_seq(&self) -> u32 {
        self.last_seq
    }

    pub fn next_seq(&self) -> u32 {
        self.last_seq.wrapping_add(1)
    }

    /// For a new session of a character that had this queue `ticks` ago:
    /// numbers start again, the bank is what it would be if the character had
    /// stayed. Otherwise leaving and entering again would refill it.
    pub fn resume(&self, ticks: u32) -> Self {
        Self {
            budget: self.budget.saturating_add(ticks).min(MAX_BURST),
            ..Self::default()
        }
    }

    /// For a character that did nothing for at least `ticks`, but about whose
    /// bank before that nothing is known: it may have been empty.
    pub fn after_absence(ticks: u32) -> Self {
        Self {
            budget: ticks.min(MAX_BURST),
            ..Self::default()
        }
    }

    /// The queue goes on in another core.
    pub fn await_missing(&mut self) {
        self.patience = DETOUR;
    }

    /// Forgets inputs that were received but not applied yet.
    pub fn clear_pending(&mut self) {
        self.pending.clear();
    }

    pub fn push(&mut self, inputs: &[MoveInput]) {
        let window = self.ticks_since_input.saturating_add(SEQ_SLACK);
        for input in inputs {
            let ahead = input.seq.saturating_sub(self.last_seq);
            if ahead == 0 || ahead > window || self.pending.len() >= MAX_PENDING {
                continue;
            }
            if let Err(at) = self.pending.binary_search_by_key(&input.seq, |i| i.seq) {
                self.pending.insert(at, *input);
            }
        }
    }

    /// Call exactly once per tick. Moves the inputs to apply now into `out`
    /// (cleared first), oldest first. Inputs beyond the budget are consumed
    /// without being applied: keeping them would only delay every later input.
    pub fn take(&mut self, out: &mut Vec<MoveInput>) {
        out.clear();
        self.budget = (self.budget + 1).min(MAX_BURST);
        self.patience = self.patience.saturating_sub(1);
        let count = if self.patience > 0 {
            // Up to the first that is missing.
            let expected = (1..).map(|n| self.last_seq.wrapping_add(n));
            let known = self.pending.iter().zip(expected);
            known.take_while(|(input, seq)| input.seq == *seq).count()
        } else {
            self.pending.len()
        };
        let Some(newest) = count.checked_sub(1).and_then(|at| self.pending.get(at)) else {
            self.ticks_since_input = self.ticks_since_input.saturating_add(1);
            return;
        };
        self.last_seq = newest.seq;
        self.ticks_since_input = 0;
        out.extend(self.pending.drain(..count).take(self.budget as usize));
        self.budget -= out.len() as u32;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    fn input(seq: u32) -> MoveInput {
        MoveInput {
            seq,
            dir: [1.0, 0.0],
            yaw: 0.0,
        }
    }

    fn tick(q: &mut InputQueue) -> Vec<u32> {
        let mut out = Vec::new();
        q.take(&mut out);
        out.iter().map(|i| i.seq).collect()
    }

    #[test]
    fn repeated_and_reordered_inputs_apply_once_in_order() {
        let mut q = InputQueue::default();
        q.push(&[input(2), input(3)]);
        q.push(&[input(1), input(2), input(3)]);
        assert_eq!(tick(&mut q), [1, 2, 3]);
        q.push(&[input(1), input(2), input(3), input(4)]);
        assert_eq!(tick(&mut q), [4]);
        q.push(&[input(3)]);
        assert!(tick(&mut q).is_empty());
        assert_eq!(q.last_seq(), 4);
    }

    #[test]
    fn a_gap_from_lost_datagrams_is_skipped() {
        let mut q = InputQueue::default();
        for _ in 0..1000 {
            assert!(tick(&mut q).is_empty());
        }
        q.push(&[input(998), input(999), input(1000)]);
        assert_eq!(tick(&mut q), [998, 999, 1000]);
    }

    #[test]
    fn far_future_numbers_do_not_block_real_ones() {
        let mut q = InputQueue::default();
        q.push(&[input(u32::MAX), input(5_000_000), input(1)]);
        assert_eq!(tick(&mut q), [1]);
        q.push(&[input(2)]);
        assert_eq!(tick(&mut q), [2]);
    }

    #[test]
    fn over_budget_inputs_are_consumed_not_delayed() {
        let mut q = InputQueue::default();
        let burst: Vec<_> = (1..=20).map(input).collect();
        q.push(&burst);
        assert_eq!(tick(&mut q), (1..=MAX_BURST).collect::<Vec<_>>());
        assert_eq!(q.last_seq(), 20);
        q.push(&[input(21), input(22)]);
        assert_eq!(tick(&mut q), [21]);
    }

    #[test]
    fn a_resumed_queue_has_the_bank_of_one_that_waited() {
        let mut q = InputQueue::default();
        q.push(&(1..=8).map(input).collect::<Vec<_>>());
        assert_eq!(tick(&mut q).len(), 8);
        for (waited, expected) in [(0, 1), (3, 4), (7, 8), (1000, 8), (u32::MAX, 8)] {
            let mut resumed = q.resume(waited);
            assert_eq!(resumed.next_seq(), 1);
            resumed.push(&(1..=8).map(input).collect::<Vec<_>>());
            assert_eq!(tick(&mut resumed).len(), expected, "after {waited} ticks");
        }
    }

    #[test]
    fn inputs_that_come_by_a_detour_are_waited_for() {
        let mut q = InputQueue::default();
        q.push(&[input(1)]);
        assert_eq!(tick(&mut q), [1]);
        q.await_missing();
        q.push(&[input(3), input(4)]);
        assert!(tick(&mut q).is_empty());
        q.push(&[input(2), input(3)]);
        assert_eq!(tick(&mut q), [2, 3, 4]);
        // But not for ever.
        q.push(&[input(6)]);
        assert!(tick(&mut q).is_empty());
        assert_eq!(tick(&mut q), [6]);
    }

    proptest! {
        #[test]
        fn never_more_than_one_per_tick_plus_burst(
            ticks in prop::collection::vec(prop::collection::vec(any::<u32>().prop_map(|s| s % 5000), 0..80), 1..100)
        ) {
            let mut q = InputQueue::default();
            let (mut applied, mut last) = (0u32, 0u32);
            for (n, seqs) in ticks.iter().enumerate() {
                for s in seqs {
                    q.push(&[input(*s)]);
                }
                for s in tick(&mut q) {
                    prop_assert!(s > last);
                    last = s;
                    applied += 1;
                }
                prop_assert!(applied <= n as u32 + 1 + MAX_BURST);
            }
        }
    }
}
