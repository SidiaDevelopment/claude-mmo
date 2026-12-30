//! What the keeper writes, in the real tables. Needs `DATABASE_URL`.

mod common;

use std::collections::HashMap;
use std::sync::Arc;
use std::time::Instant;

use common::*;
use keeper_service::book::Book;
use keeper_service::ledger::{Ledger, Reader};
use keeper_service::write::{GoldChange, GoldReason, ItemChange, Owner, Write, WriteError};
use keeping::{Act, FromKeeper, Refusal, ToKeeper};
use protocol::ItemRequest;
use rules::{Action, Change, Place, Reason};
use sqlx::PgPool;
use uuid::Uuid;

const CORE: &str = "core-test";

fn ledger(pool: &PgPool) -> Ledger {
    Ledger::new((*pool.connect_options()).clone())
}

fn owner(character: Uuid) -> (Uuid, Owner) {
    let owner = Owner {
        core: CORE.into(),
        epoch: 1,
    };
    (character, owner)
}

fn gold(character: Uuid, delta: i64, balance_after: i64, other: Uuid) -> GoldChange {
    GoldChange {
        character,
        delta,
        balance_after,
        reason: GoldReason::Trade,
        counterparty: Some(other),
    }
}

#[sqlx::test(migrations = "../../migrations")]
async fn everything_is_written_or_nothing(pool: PgPool) {
    let a = create_character(&pool, "Alice", CORE, 100).await;
    let b = create_character(&pool, "Bob", CORE, 0).await;
    let sword = give(&pool, a, "iron_sword", 0, 1).await;
    let mut ledger = ledger(&pool);
    let give_sword = |quantity| ItemChange {
        owner: b,
        previous_owner: Some(a),
        change: Change {
            item: sword,
            template: item("iron_sword"),
            action: Action::Move {
                from: Place::Bag(0),
                to: Place::Bag(0),
                quantity,
            },
            reason: Reason::Trade,
        },
    };
    let good = Write {
        op: Uuid::new_v4(),
        owners: vec![owner(a), owner(b)],
        items: vec![give_sword(1)],
        gold: vec![gold(a, -40, 60, b), gold(b, 40, 40, a)],
        progress: None,
    };
    let mut wrong_quantity = good.clone();
    wrong_quantity.items = vec![give_sword(2)];
    let mut wrong_gold = good.clone();
    wrong_gold.gold[1].balance_after = 41;
    let mut stranger = good.clone();
    stranger.gold[1].character = Uuid::new_v4();
    for write in [wrong_quantity, wrong_gold, stranger] {
        // Also not the good one that is in the same batch.
        let other = Write {
            op: Uuid::new_v4(),
            items: vec![],
            gold: vec![],
            ..good.clone()
        };
        let result = ledger.write(&[other, write]).await;
        assert!(matches!(result, Err(WriteError::Refused(_))), "{result:?}");
    }
    assert_eq!(gold_of(&pool, a).await, 100);
    assert_eq!(owner_of(&pool, sword).await, Some(a));
    assert!(ledger.done().await.unwrap().is_empty());
    assert_audit_clean(&pool).await;

    ledger.write(std::slice::from_ref(&good)).await.unwrap();
    assert_eq!((gold_of(&pool, a).await, gold_of(&pool, b).await), (60, 40));
    assert_eq!(owner_of(&pool, sword).await, Some(b));
    assert_eq!(ledger.done().await.unwrap(), [good.op]);
    let again = ledger.write(&[good]).await;
    assert!(matches!(again, Err(WriteError::Repeated)));
    assert_audit_clean(&pool).await;
}

/// The keeper of a test: the book and the real database, without lines.
struct Keeper {
    book: Book,
    ledger: Ledger,
    reader: Reader,
}

impl Keeper {
    /// Starts and knows what was done last, like the real one.
    async fn start(pool: &PgPool) -> Self {
        let mut ledger = ledger(pool);
        let done = ledger.done().await.unwrap();
        Self {
            book: Book::new(Arc::new(data().clone()), done),
            ledger,
            reader: Reader::new(pool.clone()),
        }
    }

    fn say(&mut self, message: ToKeeper) {
        self.book.take(&CORE.into(), message);
    }

    async fn settle(&mut self) -> Vec<FromKeeper> {
        loop {
            while let Some(writes) = self.book.plan(500, Instant::now()) {
                let result = if writes.is_empty() {
                    Ok(())
                } else {
                    self.ledger.write(&writes).await
                };
                self.book.written(result);
            }
            let lookups = self.book.lookups();
            if lookups.is_empty() {
                let replies = self.book.replies().into_iter();
                return replies.map(|(_, reply)| reply).collect();
            }
            for lookup in lookups {
                let stored = self.reader.look_up(lookup.character).await;
                self.book.looked_up(lookup, stored);
            }
        }
    }

    async fn results(&mut self) -> HashMap<Uuid, Result<(), Refusal>> {
        let replies = self.settle().await.into_iter();
        let pick = |reply| match reply {
            FromKeeper::Answer { id, result, .. } => Some((id, result)),
            _ => None,
        };
        replies.filter_map(pick).collect()
    }
}

/// Requests of many characters, several of each, in one transaction.
#[sqlx::test(migrations = "../../migrations")]
async fn a_window_full_of_requests_is_one_transaction(pool: PgPool) {
    let mut keeper = Keeper::start(&pool).await;
    let mut asks = Vec::new();
    let mut characters = Vec::new();
    for n in 0..40 {
        let c = create_character(&pool, &format!("Player{n}"), CORE, 100).await;
        let sword = give(&pool, c, "iron_sword", 0, 1).await;
        characters.push((c, sword));
        asks.extend([
            ask(c, 1, Act::Earn { gold: 5 }),
            ask(c, 1, Act::Loot { item: item("herb") }),
            ask(c, 1, Act::Loot { item: item("herb") }),
            ask(c, 1, Act::Item(ItemRequest::Equip { item: sword })),
            ask(
                c,
                1,
                Act::Buy {
                    item: item("health_potion"),
                    quantity: 4,
                },
            ),
            // Too expensive.
            ask(
                c,
                1,
                Act::Buy {
                    item: item("iron_sword"),
                    quantity: 1,
                },
            ),
            ask(c, 1, Act::Item(ItemRequest::Unequip { item: sword })),
            ask(c, 1, Act::Item(ItemRequest::Destroy { item: sword })),
        ]);
    }
    for (c, _) in &characters {
        keeper.say(enter(*c, 1));
    }
    keeper.settle().await;
    asks.iter()
        .for_each(|ask| keeper.say(ToKeeper::Ask(ask.clone())));
    let results = keeper.results().await;
    assert_eq!(results.values().filter(|r| r.is_err()).count(), 40);
    assert_eq!(keeper.book.counts().transactions, 1);
    let transactions: i64 =
        sqlx::query_scalar("SELECT count(DISTINCT xmin::TEXT) FROM keeper_requests")
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(transactions, 1);
    for (c, sword) in &characters {
        assert_eq!(gold_of(&pool, *c).await, 65);
        assert_eq!(owner_of(&pool, *sword).await, None);
    }
    let herbs: i64 = sqlx::query_scalar("SELECT sum(quantity) FROM items WHERE template_id = $1")
        .bind(i32::from(item("herb")))
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(herbs, 80);
    assert_audit_clean(&pool).await;
}

/// The keeper dies after it has written and before it could answer; the core asks
/// the next one the same.
#[sqlx::test(migrations = "../../migrations")]
async fn a_restart_does_nothing_twice(pool: PgPool) {
    let c = create_character(&pool, "Alice", CORE, 100).await;
    let asks = [
        ask(c, 1, Act::Earn { gold: 5 }),
        ask(c, 1, Act::Loot { item: item("herb") }),
        ask(
            c,
            1,
            Act::Buy {
                item: item("health_potion"),
                quantity: 1,
            },
        ),
    ];
    // The third keeper was told nothing about what was done: the database knows.
    for knows in [true, true, false] {
        let mut keeper = Keeper::start(&pool).await;
        if !knows {
            keeper.book = Book::new(Arc::new(data().clone()), []);
        }
        asks.iter()
            .for_each(|ask| keeper.say(ToKeeper::Ask(ask.clone())));
        let results = keeper.results().await;
        assert!(results.len() == 3 && results.values().all(|r| r.is_ok()));
        assert_eq!(gold_of(&pool, c).await, 95);
    }
    let made: i64 = sqlx::query_scalar("SELECT count(*) FROM item_audit")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(made, 2);
    assert_audit_clean(&pool).await;
}

/// Both have confirmed, but the keeper dies before the exchange: the next one
/// knows of no trade, and what was offered is where it was.
#[sqlx::test(migrations = "../../migrations")]
async fn a_restart_between_confirmation_and_exchange_leaves_nothing_half_done(pool: PgPool) {
    let a = create_character(&pool, "Alice", CORE, 100).await;
    let b = create_character(&pool, "Bob", CORE, 0).await;
    let sword = give(&pool, b, "iron_sword", 0, 1).await;
    let mut keeper = Keeper::start(&pool).await;
    let confirm = |character, deal, version| ask(character, 1, Act::Confirm { deal, version });
    for c in [a, b] {
        keeper.say(enter(c, 1));
    }
    keeper.say(ToKeeper::Ask(ask(a, 1, Act::Invite { partner: b })));
    let deal = last_deal(&keeper.settle().await).0;
    keeper.say(ToKeeper::Ask(ask(b, 1, Act::Accept { deal })));
    for (who, items, gold) in [(a, vec![], 60), (b, vec![sword], 0)] {
        let offer = Act::Offer { deal, items, gold };
        keeper.say(ToKeeper::Ask(ask(who, 1, offer)));
    }
    let (_, version) = last_deal(&keeper.settle().await);
    keeper.say(ToKeeper::Ask(confirm(a, deal, version)));
    keeper.settle().await;
    let second = confirm(b, deal, version);
    keeper.say(ToKeeper::Ask(second.clone()));
    // Worked out, but not written.
    let writes = keeper.book.plan(500, Instant::now()).unwrap();
    assert_eq!(writes.len(), 1);
    drop(keeper);

    let mut keeper = Keeper::start(&pool).await;
    keeper.say(ToKeeper::Ask(second.clone()));
    assert!(keeper.results().await[&second.id].is_err());
    assert_eq!((gold_of(&pool, a).await, gold_of(&pool, b).await), (100, 0));
    assert_eq!(owner_of(&pool, sword).await, Some(b));
    assert_audit_clean(&pool).await;
}

/// Number and version of the open trade, or the invitation.
fn last_deal(replies: &[FromKeeper]) -> (u64, u32) {
    let pick = |reply: &FromKeeper| match reply {
        FromKeeper::Trade {
            news: keeping::TradeNews::Is(deal),
            ..
        } => Some(match &deal.stage {
            keeping::Stage::Open(view) => (deal.id, view.version),
            _ => (deal.id, 0),
        }),
        _ => None,
    };
    replies.iter().rev().find_map(pick).expect("a trade")
}

/// Somebody starts a second keeper: it waits until the first has no connection,
/// and then the first can write nothing any more.
#[sqlx::test(migrations = "../../migrations")]
async fn there_is_one_keeper_at_a_time(pool: PgPool) {
    let c = create_character(&pool, "Alice", CORE, 0).await;
    let earn = |balance_after| Write {
        op: Uuid::new_v4(),
        owners: vec![owner(c)],
        items: vec![],
        gold: vec![GoldChange {
            reason: GoldReason::Loot,
            counterparty: None,
            ..gold(c, 1, balance_after, c)
        }],
        progress: None,
    };
    let (mut first, mut second) = (ledger(&pool), ledger(&pool));
    first.write(&[earn(1)]).await.unwrap();
    let refused = second.write(&[earn(2)]).await;
    assert!(matches!(refused, Err(WriteError::Unavailable(_))));
    first.write(&[earn(2)]).await.unwrap();
    // The first loses its connection.
    let cut = "SELECT count(pg_terminate_backend(l.pid)) FROM pg_locks l
               JOIN pg_database d ON d.oid = l.database
               WHERE l.locktype = 'advisory' AND l.granted AND d.datname = current_database()";
    let cut: i64 = sqlx::query_scalar(cut).fetch_one(&pool).await.unwrap();
    assert_eq!(cut, 1);
    tokio::time::sleep(std::time::Duration::from_millis(700)).await;
    second.write(&[earn(3)]).await.unwrap();
    assert!(first.write(&[earn(4)]).await.is_err());
    drop(second);
    tokio::time::sleep(std::time::Duration::from_millis(700)).await;
    assert!(first.write(&[earn(4)]).await.is_err());
    assert!(first.is_deposed());
    assert_eq!(gold_of(&pool, c).await, 3);
}
