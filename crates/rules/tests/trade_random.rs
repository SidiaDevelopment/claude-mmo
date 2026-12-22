//! Random interleavings of everything two traders can do.

mod common;

use std::collections::BTreeSet;
use std::sync::atomic::{AtomicU32, Ordering};

use common::*;
use proptest::prelude::*;
use rules::{Action, Inventory, Party, Reason, Side, Trade, TradeError, TradeStatus};
use uuid::Uuid;

#[derive(Debug, Clone)]
enum Step {
    /// Item numbers beyond the existing ones stand for unknown ids. Gold in
    /// percent of what the side has.
    Offer(Side, Vec<usize>, u64),
    /// How far behind the current version the confirmed one is.
    Confirm(Side, u32),
    Complete,
    Cancel,
    /// Loot arrives during the trade.
    Loot(Side, usize, u16),
    /// Gold is spent during the trade, in percent.
    Spend(Side, u64),
}

fn side() -> impl Strategy<Value = Side> {
    prop_oneof![Just(Side::A), Just(Side::B)]
}

fn offer() -> impl Strategy<Value = Step> {
    let items = prop_oneof![
        6 => prop::collection::btree_set(0usize..12, 0..6).prop_map(|s| s.into_iter().collect()),
        1 => prop::collection::vec(0usize..36, 0..8),
    ];
    let percent = prop_oneof![8 => 0u64..=100, 1 => 101u64..200];
    (side(), items, percent).prop_map(|(s, i, g)| Step::Offer(s, i, g))
}

/// Some offers, so that few trades are about nothing, then anything.
fn steps() -> impl Strategy<Value = Vec<Step>> {
    let offers = prop::collection::vec(offer(), 0..5);
    let steps = prop::collection::vec(step(), 1..60);
    (offers, steps).prop_map(|(offers, steps)| [offers, steps].concat())
}

fn step() -> impl Strategy<Value = Step> {
    prop_oneof![
        6 => offer(),
        16 => (side(), prop_oneof![6 => Just(0u32), 1 => 1u32..4]).prop_map(|(s, v)| Step::Confirm(s, v)),
        6 => Just(Step::Complete),
        1 => (0u8..4).prop_map(|n| if n == 0 { Step::Cancel } else { Step::Complete }),
        1 => (side(), 0usize..8, 1u16..12).prop_map(|(s, t, u)| Step::Loot(s, t, u)),
        1 => (side(), 0u64..50).prop_map(|(s, g)| Step::Spend(s, g)),
    ]
}

/// Everything outside the trade: what the two really have.
#[derive(Debug, Clone, PartialEq)]
struct World {
    inventories: [Inventory; 2],
    gold: [u64; 2],
}

impl World {
    fn ids(&self) -> BTreeSet<Uuid> {
        let items = self.inventories.iter().flat_map(|i| i.items());
        items.map(|i| i.id).collect()
    }

    fn units(&self) -> Units {
        units(self.inventories.iter().flat_map(|i| i.items()))
    }
}

/// How often the interesting things happened, to be sure they were tested.
#[derive(Default)]
struct Seen {
    completed: AtomicU32,
    merged: AtomicU32,
    bag_full: AtomicU32,
    not_enough_gold: AtomicU32,
}

fn count(counter: &AtomicU32) {
    counter.fetch_add(1, Ordering::Relaxed);
}

#[test]
fn a_trade_happens_entirely_and_as_confirmed_or_not_at_all() {
    let seen = Seen::default();
    proptest!(ProptestConfig::with_cases(5000), |(
        a in any_inventory(0),
        b in any_inventory(100),
        gold in [0u64..1000, 0u64..1000],
        steps in steps(),
    )| {
        let mut world = World { inventories: [a, b], gold };
        let mut trade = Trade::new();
        let mut next_id = 1000;
        // Kept independently of the trade: what each side agreed to.
        let mut agreed_to = [None, None];
        let mut completions = 0;

        for step in steps {
            let trade_before = trade.clone();
            let world_before = world.clone();
            let open = trade.status() == TradeStatus::Open;
            match step {
                Step::Offer(side, items, percent) => {
                    let s = side.index();
                    let ids: Vec<Uuid> = world.inventories[s].items().map(|i| i.id).collect();
                    let items: Vec<Uuid> = items.into_iter()
                        .map(|n| ids.get(n).copied().unwrap_or(id(u128::MAX - n as u128))).collect();
                    let owned = world.gold[s];
                    let offer = trade.set_offer(side, &items, owned * percent / 100, &world.inventories[s], owned);
                    if offer.is_ok() {
                        prop_assert!(open);
                        prop_assert!(!trade.has_confirmed(Side::A) && !trade.has_confirmed(Side::B));
                        prop_assert!(trade.version() > trade_before.version());
                        prop_assert_eq!(trade.offer(side.other()), trade_before.offer(side.other()));
                        prop_assert_eq!(trade.offered_items(side).collect::<Vec<_>>(), items);
                        world.inventories[s].set_locked(trade.offered_items(side)).unwrap();
                        agreed_to = [None, None];
                    } else {
                        prop_assert_eq!(&trade, &trade_before);
                    }
                }
                Step::Confirm(side, behind) => {
                    let version = trade.version().saturating_sub(behind);
                    let current = version == trade.version();
                    let result = trade.confirm(side, version);
                    prop_assert_eq!(result.is_ok(), open && current);
                    if result.is_ok() {
                        agreed_to[side.index()] =
                            Some((trade.offer(Side::A).clone(), trade.offer(Side::B).clone()));
                    } else {
                        prop_assert_eq!(&trade, &trade_before);
                    }
                }
                Step::Cancel => {
                    prop_assert_eq!(trade.cancel().is_ok(), open);
                    if open {
                        prop_assert_eq!(trade.status(), TradeStatus::Cancelled);
                    }
                }
                Step::Loot(side, t, units) => {
                    let inventory = &mut world.inventories[side.index()];
                    let new_id = || { next_id += 1; id(next_id) };
                    let plan = inventory.plan_add(id(1), TEMPLATES[t], units, Reason::Loot, rules_of, new_id);
                    if let Ok(plan) = plan { inventory.apply(&plan.changes).unwrap(); }
                    continue;
                }
                Step::Spend(side, percent) => {
                    world.gold[side.index()] -= world.gold[side.index()] * percent / 100;
                    continue;
                }
                Step::Complete => {
                    let [a, b] = &world.inventories;
                    let parties = [
                        Party { inventory: a, gold: world.gold[0] },
                        Party { inventory: b, gold: world.gold[1] },
                    ];
                    let result = trade.complete(id(2), parties, rules_of);
                    prop_assert_eq!(&world, &world_before, "planning changes nothing");
                    match result {
                        Ok(plan) => {
                            completions += 1;
                            prop_assert_eq!(completions, 1);
                            prop_assert_eq!(trade.status(), TradeStatus::Completed);
                            // Both agreed to exactly the offers that are exchanged.
                            let offers = Some((trade.offer(Side::A).clone(), trade.offer(Side::B).clone()));
                            prop_assert_eq!(&agreed_to, &[offers.clone(), offers]);
                            check_exchange(&trade, &plan, &mut world, &seen)?;
                        }
                        Err(TradeError::Closed) => prop_assert!(!open),
                        Err(TradeError::NotConfirmed) => {
                            prop_assert!(open && agreed_to.contains(&None));
                            prop_assert_eq!(&trade, &trade_before);
                        }
                        Err(error) => {
                            match error {
                                TradeError::BagFull(_) => count(&seen.bag_full),
                                TradeError::NotEnoughGold => count(&seen.not_enough_gold),
                                _ => {}
                            }
                            prop_assert!(matches!(error, TradeError::BagFull(_) | TradeError::NotEnoughGold),
                                "with locked offers nothing else can go wrong: {error}");
                            prop_assert_eq!(trade.status(), TradeStatus::Cancelled);
                        }
                    }
                }
            }
            if !open { prop_assert_eq!(&trade, &trade_before, "the end is final"); }
            if trade.status() != TradeStatus::Completed {
                // Nothing but the locks may differ.
                prop_assert_eq!(world.units(), world_before.units());
                prop_assert_eq!(world.ids(), world_before.ids());
                prop_assert_eq!(world.gold, world_before.gold);
            }
        }
    });
    for (what, counter) in [
        ("completed", seen.completed),
        ("merged", seen.merged),
        ("bag full", seen.bag_full),
        ("not enough gold", seen.not_enough_gold),
    ] {
        let times = counter.into_inner();
        println!("{what}: {times}");
        assert!(times >= 20, "{what} was hardly tested: {times}");
    }
}

/// Carries out a plan and checks that it exchanges the offers and nothing
/// else.
fn check_exchange(
    trade: &Trade,
    plan: &rules::TradePlan,
    world: &mut World,
    seen: &Seen,
) -> Result<(), TestCaseError> {
    let before = world.clone();
    let mut database = Database::new();
    for side in Side::BOTH {
        database.insert(side, &before.inventories[side.index()]);
    }
    let mut absorbed = BTreeSet::new();
    for step in &plan.changes {
        let previous = step.previous_owner.unwrap_or(step.owner);
        prop_assert_ne!(step.previous_owner, Some(step.owner));
        prop_assert_eq!(step.change.reason, Reason::Trade);
        prop_assert!(
            !matches!(step.change.action, Action::Create { .. }),
            "a trade creates nothing"
        );
        if step.change.to().is_none() {
            absorbed.insert(step.change.item);
        }
        database.write(previous, step.owner, &step.change)?;
    }
    let [a, b] = &mut world.inventories;
    plan.apply([a, b]).unwrap();

    for side in Side::BOTH {
        let (s, o) = (side.index(), side.other().index());
        check_sound(&world.inventories[s])?;
        database.check_equals(side, &world.inventories[s])?;

        // Per side: what it had, minus what it gave, plus what it got.
        let mut expected = units(before.inventories[s].items());
        for given in &trade.offer(side).items {
            *expected.get_mut(&given.template).unwrap() -= u64::from(given.quantity);
        }
        for got in &trade.offer(side.other()).items {
            *expected.entry(got.template.clone()).or_default() += u64::from(got.quantity);
        }
        expected.retain(|_, units| *units > 0);
        prop_assert_eq!(units(world.inventories[s].items()), expected);

        // Each item given has one owner, the receiver, unless all its units
        // went into stacks the receiver has.
        for given in trade.offered_items(side) {
            prop_assert!(world.inventories[s].get(given).is_none());
            let received = world.inventories[o].get(given).is_some();
            prop_assert!(received != absorbed.contains(&given));
        }
        // What was not offered stays, in its place.
        for kept in before.inventories[s].items() {
            if !trade.offered_items(side).any(|i| i == kept.id) {
                let now = world.inventories[s].get(kept.id);
                prop_assert_eq!(now.map(|i| i.place), Some(kept.place));
            }
        }

        let gold = plan.gold[s];
        let delta = trade.offer(side.other()).gold as i64 - trade.offer(side).gold as i64;
        prop_assert_eq!(gold.delta, delta);
        prop_assert_eq!(before.gold[s] as i64 + delta, gold.balance_after as i64);
        world.gold[s] = gold.balance_after;
    }
    prop_assert_eq!(plan.gold[0].delta + plan.gold[1].delta, 0);
    prop_assert_eq!(
        world.gold.iter().sum::<u64>(),
        before.gold.iter().sum::<u64>()
    );
    prop_assert_eq!(world.units(), before.units(), "no unit lost or made");
    let expected: BTreeSet<Uuid> = before.ids().difference(&absorbed).copied().collect();
    prop_assert_eq!(world.ids(), expected, "no item lost or made");
    for item in &absorbed {
        let stacks = before.inventories.iter().filter_map(|i| i.get(*item));
        prop_assert!(stacks
            .into_iter()
            .all(|i| rules_of(&i.template).max_stack > 1));
        prop_assert!(Side::BOTH
            .iter()
            .any(|s| trade.offered_items(*s).any(|i| i == *item)));
    }
    count(&seen.completed);
    if !absorbed.is_empty() {
        count(&seen.merged);
    }
    Ok(())
}
