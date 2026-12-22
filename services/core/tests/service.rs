//! The complete core against real PostgreSQL and real gRPC. Needs
//! `DATABASE_URL`; every test gets its own temporary database.

mod common;

use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

use collision::CollisionWorld;
use common::*;
use core_service::config::Timings;
use gamedata::GameData;
use protocol::{EntityKind, GameEvent, GameRequest, ServerMsg, Vec3, TICK_DT};
use rpc::core::gateway_to_core::Msg;
use rpc::core::DropReason;
use sqlx::PgPool;
use tokio::net::TcpListener;
use tonic::Code;
use uuid::Uuid;

const START: Vec3 = Vec3::new(20.0, 0.0, -20.0);

/// Admits and attaches a new character.
async fn enter(
    core: &TestCore,
    pool: &PgPool,
    gateway: &mut Gateway,
    name: &str,
    at: Vec3,
) -> Uuid {
    let character = create_character(pool, name, at, 1).await;
    core.admit(character, 1).await.unwrap();
    gateway.attach(character, 1, name).await;
    gateway.entered(name).await;
    character
}

/// Walks `steps` inputs in lockstep with the core and returns the position.
async fn walk(
    gateway: &mut Gateway,
    character: Uuid,
    session: &str,
    first: u32,
    steps: u32,
    dir: [f32; 2],
) -> Vec3 {
    let mut position = None;
    for seq in first..first + steps {
        gateway
            .send_move(character, session, vec![input(seq, dir)])
            .await;
        position = gateway.ack(session, seq).await.ack.map(|a| a.position);
    }
    position.unwrap()
}

#[sqlx::test(migrations = "../../migrations")]
async fn admit_and_attach_enter_at_the_saved_position(pool: PgPool) {
    let core = TestCore::start(&pool, timings()).await;
    let character = create_character(&pool, "Alice", START, 7).await;
    assert_eq!(core.admit(character, 7).await.unwrap(), "meadow");
    assert_eq!(
        core.admit(character, 7).await.unwrap(),
        "meadow",
        "a repeated request is harmless"
    );

    let mut gateway = core.gateway().await;
    gateway.attach(character, 7, "s1").await;
    let entered = gateway.entered("s1").await;
    assert_eq!(entered.character_id, character);
    assert_eq!((entered.position, entered.yaw), (START, 1.25));
    assert_eq!(
        (entered.stats.hp, entered.stats.max_hp, entered.stats.attack),
        (80, 100, 5)
    );
    assert!(!entered.dead && entered.items.is_empty() && entered.map == "meadow");
    assert_eq!(core.stats(false).await.players, 1);
}

#[sqlx::test(migrations = "../../migrations")]
async fn impossible_positions_enter_at_the_spawn(pool: PgPool) {
    let core = TestCore::start(&pool, timings()).await;
    let mut gateway = core.gateway().await;
    let bad = [
        ("Outside", Vec3::new(500.0, 0.0, 0.0)),
        ("Nowhere", Vec3::new(f32::NAN, 0.0, f32::INFINITY)),
    ];
    for (name, position) in bad {
        let character = create_character(&pool, name, position, 1).await;
        core.admit(character, 1).await.unwrap();
        gateway.attach(character, 1, name).await;
        let p = gateway.entered(name).await.position;
        assert!(
            collision::distance(p, Vec3::new(0.0, 0.0, 0.0)) <= 3.01,
            "{name}: {p:?}"
        );
    }
}

#[sqlx::test(migrations = "../../migrations")]
async fn a_position_inside_an_obstacle_becomes_the_nearest_free_one(pool: PgPool) {
    let core = TestCore::start(&pool, timings()).await;
    let mut gateway = core.gateway().await;
    let wanted = Vec3::new(8.0, 0.0, -6.0);
    let character = create_character(&pool, "Inside", wanted, 1).await;
    core.admit(character, 1).await.unwrap();
    gateway.attach(character, 1, "Inside").await;
    let p = gateway.entered("Inside").await.position;
    assert!(
        (2.3..3.0).contains(&collision::distance(p, wanted)),
        "{p:?}"
    );
}

#[sqlx::test(migrations = "../../migrations")]
async fn admission_is_refused_with_the_documented_codes(pool: PgPool) {
    let core = TestCore::start(&pool, timings()).await;
    let character = create_character(&pool, "Alice", START, 3).await;
    assert_eq!(
        core.admit(Uuid::new_v4(), 1).await.unwrap_err().code(),
        Code::NotFound
    );
    assert_eq!(
        core.admit(character, 2).await.unwrap_err().code(),
        Code::FailedPrecondition
    );
    assert_eq!(
        core.admit(character, 4).await.unwrap_err().code(),
        Code::FailedPrecondition
    );
    sqlx::query("UPDATE characters SET owner_core = 'other'")
        .execute(&pool)
        .await
        .unwrap();
    assert_eq!(
        core.admit(character, 3).await.unwrap_err().code(),
        Code::FailedPrecondition
    );
    sqlx::query("UPDATE characters SET owner_core = $1, map_key = 'elsewhere'")
        .bind(CORE_ID)
        .execute(&pool)
        .await
        .unwrap();
    assert_eq!(
        core.admit(character, 3).await.unwrap_err().code(),
        Code::FailedPrecondition
    );
    assert_eq!(core.stats(false).await.players, 0);

    let mut wrong = rpc::core::core_control_client::CoreControlClient::connect(format!(
        "http://{}",
        core.address
    ))
    .await
    .unwrap();
    let refused = wrong
        .get_stats(rpc::core::GetStatsRequest { reset: false })
        .await
        .unwrap_err();
    assert_eq!(refused.code(), Code::Unauthenticated);
    let request = rpc::core::EvictCharacterRequest {
        character_id: "nonsense".into(),
    };
    assert_eq!(
        core.control
            .clone()
            .evict_character(request)
            .await
            .unwrap_err()
            .code(),
        Code::InvalidArgument
    );
}

#[sqlx::test(migrations = "../../migrations")]
async fn attach_without_ownership_is_dropped(pool: PgPool) {
    let core = TestCore::start(&pool, timings()).await;
    let character = create_character(&pool, "Alice", START, 2).await;
    core.admit(character, 2).await.unwrap();
    let mut gateway = core.gateway().await;
    gateway.attach(character, 1, "old-epoch").await;
    assert_eq!(gateway.dropped("old-epoch").await, DropReason::NotOwner);
    gateway.attach(character, 3, "new-epoch").await;
    assert_eq!(gateway.dropped("new-epoch").await, DropReason::NotOwner);
    gateway.attach(Uuid::new_v4(), 1, "unknown").await;
    assert_eq!(gateway.dropped("unknown").await, DropReason::NotOwner);
    // None of that hurt the real one.
    gateway.attach(character, 2, "right").await;
    gateway.entered("right").await;
}

#[sqlx::test(migrations = "../../migrations")]
async fn movement_follows_the_shared_collision_step(pool: PgPool) {
    let core = TestCore::start(&pool, timings()).await;
    let mut gateway = core.gateway().await;
    // Starts next to the box at (8, -6) and walks diagonally into it.
    let start = Vec3::new(4.0, 0.0, -7.0);
    let character = enter(&core, &pool, &mut gateway, "Alice", start).await;

    let data = GameData::load(data_dir()).unwrap();
    let world = CollisionWorld::new(&data.maps["meadow"]);
    let player = &data.game.player;
    let mut predicted = start;
    for seq in 1..=30 {
        let dir = if seq < 20 { [1.0, 0.4] } else { [5.0, -3.0] };
        predicted = world.step(predicted, dir, player.move_speed, player.radius, TICK_DT);
        gateway
            .send_move(character, "Alice", vec![input(seq, dir)])
            .await;
        let ack = gateway.ack("Alice", seq).await.ack.unwrap();
        assert_eq!((ack.input_seq, ack.position), (seq, predicted));
    }
    assert!(
        predicted.z > -7.0 && predicted.x < 6.0,
        "slid along the wall: {predicted:?}"
    );
}

#[sqlx::test(migrations = "../../migrations")]
async fn a_flood_of_inputs_is_not_faster(pool: PgPool) {
    let core = TestCore::start(&pool, timings()).await;
    let mut gateway = core.gateway().await;
    let character = enter(
        &core,
        &pool,
        &mut gateway,
        "Alice",
        Vec3::new(-50.0, 0.0, 0.0),
    )
    .await;
    let first = gateway.ack("Alice", 0).await;
    // 1200 inputs in one second instead of 20.
    let mut seq = 1;
    for _ in 0..100 {
        for _ in 0..3 {
            gateway
                .send_move(
                    character,
                    "Alice",
                    (seq..seq + 4).map(|s| input(s, [1.0, 0.0])).collect(),
                )
                .await;
            seq += 4;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    let last = gateway.ack("Alice", seq - 1).await;
    let moved = last.ack.unwrap().position.x - first.ack.unwrap().position.x;
    let allowed = (last.tick - first.tick + 8) as f32 * 6.0 * TICK_DT;
    assert!(
        moved > 3.0 && moved <= allowed + 0.01,
        "moved {moved}, allowed {allowed}"
    );
}

#[sqlx::test(migrations = "../../migrations")]
async fn garbage_is_ignored(pool: PgPool) {
    let core = TestCore::start(&pool, timings()).await;
    let mut gateway = core.gateway().await;
    let character = enter(&core, &pool, &mut gateway, "Alice", START).await;
    let nonsense = [
        vec![],
        vec![0xff; 3],
        vec![0xff; 5000],
        (0..=255).collect::<Vec<u8>>(),
    ];
    for payload in nonsense {
        gateway
            .send_move_bytes(character, "Alice", payload.clone())
            .await;
        gateway.send_game_bytes(character, "Alice", payload).await;
    }
    let respawn = protocol::encode(&GameRequest::Respawn).unwrap();
    gateway.send_game_bytes(character, "Alice", respawn).await;
    gateway
        .send_move(
            character,
            "Alice",
            (1..=5).map(|s| input(s, [1.0, 0.0])).collect(),
        )
        .await; // too many
    gateway
        .send_move(character, "Alice", vec![input(1, [f32::NAN, 1.0])])
        .await;
    gateway
        .send_move(character, "somebody else", vec![input(1, [1.0, 0.0])])
        .await;
    gateway
        .send(Msg::Detach(rpc::core::Detach {
            character_id: "?".into(),
            session_id: "Alice".into(),
        }))
        .await;
    gateway
        .send(Msg::Hello(rpc::core::LinkHello {
            gateway_id: "again".into(),
        }))
        .await;
    gateway
        .sender
        .send(rpc::core::GatewayToCore { msg: None })
        .await
        .unwrap();
    gateway.detach(character, "somebody else").await;
    assert_eq!(gateway.ack("Alice", 1).await.ack.unwrap().position, START);
    assert_eq!(
        walk(&mut gateway, character, "Alice", 2, 1, [1.0, 0.0])
            .await
            .x,
        START.x + 0.3
    );

    // A stream that does not start with LinkHello is refused.
    let mut rude = Gateway::open(core.address).await;
    rude.detach(character, "Alice").await;
    assert_eq!(rude.next().await, None);
}

#[sqlx::test(migrations = "../../migrations")]
async fn players_see_each_other_come_move_and_go(pool: PgPool) {
    let core = TestCore::start(&pool, timings()).await;
    let (mut gateway_a, mut gateway_b) = (core.gateway().await, core.gateway().await);
    let a = enter(&core, &pool, &mut gateway_a, "Alice", START).await;
    let at = Vec3::new(22.0, 0.0, -20.0);
    let b = enter(&core, &pool, &mut gateway_b, "Bob", at).await;

    let spawn = |e| match e {
        Event::Message(_, ServerMsg::Game(GameEvent::Spawn(s))) => Some(s),
        _ => None,
    };
    let bob = gateway_a.until("Spawn of Bob", spawn).await;
    assert_eq!(bob.position, at);
    assert!(
        matches!(bob.kind, EntityKind::Player { ref name, hp: 80, max_hp: 100, dead: false, .. } if name == "Bob")
    );
    let alice = gateway_b.until("Spawn of Alice", spawn).await;

    walk(&mut gateway_a, a, "Alice", 1, 1, [1.0, 0.0]).await;
    let moved = gateway_b.until("Alice moving", |e| match e {
        Event::Move(_, m) => m.entities.first().copied(),
        _ => None,
    });
    let moved = moved.await;
    assert_eq!((moved.id, moved.position.x), (alice.id, START.x + 0.3));

    gateway_b.detach(b, "Bob").await;
    let gone = gateway_a.until("Despawn of Bob", |e| match e {
        Event::Message(_, ServerMsg::Game(GameEvent::Despawn { id })) => Some(id),
        _ => None,
    });
    assert_eq!(gone.await, bob.id);
}

#[sqlx::test(migrations = "../../migrations")]
async fn detach_saves_and_releases(pool: PgPool) {
    let core = TestCore::start(&pool, timings()).await;
    core.world.refuse_releases.store(true, Ordering::SeqCst);
    let mut gateway = core.gateway().await;
    let character = enter(&core, &pool, &mut gateway, "Alice", START).await;
    let position = walk(&mut gateway, character, "Alice", 1, 5, [0.0, -1.0]).await;
    gateway.detach(character, "Alice").await;
    eventually("save", async || {
        saved(&pool, character).await == (position, true)
    })
    .await;
    // The release is retried until world accepts it.
    tokio::time::sleep(Duration::from_millis(400)).await;
    assert!(core.releases().is_empty());
    core.world.refuse_releases.store(false, Ordering::SeqCst);
    eventually("release", async || core.releases() == [(character, 1)]).await;
    assert_eq!(core.stats(false).await.players, 0);
    let (yaw, hp): (f32, i32) = sqlx::query_as("SELECT yaw, hp FROM characters")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!((yaw, hp), (0.5, 80));
}

#[sqlx::test(migrations = "../../migrations")]
async fn state_is_saved_periodically(pool: PgPool) {
    let core = TestCore::start(
        &pool,
        Timings {
            save_interval: Duration::from_millis(300),
            ..timings()
        },
    )
    .await;
    let mut gateway = core.gateway().await;
    let character = enter(&core, &pool, &mut gateway, "Alice", START).await;
    for round in 0..3 {
        let position = walk(
            &mut gateway,
            character,
            "Alice",
            1 + round * 4,
            4,
            [0.0, -1.0],
        )
        .await;
        eventually("periodic save", async || {
            saved(&pool, character).await.0 == position
        })
        .await;
    }
    assert!(core.releases().is_empty());
}

#[sqlx::test(migrations = "../../migrations")]
async fn evict_answers_after_the_save(pool: PgPool) {
    let core = TestCore::start(&pool, timings()).await;
    let mut gateway = core.gateway().await;
    let character = enter(&core, &pool, &mut gateway, "Alice", START).await;
    let position = walk(&mut gateway, character, "Alice", 1, 5, [0.0, -1.0]).await;
    assert!(core.evict(character).await.unwrap());
    assert_eq!(saved(&pool, character).await, (position, true));
    assert_eq!(gateway.dropped("Alice").await, DropReason::Evicted);
    assert!(!core.evict(character).await.unwrap(), "already gone");
    // Entering again works right away, at the saved place.
    sqlx::query("UPDATE characters SET owner_epoch = 2")
        .execute(&pool)
        .await
        .unwrap();
    core.admit(character, 2).await.unwrap();
    gateway.attach(character, 2, "again").await;
    assert_eq!(gateway.entered("again").await.position, position);
}

#[sqlx::test(migrations = "../../migrations")]
async fn evict_waits_for_a_slow_database_and_reports_failure(pool: PgPool) {
    let timings = Timings {
        evict_timeout: Duration::from_millis(700),
        ..timings()
    };
    let core = TestCore::start(&pool, timings).await;
    let mut gateway = core.gateway().await;
    let character = enter(&core, &pool, &mut gateway, "Alice", START).await;
    core.store.set(Fault::Fail);
    assert_eq!(
        core.evict(character).await.unwrap_err().code(),
        Code::Unavailable
    );
    assert!(!saved(&pool, character).await.1);
    // The save is still being retried and a second attempt waits for it.
    core.store.set(Fault::None);
    eventually("eviction", async || core.evict(character).await.is_ok()).await;
    assert!(saved(&pool, character).await.1);
}

#[sqlx::test(migrations = "../../migrations")]
async fn a_core_that_lost_ownership_writes_nothing(pool: PgPool) {
    let core = TestCore::start(
        &pool,
        Timings {
            save_interval: Duration::from_millis(500),
            ..timings()
        },
    )
    .await;
    let mut gateway = core.gateway().await;
    let character = enter(&core, &pool, &mut gateway, "Alice", START).await;
    eventually("first save", async || saved(&pool, character).await.1).await;
    sqlx::query("UPDATE characters SET owner_epoch = 2, saved_at = created_at, pos_x = -1")
        .execute(&pool)
        .await
        .unwrap();
    let _ = gateway
        .sender
        .try_send(rpc::core::GatewayToCore { msg: None });
    assert_eq!(gateway.dropped("Alice").await, DropReason::NotOwner);
    eventually("unload", async || core.stats(false).await.players == 0).await;
    let (position, written) = saved(&pool, character).await;
    assert!(!written && position.x == -1.0);
    assert!(core.releases().is_empty(), "nothing of ours to release");
}

#[sqlx::test(migrations = "../../migrations")]
async fn a_lost_owner_is_noticed_on_eviction_too(pool: PgPool) {
    let core = TestCore::start(&pool, timings()).await;
    let character = create_character(&pool, "Alice", START, 1).await;
    core.admit(character, 1).await.unwrap();
    sqlx::query("UPDATE characters SET owner_core = 'other', pos_x = -1")
        .execute(&pool)
        .await
        .unwrap();
    assert!(core.evict(character).await.unwrap());
    assert_eq!(saved(&pool, character).await.0.x, -1.0);
}

#[sqlx::test(migrations = "../../migrations")]
async fn an_admitted_character_nobody_attaches_to_is_released(pool: PgPool) {
    let core = TestCore::start(
        &pool,
        Timings {
            attach_timeout: Duration::from_millis(500),
            ..timings()
        },
    )
    .await;
    let character = create_character(&pool, "Alice", START, 4).await;
    core.admit(character, 4).await.unwrap();
    assert!(core.releases().is_empty());
    eventually("release", async || core.releases() == [(character, 4)]).await;
    let mut gateway = core.gateway().await;
    gateway.attach(character, 4, "late").await;
    assert_eq!(gateway.dropped("late").await, DropReason::NotOwner);
}

#[sqlx::test(migrations = "../../migrations")]
async fn a_broken_link_unloads_its_characters_after_the_grace_period(pool: PgPool) {
    let core = TestCore::start(
        &pool,
        Timings {
            link_grace: Duration::from_millis(800),
            ..timings()
        },
    )
    .await;
    let (mut broken, mut healthy) = (core.gateway().await, core.gateway().await);
    let a = enter(&core, &pool, &mut broken, "Alice", START).await;
    let b = enter(&core, &pool, &mut healthy, "Bob", START).await;
    let c = enter(&core, &pool, &mut broken, "Carol", START).await;
    let position = walk(&mut broken, a, "Alice", 1, 3, [0.0, -1.0]).await;
    drop(broken);
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(
        core.stats(false).await.players,
        3,
        "still in the grace period"
    );
    // Carol's gateway came back in time.
    let mut back = core.gateway().await;
    back.attach(c, 1, "Carol").await;
    back.entered("Carol").await;
    eventually("release", async || core.releases() == [(a, 1)]).await;
    assert_eq!(saved(&pool, a).await, (position, true));
    tokio::time::sleep(Duration::from_millis(900)).await;
    assert_eq!(core.stats(false).await.players, 2);
    walk(&mut healthy, b, "Bob", 1, 1, [0.0, 1.0]).await;
}

#[sqlx::test(migrations = "../../migrations")]
async fn shutdown_saves_everybody_and_ends(pool: PgPool) {
    let mut core = TestCore::start(&pool, timings()).await;
    let mut gateway = core.gateway().await;
    let mut expected = Vec::new();
    for name in ["Alice", "Bob", "Carol"] {
        let character = enter(&core, &pool, &mut gateway, name, START).await;
        let position = walk(&mut gateway, character, name, 1, 3, [0.0, -1.0]).await;
        expected.push((character, position));
    }
    let waiting = create_character(&pool, "Dave", START, 1).await;
    core.admit(waiting, 1).await.unwrap();

    let started = Instant::now();
    core.stop.take().unwrap().send(()).unwrap();
    let mut dropped = Vec::new();
    while let Some(event) = gateway.next().await {
        if let Event::Dropped(_, character, reason) = event {
            assert_eq!(reason, DropReason::Shutdown);
            assert!(
                saved(&pool, character).await.1,
                "saved before it is dropped"
            );
            dropped.push(character);
        }
    }
    assert_eq!(dropped.len(), 3);
    (&mut core.running).await.unwrap().unwrap();
    assert!(
        started.elapsed() < Duration::from_secs(4),
        "{:?}",
        started.elapsed()
    );
    for (character, position) in expected {
        assert_eq!(saved(&pool, character).await, (position, true));
    }
    assert!(saved(&pool, waiting).await.1);
    assert_eq!(core.releases().len(), 4);
    assert_eq!(
        core.admit(waiting, 1).await.unwrap_err().code(),
        Code::Unavailable
    );
}

#[sqlx::test(migrations = "../../migrations")]
async fn shutdown_retries_saves_but_not_for_ever(pool: PgPool) {
    let timings = Timings {
        shutdown_save_limit: Duration::from_secs(4),
        ..timings()
    };
    // A database that comes back in time.
    let mut core = TestCore::start(&pool, timings.clone()).await;
    let mut gateway = core.gateway().await;
    let character = enter(&core, &pool, &mut gateway, "Alice", START).await;
    core.store.set(Fault::Fail);
    core.stop.take().unwrap().send(()).unwrap();
    tokio::time::sleep(Duration::from_millis(700)).await;
    let refused = core.admit(character, 1).await.unwrap_err();
    assert_eq!(refused.code(), Code::Unavailable);
    core.store.set(Fault::None);
    assert_eq!(gateway.dropped("Alice").await, DropReason::Shutdown);
    (&mut core.running).await.unwrap().unwrap();
    assert!(saved(&pool, character).await.1);

    // One that does not.
    let mut core = TestCore::start(&pool, timings).await;
    let mut gateway = core.gateway().await;
    enter(&core, &pool, &mut gateway, "Bob", START).await;
    core.store.set(Fault::Hang);
    core.stop.take().unwrap().send(()).unwrap();
    assert_eq!(gateway.dropped("Bob").await, DropReason::Shutdown);
    tokio::time::timeout(WAIT, &mut core.running)
        .await
        .expect("must end")
        .unwrap()
        .unwrap();
    assert!(core.releases().is_empty());
}

#[sqlx::test(migrations = "../../migrations")]
async fn a_dead_database_does_not_delay_ticks(pool: PgPool) {
    let core = TestCore::start(
        &pool,
        Timings {
            save_interval: Duration::from_millis(100),
            ..timings()
        },
    )
    .await;
    let mut gateway = core.gateway().await;
    let mut characters = Vec::new();
    for i in 0..10 {
        characters.push(enter(&core, &pool, &mut gateway, &format!("Player{i}"), START).await);
    }
    for (seq, fault) in [(1, Fault::Fail), (2, Fault::Hang)] {
        let before = core.store.saves_started.load(Ordering::SeqCst);
        core.store.set(fault);
        eventually("saves to hit the fault", async || {
            core.store.saves_started.load(Ordering::SeqCst) >= before + 10
                && (fault == Fault::Fail || core.stats(false).await.pending_db_jobs == 10)
        })
        .await;
        core.stats(true).await;
        let started = Instant::now();
        walk(&mut gateway, characters[0], "Player0", seq, 1, [0.0, 1.0]).await;
        tokio::time::sleep(Duration::from_secs(2)).await;
        let stats = core.stats(false).await;
        let expected = started.elapsed().as_millis() as u64 / 50;
        println!("{stats:?}");
        assert!(
            stats.ticks.abs_diff(expected) <= 3,
            "{} ticks, expected {expected}",
            stats.ticks
        );
        assert!(stats.tick_max_micros < 20_000, "{stats:?}");
        assert_eq!(stats.players, 10);
    }
}

#[sqlx::test(migrations = "../../migrations")]
async fn world_may_be_absent_restart_and_forget(pool: PgPool) {
    // Reserve a port, but do not serve on it yet.
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    drop(listener);
    let timings = Timings {
        heartbeat_interval: Duration::from_millis(200),
        ..timings()
    };
    let nobody = std::sync::Arc::new(WorldLog::default());
    let core =
        TestCore::start_with_world(&pool, timings, format!("http://{address}"), nobody).await;
    let mut gateway = core.gateway().await;
    let character = enter(&core, &pool, &mut gateway, "Alice", START).await;
    walk(&mut gateway, character, "Alice", 1, 20, [0.0, -1.0]).await;
    gateway.detach(character, "Alice").await;
    eventually("save", async || saved(&pool, character).await.1).await;

    let world = start_world(TcpListener::bind(address).await.unwrap()).await;
    eventually("registration", async || {
        !world.registrations.lock().unwrap().is_empty()
    })
    .await;
    eventually("late release", async || {
        *world.releases.lock().unwrap() == [(character, 1)]
    })
    .await;
    eventually("heartbeats", async || {
        world.heartbeats.load(Ordering::SeqCst) >= 3
    })
    .await;
    world.forget.store(true, Ordering::SeqCst);
    eventually("second registration", async || {
        world.registrations.lock().unwrap().len() == 2
    })
    .await;
    let registrations = world.registrations.lock().unwrap().clone();
    assert_eq!(registrations[0], registrations[1], "same boot id");
    assert_eq!(registrations[0].maps, ["meadow", "arena", "crowd"]);
    assert_eq!(
        registrations[0].grpc_addr,
        format!("http://{}", core.address)
    );
}
