//! Killing the real core process while it writes items. Needs `DATABASE_URL`.

mod common;

use std::collections::HashMap;
use std::time::Duration;

use common::process::Process;
use common::*;
use protocol::{
    EntityId, EntityKind, GameEvent, GameRequest, ItemLocation, ItemRequest, ServerMsg,
    ShopRequest, TradeClosed, TradeEvent, TradeRequest, Vec3,
};
use rules::Place;
use sqlx::PgPool;
use tokio::net::TcpListener;
use uuid::Uuid;

async fn world() -> (String, std::sync::Arc<WorldLog>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    (url, start_world(listener).await)
}

/// How long the keeper may need for what a dead core has still asked for.
const REST: Duration = Duration::from_millis(300);

/// The core dies while the keeper writes a pick-up. That is done all the same,
/// and once.
#[sqlx::test(migrations = "../../migrations")]
async fn dying_in_the_middle_of_a_pick_up_does_not_stop_it(pool: PgPool) {
    let (world_url, _world) = world().await;
    let character = create_character(&pool, "Alice", Vec3::default(), 1).await;
    place_on(&pool, character, "arena", -58.0, -60.0).await;
    let mut core = Process::start(&pool, CORE_ID, "arena", &world_url).await;
    let mut gateway = core.enter(&pool, character, "Alice").await;
    let dummy = gateway
        .game("the dummy", "Alice", |e| match e {
            GameEvent::Spawn(s) if matches!(s.kind, EntityKind::Monster { .. }) => Some(s.id),
            _ => None,
        })
        .await;
    gateway
        .request(
            character,
            "Alice",
            GameRequest::StartAttack { target: dummy },
        )
        .await;
    let drop_id = gateway
        .game("loot", "Alice", |e| match e {
            GameEvent::Spawn(s) if matches!(s.kind, EntityKind::Loot { yours: true, .. }) => {
                Some(s.id)
            }
            _ => None,
        })
        .await;

    let mut lock = pool.begin().await.unwrap();
    sqlx::query("LOCK TABLE item_audit IN SHARE MODE")
        .execute(&mut *lock)
        .await
        .unwrap();
    gateway
        .request(character, "Alice", GameRequest::PickUp { drop: drop_id })
        .await;
    eventually("the keeper to wait for the lock", async || {
        let waiting: i64 = sqlx::query_scalar(
            "SELECT count(*) FROM pg_stat_activity
             WHERE datname = current_database() AND wait_event_type = 'Lock' AND query LIKE 'INSERT INTO item_audit%'",
        )
        .fetch_one(&pool)
        .await
        .unwrap();
        waiting == 1
    })
    .await;
    core.kill();
    lock.commit().await.unwrap();

    let core = Process::start(&pool, CORE_ID, "arena", &world_url).await;
    let mut gateway = core.enter(&pool, character, "Again").await;
    assert_eq!(gateway.entered("Again").await.items.len(), 1);
    let audited: i64 = sqlx::query_scalar("SELECT count(*) FROM item_audit")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert!(audited == 1 && item_rows(&pool, character).await.len() == 1);
    assert_audit_clean(&pool).await;
}

/// The core is killed at random moments of a stream of item operations.
#[sqlx::test(migrations = "../../migrations")]
async fn dying_at_any_moment_keeps_items_consistent(pool: PgPool) {
    let (world_url, _world) = world().await;
    let character = create_character(&pool, "Alice", Vec3::default(), 1).await;
    place_on(&pool, character, "arena", 0.0, 0.0).await;
    let mut items = Vec::new();
    for slot in 0..4 {
        items.push(give_item(&pool, character, "iron_sword", Place::Bag(slot)).await);
    }
    items.sort();
    let mut audited = 0;
    for round in 0..8u32 {
        let mut core = Process::start(&pool, CORE_ID, "arena", &world_url).await;
        let session = format!("round {round}");
        let mut gateway = core.enter(&pool, character, &session).await;
        let entered = gateway.entered(&session).await;
        let shown: HashMap<Uuid, (String, Place)> = entered
            .items
            .iter()
            .map(|i| {
                let place = match i.location {
                    ItemLocation::Bag => Place::Bag(i.slot),
                    ItemLocation::Equipped => Place::Equipped(i.slot),
                };
                (i.id, (item_key(i.template), place))
            })
            .collect();
        assert_eq!(shown, item_rows(&pool, character).await);
        let end =
            tokio::time::Instant::now() + Duration::from_micros(fastrand::u64(200_000..900_000));
        let mut req = 0;
        while tokio::time::Instant::now() < end {
            req += 1;
            let item = items[fastrand::usize(..items.len())];
            let op = match req % 4 {
                0 => ItemRequest::Equip { item },
                _ => ItemRequest::MoveInBag {
                    item,
                    to_slot: fastrand::u16(..30),
                },
            };
            gateway
                .request(character, &session, GameRequest::Item { req, op })
                .await;
            tokio::time::sleep(Duration::from_millis(1)).await;
        }
        core.kill();
        tokio::time::sleep(REST).await;
        let mut rows: Vec<Uuid> = item_rows(&pool, character).await.into_keys().collect();
        rows.sort();
        assert_eq!(rows, items, "nothing lost, nothing new");
        assert_audit_clean(&pool).await;
        let now: i64 = sqlx::query_scalar("SELECT count(*) FROM item_audit")
            .fetch_one(&pool)
            .await
            .unwrap();
        println!("round {round}: {} audit rows", now - audited);
        audited = now;
    }
    assert!(audited > 30, "operations were under way: {audited}");
}

/// Two traders beside the merchant, in a core of their own.
struct Market {
    core: Process,
    gateway: Gateway,
    characters: [Uuid; 2],
    ids: [EntityId; 2],
    merchant: EntityId,
}

const NAMES: [&str; 2] = ["Alice", "Bob"];

impl Market {
    async fn open(pool: &PgPool, world_url: &str, characters: [Uuid; 2]) -> Self {
        let core = Process::start(pool, CORE_ID, "arena", world_url).await;
        let mut first = core.enter(pool, characters[0], "unused").await;
        first.entered("unused").await;
        let mut gateway = core.enter(pool, characters[1], NAMES[1]).await;
        let bob = gateway.entered(NAMES[1]).await.you;
        // Both on one link, so that one reader sees everything.
        let epoch: i64 = sqlx::query_scalar("SELECT owner_epoch FROM characters WHERE id = $1")
            .bind(characters[0])
            .fetch_one(pool)
            .await
            .unwrap();
        gateway.attach(characters[0], epoch, NAMES[0]).await;
        let alice = gateway.entered(NAMES[0]).await.you;
        let (mut merchant, mut seen) = (None, false);
        while merchant.is_none() || !seen {
            let spawn = |e| match e {
                GameEvent::Spawn(s) => Some(s),
                _ => None,
            };
            let s = gateway.game("the surroundings", NAMES[0], spawn).await;
            seen |= s.id == bob;
            if matches!(&s.kind, EntityKind::Npc { npc } if *npc == common::npc("merchant")) {
                merchant = Some(s.id);
            }
        }
        Self {
            core,
            gateway,
            characters,
            ids: [alice, bob],
            merchant: merchant.unwrap(),
        }
    }

    async fn trade(&self, who: usize, request: TradeRequest) {
        let request = GameRequest::Trade(request);
        self.gateway
            .request(self.characters[who], NAMES[who], request)
            .await;
    }

    /// Waits until both have been told this, whoever is told first.
    async fn both(&mut self, what: &str, wanted: impl Fn(&TradeEvent) -> bool) {
        let mut told = Vec::new();
        self.gateway
            .until(what, |event| {
                let Event::Message(session, ServerMsg::Game(GameEvent::Trade(event))) = event
                else {
                    return None;
                };
                if wanted(&event) && !told.contains(&session) {
                    told.push(session);
                }
                (told.len() == NAMES.len()).then_some(())
            })
            .await;
    }

    /// Everything up to the confirmations. `first` gives gold and gets items.
    async fn agree(&mut self, first: usize, gold: u64, items: Vec<Uuid>) {
        let second = 1 - first;
        let target = self.ids[second];
        self.trade(first, TradeRequest::Invite { target }).await;
        let from = self.ids[first];
        let invited = |e| match e {
            GameEvent::Trade(TradeEvent::Invited { .. }) => Some(()),
            _ => None,
        };
        self.gateway
            .game("invitation", NAMES[second], invited)
            .await;
        self.trade(second, TradeRequest::Accept { from }).await;
        let opened = |e: &TradeEvent| matches!(e, TradeEvent::Opened { .. });
        self.both("an open trade", opened).await;
        let offer = TradeRequest::SetOffer {
            items: vec![],
            gold,
        };
        self.trade(first, offer).await;
        let offered = items.len();
        self.trade(second, TradeRequest::SetOffer { items, gold: 0 })
            .await;
        let updated = |e| match e {
            GameEvent::Trade(TradeEvent::Updated(v))
                if v.mine.gold == gold && v.theirs.items.len() == offered =>
            {
                Some(v.version)
            }
            _ => None,
        };
        let version = self.gateway.game("offers", NAMES[first], updated).await;
        for who in [first, second] {
            self.trade(who, TradeRequest::Confirm { version }).await;
        }
    }
}

async fn traders(pool: &PgPool) -> [Uuid; 2] {
    let mut characters = [Uuid::nil(); 2];
    for (n, name) in NAMES.into_iter().enumerate() {
        characters[n] = create_character(pool, name, Vec3::default(), 1).await;
        place_on(pool, characters[n], "arena", -58.0 + n as f32, 60.0).await;
        give_gold(pool, characters[n], 100).await;
    }
    characters
}

/// Waits until the keeper is stopped by the lock in the middle of a
/// transaction.
async fn stuck(pool: &PgPool) {
    eventually("the keeper to wait for the lock", async || {
        let waiting: i64 = sqlx::query_scalar(
            "SELECT count(*) FROM pg_stat_activity
             WHERE datname = current_database() AND wait_event_type = 'Lock' AND query LIKE 'INSERT INTO gold_audit%'",
        )
        .fetch_one(pool)
        .await
        .unwrap();
        waiting == 1
    })
    .await;
}

/// The core dies while the keeper has written only a part: everything is done,
/// not a half.
#[sqlx::test(migrations = "../../migrations")]
async fn dying_in_the_middle_of_a_trade_or_purchase_does_not_halve_it(pool: PgPool) {
    let (world_url, _world) = world().await;
    let characters = traders(&pool).await;
    let sword = give_item(&pool, characters[1], "iron_sword", Place::Bag(0)).await;
    for purchase in [false, true] {
        let mut market = Market::open(&pool, &world_url, characters).await;
        let mut lock = pool.begin().await.unwrap();
        sqlx::query("LOCK TABLE gold_audit IN SHARE MODE")
            .execute(&mut *lock)
            .await
            .unwrap();
        if purchase {
            let op = ShopRequest::Buy {
                npc: market.merchant,
                item: item("health_potion"),
                quantity: 3,
            };
            let request = GameRequest::Shop { req: 1, op };
            let gateway = &market.gateway;
            gateway.request(characters[0], NAMES[0], request).await;
        } else {
            market.agree(0, 40, vec![sword]).await;
        }
        stuck(&pool).await;
        market.core.kill();
        lock.commit().await.unwrap();
        // Enters again, behind what the keeper is still doing.
        let market = Market::open(&pool, &world_url, characters).await;
        // The trade first, and then also the purchase of three for 30.
        let first = if purchase { 30 } else { 60 };
        assert_eq!(gold_of(&pool, characters[0]).await, first);
        assert_eq!(gold_of(&pool, characters[1]).await, 140);
        let items = item_rows(&pool, characters[0]).await;
        assert!(items.contains_key(&sword));
        assert_eq!(items.len(), 1 + usize::from(purchase));
        assert!(item_rows(&pool, characters[1]).await.is_empty());
        assert_audit_clean(&pool).await;
        drop(market);
    }
}

/// The core is killed at random moments of a series of trades.
#[sqlx::test(migrations = "../../migrations")]
async fn dying_at_any_moment_of_a_trade_is_all_or_nothing(pool: PgPool) {
    let (world_url, _world) = world().await;
    let characters = traders(&pool).await;
    let sword = give_item(&pool, characters[1], "iron_sword", Place::Bag(0)).await;
    let mut completed = 0;
    for _ in 0..8 {
        let mut market = Market::open(&pool, &world_url, characters).await;
        let life = Duration::from_micros(fastrand::u64(300_000..2_500_000));
        let trading = async {
            loop {
                let mine = item_rows(&pool, characters[0]).await;
                // Whoever has the sword sells it for 7 gold.
                let buyer = usize::from(mine.contains_key(&sword));
                market.agree(buyer, 7, vec![sword]).await;
                let reason = TradeClosed::Completed;
                let done = |e: &TradeEvent| *e == TradeEvent::Closed { reason };
                market.both("the end", done).await;
                completed += 1;
            }
        };
        let _ = tokio::time::timeout(life, trading).await;
        market.core.kill();
        tokio::time::sleep(REST).await;
        let gold = [
            gold_of(&pool, characters[0]).await,
            gold_of(&pool, characters[1]).await,
        ];
        let first_has_it = item_rows(&pool, characters[0]).await.contains_key(&sword);
        let expected = if first_has_it { [93, 107] } else { [100, 100] };
        assert_eq!(gold, expected, "the sword and its price go together");
        assert_audit_clean(&pool).await;
    }
    println!("{completed} trades completed");
    assert!(completed > 3);
}
