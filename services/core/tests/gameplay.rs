//! Playing the game through the complete core: real PostgreSQL, real gRPC,
//! real time. Exact timings are tested in combat.rs. Needs `DATABASE_URL`.

mod common;

use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Duration, Instant};

use common::*;
use core_service::store::PgStore;
use protocol::{
    ActionError, ActionKind, EntityId, EntityKind, GameEvent, GameRequest, ItemError, ItemId,
    ItemRequest, MoveInput, ShopRequest, SkillId, TradeRequest, Vec3,
};
use rules::Place;
use sqlx::PgPool;
use tokio::net::TcpListener;
use uuid::Uuid;

const BESIDE_DUMMY: (f32, f32) = (-58.0, -60.0);
const BESIDE_OGRE: (f32, f32) = (56.0, -60.0);
const BESIDE_MERCHANT: (f32, f32) = (-58.0, 60.0);

async fn new_character(pool: &PgPool, name: &str, at: (f32, f32)) -> Uuid {
    let character = create_character(pool, name, Vec3::default(), 1).await;
    place_on(pool, character, "arena", at.0, at.1).await;
    character
}

/// What world does before it admits a character again.
async fn next_epoch(pool: &PgPool, character: Uuid) -> i64 {
    sqlx::query_scalar(
        "UPDATE characters SET owner_epoch = owner_epoch + 1 WHERE id = $1 RETURNING owner_epoch",
    )
    .bind(character)
    .fetch_one(pool)
    .await
    .unwrap()
}

async fn see_monster(gateway: &mut Gateway, session: &str) -> EntityId {
    let monster = |e| match e {
        GameEvent::Spawn(s) if matches!(s.kind, EntityKind::Monster { .. }) => Some(s.id),
        _ => None,
    };
    gateway.game("a monster", session, monster).await
}

/// Waits for the answer to an item request.
async fn result(gateway: &mut Gateway, session: &str, wanted: u32) -> Result<(), ItemError> {
    let pick = |e| match e {
        GameEvent::ItemResult { req, result } if req == wanted => Some(result),
        _ => None,
    };
    gateway.game("ItemResult", session, pick).await
}

#[sqlx::test(migrations = "../../migrations")]
async fn kill_loot_equip_leave_and_restart(pool: PgPool) {
    let core = TestCore::start(&pool, timings()).await;
    let (mut gateway, mut other) = (core.gateway().await, core.gateway().await);
    let a = new_character(&pool, "Alice", BESIDE_DUMMY).await;
    let b = new_character(&pool, "Bob", (-55.0, -60.0)).await;
    for (character, name, link) in [(b, "Bob", &mut other), (a, "Alice", &mut gateway)] {
        core.admit(character, 1).await.unwrap();
        link.attach(character, 1, name).await;
        link.entered(name).await;
    }
    assert_eq!(core.stats(false).await.monsters, 64);
    let dummy = see_monster(&mut gateway, "Alice").await;
    gateway
        .request(a, "Alice", GameRequest::StartAttack { target: dummy })
        .await;
    let died = |e| matches!(e, GameEvent::Died { id, .. } if id == dummy).then_some(());
    gateway.game("death", "Alice", died).await;
    other.game("death", "Bob", died).await;
    // The loot appeared just before the death and was skipped above.
    let drop_id = find_drop(&mut gateway, a).await;
    gateway
        .request(a, "Alice", GameRequest::PickUp { drop: drop_id })
        .await;
    let gained = |e| match e {
        GameEvent::InventoryChanged { upserts, .. } => upserts.first().cloned(),
        _ => None,
    };
    let item = gateway.game("the item", "Alice", gained).await;
    assert_eq!(
        (item_key(item.template).as_str(), item.slot),
        ("rusty_sword", 0)
    );
    assert_eq!(
        item_rows(&pool, a).await[&item.id],
        ("rusty_sword".into(), Place::Bag(0))
    );

    gateway
        .request(
            a,
            "Alice",
            GameRequest::Item {
                req: 7,
                op: ItemRequest::Equip { item: item.id },
            },
        )
        .await;
    let attack = |e| match e {
        GameEvent::Stats(s) => Some(s.attack),
        _ => None,
    };
    assert_eq!(gateway.game("Stats", "Alice", attack).await, 9);
    assert_eq!(result(&mut gateway, "Alice", 7).await, Ok(()));
    let weapon = |e| match e {
        GameEvent::Appearance { weapon, .. } => Some(weapon),
        _ => None,
    };
    assert_eq!(
        other.game("Appearance", "Bob", weapon).await,
        Some(common::item("rusty_sword"))
    );
    type Row = (String, String, Option<String>, Option<String>, i64);
    let audit: Vec<Row> =
        sqlx::query_as("SELECT action, reason, from_location, to_location, owner_epoch FROM item_audit ORDER BY seq")
            .fetch_all(&pool)
            .await
            .unwrap();
    let text = |s: &str| Some(s.to_owned());
    assert_eq!(
        audit,
        [
            ("mint".into(), "loot".into(), None, text("bag"), 1),
            (
                "move".into(),
                "equip".into(),
                text("bag"),
                text("equipped"),
                1
            ),
        ]
    );

    // Leaving and coming back keeps items and health.
    gateway.detach(a, "Alice").await;
    eventually("release", async || core.releases().contains(&(a, 1))).await;
    let epoch = next_epoch(&pool, a).await;
    core.admit(a, epoch).await.unwrap();
    gateway.attach(a, epoch, "Again").await;
    let entered = gateway.entered("Again").await;
    assert_eq!(
        (
            entered.items.len(),
            entered.items[0].id,
            entered.stats.attack
        ),
        (1, item.id, 9)
    );

    // And so does another core process.
    core.evict(a).await.unwrap();
    let epoch = next_epoch(&pool, a).await;
    let second = TestCore::start(&pool, timings()).await;
    second.admit(a, epoch).await.unwrap();
    let mut gateway = second.gateway().await;
    gateway.attach(a, epoch, "Later").await;
    let later = gateway.entered("Later").await;
    assert_eq!(
        (later.items, later.stats.hp),
        (entered.items, entered.stats.hp)
    );
    assert_audit_clean(&pool).await;
}

/// Attaches again, which describes everything in view again, and
/// returns the sword on the ground.
async fn find_drop(gateway: &mut Gateway, character: Uuid) -> EntityId {
    gateway.attach(character, 1, "Alice").await;
    let sword = |e| match e {
        GameEvent::Spawn(s)
            if s.kind
                == (EntityKind::Loot {
                    item: item("rusty_sword"),
                    yours: true,
                }) =>
        {
            Some(s.id)
        }
        _ => None,
    };
    gateway.game("own loot", "Alice", sword).await
}

#[sqlx::test(migrations = "../../migrations")]
async fn a_dead_player_stays_dead_until_respawn(pool: PgPool) {
    let core = TestCore::start(&pool, timings()).await;
    let mut gateway = core.gateway().await;
    let a = new_character(&pool, "Alice", BESIDE_OGRE).await;
    core.admit(a, 1).await.unwrap();
    gateway.attach(a, 1, "Alice").await;
    let me = gateway.entered("Alice").await.you;
    let died = |e| matches!(e, GameEvent::Died { id, killer: Some(_) } if id == me).then_some(());
    gateway.game("own death", "Alice", died).await;
    assert!(core.evict(a).await.unwrap());
    let hp: i32 = sqlx::query_scalar("SELECT hp FROM characters")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(hp, 0);
    let epoch = next_epoch(&pool, a).await;
    core.admit(a, epoch).await.unwrap();
    gateway.attach(a, epoch, "Ghost").await;
    let entered = gateway.entered("Ghost").await;
    assert!(entered.dead && entered.stats.hp == 0);
    gateway.request(a, "Ghost", GameRequest::Respawn).await;
    let respawned = |e| match e {
        GameEvent::Respawned { id, hp, .. } if id == entered.you => Some(hp),
        _ => None,
    };
    assert_eq!(gateway.game("Respawned", "Ghost", respawned).await, 60);
}

/// PostgreSQL disappears for real: all connections are cut, new ones refused.
#[sqlx::test(migrations = "../../migrations")]
async fn a_lost_database_fails_item_requests_cleanly(pool: PgPool) {
    let (url, server) = database_url(&pool);
    let proxy = Proxy::start(server.clone()).await;
    let url = url.replace(&server, &proxy.address.to_string());
    let store = PgStore::connect_lazy(&url, CORE_ID).unwrap();
    let mut store = TestStore::around(store, &pool);
    store.keeper = Some(keeper::start(url).await);
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let world_url = format!("http://{}", listener.local_addr().unwrap());
    let world = start_world(listener).await;
    let core = TestCore::start_with(Arc::new(store), timings(), world_url, world).await;
    let a = new_character(&pool, "Alice", (0.0, 0.0)).await;
    let sword = give_item(&pool, a, "iron_sword", Place::Bag(0)).await;
    let mut gateway = core.gateway().await;
    core.admit(a, 1).await.unwrap();
    gateway.attach(a, 1, "Alice").await;
    gateway.entered("Alice").await;

    proxy.set_open(false);
    core.stats(true).await;
    let started = Instant::now();
    gateway
        .request(
            a,
            "Alice",
            GameRequest::Item {
                req: 1,
                op: ItemRequest::Equip { item: sword },
            },
        )
        .await;
    assert_eq!(
        result(&mut gateway, "Alice", 1).await,
        Err(ItemError::Failed)
    );
    let stats = core.stats(false).await;
    let expected = started.elapsed().as_millis() as u64 / 50;
    assert!(
        stats.ticks.abs_diff(expected) <= 3 && stats.tick_max_micros < 20_000,
        "{stats:?}, expected {expected}"
    );

    proxy.set_open(true);
    // Cuts at random moments while an item is moved around.
    let mut outcomes = HashMap::new();
    for req in 2..60u32 {
        let op = ItemRequest::MoveInBag {
            item: sword,
            to_slot: (req % 30) as u16,
        };
        gateway
            .request(a, "Alice", GameRequest::Item { req, op })
            .await;
        if req % 4 == 0 {
            tokio::time::sleep(Duration::from_micros(fastrand::u64(..60_000))).await;
            proxy.set_open(false);
            tokio::time::sleep(Duration::from_millis(20)).await;
            proxy.set_open(true);
        }
        let outcome = result(&mut gateway, "Alice", req).await;
        *outcomes.entry(format!("{outcome:?}")).or_insert(0) += 1;
        assert!(matches!(outcome, Ok(()) | Err(ItemError::Failed)));
    }
    println!("{outcomes:?}");
    gateway.attach(a, 1, "Alice").await;
    let items = gateway.entered("Alice").await.items;
    let rows = item_rows(&pool, a).await;
    assert_eq!((items.len(), rows.len()), (1, 1));
    assert_eq!(rows[&sword].1, Place::Bag(items[0].slot));
    assert_audit_clean(&pool).await;
}

fn hostile_request(random: &mut fastrand::Rng, items: &[Uuid]) -> GameRequest {
    let entity = |random: &mut fastrand::Rng| match random.u8(..4) {
        0 => EntityId(random.u32(..)),
        1 => EntityId(random.choice([0, u32::MAX, u32::MAX - 1]).unwrap()),
        _ => EntityId(random.u32(..80)),
    };
    let item = if random.bool() {
        *random.choice(items).unwrap()
    } else {
        Uuid::from_u128(random.u128(..))
    };
    let quantity = random.choice([0, 1, 2, 99, 100, u16::MAX]).unwrap();
    match random.u8(..18) {
        12 | 13 => {
            let known = ["health_potion", "iron_sword", "relic"].map(common::item);
            let any = ItemId(random.u16(..));
            let template = *random
                .choice([&known[0], &known[1], &known[2], &any, &ItemId(0)])
                .unwrap();
            let op = ShopRequest::Buy {
                npc: entity(random),
                item: template,
                quantity,
            };
            let req = random.u32(..);
            GameRequest::Shop { req, op }
        }
        14 => {
            let op = ShopRequest::Sell {
                npc: entity(random),
                item,
                quantity,
            };
            let req = random.u32(..);
            GameRequest::Shop { req, op }
        }
        15 => GameRequest::Trade(match random.u8(..4) {
            0 => TradeRequest::Accept {
                from: entity(random),
            },
            1 => TradeRequest::Decline {
                from: entity(random),
            },
            2 => TradeRequest::Cancel,
            _ => TradeRequest::Invite {
                target: entity(random),
            },
        }),
        16 => {
            let count = random.usize(..80);
            let items = (0..count).map(|_| *random.choice(items).unwrap());
            let mut items: Vec<Uuid> = items.collect();
            if random.bool() {
                items = vec![item; count];
            }
            let gold = random.choice([0, 1, 51, u64::MAX]).unwrap();
            GameRequest::Trade(TradeRequest::SetOffer { items, gold })
        }
        17 => GameRequest::Trade(TradeRequest::Confirm {
            version: random.choice([0, 1, 2, 3, u32::MAX]).unwrap(),
        }),
        0 => GameRequest::StartAttack {
            target: entity(random),
        },
        1 => GameRequest::StopAttack,
        2 => {
            let skill = match random.u8(..6) {
                0 => common::skill("power_strike"),
                1 => SkillId(0),
                4 => common::skill("whirlwind"),
                5 => common::skill("mend"),
                2 => SkillId(u16::MAX),
                _ => SkillId(random.u16(..)),
            };
            GameRequest::UseSkill {
                skill,
                target: random.bool().then(|| entity(random)),
            }
        }
        3 | 4 => GameRequest::PickUp {
            drop: entity(random),
        },
        5 => GameRequest::Respawn,
        n => {
            let op = match n {
                6 | 7 => ItemRequest::MoveInBag {
                    item,
                    to_slot: random.choice([0, 1, 29, 30, u16::MAX, 5]).unwrap(),
                },
                8 | 9 => ItemRequest::Equip { item },
                10 if random.bool() => ItemRequest::Unequip { item },
                10 => ItemRequest::Use { item },
                _ => ItemRequest::Destroy { item },
            };
            GameRequest::Item {
                req: random.u32(..),
                op,
            }
        }
    }
}

#[sqlx::test(migrations = "../../migrations")]
async fn hostile_clients_break_nothing(pool: PgPool) {
    let seed = fastrand::u64(..);
    println!("seed {seed}");
    let mut random = fastrand::Rng::with_seed(seed);
    let core = TestCore::start(&pool, timings()).await;
    let gateway = core.gateway().await;
    let mut clients = Vec::new();
    let mut items = Vec::new();
    for (name, at) in [
        ("Alice", BESIDE_MERCHANT),
        ("Bob", BESIDE_MERCHANT),
        ("Mallory", BESIDE_OGRE),
    ] {
        let character = new_character(&pool, name, at).await;
        for slot in 0..12 {
            let template = random
                .choice(["iron_sword", "health_potion", GONE])
                .unwrap();
            items.push(give_item(&pool, character, template, Place::Bag(slot)).await);
        }
        give_gold(&pool, character, 50).await;
        // Not loaded yet: ignored.
        gateway
            .request(character, name, hostile_request(&mut random, &items))
            .await;
        core.admit(character, 1).await.unwrap();
        gateway
            .request(character, name, hostile_request(&mut random, &items))
            .await;
        gateway.attach(character, 1, name).await;
        clients.push((character, name));
    }
    core.stats(true).await;
    let Gateway { sender, mut stream } = gateway;
    // Somebody has to read the answers.
    let reader = tokio::spawn(async move {
        let mut messages = 0u64;
        while let Ok(Some(_)) = stream.message().await {
            messages += 1;
        }
        messages
    });
    let gateway = Gateway {
        sender,
        stream: core.gateway().await.stream,
    };
    for round in 0..200u32 {
        for (character, name) in &clients {
            for _ in 0..random.usize(..150) {
                let request = hostile_request(&mut random, &items);
                for _ in 0..random.usize(1..3) {
                    gateway.request(*character, name, request.clone()).await;
                }
            }
            let noise: Vec<u8> = (0..random.usize(..200)).map(|_| random.u8(..)).collect();
            gateway
                .send_game_bytes(*character, name, noise.clone())
                .await;
            gateway.send_move_bytes(*character, name, noise).await;
            let wild = MoveInput {
                seq: random.u32(..),
                dir: [random.f32() * 1e30, f32::NAN],
                yaw: f32::INFINITY,
            };
            gateway
                .send_move(*character, name, vec![wild, input(round, [1.0, 0.0])])
                .await;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    let stats = core.stats(false).await;
    println!("{stats:?}");
    assert!(stats.players == 3 && stats.tick_p99_micros < 50_000);
    // Leaving with everything still in progress, and requests after that.
    for (character, name) in &clients {
        gateway
            .request(*character, name, hostile_request(&mut random, &items))
            .await;
        gateway.detach(*character, name).await;
        gateway
            .request(*character, name, hostile_request(&mut random, &items))
            .await;
    }
    eventually("everybody left", async || {
        core.stats(false).await.players == 0
    })
    .await;
    eventually("no database work left", async || {
        core.stats(false).await.pending_db_jobs == 0
    })
    .await;
    assert_audit_clean(&pool).await;
    let operations: i64 = sqlx::query_scalar("SELECT count(*) FROM item_audit")
        .fetch_one(&pool)
        .await
        .unwrap();
    println!("{operations} audit rows");
    assert!(operations > 40, "some requests were valid");
    // Items and their owners are what they were, except for destroyed ones.
    let strangers: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM item_audit a JOIN item_audit m ON m.item_id = a.item_id AND m.action = 'mint'
         WHERE m.character_id <> a.character_id AND a.reason <> 'trade'",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(strangers, 0);
    let sources: Vec<String> = sqlx::query_scalar(
        "SELECT DISTINCT reason FROM gold_audit WHERE delta > 0 AND core_id <> 'test'",
    )
    .fetch_all(&pool)
    .await
    .unwrap();
    assert!(
        sources.iter().all(|s| s == "shop_sell" || s == "trade"),
        "{sources:?}"
    );
    drop(core);
    reader.abort();
}

#[sqlx::test(migrations = "../../migrations")]
async fn every_item_request_is_answered_exactly_once(pool: PgPool) {
    let core = TestCore::start(&pool, timings()).await;
    let mut gateway = core.gateway().await;
    let a = new_character(&pool, "Alice", (0.0, 0.0)).await;
    let item = give_item(&pool, a, "wolf_pelt", Place::Bag(0)).await;
    core.admit(a, 1).await.unwrap();
    gateway.attach(a, 1, "Alice").await;
    gateway.entered("Alice").await;
    for req in 0..100u32 {
        let op = ItemRequest::MoveInBag {
            item,
            to_slot: 1 + (req % 29) as u16,
        };
        gateway
            .request(a, "Alice", GameRequest::Item { req, op })
            .await;
    }
    gateway.request(a, "Alice", GameRequest::Respawn).await;
    let mut answers: HashMap<u32, Result<(), ItemError>> = HashMap::new();
    let mut slot = 0;
    let mut refused = false;
    while answers.len() < 100 || !refused {
        gateway
            .game("answers", "Alice", |e| match e {
                GameEvent::ItemResult { req, result } => {
                    assert!(answers.insert(req, result).is_none(), "answered twice");
                    Some(())
                }
                GameEvent::InventoryChanged { upserts, .. } => {
                    slot = upserts[0].slot;
                    Some(())
                }
                GameEvent::ActionRejected { action, reason } => {
                    assert_eq!(
                        (action, reason),
                        (ActionKind::Respawn, ActionError::WrongState)
                    );
                    refused = true;
                    Some(())
                }
                _ => None,
            })
            .await;
    }
    let done = answers.values().filter(|r| r.is_ok()).count();
    assert!(
        done >= 9
            && answers
                .values()
                .all(|r| matches!(r, Ok(()) | Err(ItemError::Busy))),
        "{answers:?}"
    );
    assert_eq!(item_rows(&pool, a).await[&item].1, Place::Bag(slot));
    assert_audit_clean(&pool).await;
}

/// Leaves and enters as fast as the real core allows, with the steps world
/// does, using the whole movement bank each time.
#[sqlx::test(migrations = "../../migrations")]
async fn rapid_reentry_is_not_faster_than_walking(pool: PgPool) {
    let core = TestCore::start(&pool, timings()).await;
    let mut gateway = core.gateway().await;
    let a = new_character(&pool, "Alice", (-30.0, 0.0)).await;
    core.admit(a, 1).await.unwrap();
    gateway.attach(a, 1, "s1").await;
    let start = gateway.entered("s1").await.position;
    let before = core.stats(false).await.ticks;
    let (mut epoch, mut position, cycles) = (1, start, 20);
    for _ in 0..cycles {
        let session = format!("s{epoch}");
        let steps: Vec<MoveInput> = (1..=8).map(|seq| input(seq, [1.0, 0.0])).collect();
        for part in steps.chunks(4) {
            gateway.send_move(a, &session, part.to_vec()).await;
        }
        gateway.ack(&session, 8).await;
        gateway.detach(a, &session).await;
        core.evict(a).await.unwrap();
        epoch = next_epoch(&pool, a).await;
        core.admit(a, epoch).await.unwrap();
        gateway.attach(a, epoch, &format!("s{epoch}")).await;
        position = gateway.entered(&format!("s{epoch}")).await.position;
    }
    let ticks = core.stats(false).await.ticks - before;
    let (travelled, allowed) = (position.x - start.x, (ticks + 8) as f32 * 6.0 * 0.05);
    println!(
        "{travelled:.1} m in {ticks} ticks ({:.1} per cycle), allowed {allowed:.1}",
        ticks as f32 / cycles as f32
    );
    assert!(
        travelled <= allowed + 0.01,
        "{travelled} m in {ticks} ticks, allowed {allowed}"
    );
}
