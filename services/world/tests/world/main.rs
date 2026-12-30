//! Tests of the world service over real sockets and a real database, with a
//! fake core.

#[path = "../support/database_trouble.rs"]
mod database_trouble;
#[allow(dead_code)]
#[path = "../support/fake_core.rs"]
mod fake_core;
#[path = "../support/isolated.rs"]
mod isolated;

mod areas;
mod env;
mod interleavings;
mod transfer;

use std::time::Duration;

use env::{connect, open_and_enter, owned_by, wait_until, Env};
use fake_core::{map_key, Behaviour, Event};
use isolated::{environment_permit, HEARTBEAT_TIMEOUT, PATIENCE, SECRET};
use rpc::world::world_registry_client::WorldRegistryClient;
use rpc::world::world_sessions_client::WorldSessionsClient;
use rpc::world::*;
use sqlx::PgPool;
use svc_common::AttachSecret;
use tonic::{Code, Status};
use uuid::Uuid;

async fn next_kick(events: &mut tonic::Streaming<GatewayEvent>) -> Uuid {
    let event = tokio::time::timeout(PATIENCE, events.message())
        .await
        .expect("a kick in time");
    let Some(gateway_event::Event::Kick(kick)) = event.unwrap().unwrap().event else {
        panic!("not a kick")
    };
    assert_eq!(kick.reason(), KickReason::LoggedInElsewhere);
    kick.session_id.parse().unwrap()
}

#[sqlx::test(migrations = "../../migrations")]
async fn character_rules(pool: PgPool) {
    let env = Env::new(pool).await;
    let (alice, bob) = (env.account("Alice").await, env.account("Bob").await);
    let hero = env.create(alice, "Hero").await.unwrap();
    assert_eq!(
        (hero.name.as_str(), map_key(hero.map_id).as_str()),
        ("Hero", "town")
    );

    for name in [
        "",
        "ab",
        "x".repeat(17).as_str(),
        "1abc",
        "a b c",
        "héro",
        "a\0bc",
    ] {
        assert_eq!(
            env.create(alice, name).await.unwrap_err().code(),
            Code::InvalidArgument,
            "{name:?}"
        );
    }
    assert_eq!(
        env.create(bob, "hERO").await.unwrap_err().code(),
        Code::AlreadyExists
    );
    assert_eq!(
        env.create(Uuid::new_v4(), "Ghost")
            .await
            .unwrap_err()
            .code(),
        Code::NotFound
    );

    // The limit holds even for simultaneous requests.
    let names: Vec<String> = (0..8).map(|i| format!("Alt{i}")).collect();
    let results = tokio::join!(
        env.create(alice, &names[0]),
        env.create(alice, &names[1]),
        env.create(alice, &names[2]),
        env.create(alice, &names[3]),
        env.create(alice, &names[4]),
        env.create(alice, &names[5]),
    );
    let results = [
        results.0, results.1, results.2, results.3, results.4, results.5,
    ];
    assert_eq!(
        results.iter().filter(|r| r.is_ok()).count(),
        protocol::MAX_CHARACTERS_PER_ACCOUNT - 1
    );
    assert!(results
        .iter()
        .flat_map(|r| r.as_ref().err())
        .all(|e| e.code() == Code::ResourceExhausted));

    let list = |account: Uuid| {
        let mut client = env.client.clone();
        async move {
            let request = ListCharactersRequest {
                account_id: account.to_string(),
            };
            client
                .list_characters(request)
                .await
                .unwrap()
                .into_inner()
                .characters
        }
    };
    assert_eq!(list(alice).await.len(), 4);
    assert_eq!(list(alice).await[0], hero);
    assert_eq!(list(bob).await, []);

    let data =
        gamedata::GameData::load(concat!(env!("CARGO_MANIFEST_DIR"), "/../../data")).unwrap();
    let row: (i32, f32, f32, f32, i32, Option<String>, i64) = sqlx::query_as(
        "SELECT map_id, pos_x, pos_y, pos_z, hp, owner_core, owner_epoch FROM characters WHERE name = 'Hero'",
    )
    .fetch_one(&env.pool)
    .await
    .unwrap();
    let spawn = data.maps["town"].spawn;
    let expected = (
        i32::from(data.game.world.start_map),
        spawn[0],
        0.0,
        spawn[1],
        data.game.player.max_hp as i32,
        None,
        0,
    );
    assert_eq!(row, expected);
}

#[sqlx::test(migrations = "../../migrations")]
async fn enter_world_assigns_and_release_clears(pool: PgPool) {
    let env = Env::new(pool).await;
    let core = env.core("core-1", &["town"]).await;
    let (account, session, character) = env.player("Alice").await;
    let reply = env.enter(account, session, character).await.unwrap();
    assert_eq!(reply.core_id, "core-1");
    assert_eq!(reply.core_grpc_addr, format!("http://{}", core.addr));
    assert_eq!(
        (reply.owner_epoch, map_key(reply.map_id).as_str()),
        (1, "town")
    );
    assert_eq!(reply.character_name, "Alice");
    assert_eq!(env.owner(character).await, owned_by("core-1", 1));
    assert_eq!(
        core.events(),
        [Event::Admit {
            character,
            epoch: 1
        }]
    );

    // Entering again evicts first and moves the epoch forward.
    assert_eq!(
        env.enter(account, session, character)
            .await
            .unwrap()
            .owner_epoch,
        2
    );
    assert_eq!(
        core.events()[1..],
        [
            Event::Evict {
                character,
                was_loaded: true
            },
            Event::Admit {
                character,
                epoch: 2
            }
        ]
    );
    assert_eq!(core.violations(), Vec::<String>::new());

    let channel = svc_common::lazy_channel(&env.world.url()).unwrap();
    let mut registry =
        WorldRegistryClient::with_interceptor(channel, AttachSecret::new(SECRET).unwrap());
    let mut release = async |core: &str, epoch: i64| {
        let character_id = character.to_string();
        registry
            .release_character(ReleaseCharacterRequest {
                core_id: core.into(),
                character_id,
                owner_epoch: epoch,
            })
            .await
            .unwrap();
        env.owner(character).await
    };
    assert_eq!(
        release("core-1", 1).await,
        owned_by("core-1", 2),
        "stale epoch is a no-op"
    );
    assert_eq!(
        release("core-2", 2).await,
        owned_by("core-1", 2),
        "another core is a no-op"
    );
    assert_eq!(release("core-1", 2).await, (None, 3));
    assert_eq!(release("core-1", 2).await, (None, 3), "idempotent");
}

#[sqlx::test(migrations = "../../migrations")]
async fn enter_world_refusals(pool: PgPool) {
    let env = Env::new(pool).await;
    let (alice, session, hers) = env.player("Alice").await;
    let (bob, bobs_session, his) = env.player("Bob").await;
    // No core yet.
    assert_eq!(
        env.enter(alice, session, hers).await.unwrap_err().code(),
        Code::Unavailable
    );
    assert_eq!(env.owner(hers).await, (None, 0));

    let core = env.core("core-1", &["town"]).await;
    let code = |r: Result<EnterWorldReply, Status>| r.unwrap_err().code();
    assert_eq!(code(env.enter(alice, session, his).await), Code::NotFound);
    assert_eq!(
        code(env.enter(alice, session, Uuid::new_v4()).await),
        Code::NotFound
    );
    assert_eq!(
        code(env.enter(alice, bobs_session, hers).await),
        Code::FailedPrecondition
    );
    assert_eq!(
        code(env.enter(bob, session, hers).await),
        Code::FailedPrecondition
    );
    assert_eq!(
        code(env.enter(alice, Uuid::new_v4(), hers).await),
        Code::FailedPrecondition
    );
    assert_eq!(core.events(), []);
    assert_eq!(
        (env.owner(hers).await, env.owner(his).await),
        ((None, 0), (None, 0))
    );
}

#[sqlx::test(migrations = "../../migrations")]
async fn failed_admit_leaves_the_character_unowned(pool: PgPool) {
    let env = Env::new(pool).await;
    let core = env.core("core-1", &["town"]).await;
    let (account, session, character) = env.player("Alice").await;
    for (i, behaviour) in [Behaviour::Refuse, Behaviour::Hang].into_iter().enumerate() {
        core.set_admit(behaviour);
        assert_eq!(
            env.enter(account, session, character)
                .await
                .unwrap_err()
                .code(),
            Code::Unavailable
        );
        assert_eq!(env.owner(character).await, (None, 2 * (i as i64 + 1)));
    }
    core.set_admit(Behaviour::Normal);
    assert_eq!(
        env.enter(account, session, character)
            .await
            .unwrap()
            .owner_epoch,
        5
    );
}

#[sqlx::test(migrations = "../../migrations")]
async fn eviction_problems(pool: PgPool) {
    let env = Env::new(pool).await;
    let core = env.core("core-1", &["town"]).await;
    let (account, session, character) = env.player("Alice").await;
    env.enter(account, session, character).await.unwrap();

    // Alive but cannot save, at all or not yet: the character stays where it
    // is, or what the core still has to save would be lost.
    for behaviour in [Behaviour::Refuse, Behaviour::Unsaved] {
        core.set_evict(behaviour);
        let error = env.enter(account, session, character).await.unwrap_err();
        assert_eq!(error.code(), Code::Unavailable);
        assert_eq!(env.owner(character).await, owned_by("core-1", 1));
        assert!(core.is_loaded(character));
    }

    // Does not answer: treated as unreachable, ownership moves on.
    core.set_evict(Behaviour::Hang);
    assert_eq!(
        env.enter(account, session, character)
            .await
            .unwrap()
            .owner_epoch,
        2
    );
}

#[sqlx::test(migrations = "../../migrations")]
async fn evicted_without_a_host_for_the_map_is_released(pool: PgPool) {
    let env = Env::new(pool).await;
    let _core = env.core("core-1", &["town"]).await;
    let (account, session, character) = env.player("Alice").await;
    env.enter(account, session, character).await.unwrap();
    sqlx::query("UPDATE characters SET map_id = 902")
        .execute(&env.pool)
        .await
        .unwrap();
    assert_eq!(
        env.enter(account, session, character)
            .await
            .unwrap_err()
            .code(),
        Code::Unavailable
    );
    assert_eq!(env.owner(character).await, (None, 2));
}

#[sqlx::test(migrations = "../../migrations")]
async fn core_restart_clears_ownership(pool: PgPool) {
    let env = Env::new(pool).await;
    let mut core = env.core("core-1", &["town"]).await;
    let _other = env.core("core-2", &["elsewhere"]).await;
    let (account, session, character) = env.player("Alice").await;
    let (_, _, untouched) = env.player("Bob").await;
    env.enter(account, session, character).await.unwrap();
    sqlx::query("UPDATE characters SET owner_core = 'core-2', owner_epoch = 7 WHERE id = $1")
        .bind(untouched)
        .execute(&env.pool)
        .await
        .unwrap();

    // Restart faster than the heartbeat timeout: only the boot_id tells.
    let port = core.addr.port();
    core.kill();
    let core = env.core_on_port("core-1", &["town"], port).await;
    assert_eq!(env.owner(character).await, (None, 2));
    assert_eq!(env.owner(untouched).await, owned_by("core-2", 7));
    assert_eq!(
        env.enter(account, session, character)
            .await
            .unwrap()
            .owner_epoch,
        3
    );
    assert_eq!(
        core.events(),
        [Event::Admit {
            character,
            epoch: 3
        }]
    );
}

/// World's container was paused, or its machine froze. The cores ran on and
/// tried to send heartbeats all the time: their players must not notice.
#[sqlx::test(migrations = "../../migrations")]
async fn a_stall_of_world_costs_no_core_its_characters(pool: PgPool) {
    let env = Env::new(pool).await;
    let core = env.core("core-1", &["town"]).await;
    let (account, session, character) = env.player("Alice").await;
    env.enter(account, session, character).await.unwrap();
    env.world.stall(HEARTBEAT_TIMEOUT * 3 / 2).await;
    // The core has been heard again as soon as somebody else can enter there.
    let (bob, _, bobs) = env.player("Bob").await;
    env.enter_eventually(bob, bobs).await;
    assert_eq!(env.owner(character).await, owned_by("core-1", 1));
    assert!(core.holds(character, 1));
    // And a new login still takes the character from it properly.
    env.enter_eventually(account, character).await;
    let evicted = Event::Evict {
        character,
        was_loaded: true,
    };
    assert!(core.events().contains(&evicted), "{:?}", core.events());
    assert_eq!(core.violations(), Vec::<String>::new());
}

/// The time limit for an eviction passes while world does not run: that says
/// nothing about the core, so the character must stay with it.
#[sqlx::test(migrations = "../../migrations")]
async fn a_stall_of_world_during_an_eviction(pool: PgPool) {
    let env = Env::new(pool).await;
    let core = env.core("core-1", &["town"]).await;
    let (account, session, character) = env.player("Alice").await;
    env.enter(account, session, character).await.unwrap();
    core.set_evict(Behaviour::Hang);
    let (entering, ()) = tokio::join!(env.enter(account, session, character), async {
        wait_until("the core is asked", async || core.evict_calls() > 0).await;
        env.world.stall(Duration::from_secs(13)).await;
    });
    assert_eq!(entering.unwrap_err().code(), Code::Unavailable);
    assert_eq!(env.owner(character).await, owned_by("core-1", 1));
}

#[sqlx::test(migrations = "../../migrations")]
async fn silent_core_is_down_until_it_registers_again(pool: PgPool) {
    let env = Env::new(pool).await;
    let core = env.core("core-1", &["town"]).await;
    let (account, session, character) = env.player("Alice").await;
    env.enter(account, session, character).await.unwrap();
    core.stop_heartbeats().await;
    tokio::time::sleep(HEARTBEAT_TIMEOUT).await;
    assert_eq!(
        env.enter(account, session, character)
            .await
            .unwrap_err()
            .code(),
        Code::Unavailable
    );
    assert_eq!(
        env.owner(character).await,
        owned_by("core-1", 1),
        "nothing was evicted, so nothing changes"
    );

    core.resume_heartbeats();
    wait_until(
        "the core registers again and loses its characters",
        async || env.owner(character).await == (None, 2),
    )
    .await;
}

#[sqlx::test(migrations = "../../migrations")]
async fn character_moves_to_another_core_when_its_core_is_gone(pool: PgPool) {
    let env = Env::new(pool).await;
    let mut first = env.core("core-1", &["town"]).await;
    let (account, session, character) = env.player("Alice").await;
    env.enter(account, session, character).await.unwrap();
    first.kill();
    let _second = env.core("core-2", &["town"]).await;
    // World hears nothing from a process that is gone.
    tokio::time::sleep(HEARTBEAT_TIMEOUT + Duration::from_secs(1)).await;
    let reply = env.enter(account, session, character).await.unwrap();
    assert_eq!((reply.core_id.as_str(), reply.owner_epoch), ("core-2", 2));
}

#[sqlx::test(migrations = "../../migrations")]
async fn newer_session_evicts_then_kicks(pool: PgPool) {
    let env = Env::new(pool).await;
    let core = env.core("core-1", &["town"]).await;
    let mut events = env.watch("g1").await;
    let (account, first, character) = env.player("Alice").await;
    env.enter(account, first, character).await.unwrap();
    let before = position_x(&env.pool).await;

    let second = env.open("g2", account).await;
    assert_eq!(next_kick(&mut events).await, first);
    assert_eq!(
        core.events()[1..],
        [Event::Evict {
            character,
            was_loaded: true
        }]
    );
    assert_eq!(env.owner(character).await, (None, 2));
    let saved = position_x(&env.pool).await;
    assert_eq!(saved, before + 1.0, "the eviction saved");

    assert_eq!(
        env.enter(account, first, character)
            .await
            .unwrap_err()
            .code(),
        Code::FailedPrecondition
    );
    // The old gateway reports the end of the old session late.
    let close = CloseSessionRequest {
        gateway_id: "g1".into(),
        session_id: first.to_string(),
    };
    env.client.clone().close_session(close).await.unwrap();
    assert_eq!(
        env.enter(account, second, character)
            .await
            .unwrap()
            .owner_epoch,
        3
    );
}

async fn position_x(pool: &PgPool) -> f32 {
    sqlx::query_scalar("SELECT pos_x FROM characters")
        .fetch_one(pool)
        .await
        .unwrap()
}

#[sqlx::test(migrations = "../../migrations")]
async fn simultaneous_sessions_and_entries_stay_consistent(pool: PgPool) {
    let env = Env::new(pool).await;
    let core = env.core("core-1", &["town"]).await;
    let mut events = env.watch("g1").await;
    let (account, first, character) = env.player("Alice").await;
    let attempt = async || {
        let session = env.open("g1", account).await;
        let entered = env.enter(account, session, character).await;
        (session, entered)
    };
    let results = tokio::join!(
        attempt(),
        attempt(),
        attempt(),
        attempt(),
        attempt(),
        attempt()
    );
    let results = [
        results.0, results.1, results.2, results.3, results.4, results.5,
    ];

    let mut kicked = Vec::new();
    for _ in 0..6 {
        kicked.push(next_kick(&mut events).await);
    }
    assert!(kicked.contains(&first));
    let survivors: Vec<_> = results
        .iter()
        .filter(|(s, _)| !kicked.contains(s))
        .collect();
    assert_eq!(survivors.len(), 1);
    let last_epoch = survivors[0]
        .1
        .as_ref()
        .expect("the surviving session can enter")
        .owner_epoch;
    assert_eq!(env.owner(character).await, owned_by("core-1", last_epoch));

    assert_eq!(
        core.violations(),
        Vec::<String>::new(),
        "always evicted before admitted again"
    );
    let epochs: Vec<i64> = core
        .events()
        .iter()
        .filter_map(|e| {
            if let Event::Admit { epoch, .. } = e {
                Some(*epoch)
            } else {
                None
            }
        })
        .collect();
    assert!(epochs.is_sorted_by(|a, b| a < b), "{epochs:?}");
}

#[sqlx::test(migrations = "../../migrations")]
async fn cancelled_enter_world_still_completes(pool: PgPool) {
    let env = Env::new(pool).await;
    let core = env.core("core-1", &["town"]).await;
    let (account, _, character) = env.player("Alice").await;
    core.set_admit(Behaviour::Hang);
    let call = tokio::spawn(open_and_enter(env.client.clone(), account, character));
    wait_until("the core is asked", async || !core.events().is_empty()).await;
    assert_eq!(env.owner(character).await, owned_by("core-1", 1));
    call.abort();
    assert!(call.await.unwrap_err().is_cancelled());
    // World notices the admit timeout and releases although nobody waits.
    wait_until("the character is released", async || {
        env.owner(character).await == (None, 2)
    })
    .await;
}

#[sqlx::test(migrations = "../../migrations")]
async fn restarted_world_is_rebuilt_without_touching_players(pool: PgPool) {
    let mut env = Env::new(pool).await;
    let core = env.core("core-1", &["town"]).await;
    let (account, session, character) = env.player("Alice").await;
    env.enter(account, session, character).await.unwrap();
    env.world.restart().await;
    env.client = connect(&env.world.url());

    let _events = env.watch("g1").await;
    assert_eq!(
        env.enter(account, session, character)
            .await
            .unwrap_err()
            .code(),
        Code::FailedPrecondition
    );
    let sessions = vec![SessionInfo {
        session_id: session.to_string(),
        account_id: account.to_string(),
    }];
    let sync = SyncSessionsRequest {
        gateway_id: "g1".into(),
        sessions,
    };
    env.client.clone().sync_sessions(sync).await.unwrap();

    // The core registers again with the same boot_id and keeps its players.
    let deadline = tokio::time::Instant::now() + PATIENCE;
    loop {
        assert_eq!(env.owner(character).await, owned_by("core-1", 1));
        assert!(core.is_loaded(character));
        match env.enter(account, session, character).await {
            Ok(reply) => break assert_eq!(reply.owner_epoch, 2),
            Err(e) => assert_eq!(e.code(), Code::Unavailable),
        }
        assert!(tokio::time::Instant::now() < deadline);
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    assert_eq!(core.violations(), Vec::<String>::new());
}

/// World has just restarted, and the core with the player on it has not
/// registered again. It is not dead: giving its characters to another core
/// would lose what it has not saved.
#[sqlx::test(migrations = "../../migrations")]
async fn restarted_world_waits_for_the_core_of_a_character(pool: PgPool) {
    let mut env = Env::new(pool).await;
    let first = env.core("core-1", &["town"]).await;
    let (account, session, character) = env.player("Alice").await;
    env.enter(account, session, character).await.unwrap();
    // Another core could take over the map at once.
    let second = env.core("core-2", &["town"]).await;
    let (bob, _, bobs) = env.player("Bob").await;
    first.stop_heartbeats().await;
    // Long enough that the first core cannot be taken for dead meanwhile.
    env.world.set_heartbeat_timeout(PATIENCE * 2);
    env.world.restart().await;
    env.client = connect(&env.world.url());
    // Bob can enter: the second core is there, only the first is missing.
    assert_eq!(env.enter_eventually(bob, bobs).await.core_id, "core-2");
    let entering = open_and_enter(env.client.clone(), account, character).await;
    assert_eq!(entering.unwrap_err().code(), Code::Unavailable);
    assert_eq!(env.owner(character).await, owned_by("core-1", 1));

    first.resume_heartbeats();
    // The login evicts and releases, then the character is assigned. If the
    // core comes back between the two, entering does both in one step.
    let reply = env.enter_eventually(account, character).await;
    let epoch = reply.owner_epoch;
    assert!((2..=3).contains(&epoch), "{epoch}");
    let evicted = Event::Evict {
        character,
        was_loaded: true,
    };
    assert!(first.events().contains(&evicted), "{:?}", first.events());
    assert_eq!(first.violations(), Vec::<String>::new());

    // One that stays away is dead after the usual time.
    let (owner, other) = match reply.core_id.as_str() {
        "core-1" => (&first, "core-2"),
        _ => (&second, "core-1"),
    };
    owner.stop_heartbeats().await;
    env.world.set_heartbeat_timeout(HEARTBEAT_TIMEOUT);
    env.world.restart().await;
    env.client = connect(&env.world.url());
    let reply = env.enter_eventually(account, character).await;
    assert_eq!(
        (reply.core_id.as_str(), reply.owner_epoch),
        (other, epoch + 1)
    );
}

#[sqlx::test(migrations = "../../migrations")]
async fn every_internal_call_needs_the_secret(pool: PgPool) {
    let env = Env::new(pool).await;
    let channel = svc_common::lazy_channel(&env.world.url()).unwrap();
    let mut sessions = WorldSessionsClient::new(channel.clone());
    let mut registry = WorldRegistryClient::new(channel);
    let codes = [
        sessions
            .open_session(OpenSessionRequest::default())
            .await
            .unwrap_err()
            .code(),
        sessions
            .close_session(CloseSessionRequest::default())
            .await
            .unwrap_err()
            .code(),
        sessions
            .sync_sessions(SyncSessionsRequest::default())
            .await
            .unwrap_err()
            .code(),
        sessions
            .watch_gateway(WatchGatewayRequest::default())
            .await
            .unwrap_err()
            .code(),
        sessions
            .list_characters(ListCharactersRequest::default())
            .await
            .unwrap_err()
            .code(),
        sessions
            .create_character(CreateCharacterRequest::default())
            .await
            .unwrap_err()
            .code(),
        sessions
            .enter_world(EnterWorldRequest::default())
            .await
            .unwrap_err()
            .code(),
        registry
            .register_core(RegisterCoreRequest::default())
            .await
            .unwrap_err()
            .code(),
        registry
            .heartbeat(HeartbeatRequest::default())
            .await
            .unwrap_err()
            .code(),
        registry
            .release_character(ReleaseCharacterRequest::default())
            .await
            .unwrap_err()
            .code(),
        registry
            .transfer_character(TransferCharacterRequest::default())
            .await
            .unwrap_err()
            .code(),
    ];
    assert_eq!(codes, [Code::Unauthenticated; 11]);
    // With the secret but malformed ids: an error, not a crash.
    let bad = env
        .client
        .clone()
        .open_session(OpenSessionRequest::default())
        .await;
    assert_eq!(bad.unwrap_err().code(), Code::InvalidArgument);
    assert!(svc_common::check_health(&env.world.url()).await);
}

#[sqlx::test(migrations = "../../migrations")]
async fn shutdown_finishes_with_a_gateway_connected(pool: PgPool) {
    let _permit = environment_permit().await;
    let config = world_service::Config {
        grpc_addr: ([127, 0, 0, 1], 0).into(),
        data_dir: concat!(env!("CARGO_MANIFEST_DIR"), "/../../data").into(),
        internal_secret: SECRET.into(),
        heartbeat_timeout: Duration::from_secs(6),
        core_call_timeout: Duration::from_secs(5),
        evict_timeout: Duration::from_secs(12),
    };
    let world = world_service::World::bind(config, pool).await.unwrap();
    let mut client = connect(&format!("http://{}", world.grpc_addr().unwrap()));
    let (stop, stopped) = tokio::sync::oneshot::channel::<()>();
    let task = tokio::spawn(world.run(async {
        let _ = stopped.await;
    }));
    let _events = client
        .watch_gateway(WatchGatewayRequest {
            gateway_id: "g1".into(),
        })
        .await
        .unwrap();
    let started = std::time::Instant::now();
    stop.send(()).unwrap();
    task.await.unwrap().unwrap();
    // After 8 s world would have given up waiting for the open stream.
    assert!(
        started.elapsed() < Duration::from_secs(8),
        "{:?}",
        started.elapsed()
    );
}
