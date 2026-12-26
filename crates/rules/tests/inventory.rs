mod common;

use common::*;
use rules::{
    Action, Change, Inventory, Item, ItemId, Layout, Operation,
    Place::{Bag, Equipped},
    Reason, RuleError,
};
use uuid::Uuid;

const OP: Uuid = Uuid::from_u128(0x0b);

fn run(inventory: &mut Inventory, operation: Operation) -> Result<Vec<Change>, RuleError> {
    let plan = inventory.plan(OP, operation, rules_of)?;
    assert_eq!(plan.op_id, OP);
    inventory.apply(&plan.changes).unwrap();
    Ok(plan.changes)
}

fn move_to(n: u128, to_slot: u16) -> Operation {
    Operation::MoveInBag {
        item: id(n),
        to_slot,
    }
}

fn sell(n: u128, units: u16) -> Operation {
    Operation::Sell { item: id(n), units }
}

/// Adds units whose new items are numbered from 100.
fn add(inventory: &mut Inventory, template: ItemId, units: u16) -> Result<Vec<Change>, RuleError> {
    let mut next = 100;
    let new_id = || {
        next += 1;
        id(next - 1)
    };
    let plan = inventory.plan_add(OP, template, units, Reason::ShopBuy, rules_of, new_id)?;
    assert_eq!(plan.op_id, OP);
    inventory.apply(&plan.changes).unwrap();
    Ok(plan.changes)
}

fn actions(changes: &[Change]) -> Vec<(u128, Action, Reason)> {
    let entry = |c: &Change| (c.item.as_u128(), c.action, c.reason);
    changes.iter().map(entry).collect()
}

#[test]
fn move_to_free_slot_swap_and_same_slot() {
    let mut inv = inventory(&[(1, PELT, Bag(0), 1), (2, POTION, Bag(2), 4)]);
    assert_eq!(run(&mut inv, move_to(1, 3)).unwrap().len(), 1);
    assert_eq!(contents(&inv), [(2, Bag(2), 4), (1, Bag(3), 1)]);
    let swap = run(&mut inv, move_to(1, 2)).unwrap();
    assert_eq!((swap.len(), swap[0].reason), (2, Reason::Rearrange));
    assert_eq!(contents(&inv), [(1, Bag(2), 1), (2, Bag(3), 4)]);
    assert!(run(&mut inv, move_to(1, 2)).unwrap().is_empty());
}

#[test]
fn moving_onto_the_same_template_merges() {
    // Everything fits, exactly.
    let mut inv = inventory(&[(1, POTION, Bag(0), 4), (2, POTION, Bag(1), 6)]);
    let changes = run(&mut inv, move_to(1, 1)).unwrap();
    let grown = Action::Adjust {
        at: Bag(1),
        from: 6,
        to: 10,
    };
    let gone = Action::Destroy {
        at: Bag(0),
        quantity: 4,
    };
    assert_eq!(
        actions(&changes),
        [(2, grown, Reason::Merge), (1, gone, Reason::Merge)]
    );
    assert_eq!(contents(&inv), [(2, Bag(1), 10)]);

    // A remainder stays where it was.
    let mut inv = inventory(&[(1, POTION, Bag(0), 5), (2, POTION, Bag(1), 6)]);
    run(&mut inv, move_to(1, 1)).unwrap();
    assert_eq!(contents(&inv), [(1, Bag(0), 1), (2, Bag(1), 10)]);

    // Nothing fits onto a full stack, so the two swap; likewise two items
    // that do not stack.
    run(&mut inv, move_to(1, 1)).unwrap();
    assert_eq!(contents(&inv), [(2, Bag(0), 10), (1, Bag(1), 1)]);
    let mut inv = inventory(&[(1, SWORD, Bag(0), 1), (2, SWORD, Bag(1), 1)]);
    run(&mut inv, move_to(1, 1)).unwrap();
    assert_eq!(contents(&inv), [(2, Bag(0), 1), (1, Bag(1), 1)]);
}

#[test]
fn every_equipment_slot() {
    let mut inv = inventory(&[
        (1, RING, Bag(0), 1),
        (2, ARMOR, Bag(1), 1),
        (3, HELMET, Bag(2), 1),
        (4, SWORD, Bag(3), 1),
    ]);
    for n in 1..=4 {
        let changes = run(&mut inv, Operation::Equip { item: id(n) }).unwrap();
        assert_eq!((changes.len(), changes[0].reason), (1, Reason::Equip));
    }
    let worn = [
        (4, Equipped(0), 1),
        (3, Equipped(1), 1),
        (2, Equipped(2), 1),
        (1, Equipped(3), 1),
    ];
    assert_eq!(contents(&inv), worn);
}

#[test]
fn equip_puts_the_old_one_in_the_vacated_slot_even_with_a_full_bag() {
    let mut inv = inventory(&[
        (1, SWORD, Equipped(0), 1),
        (2, PELT, Bag(0), 1),
        (3, SWORD, Bag(1), 1),
        (4, PELT, Bag(2), 1),
        (5, PELT, Bag(3), 1),
    ]);
    let changes = run(&mut inv, Operation::Equip { item: id(3) }).unwrap();
    let reasons: Vec<_> = changes.iter().map(|c| c.reason).collect();
    assert_eq!(reasons, [Reason::Equip, Reason::Unequip]);
    assert_eq!(inv.at(Equipped(0)).unwrap().id, id(3));
    assert_eq!(inv.at(Bag(1)).unwrap().id, id(1));
}

#[test]
fn unequip_takes_the_first_free_slot() {
    let mut inv = inventory(&[
        (1, RING, Equipped(3), 1),
        (2, PELT, Bag(0), 1),
        (3, PELT, Bag(2), 1),
    ]);
    run(&mut inv, Operation::Unequip { item: id(1) }).unwrap();
    assert_eq!(inv.get(id(1)).unwrap().place, Bag(1));
}

#[test]
fn use_sell_and_destroy() {
    let mut inv = inventory(&[(1, POTION, Bag(0), 7), (2, POTION, Bag(1), 1)]);
    let used = run(&mut inv, Operation::Use { item: id(1) }).unwrap();
    let less = Action::Adjust {
        at: Bag(0),
        from: 7,
        to: 6,
    };
    assert_eq!(actions(&used), [(1, less, Reason::Use)]);
    // The last unit takes the item with it.
    let used = run(&mut inv, Operation::Use { item: id(2) }).unwrap();
    let gone = Action::Destroy {
        at: Bag(1),
        quantity: 1,
    };
    assert_eq!(actions(&used), [(2, gone, Reason::Use)]);

    run(&mut inv, sell(1, 5)).unwrap();
    assert_eq!(contents(&inv), [(1, Bag(0), 1)]);
    let sold = run(&mut inv, sell(1, 1)).unwrap();
    assert_eq!((sold[0].to(), sold[0].reason), (None, Reason::ShopSell));
    assert_eq!(contents(&inv), []);

    let mut inv = inventory(&[(1, POTION, Bag(0), 7)]);
    let destroyed = run(&mut inv, Operation::Destroy { item: id(1) }).unwrap();
    assert_eq!(
        (destroyed[0].from(), destroyed[0].to()),
        (Some(Bag(0)), None)
    );
    assert_eq!(destroyed[0].quantity(), 7);
    assert_eq!(contents(&inv), []);
}

#[test]
fn units_to_remove_must_be_there() {
    let inv = inventory(&[(1, POTION, Bag(0), 7)]);
    for units in [0, 8, u16::MAX] {
        let refused = inv.plan(OP, sell(1, units), rules_of);
        assert_eq!(refused, Err(RuleError::InvalidQuantity));
    }
    assert!(inv.plan(OP, sell(1, 7), rules_of).is_ok());
}

#[test]
fn adding_fills_stacks_first_and_then_free_slots() {
    let mut inv = inventory(&[
        (1, PELT, Bag(0), 1),
        (2, POTION, Bag(1), 8),
        (3, POTION, Bag(3), 9),
    ]);
    let changes = add(&mut inv, POTION, 7).unwrap();
    let new = Action::Create {
        at: Bag(2),
        quantity: 4,
    };
    assert_eq!(changes.len(), 3);
    assert_eq!(actions(&changes)[2], (100, new, Reason::ShopBuy));
    assert_eq!(
        contents(&inv),
        [
            (1, Bag(0), 1),
            (2, Bag(1), 10),
            (100, Bag(2), 4),
            (3, Bag(3), 10)
        ]
    );
    // A full bag still takes what fits into its stacks: exactly 6.
    let before = inv.clone();
    assert_eq!(add(&mut inv, POTION, 7), Err(RuleError::BagFull));
    assert_eq!(inv, before);
    add(&mut inv, POTION, 6).unwrap();
    assert_eq!(add(&mut inv, POTION, 1), Err(RuleError::BagFull));
    assert_eq!(add(&mut inv, PELT, 1), Err(RuleError::BagFull));
}

#[test]
fn adding_at_the_limits() {
    // Exactly the whole bag, and one unit more.
    let mut inv = inventory(&[]);
    assert_eq!(add(&mut inv, POTION, 41), Err(RuleError::BagFull));
    assert_eq!(add(&mut inv, POTION, u16::MAX), Err(RuleError::BagFull));
    assert_eq!(add(&mut inv, POTION, 40).unwrap().len(), 4);
    let mut inv = inventory(&[]);
    assert_eq!(add(&mut inv, SWORD, 5), Err(RuleError::BagFull));
    assert_eq!(add(&mut inv, SWORD, 4).unwrap().len(), 4);
    assert_eq!(add(&mut inv, SWORD, 0), Err(RuleError::InvalidQuantity));

    // No overflow at the largest possible stack.
    let mut inv = inventory(&[(1, ENDLESS, Bag(0), u16::MAX - 1)]);
    add(&mut inv, ENDLESS, u16::MAX).unwrap();
    assert_eq!(
        contents(&inv),
        [(1, Bag(0), u16::MAX), (100, Bag(1), u16::MAX - 1)]
    );
    run(&mut inv, move_to(1, 1)).unwrap();
    assert_eq!(
        contents(&inv),
        [(1, Bag(0), u16::MAX - 1), (100, Bag(1), u16::MAX)]
    );

    // A maximum of 0 is treated as 1.
    let mut inv = inventory(&[]);
    assert_eq!(add(&mut inv, ZERO, 2).unwrap().len(), 2);
}

#[test]
fn new_ids_must_be_new() {
    let inv = inventory(&[(1, PELT, Bag(0), 1)]);
    let add = |units, new_id| {
        let new_id = || id(new_id);
        inv.plan_add(OP, PELT, units, Reason::Loot, rules_of, new_id)
    };
    assert_eq!(add(1, 1), Err(RuleError::Inconsistent));
    assert_eq!(add(2, 9), Err(RuleError::Inconsistent), "the same id twice");
    assert_eq!(add(1, 9).unwrap().changes[0].item, id(9));
}

#[test]
fn a_stack_above_a_lowered_maximum_shrinks_but_never_grows() {
    let mut inv = inventory(&[(1, ARROW, Bag(0), 50), (2, ARROW, Bag(1), 2)]);
    add(&mut inv, ARROW, 1).unwrap();
    assert_eq!(contents(&inv), [(1, Bag(0), 50), (2, Bag(1), 3)]);
    run(&mut inv, move_to(2, 0)).unwrap();
    assert_eq!(contents(&inv), [(2, Bag(0), 3), (1, Bag(1), 50)]);
    run(&mut inv, sell(1, 49)).unwrap();
    run(&mut inv, sell(2, 1)).unwrap();
    run(&mut inv, move_to(1, 0)).unwrap();
    assert_eq!(contents(&inv), [(2, Bag(0), 3)]);
}

#[test]
fn locked_items_stay_as_they_are() {
    let mut inv = inventory(&[
        (1, POTION, Bag(0), 5),
        (2, SWORD, Bag(1), 1),
        (3, POTION, Bag(2), 5),
        (4, HELMET, Bag(3), 1),
        (5, SWORD, Equipped(0), 1),
        (6, HELMET, Equipped(1), 1),
    ]);
    inv.set_locked([id(1), id(2), id(6)]).unwrap();
    let refused = [
        move_to(1, 1),
        move_to(1, 2),
        move_to(3, 0), // would merge into a locked stack
        move_to(4, 1), // would swap with a locked item
        Operation::Equip { item: id(2) },
        Operation::Equip { item: id(4) }, // would displace a locked item
        Operation::Unequip { item: id(6) },
        Operation::Destroy { item: id(1) },
        Operation::Use { item: id(1) },
        sell(1, 1),
    ];
    for operation in refused {
        let result = inv.plan(OP, operation, rules_of);
        assert_eq!(result, Err(RuleError::Locked), "{operation:?}");
    }
    // Others are free, and new units go around the locked stack.
    run(&mut inv, move_to(4, 2)).unwrap();
    assert_eq!(add(&mut inv, POTION, 6), Err(RuleError::BagFull));
    add(&mut inv, POTION, 5).unwrap();
    assert_eq!(inv.get(id(1)).unwrap().quantity, 5);

    // Locking replaces the earlier locks, or fails without changing them.
    let before = inv.clone();
    assert_eq!(inv.set_locked([id(3), id(99)]), Err(RuleError::NoSuchItem));
    assert_eq!(inv, before);
    inv.set_locked([id(3)]).unwrap();
    assert!(inv.is_locked(id(3)) && !inv.is_locked(id(1)));
    run(&mut inv, Operation::Use { item: id(1) }).unwrap();
    inv.unlock_all();
    run(&mut inv, Operation::Use { item: id(3) }).unwrap();
}

#[test]
fn the_lock_of_a_destroyed_item_is_gone() {
    let mut inv = inventory(&[(1, POTION, Bag(0), 5)]);
    // Planned and committed before the lock.
    let plan = inv.plan(OP, sell(1, 5), rules_of).unwrap();
    inv.set_locked([id(1)]).unwrap();
    inv.apply(&plan.changes).unwrap();
    assert!(!inv.is_locked(id(1)));
}

#[test]
fn every_other_refusal() {
    let inv = inventory(&[
        (1, SWORD, Equipped(0), 1),
        (2, PELT, Bag(0), 1),
        (3, CAPE, Bag(1), 1),
        (4, SWORD, Bag(2), 2),
        (5, PELT, Bag(3), 1),
    ]);
    let refused = |operation, error| {
        let result = inv.plan(OP, operation, rules_of);
        assert_eq!(result, Err(error), "{operation:?}");
    };
    refused(move_to(99, 0), RuleError::NoSuchItem);
    refused(Operation::Equip { item: id(99) }, RuleError::NoSuchItem);
    refused(Operation::Unequip { item: id(99) }, RuleError::NoSuchItem);
    refused(Operation::Destroy { item: id(99) }, RuleError::NoSuchItem);
    refused(Operation::Use { item: id(99) }, RuleError::NoSuchItem);
    refused(sell(99, 1), RuleError::NoSuchItem);

    refused(move_to(2, 4), RuleError::InvalidSlot);
    refused(move_to(2, u16::MAX), RuleError::InvalidSlot);

    refused(move_to(1, 0), RuleError::WrongLocation);
    refused(Operation::Equip { item: id(1) }, RuleError::WrongLocation);
    refused(Operation::Unequip { item: id(2) }, RuleError::WrongLocation);
    refused(Operation::Destroy { item: id(1) }, RuleError::WrongLocation);
    refused(Operation::Use { item: id(1) }, RuleError::WrongLocation);
    refused(sell(1, 1), RuleError::WrongLocation);

    refused(Operation::Equip { item: id(2) }, RuleError::NotEquippable);
    refused(Operation::Equip { item: id(3) }, RuleError::NotEquippable);
    // Two units in one stack cannot both be worn.
    refused(Operation::Equip { item: id(4) }, RuleError::NotEquippable);

    refused(Operation::Unequip { item: id(1) }, RuleError::BagFull);
}

#[test]
fn stored_items_that_contradict_each_other_are_refused() {
    let restore = |items: Vec<Item>| Inventory::restore(LAYOUT, items).unwrap_err();
    let pelt = |n, place| item(n, PELT, place, 1);
    let same_place = vec![pelt(1, Bag(0)), pelt(2, Bag(0))];
    assert_eq!(restore(same_place), RuleError::Inconsistent);
    let same_id = vec![pelt(1, Bag(0)), pelt(1, Bag(1))];
    assert_eq!(restore(same_id), RuleError::Inconsistent);
    assert_eq!(restore(vec![pelt(1, Bag(4))]), RuleError::InvalidSlot);
    assert_eq!(restore(vec![pelt(1, Equipped(4))]), RuleError::InvalidSlot);
    let nothing = vec![item(1, POTION, Bag(0), 0)];
    assert_eq!(restore(nothing), RuleError::InvalidQuantity);
}

#[test]
fn outdated_or_broken_changes_are_refused_completely() {
    let mut inv = inventory(&[(1, PELT, Bag(0), 1), (2, POTION, Bag(1), 5)]);
    let before = inv.clone();
    let swap = inv.plan(OP, move_to(1, 1), rules_of).unwrap().changes;
    assert!(inv.apply(&swap[..1]).is_err(), "half a swap");

    let fine = inv.plan(OP, move_to(1, 2), rules_of).unwrap().changes;
    let (at, quantity) = (Bag(1), 5);
    let (from, to) = (Bag(1), Bag(3));
    let broken = [
        (2, POTION, Action::Create { at: to, quantity }),
        (9, POTION, Action::Create { at, quantity }),
        (
            9,
            POTION,
            Action::Create {
                at: Bag(4),
                quantity,
            },
        ),
        (
            9,
            POTION,
            Action::Create {
                at: to,
                quantity: 0,
            },
        ),
        (9, POTION, Action::Move { from, to, quantity }),
        (2, PELT, Action::Move { from, to, quantity }),
        (
            2,
            POTION,
            Action::Move {
                from: Bag(2),
                to,
                quantity,
            },
        ),
        (
            2,
            POTION,
            Action::Move {
                from,
                to: Bag(7),
                quantity,
            },
        ),
        (
            2,
            POTION,
            Action::Move {
                from,
                to,
                quantity: 4,
            },
        ),
        (2, POTION, Action::Adjust { at, from: 4, to: 6 }),
        (2, POTION, Action::Adjust { at, from: 5, to: 0 }),
        (
            2,
            POTION,
            Action::Adjust {
                at: Bag(0),
                from: 5,
                to: 6,
            },
        ),
        (2, POTION, Action::Destroy { at, quantity: 4 }),
        (9, POTION, Action::Destroy { at, quantity }),
    ];
    for (n, template, action) in broken {
        let change = Change {
            item: id(n),
            template,
            action,
            reason: Reason::Rearrange,
        };
        let good = fine.clone().into_iter();
        // Also after changes that would be fine.
        let changes: Vec<Change> = good.chain([change.clone()]).collect();
        assert_eq!(inv.apply(&[change]), Err(RuleError::Inconsistent));
        assert!(inv.apply(&changes).is_err());
        assert_eq!(inv, before);
    }
    inv.apply(&swap).unwrap();
    assert!(inv.apply(&swap).is_err(), "applied twice");
}

#[test]
fn places_and_quantity_of_a_change_match_the_audit_table() {
    let change = |action| Change {
        item: id(1),
        template: POTION,
        action,
        reason: Reason::Loot,
    };
    let (a, b) = (Bag(0), Bag(1));
    let expected = [
        (Action::Create { at: a, quantity: 2 }, None, Some(a), 2),
        (
            Action::Move {
                from: a,
                to: b,
                quantity: 3,
            },
            Some(a),
            Some(b),
            3,
        ),
        (
            Action::Adjust {
                at: a,
                from: 4,
                to: 5,
            },
            Some(a),
            Some(a),
            5,
        ),
        (Action::Destroy { at: a, quantity: 6 }, Some(a), None, 6),
    ];
    for (action, from, to, quantity) in expected {
        let change = change(action);
        assert_eq!(
            (change.from(), change.to(), change.quantity()),
            (from, to, quantity)
        );
    }
}

#[test]
fn the_character_layout_matches_the_database() {
    let layout = Layout {
        bag_slots: rules::BAG_SLOTS,
        equipment_slots: rules::EQUIPMENT_SLOTS,
    };
    assert_eq!((layout.bag_slots, layout.equipment_slots), (30, 4));
}

/// New items are numbered on from the highest number, or from 100.
fn exchange(
    inventory: &mut Inventory,
    take: &[(ItemId, u16)],
    add: &[(ItemId, u16)],
) -> Result<Vec<Change>, RuleError> {
    let highest = inventory.items().map(|i| i.id.as_u128()).max();
    let mut ids = (highest.unwrap_or(0).max(99) + 1..).map(id);
    let new_id = || ids.next().unwrap();
    let plan = inventory.plan_exchange(OP, take, add, Reason::Story, rules_of, new_id)?;
    inventory.apply(&plan.changes).unwrap();
    Ok(plan.changes)
}

#[test]
fn an_exchange_takes_small_stacks_first_and_uses_their_room() {
    let mut inv = inventory(&[
        (1, POTION, Bag(0), 8),
        (2, POTION, Bag(1), 2),
        (3, PELT, Bag(2), 1),
        (4, PELT, Bag(3), 1),
        (5, SWORD, Equipped(0), 1),
    ]);
    let changes = exchange(&mut inv, &[(POTION, 3)], &[(HELMET, 1)]).unwrap();
    assert!(changes.iter().all(|c| c.reason == Reason::Story));
    assert_eq!(
        contents(&inv),
        [
            (1, Bag(0), 7),
            (100, Bag(1), 1),
            (3, Bag(2), 1),
            (4, Bag(3), 1),
            (5, Equipped(0), 1),
        ]
    );
    // All or nothing: too few, worn, or no room.
    let before = inv.clone();
    for (take, add, error) in [
        (vec![(PELT, 2), (POTION, 8)], vec![], RuleError::NoSuchItem),
        (vec![(SWORD, 1)], vec![], RuleError::NoSuchItem),
        (vec![(PELT, 1)], vec![(RING, 2)], RuleError::BagFull),
        (vec![(PELT, 1)], vec![(RING, 0)], RuleError::InvalidQuantity),
    ] {
        assert_eq!(exchange(&mut inv, &take, &add), Err(error));
        assert_eq!(inv, before);
    }
    // What is offered in a trade is not taken.
    inv.set_locked([id(1)]).unwrap();
    let locked = exchange(&mut inv, &[(POTION, 1)], &[]);
    assert_eq!(locked, Err(RuleError::NoSuchItem));
    // Several things at once.
    inv.unlock_all();
    exchange(
        &mut inv,
        &[(PELT, 2), (POTION, 7)],
        &[(ARROW, 4), (RING, 1)],
    )
    .unwrap();
    assert_eq!(inv.items().count(), 5);
}
