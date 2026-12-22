//! Tests of the world service over real sockets and a real database, with a
//! fake core.

#[allow(dead_code)]
#[path = "support/fake_core.rs"]
mod fake_core;
#[path = "support/isolated.rs"]
mod isolated;

use std::time::Duration;

use fake_core::{Behaviour, Event, FakeCore, Options};
use isolated::{WorldProcess, SECRET};
use rpc::world::world_registry_client::WorldRegistryClient;
use rpc::world::world_sessions_client::WorldSessionsClient;
use rpc::world::*;
use sqlx::PgPool;
use svc_common::AttachSecret;
use tonic::service::interceptor::InterceptedService;
use tonic::transport::Channel;
use tonic::{Code, Status};
use uuid::Uuid;

type Client = WorldSessionsClient<InterceptedService<Channel, AttachSecret>>;

struct Env {
    pool: PgPool,
    world: WorldProcess,
    client: Client,
}

impl Env {
    async fn new(pool: PgPool) -> Self {
        let world = WorldProcess::start(&pool.connect_options()).await;
        let client = connect(&world.url());
        Self {
            pool,
            world,
            client,
        }
    }

    async fn core(&self, id: &str, maps: &[&str]) -> FakeCore {
        self.core_on_port(id, maps, 0).await
    }

    async fn core_on_port(&self, id: &str, maps: &[&str], port: u16) -> FakeCore {
        FakeCore::start(Options {
            id: id.into(),
            maps: maps.iter().map(|m| m.to_string()).collect(),
            port,
            world_url: self.world.url(),
            database: (*self.pool.connect_options()).clone(),
        })
        .await
    }

    async fn account(&self, name: &str) -> Uuid {
        sqlx::query_scalar(
            "INSERT INTO accounts (username, password_hash) VALUES ($1, 'x') RETURNING id",
        )
        .bind(name)
        .fetch_one(&self.pool)
        .await
        .unwrap()
    }

    async fn create(&self, account: Uuid, name: &str) -> Result<CharacterInfo, Status> {
        let request = CreateCharacterRequest {
            account_id: account.to_string(),
            name: name.into(),
        };
        self.client
            .clone()
            .create_character(request)
            .await
            .map(|r| r.into_inner().character.unwrap())
    }

    async fn open(&self, gateway: &str, account: Uuid) -> Uuid {
        let session = Uuid::new_v4();
        let request = OpenSessionRequest {
            gateway_id: gateway.into(),
            session_id: session.to_string(),
            account_id: account.to_string(),
        };
        self.client.clone().open_session(request).await.unwrap();
        session
    }

    async fn enter(
        &self,
        account: Uuid,
        session: Uuid,
        character: Uuid,
    ) -> Result<EnterWorldReply, Status> {
        let request = EnterWorldRequest {
            account_id: account.to_string(),
            session_id: session.to_string(),
            character_id: character.to_string(),
        };
        self.client
            .clone()
            .enter_world(request)
            .await
            .map(|r| r.into_inner())
    }

    async fn watch(&self, gateway: &str) -> tonic::Streaming<GatewayEvent> {
        let request = WatchGatewayRequest {
            gateway_id: gateway.into(),
        };
        self.client
            .clone()
            .watch_gateway(request)
            .await
            .unwrap()
            .into_inner()
    }

    /// (owner_core, owner_epoch)
    async fn owner(&self, character: Uuid) -> (Option<String>, i64) {
        sqlx::query_as("SELECT owner_core, owner_epoch FROM characters WHERE id = $1")
            .bind(character)
            .fetch_one(&self.pool)
            .await
            .unwrap()
    }

    /// An account with a session and one character.
    async fn player(&self, name: &str) -> (Uuid, Uuid, Uuid) {
        let account = self.account(name).await;
        let character = self
            .create(account, name)
            .await
            .unwrap()
            .id
            .parse()
            .unwrap();
        (account, self.open("g1", account).await, character)
    }
}

fn connect(url: &str) -> Client {
    WorldSessionsClient::with_interceptor(
        svc_common::lazy_channel(url).unwrap(),
        AttachSecret::new(SECRET).unwrap(),
    )
}

async fn next_kick(events: &mut tonic::Streaming<GatewayEvent>) -> Uuid {
    let event = tokio::time::timeout(Duration::from_secs(5), events.message())
        .await
        .expect("a kick in time");
    let Some(gateway_event::Event::Kick(kick)) = event.unwrap().unwrap().event else {
        panic!("not a kick")
    };
    assert_eq!(kick.reason(), KickReason::LoggedInElsewhere);
    kick.session_id.parse().unwrap()
}

fn owned_by(core: &str, epoch: i64) -> (Option<String>, i64) {
    (Some(core.to_owned()), epoch)
}

#[sqlx::test(migrations = "../../migrations")]
async fn character_rules(pool: PgPool) {
    let env = Env::new(pool).await;
    let (alice, bob) = (env.account("Alice").await, env.account("Bob").await);
    let hero = env.create(alice, "Hero").await.unwrap();
    assert_eq!(
        (hero.name.as_str(), hero.map_key.as_str()),
        ("Hero", "meadow")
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
    let row: (String, f32, f32, f32, i32, Option<String>, i64) = sqlx::query_as(
        "SELECT map_key, pos_x, pos_y, pos_z, hp, owner_core, owner_epoch FROM characters WHERE name = 'Hero'",
    )
    .fetch_one(&env.pool)
    .await
    .unwrap();
    let spawn = data.maps[&data.game.world.start_map].spawn;
    let expected = (
        data.game.world.start_map.clone(),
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
    let core = env.core("core-1", &["meadow"]).await;
    let (account, session, character) = env.player("Alice").await;
    let reply = env.enter(account, session, character).await.unwrap();
    assert_eq!(reply.core_id, "core-1");
    assert_eq!(reply.core_grpc_addr, format!("http://{}", core.addr));
    assert_eq!((reply.owner_epoch, reply.map_key.as_str()), (1, "meadow"));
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

    let core = env.core("core-1", &["meadow"]).await;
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
    let core = env.core("core-1", &["meadow"]).await;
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
    let core = env.core("core-1", &["meadow"]).await;
    let (account, session, character) = env.player("Alice").await;
    env.enter(account, session, character).await.unwrap();

    // Alive but cannot save: the character stays where it is.
    core.set_evict(Behaviour::Refuse);
    assert_eq!(
        env.enter(account, session, character)
            .await
            .unwrap_err()
            .code(),
        Code::Unavailable
    );
    assert_eq!(env.owner(character).await, owned_by("core-1", 1));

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
    let _core = env.core("core-1", &["meadow"]).await;
    let (account, session, character) = env.player("Alice").await;
    env.enter(account, session, character).await.unwrap();
    sqlx::query("UPDATE characters SET map_key = 'nowhere'")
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
    let mut core = env.core("core-1", &["meadow"]).await;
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
    let core = env.core_on_port("core-1", &["meadow"], port).await;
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

#[sqlx::test(migrations = "../../migrations")]
async fn silent_core_is_down_until_it_registers_again(pool: PgPool) {
    let env = Env::new(pool).await;
    let core = env.core("core-1", &["meadow"]).await;
    let (account, session, character) = env.player("Alice").await;
    env.enter(account, session, character).await.unwrap();
    core.set_heartbeats(false);
    tokio::time::sleep(Duration::from_millis(1300)).await;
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

    core.set_heartbeats(true);
    let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
    while env.owner(character).await != (None, 2) {
        assert!(
            tokio::time::Instant::now() < deadline,
            "ownership is cleared when the core registers again"
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

#[sqlx::test(migrations = "../../migrations")]
async fn character_moves_to_another_core_when_its_core_is_gone(pool: PgPool) {
    let env = Env::new(pool).await;
    let mut first = env.core("core-1", &["meadow"]).await;
    let (account, session, character) = env.player("Alice").await;
    env.enter(account, session, character).await.unwrap();
    first.kill();
    let _second = env.core("core-2", &["meadow"]).await;
    tokio::time::sleep(Duration::from_millis(1200)).await;
    let reply = env.enter(account, session, character).await.unwrap();
    assert_eq!((reply.core_id.as_str(), reply.owner_epoch), ("core-2", 2));
}

#[sqlx::test(migrations = "../../migrations")]
async fn newer_session_evicts_then_kicks(pool: PgPool) {
    let env = Env::new(pool).await;
    let core = env.core("core-1", &["meadow"]).await;
    let mut events = env.watch("g1").await;
    let (account, first, character) = env.player("Alice").await;
    env.enter(account, first, character).await.unwrap();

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
    let saved_x: f32 = sqlx::query_scalar("SELECT pos_x FROM characters")
        .fetch_one(&env.pool)
        .await
        .unwrap();
    assert_eq!(saved_x, 1.0, "the eviction saved");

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

#[sqlx::test(migrations = "../../migrations")]
async fn simultaneous_sessions_and_entries_stay_consistent(pool: PgPool) {
    let env = Env::new(pool).await;
    let core = env.core("core-1", &["meadow"]).await;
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
    let core = env.core("core-1", &["meadow"]).await;
    let (account, session, character) = env.player("Alice").await;
    core.set_admit(Behaviour::Hang);
    let hung_up = tokio::time::timeout(
        Duration::from_millis(500),
        env.enter(account, session, character),
    )
    .await;
    assert!(hung_up.is_err());
    assert_eq!(env.owner(character).await, owned_by("core-1", 1));
    // World notices the admit timeout and releases although nobody waits.
    tokio::time::sleep(Duration::from_millis(2200)).await;
    assert_eq!(env.owner(character).await, (None, 2));
}

#[sqlx::test(migrations = "../../migrations")]
async fn restarted_world_is_rebuilt_without_touching_players(pool: PgPool) {
    let mut env = Env::new(pool).await;
    let core = env.core("core-1", &["meadow"]).await;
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
    let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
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
    ];
    assert_eq!(codes, [Code::Unauthenticated; 10]);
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
    let config = world_service::Config {
        grpc_addr: ([127, 0, 0, 1], 0).into(),
        data_dir: concat!(env!("CARGO_MANIFEST_DIR"), "/../../data").into(),
        internal_secret: SECRET.into(),
        heartbeat_timeout: Duration::from_secs(6),
        core_call_timeout: Duration::from_secs(5),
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
    assert!(
        started.elapsed() < Duration::from_secs(5),
        "{:?}",
        started.elapsed()
    );
}
