//! Killing the real core process while it writes items. Needs `DATABASE_URL`.

mod common;

use std::collections::HashMap;
use std::net::SocketAddr;
use std::process::{Child, Command, Stdio};
use std::time::Duration;

use common::*;
use protocol::{EntityKind, GameEvent, GameRequest, ItemLocation, ItemRequest, Vec3};
use rpc::core::core_control_client::CoreControlClient;
use rpc::core::AdmitCharacterRequest;
use rules::Place;
use sqlx::PgPool;
use svc_common::AttachSecret;
use tokio::net::TcpListener;
use uuid::Uuid;

/// A core process; killed without warning by `kill` or when dropped.
struct Process {
    child: Child,
    address: SocketAddr,
}

impl Process {
    async fn start(pool: &PgPool, world_url: &str) -> Self {
        let free = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = free.local_addr().unwrap();
        drop(free);
        let child = Command::new(env!("CARGO_BIN_EXE_core"))
            .env("CORE_ID", CORE_ID)
            .env("CORE_MAPS", "arena")
            .env("CORE_GRPC_ADDR", address.to_string())
            .env("CORE_ADVERTISE_URL", format!("http://{address}"))
            .env("WORLD_GRPC_URL", world_url)
            .env("DATABASE_URL", database_url(pool).0)
            .env("INTERNAL_SECRET", SECRET)
            .env("MMO_DATA_DIR", data_dir())
            .env("LOG_LEVEL", "warn")
            .stdout(Stdio::null())
            .spawn()
            .unwrap();
        let process = Self { child, address };
        eventually("the core to listen", async || {
            tokio::net::TcpStream::connect(address).await.is_ok()
        })
        .await;
        process
    }

    fn kill(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }

    /// What world and a gateway do to let a character in.
    async fn enter(&self, pool: &PgPool, character: Uuid, session: &str) -> Gateway {
        // Waits for transactions of a dead core that are still ending.
        let epoch: i64 = sqlx::query_scalar(
            "UPDATE characters SET owner_core = $2, owner_epoch = owner_epoch + 1 WHERE id = $1 RETURNING owner_epoch",
        )
        .bind(character)
        .bind(CORE_ID)
        .fetch_one(pool)
        .await
        .unwrap();
        let channel = svc_common::lazy_channel(&format!("http://{}", self.address)).unwrap();
        CoreControlClient::with_interceptor(channel, AttachSecret::new(SECRET).unwrap())
            .admit_character(AdmitCharacterRequest {
                character_id: character.to_string(),
                owner_epoch: epoch,
                account_id: String::new(),
            })
            .await
            .unwrap();
        let gateway = Gateway::connect(self.address).await;
        gateway.attach(character, epoch, session).await;
        gateway
    }
}

impl Drop for Process {
    fn drop(&mut self) {
        self.kill();
    }
}

async fn world() -> (String, std::sync::Arc<WorldLog>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    (url, start_world(listener).await)
}

/// The core dies in the middle of the transaction of a pick-up: the item row
/// is inserted, the audit row is not.
#[sqlx::test(migrations = "../../migrations")]
async fn dying_in_the_middle_of_a_pick_up_leaves_nothing(pool: PgPool) {
    let (world_url, _world) = world().await;
    let character = create_character(&pool, "Alice", Vec3::default(), 1).await;
    place_on(&pool, character, "arena", -58.0, -60.0).await;
    let mut core = Process::start(&pool, &world_url).await;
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
    eventually("the core to wait for the lock", async || {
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

    let core = Process::start(&pool, &world_url).await;
    let mut gateway = core.enter(&pool, character, "Again").await;
    assert!(gateway.entered("Again").await.items.is_empty());
    let audited: i64 = sqlx::query_scalar("SELECT count(*) FROM item_audit")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert!(audited == 0 && item_rows(&pool, character).await.is_empty());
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
        let mut core = Process::start(&pool, &world_url).await;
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
                (i.id, (i.template.clone(), place))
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
        // Like `enter`, wait until the transactions of the dead core ended.
        sqlx::query("SELECT 1 FROM characters FOR UPDATE")
            .execute(&pool)
            .await
            .unwrap();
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
