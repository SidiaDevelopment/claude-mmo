//! Proofs about the trade state machine and the gold arithmetic, checked by
//! Kani for every possible input (run `kani/run.ps1`).
//!
//! The proofs do not trust the machine's own version and flags. They count
//! offer changes themselves (`Watch::offers_seen`) and remember at which count
//! each side last confirmed.

use super::gold::settle;
use super::machine::{Machine, Side, TradeStatus};
use super::TradeError;

/// Length of the sequences in `any_sequence_from_a_new_trade`.
const STEPS: usize = 8;

/// What an outside observer knows about a trade.
struct Watch {
    /// The version the trade started at.
    first_version: u32,
    /// How many times an offer was changed.
    offers_seen: u32,
    /// `offers_seen` when each side last confirmed.
    confirmed_at: [Option<u32>; 2],
    completions: u32,
}

impl Watch {
    fn agreed(&self) -> bool {
        self.confirmed_at == [Some(self.offers_seen); 2]
    }
}

fn any_side() -> Side {
    if kani::any() {
        Side::A
    } else {
        Side::B
    }
}

/// Makes one arbitrary transition and checks all rules about it.
fn any_step(machine: &mut Machine, watch: &mut Watch) {
    let before = machine.clone();
    let action: u8 = kani::any();
    kani::assume(action < 4);
    let result = match action {
        0 => {
            let result = machine.change_offer();
            if result.is_ok() {
                watch.offers_seen += 1;
                // (b)
                assert!(machine.confirmed == [false; 2], "offer change clears both");
                assert!(machine.version > before.version, "version increases");
            }
            result
        }
        1 => {
            let side = any_side();
            let version: u32 = kani::any();
            let result = machine.confirm(side, version);
            if result.is_ok() {
                assert!(version == before.version, "only the current version");
                watch.confirmed_at[side.index()] = Some(watch.offers_seen);
            }
            result
        }
        2 => {
            let result = machine.complete();
            if result.is_ok() {
                watch.completions += 1;
                // (a)
                assert!(watch.agreed(), "both confirmed the current offers");
            }
            result
        }
        _ => machine.cancel(),
    };
    // (c)
    assert!(watch.completions <= 1, "completes at most once");
    if before.status != TradeStatus::Open {
        assert!(result == Err(TradeError::Closed), "nothing after the end");
    }
    if result.is_err() {
        assert!(*machine == before, "a refusal changes nothing");
    }
    assert!(
        (machine.status == TradeStatus::Completed) == (watch.completions == 1),
        "completed only by completing"
    );
}

/// Every sequence of up to `STEPS` transitions of a new trade, whatever
/// version it starts at.
#[kani::proof]
#[kani::unwind(9)]
fn any_sequence_from_a_new_trade() {
    let first_version = kani::any();
    let mut machine = Machine::starting_at(first_version);
    let mut watch = Watch {
        first_version,
        offers_seen: 0,
        confirmed_at: [None; 2],
        completions: 0,
    };
    for _ in 0..STEPS {
        any_step(&mut machine, &mut watch);
    }
    // The proof would be worthless if these could not happen.
    kani::cover!(machine.status == TradeStatus::Completed, "can complete");
    kani::cover!(machine.status == TradeStatus::Cancelled, "can be cancelled");
    kani::cover!(
        machine.status == TradeStatus::Completed && watch.offers_seen == 5,
        "can complete after five offers"
    );
}

/// The link between the machine and the observer: the version counts the offer
/// changes from the first version on, a flag means a confirmation of the current offers, and "completed"
/// means completed once, by agreement.
fn linked(machine: &Machine, watch: &Watch) -> bool {
    let flags_are_true = Side::BOTH.iter().all(|side| {
        !machine.confirmed[side.index()]
            || watch.confirmed_at[side.index()] == Some(watch.offers_seen)
    });
    let completed = machine.status == TradeStatus::Completed;
    let from_the_past = |at: &Option<u32>| at.is_none_or(|at| at <= watch.offers_seen);
    watch.first_version.checked_add(watch.offers_seen) == Some(machine.version)
        && watch.confirmed_at.iter().all(from_the_past)
        && flags_are_true
        && watch.completions == u32::from(completed)
        && (!completed || watch.agreed())
}

/// Sequences of any length, by induction: a new trade is `linked`, and from
/// any `linked` state whatsoever each transition obeys the rules and leads to
/// a `linked` state again.
#[kani::proof]
#[kani::unwind(3)]
fn any_step_from_any_state() {
    let first_version = kani::any();
    let new = Watch {
        first_version,
        offers_seen: 0,
        confirmed_at: [None; 2],
        completions: 0,
    };
    assert!(linked(&Machine::starting_at(first_version), &new));

    let status = match kani::any::<u8>() {
        0 => TradeStatus::Open,
        1 => TradeStatus::Completed,
        _ => TradeStatus::Cancelled,
    };
    let mut machine = Machine {
        status,
        version: kani::any(),
        confirmed: kani::any(),
    };
    let mut watch = Watch {
        first_version: kani::any(),
        offers_seen: kani::any(),
        confirmed_at: kani::any(),
        completions: kani::any(),
    };
    kani::assume(linked(&machine, &watch));
    any_step(&mut machine, &mut watch);
    assert!(linked(&machine, &watch), "still linked");
    kani::cover!(status == TradeStatus::Open && machine.status == TradeStatus::Completed);
}

/// For all balances and offers: no gold appears, vanishes or goes negative.
#[kani::proof]
fn gold_is_conserved() {
    let balances: [u64; 2] = kani::any();
    let offered: [u64; 2] = kani::any();
    if let Ok([a, b]) = settle(balances, offered) {
        assert!(
            a.delta.checked_add(b.delta) == Some(0),
            "deltas sum to zero"
        );
        for (side, change) in [(0, a), (1, b)] {
            assert!(offered[side] <= balances[side], "pays only what it has");
            assert!(change.balance_after <= i64::MAX as u64);
            assert!(
                balances[side] as i128 + change.delta as i128 == change.balance_after as i128,
                "balance follows the delta"
            );
            assert!(
                change.delta as i128 == offered[1 - side] as i128 - offered[side] as i128,
                "delta is received minus paid"
            );
        }
        kani::cover!(a.delta < 0);
    }
}
