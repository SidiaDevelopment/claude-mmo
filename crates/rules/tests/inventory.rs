use std::collections::{HashMap, HashSet};

use proptest::prelude::*;
use rules::{Change, Inventory, Item, Layout, Operation, Place, Reason, RuleError};
use uuid::Uuid;

const LAYOUT: Layout = Layout {
    bag_slots: 4,
    equipment_slots: 2,
};

fn id(n: u128) -> Uuid {
    Uuid::from_u128(n)
}

/// "sword" goes in slot 0, "ring" in slot 1, "cape" in a slot that does not
/// exist, everything else nowhere.
fn slot_of(template: &str) -> Option<u16> {
    match template {
        "sword" => Some(0),
        "ring" => Some(1),
        "cape" => Some(9),
        _ => None,
    }
}

fn inventory(items: &[(u128, &str, Place)]) -> Inventory {
    let items = items.iter().map(|(n, t, place)| Item {
        id: id(*n),
        template: t.to_string(),
        place: *place,
    });
    Inventory::restore(LAYOUT, items).unwrap()
}

fn run(inventory: &mut Inventory, operation: Operation) -> Result<Vec<Change>, RuleError> {
    let changes = inventory.plan(operation, slot_of)?;
    inventory.apply(&changes).unwrap();
    Ok(changes)
}

use Place::{Bag, Equipped};

#[test]
fn move_to_free_slot_swap_and_same_slot() {
    let mut inv = inventory(&[(1, "pelt", Bag(0)), (2, "sword", Bag(2))]);
    assert_eq!(
        run(
            &mut inv,
            Operation::MoveInBag {
                item: id(1),
                to_slot: 3
            }
        )
        .unwrap()
        .len(),
        1
    );
    assert_eq!(inv.get(id(1)).unwrap().place, Bag(3));
    let swap = run(
        &mut inv,
        Operation::MoveInBag {
            item: id(1),
            to_slot: 2,
        },
    )
    .unwrap();
    assert_eq!((swap.len(), swap[0].reason), (2, Reason::Rearrange));
    assert_eq!(
        (inv.get(id(1)).unwrap().place, inv.get(id(2)).unwrap().place),
        (Bag(2), Bag(3))
    );
    assert!(run(
        &mut inv,
        Operation::MoveInBag {
            item: id(1),
            to_slot: 2
        }
    )
    .unwrap()
    .is_empty());
}

#[test]
fn equip_puts_the_old_one_in_the_vacated_slot_even_with_a_full_bag() {
    let mut inv = inventory(&[
        (1, "sword", Equipped(0)),
        (2, "pelt", Bag(0)),
        (3, "sword", Bag(1)),
        (4, "pelt", Bag(2)),
        (5, "ring", Bag(3)),
    ]);
    let changes = run(&mut inv, Operation::Equip { item: id(3) }).unwrap();
    assert_eq!(
        changes.iter().map(|c| c.reason).collect::<Vec<_>>(),
        [Reason::Equip, Reason::Unequip]
    );
    assert_eq!(
        (inv.get(id(3)).unwrap().place, inv.get(id(1)).unwrap().place),
        (Equipped(0), Bag(1))
    );
    // An empty equipment slot needs no swap.
    assert_eq!(
        run(&mut inv, Operation::Equip { item: id(5) })
            .unwrap()
            .len(),
        1
    );
    assert_eq!(inv.at(Equipped(1)).unwrap().id, id(5));
}

#[test]
fn unequip_takes_the_first_free_slot() {
    let mut inv = inventory(&[
        (1, "sword", Equipped(0)),
        (2, "pelt", Bag(0)),
        (3, "pelt", Bag(2)),
    ]);
    run(&mut inv, Operation::Unequip { item: id(1) }).unwrap();
    assert_eq!(inv.get(id(1)).unwrap().place, Bag(1));
}

#[test]
fn destroy_and_mint() {
    let mut inv = inventory(&[(1, "pelt", Bag(0)), (2, "pelt", Bag(1))]);
    let changes = run(&mut inv, Operation::Destroy { item: id(1) }).unwrap();
    assert_eq!((changes[0].from, changes[0].to), (Some(Bag(0)), None));
    assert!(inv.get(id(1)).is_none());
    let mint = inv.plan_mint(id(9), "ring").unwrap();
    assert_eq!(
        (mint.from, mint.to, mint.reason),
        (None, Some(Bag(0)), Reason::Loot)
    );
    inv.apply(&[mint]).unwrap();
    assert_eq!(inv.plan_mint(id(9), "ring"), Err(RuleError::Inconsistent));
}

#[test]
fn every_refusal() {
    let inv = inventory(&[
        (1, "sword", Equipped(0)),
        (2, "pelt", Bag(0)),
        (3, "cape", Bag(1)),
        (4, "pelt", Bag(2)),
        (5, "pelt", Bag(3)),
    ]);
    let plan = |operation| inv.plan(operation, slot_of).unwrap_err();
    let unknown = id(99);
    for operation in [
        Operation::MoveInBag {
            item: unknown,
            to_slot: 0,
        },
        Operation::Equip { item: unknown },
        Operation::Unequip { item: unknown },
        Operation::Destroy { item: unknown },
    ] {
        assert_eq!(plan(operation), RuleError::NoSuchItem);
    }
    assert_eq!(
        plan(Operation::MoveInBag {
            item: id(2),
            to_slot: 4
        }),
        RuleError::InvalidSlot
    );
    assert_eq!(
        plan(Operation::MoveInBag {
            item: id(2),
            to_slot: u16::MAX
        }),
        RuleError::InvalidSlot
    );
    assert_eq!(
        plan(Operation::MoveInBag {
            item: id(1),
            to_slot: 0
        }),
        RuleError::WrongLocation
    );
    assert_eq!(
        plan(Operation::Equip { item: id(1) }),
        RuleError::WrongLocation
    );
    assert_eq!(
        plan(Operation::Unequip { item: id(2) }),
        RuleError::WrongLocation
    );
    assert_eq!(
        plan(Operation::Destroy { item: id(1) }),
        RuleError::WrongLocation
    );
    assert_eq!(
        plan(Operation::Equip { item: id(2) }),
        RuleError::NotEquippable
    );
    assert_eq!(
        plan(Operation::Equip { item: id(3) }),
        RuleError::NotEquippable
    );
    assert_eq!(plan(Operation::Unequip { item: id(1) }), RuleError::BagFull);
    assert_eq!(inv.plan_mint(id(9), "pelt"), Err(RuleError::BagFull));
}

#[test]
fn stored_items_that_contradict_each_other_are_refused() {
    let item = |n, place| Item {
        id: id(n),
        template: "pelt".into(),
        place,
    };
    let restore = |items: Vec<Item>| Inventory::restore(LAYOUT, items).unwrap_err();
    assert_eq!(
        restore(vec![item(1, Bag(0)), item(2, Bag(0))]),
        RuleError::Inconsistent
    );
    assert_eq!(
        restore(vec![item(1, Bag(0)), item(1, Bag(1))]),
        RuleError::Inconsistent
    );
    assert_eq!(restore(vec![item(1, Bag(4))]), RuleError::InvalidSlot);
    assert_eq!(restore(vec![item(1, Equipped(2))]), RuleError::InvalidSlot);
}

#[test]
fn outdated_or_broken_changes_are_refused_completely() {
    let mut inv = inventory(&[(1, "pelt", Bag(0)), (2, "pelt", Bag(1))]);
    let before = inv.clone();
    let swap = inv
        .plan(
            Operation::MoveInBag {
                item: id(1),
                to_slot: 1,
            },
            slot_of,
        )
        .unwrap();
    assert!(inv.apply(&swap[..1]).is_err(), "half a swap");
    let change = |item, from, to| Change {
        item: id(item),
        template: "pelt".into(),
        from,
        to,
        reason: Reason::Rearrange,
    };
    for broken in [
        change(1, None, None),
        change(1, None, Some(Bag(3))),
        change(1, Some(Bag(1)), Some(Bag(3))),
        change(1, Some(Bag(0)), Some(Bag(7))),
        change(7, Some(Bag(2)), None),
    ] {
        assert_eq!(inv.apply(&[broken]), Err(RuleError::Inconsistent));
    }
    assert_eq!(inv, before);
    inv.apply(&swap).unwrap();
    assert!(inv.apply(&swap).is_err(), "applied twice");
}

/// What a random step does. Item numbers beyond the existing ones stand for
/// ids nobody has.
#[derive(Debug, Clone)]
enum Step {
    Move(usize, u16),
    Equip(usize),
    Unequip(usize),
    Destroy(usize),
    Mint(u8),
}

fn step() -> impl Strategy<Value = Step> {
    let slot = prop_oneof![8 => 0u16..30, 1 => any::<u16>()];
    prop_oneof![
        4 => (0usize..40, slot).prop_map(|(i, s)| Step::Move(i, s)),
        3 => (0usize..40).prop_map(Step::Equip),
        2 => (0usize..40).prop_map(Step::Unequip),
        1 => (0usize..40).prop_map(Step::Destroy),
        3 => any::<u8>().prop_map(Step::Mint),
    ]
}

fn template(n: u8) -> &'static str {
    ["sword", "ring", "pelt", "cape"][n as usize % 4]
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(400))]

    #[test]
    fn random_operations_never_lose_or_duplicate(
        bag_slots in 1u16..=30,
        start in prop::collection::btree_map(0u16..30, any::<u8>(), 0..30),
        equipped in prop::collection::btree_map(0u16..2, any::<u8>(), 0..=2),
        steps in prop::collection::vec(step(), 1..300),
    ) {
        let layout = Layout { bag_slots, equipment_slots: 2 };
        let places = start.iter().filter(|(s, _)| **s < bag_slots).map(|(s, t)| (Bag(*s), *t))
            .chain(equipped.iter().map(|(s, t)| (Equipped(*s), *t)));
        let items: Vec<Item> = places.enumerate()
            .map(|(n, (place, t))| Item { id: id(n as u128), template: template(t).into(), place }).collect();
        let mut next = items.len() as u128;
        let mut inventory = Inventory::restore(layout, items.clone()).unwrap();
        // The database: one row per item.
        let mut rows: HashMap<Uuid, (String, Place)> =
            items.into_iter().map(|i| (i.id, (i.template, i.place))).collect();

        for step in steps {
            let before = inventory.clone();
            let ids: Vec<Uuid> = before.items().map(|i| i.id).collect();
            let mut expected: HashSet<Uuid> = ids.iter().copied().collect();
            let pick = |n: usize| ids.get(n).copied().unwrap_or(Uuid::from_u128(u128::MAX - n as u128));
            let planned = match step {
                Step::Move(i, to_slot) => inventory.plan(Operation::MoveInBag { item: pick(i), to_slot }, slot_of),
                Step::Equip(i) => inventory.plan(Operation::Equip { item: pick(i) }, slot_of),
                Step::Unequip(i) => inventory.plan(Operation::Unequip { item: pick(i) }, slot_of),
                Step::Destroy(i) => {
                    let planned = inventory.plan(Operation::Destroy { item: pick(i) }, slot_of);
                    if planned.is_ok() { expected.remove(&pick(i)); }
                    planned
                }
                Step::Mint(t) => {
                    let planned = inventory.plan_mint(id(next), template(t)).map(|c| vec![c]);
                    if planned.is_ok() { expected.insert(id(next)); next += 1; }
                    planned
                }
            };
            prop_assert_eq!(&inventory, &before, "planning changes nothing");
            let Ok(changes) = planned else { continue };
            inventory.apply(&changes).unwrap();

            for c in &changes {
                match (c.from, c.to) {
                    (None, Some(to)) => prop_assert!(rows.insert(c.item, (c.template.clone(), to)).is_none()),
                    (Some(from), Some(to)) => {
                        let row = rows.get_mut(&c.item).unwrap();
                        prop_assert_eq!(&*row, &(c.template.clone(), from));
                        row.1 = to;
                    }
                    (Some(from), None) => prop_assert_eq!(rows.remove(&c.item), Some((c.template.clone(), from))),
                    (None, None) => prop_assert!(false, "empty change"),
                }
            }
            let held: HashMap<Uuid, (String, Place)> =
                inventory.items().map(|i| (i.id, (i.template.clone(), i.place))).collect();
            prop_assert_eq!(held.len(), inventory.items().count());
            prop_assert_eq!(held.keys().copied().collect::<HashSet<_>>(), expected);
            prop_assert_eq!(held.values().map(|h| h.1).collect::<HashSet<_>>().len(), held.len());
            let in_bounds = held.values().all(|(_, place)| match place {
                Bag(s) => *s < bag_slots,
                Equipped(s) => *s < 2,
            });
            prop_assert!(in_bounds);
            prop_assert_eq!(&held, &rows);
        }
    }
}
