mod common;

use common::*;
use rules::{
    Action, GoldChange, Inventory, Party,
    Place::{Bag, Equipped},
    Reason, RuleError, Side, Trade, TradeError, TradePlan, TradeStatus,
};
use uuid::Uuid;

use Side::{A, B};

const OP: Uuid = Uuid::from_u128(0x0b);

fn complete(
    trade: &mut Trade,
    a: (&Inventory, u64),
    b: (&Inventory, u64),
) -> Result<TradePlan, TradeError> {
    let party = |(inventory, gold)| Party { inventory, gold };
    trade.complete(OP, [party(a), party(b)], rules_of)
}

/// A trade of these items and this gold, confirmed by both.
fn agreed(a: (&Inventory, &[u128], u64), b: (&Inventory, &[u128], u64)) -> Trade {
    let mut trade = Trade::new();
    for (side, (inventory, items, gold)) in [(A, a), (B, b)] {
        let items: Vec<Uuid> = items.iter().map(|n| id(*n)).collect();
        trade
            .set_offer(side, &items, gold, inventory, gold)
            .unwrap();
    }
    confirm_both(&mut trade);
    trade
}

fn confirm_both(trade: &mut Trade) {
    for side in Side::BOTH {
        trade.confirm(side, trade.version()).unwrap();
    }
}

#[test]
fn a_simple_trade() {
    let mut a = inventory(&[(1, "sword", Bag(2), 1), (2, "pelt", Bag(0), 1)]);
    let mut b = inventory(&[(11, "ring", Bag(3), 1)]);
    let mut trade = Trade::new();
    assert_eq!((trade.version(), trade.status()), (1, TradeStatus::Open));
    trade.set_offer(A, &[id(1)], 0, &a, 50).unwrap();
    trade.set_offer(B, &[id(11)], 30, &b, 100).unwrap();
    assert_eq!(trade.version(), 3);
    assert_eq!(trade.offer(B).gold, 30);
    assert_eq!(trade.offer(A).items[0].template, "sword");
    trade.confirm(B, 3).unwrap();
    assert!(!trade.is_ready());
    trade.confirm(A, 3).unwrap();
    assert!(trade.is_ready());

    let plan = complete(&mut trade, (&a, 50), (&b, 100)).unwrap();
    assert_eq!(trade.status(), TradeStatus::Completed);
    assert_eq!(plan.op_id, OP);
    let gold = |delta, balance_after| GoldChange {
        delta,
        balance_after,
    };
    assert_eq!(plan.gold, [gold(30, 80), gold(-30, 70)]);
    let sword = &plan.changes[0];
    assert_eq!((sword.owner, sword.previous_owner), (B, Some(A)));
    assert_eq!(sword.change.reason, Reason::Trade);
    let handed_over = Action::Move {
        from: Bag(2),
        to: Bag(0),
        quantity: 1,
    };
    assert_eq!(sword.change.action, handed_over);
    plan.apply([&mut a, &mut b]).unwrap();
    assert_eq!(contents(&a), [(2, Bag(0), 1), (11, Bag(1), 1)]);
    assert_eq!(contents(&b), [(1, Bag(0), 1)]);

    // Once.
    let again = plan.apply([&mut a, &mut b]);
    assert_eq!(again, Err(RuleError::Inconsistent));
    let again = complete(&mut trade, (&a, 80), (&b, 70));
    assert_eq!(again, Err(TradeError::Closed));
}

#[test]
fn any_offer_change_clears_both_confirmations() {
    let a = inventory(&[(1, "sword", Bag(0), 1)]);
    for side in Side::BOTH {
        let mut trade = Trade::new();
        confirm_both(&mut trade);
        // Even one that offers the same again.
        trade.set_offer(side, &[], 0, &a, 0).unwrap();
        assert!(!trade.has_confirmed(A) && !trade.has_confirmed(B));
        assert_eq!(trade.version(), 2);
        assert_eq!(trade.confirm(A, 1), Err(TradeError::StaleVersion));
        assert_eq!(trade.confirm(A, 3), Err(TradeError::StaleVersion));
        assert!(!trade.has_confirmed(A));
        trade.confirm(A, 2).unwrap();
        trade.confirm(A, 2).unwrap();
        let early = complete(&mut trade, (&a, 0), (&a, 0));
        assert_eq!(early, Err(TradeError::NotConfirmed));
        assert_eq!(trade.status(), TradeStatus::Open);
        assert!(trade.has_confirmed(A), "still");
    }
}

#[test]
fn refused_offers_change_nothing() {
    let mut a = inventory(&[
        (1, "sword", Bag(0), 1),
        (2, "sword", Equipped(0), 1),
        (3, "potion", Bag(1), 5),
    ]);
    let mut trade = Trade::new();
    trade.set_offer(A, &[id(1)], 5, &a, 10).unwrap();
    a.set_locked(trade.offered_items(A)).unwrap();
    confirm_both(&mut trade);
    let before = trade.clone();
    let mut refused = |items: &[u128], gold, inventory: &Inventory, error| {
        let items: Vec<Uuid> = items.iter().map(|n| id(*n)).collect();
        assert_eq!(trade.set_offer(A, &items, gold, inventory, 10), Err(error));
        assert_eq!(trade, before);
    };
    refused(&[99], 0, &a, TradeError::InvalidItem);
    refused(&[2], 0, &a, TradeError::InvalidItem);
    refused(&[3, 1, 3], 0, &a, TradeError::InvalidItem);
    refused(&[1], 11, &a, TradeError::NotEnoughGold);
    refused(&[1], u64::MAX, &a, TradeError::NotEnoughGold);
    let mut locked = a.clone();
    locked.set_locked([id(1), id(3)]).unwrap();
    refused(&[1, 3], 0, &locked, TradeError::Locked);

    // The items of the offer itself are locked and may stay in it.
    trade.set_offer(A, &[id(3), id(1)], 10, &a, 10).unwrap();
    assert_eq!(trade.offered_items(A).collect::<Vec<_>>(), [id(3), id(1)]);
}

#[test]
fn nothing_happens_after_the_end() {
    let a = inventory(&[]);
    let mut cancelled = Trade::new();
    confirm_both(&mut cancelled);
    cancelled.cancel().unwrap();
    let mut completed = Trade::new();
    confirm_both(&mut completed);
    complete(&mut completed, (&a, 0), (&a, 0)).unwrap();
    for mut trade in [cancelled, completed] {
        let before = trade.clone();
        assert!(!trade.is_ready());
        let version = trade.version();
        assert_eq!(trade.cancel(), Err(TradeError::Closed));
        assert_eq!(trade.confirm(A, version), Err(TradeError::Closed));
        let offer = trade.set_offer(A, &[], 0, &a, 0);
        assert_eq!(offer, Err(TradeError::Closed));
        let result = complete(&mut trade, (&a, 0), (&a, 0));
        assert_eq!(result, Err(TradeError::Closed));
        assert_eq!(trade, before);
    }
}

#[test]
fn room_counts_what_is_given_away_and_what_fits_into_stacks() {
    let full = [
        (1, "sword", Bag(0), 1),
        (2, "pelt", Bag(1), 1),
        (3, "pelt", Bag(2), 1),
        (4, "potion", Bag(3), 8),
    ];
    let a = inventory(&full);
    let b = inventory(&[
        (11, "ring", Bag(0), 1),
        (12, "potion", Bag(1), 2),
        (13, "potion", Bag(2), 3),
        (14, "ring", Bag(3), 1),
    ]);
    // Full, but one goes and one comes.
    let mut trade = agreed((&a, &[1], 0), (&b, &[11], 0));
    let plan = complete(&mut trade, (&a, 0), (&b, 0)).unwrap();
    let (mut a2, mut b2) = (a.clone(), b.clone());
    plan.apply([&mut a2, &mut b2]).unwrap();
    assert_eq!(a2.at(Bag(0)).unwrap().id, id(11));
    assert_eq!(b2.at(Bag(0)).unwrap().id, id(1));

    // Two potions fit into the stack of eight; that item is used up.
    let mut trade = agreed((&a, &[], 0), (&b, &[12], 0));
    let plan = complete(&mut trade, (&a, 0), (&b, 0)).unwrap();
    let (mut a2, mut b2) = (a.clone(), b.clone());
    plan.apply([&mut a2, &mut b2]).unwrap();
    assert_eq!(a2.get(id(4)).unwrap().quantity, 10);
    assert!(b2.get(id(12)).is_none());

    // Three do not, on either side; and then nothing is possible any more.
    for swapped in [false, true] {
        let (one, two) = ((&a, &[][..], 0), (&b, &[13][..], 0));
        let (mut trade, parties) = if swapped {
            (agreed(two, one), ((&b, 0), (&a, 0)))
        } else {
            (agreed(one, two), ((&a, 0), (&b, 0)))
        };
        let side = if swapped { B } else { A };
        let result = complete(&mut trade, parties.0, parties.1);
        assert_eq!(result, Err(TradeError::BagFull(side)));
        assert_eq!(trade.status(), TradeStatus::Cancelled);
    }
}

#[test]
fn a_partly_merged_stack_is_split_correctly() {
    let mut a = inventory(&[(1, "potion", Bag(3), 7)]);
    let mut b = inventory(&[(11, "potion", Bag(0), 8), (12, "potion", Bag(1), 9)]);
    // The locked stack is left alone.
    b.set_locked([id(12)]).unwrap();
    let mut trade = agreed((&a, &[1], 0), (&b, &[], 0));
    let plan = complete(&mut trade, (&a, 0), (&b, 0)).unwrap();
    plan.apply([&mut a, &mut b]).unwrap();
    assert_eq!(contents(&a), []);
    assert_eq!(
        contents(&b),
        [(11, Bag(0), 10), (12, Bag(1), 9), (1, Bag(2), 5)]
    );
}

#[test]
fn what_was_confirmed_must_still_be_true() {
    let a = inventory(&[(1, "potion", Bag(0), 5)]);
    let b = inventory(&[]);
    let changed = [
        inventory(&[]),
        inventory(&[(1, "potion", Bag(0), 4)]),
        inventory(&[(1, "potion", Bag(0), 6)]),
        inventory(&[(1, "pelt", Bag(0), 5)]),
        inventory(&[(1, "potion", Equipped(0), 5)]),
    ];
    for now in changed {
        let mut trade = agreed((&a, &[1], 0), (&b, &[], 0));
        let result = complete(&mut trade, (&now, 0), (&b, 0));
        assert_eq!(result, Err(TradeError::OfferChanged));
        assert_eq!(trade.status(), TradeStatus::Cancelled);
    }
    // Another place is no difference.
    let moved = inventory(&[(1, "potion", Bag(2), 5)]);
    let mut trade = agreed((&a, &[1], 0), (&b, &[], 0));
    assert!(complete(&mut trade, (&moved, 0), (&b, 0)).is_ok());
    // The gold was spent meanwhile.
    let mut trade = agreed((&a, &[], 7), (&b, &[], 0));
    let result = complete(&mut trade, (&a, 6), (&b, 0));
    assert_eq!(result, Err(TradeError::NotEnoughGold));
    // Both claim to have the same item.
    let mut trade = agreed((&a, &[1], 0), (&b, &[], 0));
    let result = complete(&mut trade, (&a, 0), (&a, 0));
    assert_eq!(result, Err(TradeError::Inconsistent));
}

#[test]
fn gold_at_the_limits() {
    let none = inventory(&[]);
    let max = i64::MAX as u64;
    let trade_gold = |offers: [u64; 2], owned: [u64; 2]| {
        let mut trade = agreed((&none, &[], offers[0]), (&none, &[], offers[1]));
        complete(&mut trade, (&none, owned[0]), (&none, owned[1])).map(|p| p.gold)
    };
    let all = trade_gold([max, 0], [max, 0]).unwrap();
    assert_eq!((all[0].delta, all[0].balance_after), (-i64::MAX, 0));
    assert_eq!((all[1].delta, all[1].balance_after), (i64::MAX, max));
    let crossed = trade_gold([max, max], [max, max]).unwrap();
    assert_eq!((crossed[0].delta, crossed[1].delta), (0, 0));
    let refused = trade_gold([1, 0], [1, max]);
    assert_eq!(refused, Err(TradeError::TooMuchGold));
    let refused = trade_gold([u64::MAX, u64::MAX], [u64::MAX, u64::MAX]);
    assert_eq!(refused, Err(TradeError::TooMuchGold));
}

#[test]
fn a_plan_that_does_not_fit_changes_neither_side() {
    let a = inventory(&[(1, "sword", Bag(0), 1)]);
    let b = inventory(&[(11, "ring", Bag(0), 1)]);
    let mut trade = agreed((&a, &[1], 0), (&b, &[11], 0));
    let plan = complete(&mut trade, (&a, 0), (&b, 0)).unwrap();
    let mut a2 = a.clone();
    let mut without = inventory(&[]);
    assert!(plan.apply([&mut a2, &mut without]).is_err());
    assert_eq!((a2, without), (a, inventory(&[])));
}
