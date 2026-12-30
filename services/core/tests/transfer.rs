//! Portals between two complete cores: real gRPC, real PostgreSQL, and a
//! world that is fake (with the real ownership rules and every failure) or
//! the real service. Needs `DATABASE_URL`.

mod common;

use std::sync::Arc;
use std::time::Duration;

use common::process::Process;
use common::*;
use core_service::config::Timings;
use protocol::{EntityKind, GameEvent, GameRequest, ItemRequest, ShopRequest, Vec3};
use rpc::core::DropReason;
use rules::Place;
use sqlx::PgPool;
use tokio::net::TcpListener;
use uuid::Uuid;

const OTHER: &str = "core-other";
const IN_PORTAL: (f32, f32) = (-60.0, 84.0);

fn quick() -> Timings {
    Timings {
        transfer_timeout: Duration::from_millis(700),
        ..timings()
    }
}

struct Two {
    arena: TestCore,
    haven: TestCore,
    world: Arc<WorldLog>,
}

async fn fake_world(pool: &PgPool) -> (String, Arc<WorldLog>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let world = start_world(listener).await;
    world.pool.set(pool.clone()).unwrap();
    (url, world)
}

async fn core(
    pool: &PgPool,
    id: &str,
    maps: &[&str],
    timings: Timings,
    world_url: &str,
    world: &Arc<WorldLog>,
) -> TestCore {
    let store = Arc::new(TestStore::of_core(pool, id));
    let social = "http://127.0.0.1:9";
    let (url, world) = (world_url.to_owned(), world.clone());
    TestCore::start_as(id, maps, store, timings, url, world, social).await
}

impl Two {
    async fn start(pool: &PgPool, timings: Timings) -> Self {
        let (url, world) = fake_world(pool).await;
        let arena = core(pool, CORE_ID, &["arena"], timings.clone(), &url, &world).await;
        let haven = core(pool, OTHER, &["haven"], timings, &url, &world).await;
        eventually("both to register", async || {
            world.registrations.lock().unwrap().len() == 2
        })
        .await;
        Self {
            arena,
            haven,
            world,
        }
    }

    fn set(&self, mode: Transfer) {
        *self.world.transfer.lock().unwrap() = mode;
    }

    fn asked(&self) -> usize {
        self.world.transfers.lock().unwrap().len()
    }
}

/// A character with things to lose.
async fn traveller(pool: &PgPool, name: &str, at: (f32, f32)) -> Uuid {
    let character = create_character(pool, name, Vec3::default(), 1).await;
    place_on(pool, character, "arena", at.0, at.1).await;
    give_gold(pool, character, 77).await;
    give_stack(pool, character, "health_potion", Place::Bag(4), 7).await;
    give_item(pool, character, "iron_sword", Place::Equipped(0)).await;
    sqlx::query("UPDATE characters SET xp = 330 WHERE id = $1")
        .bind(character)
        .execute(pool)
        .await
        .unwrap();
    character
}

async fn enter(core: &TestCore, character: Uuid, epoch: i64, session: &str) -> Gateway {
    core.admit(character, epoch).await.unwrap();
    let mut gateway = core.gateway().await;
    gateway.attach(character, epoch, session).await;
    gateway.entered(session).await;
    gateway
}

async fn row(pool: &PgPool, character: Uuid) -> (String, Option<String>, i64) {
    let (map, owner, epoch): (i32, _, _) =
        sqlx::query_as("SELECT map_id, owner_core, owner_epoch FROM characters WHERE id = $1")
            .bind(character)
            .fetch_one(pool)
            .await
            .unwrap();
    (map_key_of(map), owner, epoch)
}

/// Lets the character in where the database says it is, as world does, and
/// checks that nothing is missing.
async fn assert_complete(pool: &PgPool, two: &Two, character: Uuid) -> String {
    let (map, ..) = row(pool, character).await;
    let (core, id) = match map.as_str() {
        "arena" => (&two.arena, CORE_ID),
        "haven" => (&two.haven, OTHER),
        other => panic!("{other}"),
    };
    let epoch = take(pool, character, id).await;
    core.admit(character, epoch).await.unwrap();
    let mut gateway = core.gateway().await;
    gateway.attach(character, epoch, "check").await;
    let entered = gateway.entered("check").await;
    assert_eq!(map_key(entered.map), map);
    let mut items: Vec<_> = entered
        .items
        .iter()
        .map(|i| (item_key(i.template), i.quantity))
        .collect();
    items.sort();
    assert_eq!(
        items,
        [("health_potion".into(), 7), ("iron_sword".into(), 1)]
    );
    let stats = entered.stats;
    assert_eq!((stats.gold, stats.level, stats.xp), (77, 3, 10));
    assert_audit_clean(pool).await;
    map
}

async fn take(pool: &PgPool, character: Uuid, core_id: &str) -> i64 {
    sqlx::query_scalar(
        "UPDATE characters SET owner_core = $2, owner_epoch = owner_epoch + 1 WHERE id = $1 RETURNING owner_epoch",
    )
    .bind(character)
    .bind(core_id)
    .fetch_one(pool)
    .await
    .unwrap()
}

#[sqlx::test(migrations = "../../migrations")]
async fn there_and_back_again(pool: PgPool) {
    let two = Two::start(&pool, timings()).await;
    let character = traveller(&pool, "Alice", (-60.0, 82.0)).await;
    let mut gateway = enter(&two.arena, character, 1, "s").await;
    // Walk in.
    for seq in 1..=8 {
        let step = vec![input(seq, [0.0, 1.0])];
        gateway.send_move(character, "s", step).await;
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    let to = gateway.transferred("s").await;
    let address = format!("http://{}", two.haven.address);
    assert_eq!(
        (to.core_grpc_addr, map_key_of(to.map_id)),
        (address, "haven".into())
    );
    let expected = ("haven".into(), Some(OTHER.into()), to.owner_epoch);
    assert_eq!(row(&pool, character).await, expected);
    assert_eq!(two.arena.stats(false).await.players, 0);
    assert!(two.arena.releases().is_empty());

    let mut there = two.haven.gateway().await;
    there.attach(character, to.owner_epoch, "s").await;
    let entered = there.entered("s").await;
    assert_eq!(entered.position, Vec3::default());
    assert_eq!((entered.stats.gold, entered.stats.level), (77, 3));
    // And back: 10 m to the portal, stopping inside.
    for seq in 1..=30 {
        let step = vec![input(seq, [0.0, 1.0])];
        there.send_move(character, "s", step).await;
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    let back = there.transferred("s").await;
    assert_eq!(map_key_of(back.map_id), "arena");
    gateway.attach(character, back.owner_epoch, "s").await;
    let entered = gateway.entered("s").await;
    assert_eq!(entered.position, Vec3::new(-60.0, 0.0, 75.0));
    assert_eq!(assert_complete(&pool, &two, character).await, "arena");
}

/// Every answer of world, and none.
#[sqlx::test(migrations = "../../migrations")]
async fn every_outcome_leaves_the_character_in_one_place(pool: PgPool) {
    let two = Two::start(&pool, quick()).await;
    let cases = [
        (Transfer::Refuse, true, "arena"),
        (Transfer::Error, true, "arena"),
        (Transfer::Hang, true, "arena"),
        (Transfer::Lose, false, "arena"),
        (Transfer::MoveAndError, false, "haven"),
        (Transfer::MoveAndHang, false, "haven"),
    ];
    for (n, (mode, stays, map)) in cases.into_iter().enumerate() {
        println!("{mode:?}");
        two.set(mode);
        let before = two.asked();
        let character = traveller(&pool, &format!("Alice{n}"), IN_PORTAL).await;
        let mut gateway = enter(&two.arena, character, 1, "s").await;
        if stays {
            eventually("world to be asked", async || two.asked() > before).await;
            // Frozen until the answer, then it walks out of the portal.
            let mut seq = 0;
            loop {
                seq += 1;
                let step = vec![input(seq, [1.0, 0.0])];
                gateway.send_move(character, "s", step).await;
                let ack = gateway.ack("s", seq).await.ack.unwrap();
                if ack.position.x > -57.5 {
                    break;
                }
                assert!(seq < 200, "{mode:?}: still frozen");
            }
            let expected = ("arena".into(), Some(CORE_ID.into()), 1);
            assert_eq!(row(&pool, character).await, expected, "{mode:?}");
            // It really works on: items can be changed.
            let npc = protocol::EntityId(0);
            let op = ShopRequest::Buy {
                npc,
                item: item("health_potion"),
                quantity: 1,
            };
            let request = GameRequest::Shop { req: 3, op };
            gateway.request(character, "s", request).await;
            let answer = |e| matches!(e, GameEvent::ShopResult { req: 3, .. }).then_some(());
            gateway.game("an answer", "s", answer).await;
            assert!(two.arena.evict(character).await.unwrap());
        } else {
            let reason = gateway.dropped("s").await;
            assert_eq!(reason, DropReason::TransferFailed, "{mode:?}");
        }
        assert_eq!(assert_complete(&pool, &two, character).await, map);
    }
}

#[sqlx::test(migrations = "../../migrations")]
async fn an_unreachable_world_changes_nothing(pool: PgPool) {
    let (_, world) = fake_world(&pool).await;
    let nowhere = "http://127.0.0.1:9";
    let arena = core(&pool, CORE_ID, &["arena"], quick(), nowhere, &world).await;
    let character = traveller(&pool, "Alice", IN_PORTAL).await;
    let mut gateway = enter(&arena, character, 1, "s").await;
    let mut seq = 0;
    loop {
        seq += 1;
        let step = vec![input(seq, [1.0, 0.0])];
        gateway.send_move(character, "s", step).await;
        if gateway.ack("s", seq).await.ack.unwrap().position.x > -57.5 {
            break;
        }
    }
    assert!(arena.evict(character).await.unwrap());
    let expected = ("arena".into(), Some(CORE_ID.into()), 1);
    assert_eq!(row(&pool, character).await, expected);
}

/// The destination does not let the character in.
#[sqlx::test(migrations = "../../migrations")]
async fn a_destination_that_refuses(pool: PgPool) {
    let two = Two::start(&pool, quick()).await;
    two.haven.store.set(Fault::Fail);
    let character = traveller(&pool, "Alice", IN_PORTAL).await;
    let mut gateway = enter(&two.arena, character, 1, "s").await;
    assert_eq!(gateway.dropped("s").await, DropReason::TransferFailed);
    two.haven.store.set(Fault::None);
    assert_eq!(assert_complete(&pool, &two, character).await, "arena");
}

#[sqlx::test(migrations = "../../migrations")]
async fn one_core_with_both_maps(pool: PgPool) {
    let (url, world) = fake_world(&pool).await;
    let maps = ["arena", "haven"];
    let both = core(&pool, CORE_ID, &maps, timings(), &url, &world).await;
    eventually("registration", async || {
        !world.registrations.lock().unwrap().is_empty()
    })
    .await;
    let character = traveller(&pool, "Alice", IN_PORTAL).await;
    let mut gateway = enter(&both, character, 1, "s").await;
    let to = gateway.transferred("s").await;
    assert_eq!(
        (map_key_of(to.map_id).as_str(), to.owner_epoch),
        ("haven", 2)
    );
    gateway.attach(character, 2, "s").await;
    let entered = gateway.entered("s").await;
    assert_eq!((entered.map, entered.stats.gold), (map("haven"), 77));
    assert_eq!(both.stats(false).await.players, 1);
    assert_audit_clean(&pool).await;
}

/// The source goes on writing although the character has been moved and is
/// somewhere else: nothing of it arrives.
#[sqlx::test(migrations = "../../migrations")]
async fn a_source_that_lost_ownership_writes_nothing(pool: PgPool) {
    let two = Two::start(&pool, timings()).await;
    let character = traveller(&pool, "Alice", (0.0, 0.0)).await;
    let mut gateway = enter(&two.arena, character, 1, "s").await;
    sqlx::query("UPDATE characters SET owner_core = $1, owner_epoch = 2, map_id = 1002, pos_x = 1, pos_z = 1")
        .bind(OTHER)
        .execute(&pool)
        .await
        .unwrap();
    // Until then what it asks is still done: that is how whatever is on its way
    // at a hand-over gets finished.
    two.haven.admit(character, 2).await.unwrap();
    let items = item_rows(&pool, character).await;
    let potions = items.iter().find(|i| i.1 .0 == "health_potion").unwrap();
    let op = ItemRequest::Destroy { item: *potions.0 };
    let request = GameRequest::Item { req: 1, op };
    gateway.request(character, "s", request).await;
    assert_eq!(gateway.dropped("s").await, DropReason::NotOwner);
    assert_eq!(saved(&pool, character).await.0, Vec3::new(1.0, 0.0, 1.0));
    assert_eq!(assert_complete(&pool, &two, character).await, "haven");
}

/// Requests of all kinds arrive while the character walks into the portal.
#[sqlx::test(migrations = "../../migrations")]
async fn requests_racing_the_portal(pool: PgPool) {
    let two = Two::start(&pool, timings()).await;
    for round in 0..8 {
        let character = create_character(&pool, &format!("Racer{round}"), Vec3::default(), 1).await;
        place_on(&pool, character, "arena", -60.0, 82.6).await;
        let stack = give_stack(&pool, character, "health_potion", Place::Bag(0), 20).await;
        let mut gateway = enter(&two.arena, character, 1, "s").await;
        for seq in 1..=30u32 {
            let step = vec![input(seq, [0.0, 1.0])];
            gateway.send_move(character, "s", step).await;
            for item in [stack, Uuid::new_v4()] {
                let to_slot = (seq % 30) as u16;
                let op = match seq % 3 {
                    0 => ItemRequest::MoveInBag { item, to_slot },
                    1 => ItemRequest::Use { item },
                    _ => ItemRequest::Unequip { item },
                };
                let request = GameRequest::Item { req: seq, op };
                gateway.request(character, "s", request).await;
            }
            tokio::time::sleep(Duration::from_millis(fastrand::u64(..6))).await;
        }
        let to = gateway.transferred("s").await;
        let rows = stack_rows(&pool, character).await;
        let mut there = two.haven.gateway().await;
        there.attach(character, to.owner_epoch, "s").await;
        let shown = there.entered("s").await.items;
        assert_eq!((shown.len(), rows.len()), (1, 1));
        let (_, place, quantity) = &rows[&stack];
        assert_eq!(
            (shown[0].quantity, Place::Bag(shown[0].slot)),
            (*quantity, *place)
        );
        assert_audit_clean(&pool).await;
    }
}

// ------------------------------------------------------ the real world ---

async fn real_world(pool: &PgPool) -> (String, tokio::sync::oneshot::Sender<()>) {
    let config = world_service::Config {
        grpc_addr: "127.0.0.1:0".parse().unwrap(),
        data_dir: data_dir(),
        internal_secret: SECRET.into(),
        heartbeat_timeout: Duration::from_secs(6),
        core_call_timeout: Duration::from_secs(5),
        evict_timeout: Duration::from_secs(12),
    };
    let own = sqlx::postgres::PgPoolOptions::new()
        .max_connections(3)
        .connect_with((*pool.connect_options()).clone())
        .await
        .unwrap();
    let world = world_service::World::bind(config, own).await.unwrap();
    let url = format!("http://{}", world.grpc_addr().unwrap());
    let (stop, stopped) = tokio::sync::oneshot::channel();
    tokio::spawn(world.run(async {
        let _ = stopped.await;
    }));
    (url, stop)
}

#[sqlx::test(migrations = "../../migrations")]
async fn through_the_real_world_service(pool: PgPool) {
    let (url, _stop) = real_world(&pool).await;
    let unused = Arc::new(WorldLog::default());
    let arena = core(&pool, CORE_ID, &["arena"], timings(), &url, &unused).await;
    let character = traveller(&pool, "Alice", IN_PORTAL).await;
    // Nobody hosts the haven yet.
    let mut gateway = enter(&arena, character, 1, "s").await;
    tokio::time::sleep(Duration::from_secs(1)).await;
    assert_eq!(row(&pool, character).await.2, 1, "still here");
    let haven = core(&pool, OTHER, &["haven"], timings(), &url, &unused).await;
    // It is tried again every three seconds.
    let to = gateway.transferred("s").await;
    let address = format!("http://{}", haven.address);
    assert_eq!(
        (to.core_grpc_addr, map_key_of(to.map_id)),
        (address, "haven".into())
    );
    let mut there = haven.gateway().await;
    there.attach(character, to.owner_epoch, "s").await;
    let entered = there.entered("s").await;
    assert_eq!((entered.items.len(), entered.stats.gold), (2, 77));
    // Leaving releases it, with the new epoch.
    there.detach(character, "s").await;
    eventually("release", async || row(&pool, character).await.1.is_none()).await;
    assert_audit_clean(&pool).await;
}

// -------------------------------------------------------- killed cores ---

struct Crash {
    pool: PgPool,
    world_url: String,
    world: Arc<WorldLog>,
    arena: Process,
    haven: Process,
    character: Uuid,
    gateway: Gateway,
}

impl Crash {
    /// The character stands beside the portal.
    async fn new(pool: &PgPool, name: &str) -> Self {
        let (world_url, world) = fake_world(pool).await;
        let arena = Process::start(pool, CORE_ID, "arena", &world_url).await;
        let haven = Process::start(pool, OTHER, "haven", &world_url).await;
        eventually("both to register", async || {
            world.registrations.lock().unwrap().len() == 2
        })
        .await;
        let character = traveller(pool, name, (-57.8, 85.0)).await;
        let mut gateway = arena.enter(pool, character, "s").await;
        gateway.entered("s").await;
        Self {
            pool: pool.clone(),
            world_url,
            world,
            arena,
            haven,
            character,
            gateway,
        }
    }

    async fn step_in(&self) {
        for seq in 1..=4 {
            let step = vec![input(seq, [-1.0, 0.0])];
            self.gateway.send_move(self.character, "s", step).await;
        }
    }

    /// Both cores start again, and the character is where it should be, with
    /// everything it had.
    async fn assert_on(mut self, map: &str) {
        self.arena.kill();
        self.haven.kill();
        *self.world.transfer.lock().unwrap() = Transfer::Refuse;
        let (at, ..) = row(&self.pool, self.character).await;
        assert_eq!(at, map);
        let id = if map == "arena" { CORE_ID } else { OTHER };
        let core = Process::start(&self.pool, id, map, &self.world_url).await;
        let mut gateway = core.enter(&self.pool, self.character, "again").await;
        let entered = gateway.entered("again").await;
        assert_eq!(map_key(entered.map), map);
        let units: u16 = entered.items.iter().map(|i| i.quantity).sum();
        assert_eq!((entered.items.len(), units), (2, 8));
        assert_eq!((entered.stats.gold, entered.stats.level), (77, 3));
        assert_audit_clean(&self.pool).await;
    }
}

#[sqlx::test(migrations = "../../migrations")]
async fn the_source_dies_before_the_save(pool: PgPool) {
    let mut c = Crash::new(&pool, "Alice").await;
    let mut lock = pool.begin().await.unwrap();
    sqlx::query("SELECT 1 FROM characters FOR UPDATE")
        .execute(&mut *lock)
        .await
        .unwrap();
    c.step_in().await;
    eventually("the save to wait", async || {
        let waiting: i64 = sqlx::query_scalar(
            "SELECT count(*) FROM pg_stat_activity
             WHERE datname = current_database() AND wait_event_type = 'Lock' AND query LIKE 'UPDATE characters%'",
        )
        .fetch_one(&pool)
        .await
        .unwrap();
        waiting == 1
    })
    .await;
    c.arena.kill();
    lock.commit().await.unwrap();
    assert!(c.world.transfers.lock().unwrap().is_empty());
    c.assert_on("arena").await;
}

#[sqlx::test(migrations = "../../migrations")]
async fn the_source_dies_while_world_is_asked(pool: PgPool) {
    let mut c = Crash::new(&pool, "Alice").await;
    *c.world.transfer.lock().unwrap() = Transfer::Hang;
    c.step_in().await;
    eventually("world to be asked", async || {
        !c.world.transfers.lock().unwrap().is_empty()
    })
    .await;
    c.arena.kill();
    c.assert_on("arena").await;
}

#[sqlx::test(migrations = "../../migrations")]
async fn the_source_dies_after_the_move(pool: PgPool) {
    let mut c = Crash::new(&pool, "Alice").await;
    *c.world.transfer.lock().unwrap() = Transfer::MoveAndHang;
    c.step_in().await;
    eventually("the move", async || {
        row(&pool, c.character).await.0 == "haven"
    })
    .await;
    c.arena.kill();
    c.assert_on("haven").await;
}

#[sqlx::test(migrations = "../../migrations")]
async fn the_destination_dies_after_the_admission(pool: PgPool) {
    let mut c = Crash::new(&pool, "Alice").await;
    c.step_in().await;
    let to = c.gateway.transferred("s").await;
    assert_eq!(map_key_of(to.map_id), "haven");
    c.haven.kill();
    c.assert_on("haven").await;
}

/// Kills the source at a random moment around the transfer.
#[sqlx::test(migrations = "../../migrations")]
async fn the_source_dies_at_any_moment(pool: PgPool) {
    let mut on = Vec::new();
    for round in 0..6 {
        let mut c = Crash::new(&pool, &format!("Alice{round}")).await;
        c.step_in().await;
        tokio::time::sleep(Duration::from_millis(fastrand::u64(..130))).await;
        c.arena.kill();
        // Whatever world was doing goes on without the source.
        tokio::time::sleep(Duration::from_millis(500)).await;
        let map = row(&pool, c.character).await.0;
        on.push(map.clone());
        c.assert_on(&map).await;
    }
    println!("{on:?}");
}

#[sqlx::test(migrations = "../../migrations")]
async fn portals_and_shops_are_shown(pool: PgPool) {
    let two = Two::start(&pool, timings()).await;
    let character = create_character(&pool, "Alice", Vec3::default(), 1).await;
    place_on(&pool, character, "haven", 0.0, 0.0).await;
    let epoch = take(&pool, character, OTHER).await;
    two.haven.admit(character, epoch).await.unwrap();
    let mut gateway = two.haven.gateway().await;
    gateway.attach(character, epoch, "s").await;
    let mut seen = Vec::new();
    while seen.len() < 3 {
        let kind = |e| match e {
            GameEvent::Spawn(s) => Some(s.kind),
            _ => None,
        };
        seen.push(gateway.game("something", "s", kind).await);
    }
    let npc = EntityKind::Npc {
        npc: npc("merchant"),
    };
    let portal = EntityKind::Portal {
        name: "To the arena".into(),
        target_map: map("arena"),
    };
    assert!(seen.contains(&npc) && seen.contains(&portal), "{seen:?}");
}
