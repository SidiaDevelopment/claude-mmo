//! Long random sequences of inventory operations.

mod common;

use common::*;
use proptest::prelude::*;
use rules::{Operation, Reason};
use uuid::Uuid;

/// What a random step does. Item numbers beyond the existing ones stand for
/// ids nobody has.
#[derive(Debug, Clone)]
enum Step {
    Move(usize, u16),
    Equip(usize),
    Unequip(usize),
    Destroy(usize),
    Use(usize),
    Sell(usize, u16),
    Add(usize, u16),
    /// Take of one template, add of another, or of the same.
    Exchange((usize, u16), (usize, u16)),
    Lock(Vec<usize>),
    Unlock,
}

fn step() -> impl Strategy<Value = Step> {
    let slot = prop_oneof![8 => 0u16..6, 8 => 0u16..30, 1 => any::<u16>()];
    let units = || prop_oneof![10 => 0u16..=12, 3 => 0u16..=99, 1 => any::<u16>()];
    let item = || 0usize..36;
    prop_oneof![
        8 => (item(), slot).prop_map(|(i, s)| Step::Move(i, s)),
        3 => item().prop_map(Step::Equip),
        2 => item().prop_map(Step::Unequip),
        1 => item().prop_map(Step::Destroy),
        2 => item().prop_map(Step::Use),
        2 => (item(), units()).prop_map(|(i, u)| Step::Sell(i, u)),
        4 => (0usize..8, units()).prop_map(|(t, u)| Step::Add(t, u)),
        3 => ((0usize..8, 0u16..=12), (0usize..8, 1u16..=12))
            .prop_map(|(take, add)| Step::Exchange(take, add)),
        1 => prop::collection::vec(item(), 0..4).prop_map(Step::Lock),
        1 => Just(Step::Unlock),
    ]
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(500))]

    #[test]
    fn random_operations_never_lose_or_duplicate(
        start in any_inventory(0),
        steps in prop::collection::vec(step(), 1..300),
    ) {
        let mut inventory = start;
        let mut next_id = 1000;
        let mut database = Database::new();
        database.insert((), &inventory);

        for (n, step) in steps.into_iter().enumerate() {
            let before = inventory.clone();
            let ids: Vec<Uuid> = before.items().map(|i| i.id).collect();
            let pick = |n: usize| ids.get(n).copied().unwrap_or(id(u128::MAX - n as u128));
            let op_id = id(1_000_000 + n as u128);
            let operation = match step {
                Step::Move(i, to_slot) => Operation::MoveInBag { item: pick(i), to_slot },
                Step::Equip(i) => Operation::Equip { item: pick(i) },
                Step::Unequip(i) => Operation::Unequip { item: pick(i) },
                Step::Destroy(i) => Operation::Destroy { item: pick(i) },
                Step::Use(i) => Operation::Use { item: pick(i) },
                Step::Sell(i, units) => Operation::Sell { item: pick(i), units },
                Step::Add(t, quantity) => {
                    let template = TEMPLATES[t];
                    let new_id = || { next_id += 1; id(next_id) };
                    let plan = inventory.plan_add(op_id, template, quantity, Reason::Loot, rules_of, new_id);
                    prop_assert_eq!(&inventory, &before, "planning changes nothing");
                    let max = u32::from(rules_of(template).max_stack);
                    let bag = before.items().filter(|i| matches!(i.place, rules::Place::Bag(_))).collect::<Vec<_>>();
                    let room: u32 = bag.iter()
                        .filter(|i| i.template == template && !before.is_locked(i.id))
                        .map(|i| max - u32::from(i.quantity)).sum();
                    let free = u32::from(before.layout().bag_slots) - bag.len() as u32;
                    let fits = quantity > 0 && u32::from(quantity) <= room + free * max;
                    prop_assert_eq!(plan.is_ok(), fits, "refused exactly if it does not fit");
                    if let Ok(plan) = plan {
                        for change in &plan.changes { database.write((), (), change)?; }
                        inventory.apply(&plan.changes).unwrap();
                        let mut expected = units(before.items());
                        *expected.entry(template).or_default() += u64::from(quantity);
                        prop_assert_eq!(units(inventory.items()), expected);
                    }
                    check(&before, &inventory, &database)?;
                    continue;
                }
                Step::Exchange(take, add) => {
                    let of = |(t, units): (usize, u16)| (TEMPLATES[t], units);
                    let (take, add) = (of(take), of(add));
                    let new_id = || { next_id += 1; id(next_id) };
                    let plan = inventory.plan_exchange(op_id, &[take], &[add], Reason::Story, rules_of, new_id);
                    prop_assert_eq!(&inventory, &before, "planning changes nothing");
                    let there: u16 = before.items()
                        .filter(|i| matches!(i.place, rules::Place::Bag(_)))
                        .filter(|i| i.template == take.0 && !before.is_locked(i.id))
                        .map(|i| i.quantity).sum();
                    let missing = there < take.1;
                    prop_assert_eq!(plan == Err(rules::RuleError::NoSuchItem), missing);
                    if let Ok(plan) = plan {
                        for change in &plan.changes { database.write((), (), change)?; }
                        inventory.apply(&plan.changes).unwrap();
                        let mut expected = units(before.items());
                        *expected.entry(take.0).or_default() -= u64::from(take.1);
                        *expected.entry(add.0).or_default() += u64::from(add.1);
                        expected.retain(|_, units| *units > 0);
                        prop_assert_eq!(units(inventory.items()), expected);
                    }
                    check(&before, &inventory, &database)?;
                    continue;
                }
                Step::Lock(items) => {
                    let known = items.iter().all(|i| *i < ids.len());
                    let result = inventory.set_locked(items.into_iter().map(pick));
                    prop_assert_eq!(result.is_ok(), known);
                    continue;
                }
                Step::Unlock => { inventory.unlock_all(); continue; }
            };

            let planned = inventory.plan(op_id, operation, rules_of);
            prop_assert_eq!(&inventory, &before, "planning changes nothing");
            let Ok(plan) = planned else { continue };
            prop_assert_eq!(plan.op_id, op_id);
            for change in &plan.changes { database.write((), (), change)?; }
            inventory.apply(&plan.changes).unwrap();

            // Only what was explicitly removed is gone.
            let removed = match operation {
                Operation::Use { item } => Some((item, 1)),
                Operation::Sell { item, units } => Some((item, units)),
                Operation::Destroy { item } => Some((item, before.get(item).unwrap().quantity)),
                _ => None,
            };
            let mut expected = units(before.items());
            if let Some((item, quantity)) = removed {
                let of = expected.get_mut(&before.get(item).unwrap().template).unwrap();
                *of -= u64::from(quantity);
            }
            expected.retain(|_, units| *units > 0);
            prop_assert_eq!(units(inventory.items()), expected);
            check(&before, &inventory, &database)?;
        }
    }
}

fn check(
    before: &rules::Inventory,
    after: &rules::Inventory,
    database: &Database<()>,
) -> Result<(), TestCaseError> {
    check_sound(after)?;
    database.check_equals((), after)?;
    for item in before.items().filter(|i| before.is_locked(i.id)) {
        prop_assert_eq!(after.get(item.id), Some(item), "locked");
        prop_assert!(after.is_locked(item.id));
    }
    Ok(())
}
