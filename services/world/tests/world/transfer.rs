//! Portal transfers: success, every refusal, failures at every step, races.

use std::time::Duration;

use rpc::world::{RegisterCoreRequest, ReleaseCharacterRequest, TransferCharacterRequest};
use sqlx::PgPool;
use tonic::Code;
use uuid::Uuid;

use crate::env::{open_and_enter, owned_by, wait_until, Env, Row};
use crate::fake_core::{map_id, map_key, Behaviour, Event, FakeCore, Outcome};
use crate::isolated::{HEARTBEAT_TIMEOUT, PATIENCE};

const TARGET: (f32, f32) = (5.0, -6.5);

/// Two cores, and Alice in town on core-1 at epoch 1.
struct Scene {
    env: Env,
    town: FakeCore,
    meadow: FakeCore,
    account: Uuid,
    character: Uuid,
}

impl Scene {
    async fn new(pool: PgPool) -> Self {
        let env = Env::new(pool).await;
        let town = env.core("core-1", &["town"]).await;
        let meadow = env.core("core-2", &["meadow"]).await;
        let (account, session, character) = env.player("Alice").await;
        let reply = env.enter(account, session, character).await.unwrap();
        assert_eq!((reply.core_id.as_str(), reply.owner_epoch), ("core-1", 1));
        Self {
            env,
            town,
            meadow,
            account,
            character,
        }
    }

    async fn row(&self) -> Row {
        self.env.row(self.character).await
    }

    /// Core-1's request as it should be; tests spoil single fields.
    fn request(&self) -> TransferCharacterRequest {
        TransferCharacterRequest {
            core_id: "core-1".into(),
            character_id: self.character.to_string(),
            owner_epoch: 1,
            target_map_id: map_id("meadow"),
            target_x: TARGET.0,
            target_z: TARGET.1,
            source_map_id: map_id("town"),
            source_x: 1.5,
            source_z: -30.0,
        }
    }

    async fn wait_for_owner(&self, core: &str) {
        wait_until("ownership has moved", async || {
            self.row().await.owner.as_deref() == Some(core)
        })
        .await;
    }

    /// Whatever happened: the player can enter, on exactly one core, on the
    /// map the database names, at a higher epoch.
    async fn assert_enters(&self, map: &str) {
        let before = self.row().await;
        assert_eq!(before.map, map);
        let reply = self
            .env
            .enter_eventually(self.account, self.character)
            .await;
        let core = if map == "town" { "core-1" } else { "core-2" };
        assert_eq!(
            (reply.core_id.as_str(), map_key(reply.map_id).as_str()),
            (core, map)
        );
        assert!(reply.owner_epoch > before.epoch);
        let now = self.row().await;
        assert_eq!(
            (now.owner.as_deref(), now.epoch, now.map.as_str()),
            (Some(core), reply.owner_epoch, map)
        );
        assert_eq!(self.town.violations(), Vec::<String>::new());
        assert_eq!(self.meadow.violations(), Vec::<String>::new());
    }
}

fn at_target(epoch: i64) -> Row {
    Row {
        map: "meadow".into(),
        at: TARGET,
        owner: Some("core-2".into()),
        epoch,
    }
}

#[sqlx::test(migrations = "../../migrations")]
async fn success_changes_everything_in_one_step(pool: PgPool) {
    let s = Scene::new(pool).await;
    let start = s.row().await;
    let transfer = s.town.start_transfer(s.character, "meadow", TARGET);
    // Watch the row all the time: no state in between may ever be visible.
    let watch = async {
        loop {
            let row = s.row().await;
            if row == at_target(2) {
                return;
            }
            assert_eq!(
                (row.map.as_str(), row.owner.as_deref(), row.epoch, row.at.1),
                ("town", Some("core-1"), 1, start.at.1)
            );
        }
    };
    let (outcome, ()) = tokio::join!(transfer, watch);
    let Outcome::Moved(reply) = outcome.unwrap() else {
        panic!("not moved")
    };
    assert!(reply.moved && !reply.still_owner);
    assert_eq!((reply.core_id.as_str(), reply.owner_epoch), ("core-2", 2));
    assert_eq!(reply.core_grpc_addr, format!("http://{}", s.meadow.addr));
    assert_eq!(s.row().await, at_target(2));
    assert_eq!(
        s.meadow.events(),
        [Event::Admit {
            character: s.character,
            epoch: 2
        }]
    );
    assert!(s.meadow.is_loaded(s.character) && !s.town.is_loaded(s.character));

    // And back again.
    let back = s.meadow.transfer(s.character, "town", (0.0, 0.0)).await;
    assert!(matches!(back, Outcome::Moved(_)), "{back:?}");
    assert_eq!(s.env.owner(s.character).await, owned_by("core-1", 3));
    s.assert_enters("town").await;
}

#[sqlx::test(migrations = "../../migrations")]
async fn between_two_maps_of_one_core(pool: PgPool) {
    let env = Env::new(pool).await;
    let core = env.core("core-1", &["town", "meadow"]).await;
    let (account, session, character) = env.player("Alice").await;
    env.enter(account, session, character).await.unwrap();
    let outcome = core.transfer(character, "meadow", TARGET).await;
    assert!(matches!(outcome, Outcome::Moved(_)), "{outcome:?}");
    let row = env.row(character).await;
    assert_eq!((row.map.as_str(), row.at), ("meadow", TARGET));
    assert_eq!((row.owner.as_deref(), row.epoch), (Some("core-1"), 2));
    assert!(core.is_loaded(character));
    assert_eq!(core.violations(), Vec::<String>::new());
}

#[sqlx::test(migrations = "../../migrations")]
async fn refusals_change_nothing(pool: PgPool) {
    let s = Scene::new(pool).await;
    // This core claims a map that is not in the game data.
    let _odd = s.env.core("core-3", &["atlantis"]).await;
    let mut registry = s.env.registry();
    let before = s.row().await;
    let good = s.request();

    let refused = [
        ("wrong owner", {
            let core_id = "core-2".into();
            TransferCharacterRequest {
                core_id,
                ..good.clone()
            }
        }),
        ("unknown caller", {
            let core_id = String::new();
            TransferCharacterRequest {
                core_id,
                ..good.clone()
            }
        }),
        ("stale epoch", {
            TransferCharacterRequest {
                owner_epoch: 0,
                ..good.clone()
            }
        }),
        ("epoch from the future", {
            TransferCharacterRequest {
                owner_epoch: 2,
                ..good.clone()
            }
        }),
        ("unknown map", {
            let target_map_id = map_id("atlantis");
            TransferCharacterRequest {
                target_map_id,
                ..good.clone()
            }
        }),
        ("no map", {
            let target_map_id = 0;
            TransferCharacterRequest {
                target_map_id,
                ..good.clone()
            }
        }),
        ("a number that is no id", {
            let target_map_id = 65_537;
            TransferCharacterRequest {
                target_map_id,
                ..good.clone()
            }
        }),
        ("unknown source map", {
            let source_map_id = map_id("atlantis");
            TransferCharacterRequest {
                source_map_id,
                ..good.clone()
            }
        }),
    ];
    for (what, request) in refused {
        let reply = registry
            .transfer_character(request)
            .await
            .unwrap()
            .into_inner();
        assert!(!reply.moved && reply.still_owner, "{what}");
        assert_eq!(s.row().await, before, "{what}");
    }
    let malformed = [
        (Code::InvalidArgument, {
            let character_id = "x".into();
            TransferCharacterRequest {
                character_id,
                ..good.clone()
            }
        }),
        (Code::InvalidArgument, {
            TransferCharacterRequest {
                target_x: f32::NAN,
                ..good.clone()
            }
        }),
        (Code::InvalidArgument, {
            TransferCharacterRequest {
                source_z: f32::INFINITY,
                ..good.clone()
            }
        }),
        (Code::NotFound, {
            let character_id = Uuid::new_v4().to_string();
            TransferCharacterRequest {
                character_id,
                ..good.clone()
            }
        }),
    ];
    for (code, request) in malformed {
        let error = registry.transfer_character(request).await.unwrap_err();
        assert_eq!(error.code(), code);
        assert_eq!(s.row().await, before);
    }

    // The core for the map is there, but silent for too long.
    s.meadow.stop_heartbeats().await;
    tokio::time::sleep(HEARTBEAT_TIMEOUT).await;
    let reply = registry
        .transfer_character(good)
        .await
        .unwrap()
        .into_inner();
    assert!(!reply.moved && reply.still_owner, "no live core");
    assert_eq!(s.row().await, before);
    assert_eq!(s.meadow.events(), []);

    // As a core sees it: it unfreezes the character and can try again later.
    let outcome = s.town.transfer(s.character, "meadow", TARGET).await;
    assert_eq!(outcome, Outcome::Stayed);
    assert!(s.town.is_loaded(s.character));
    s.meadow.resume_heartbeats();
    let deadline = tokio::time::Instant::now() + PATIENCE;
    while !matches!(
        s.town.transfer(s.character, "meadow", TARGET).await,
        Outcome::Moved(_)
    ) {
        assert!(tokio::time::Instant::now() < deadline);
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    s.assert_enters("meadow").await;
}

#[sqlx::test(migrations = "../../migrations")]
async fn destination_fails_after_the_transaction(pool: PgPool) {
    let mut s = Scene::new(pool).await;
    let mut epoch = 1;
    for what in ["refuses", "hangs", "hangs after loading", "is gone"] {
        let behaviour = match what {
            "refuses" => Behaviour::Refuse,
            "hangs" => Behaviour::Hang,
            "hangs after loading" => Behaviour::DoAndHang,
            _ => {
                // World still believes it is alive.
                s.meadow.kill();
                Behaviour::Normal
            }
        };
        s.meadow.set_admit(behaviour);
        let before = s.row().await;
        let outcome = s.town.transfer(s.character, "meadow", TARGET).await;
        assert_eq!(outcome, Outcome::Lost, "{what}");
        let expected = Row {
            // The core's save before the transfer moved it by one.
            at: (before.at.0 + 1.0, before.at.1),
            owner: None,
            // One step to the destination, one step back.
            epoch: epoch + 2,
            map: "town".into(),
        };
        assert_eq!(s.row().await, expected, "{what}");
        assert!(!s.town.is_loaded(s.character));
        s.assert_enters("town").await;
        epoch = s.row().await.epoch;
    }
}

/// Its new registration clears the ownership before the transfer is undone.
#[sqlx::test(migrations = "../../migrations")]
async fn destination_restarts_during_the_admit(pool: PgPool) {
    let s = Scene::new(pool).await;
    s.meadow.set_admit(Behaviour::Hang);
    s.meadow.stop_heartbeats().await;
    let transfer = s.town.start_transfer(s.character, "meadow", TARGET);
    s.wait_for_owner("core-2").await;
    let restarted = RegisterCoreRequest {
        core_id: "core-2".into(),
        boot_id: Uuid::new_v4().to_string(),
        grpc_addr: format!("http://{}", s.meadow.addr),
        map_ids: vec![map_id("meadow")],
        area: None,
    };
    s.env.registry().register_core(restarted).await.unwrap();
    let row = s.row().await;
    assert_eq!((row.owner, row.epoch), (None, 3));
    assert_eq!(transfer.await.unwrap(), Outcome::Lost);
    let row = s.row().await;
    assert_eq!((row.owner, row.epoch, row.map.as_str()), (None, 4, "town"));
    s.assert_enters("town").await;
}

#[sqlx::test(migrations = "../../migrations")]
async fn world_dies_before_the_transaction(pool: PgPool) {
    let mut s = Scene::new(pool).await;
    // Not reachable at all: the core finds out that it is still the owner.
    s.env.world.kill();
    let outcome = s.town.transfer(s.character, "meadow", TARGET).await;
    assert_eq!(outcome, Outcome::Stayed);
    assert_eq!(s.env.owner(s.character).await, owned_by("core-1", 1));
    assert!(s.town.is_loaded(s.character));
    s.env.world.restart().await;
    s.assert_enters("town").await;

    // Killed while its update waits for a row lock. PostgreSQL may or may not
    // still execute the update, but it cannot do half of it.
    let epoch = s.row().await.epoch;
    s.env
        .registry()
        .register_core(RegisterCoreRequest {
            core_id: "core-2".into(),
            boot_id: s.meadow.boot_id.to_string(),
            grpc_addr: format!("http://{}", s.meadow.addr),
            map_ids: vec![map_id("meadow")],
            area: None,
        })
        .await
        .unwrap();
    let mut lock = s.env.pool.begin().await.unwrap();
    sqlx::query("SELECT 1 FROM characters FOR UPDATE")
        .execute(&mut *lock)
        .await
        .unwrap();
    let mut registry = s.env.registry();
    let request = TransferCharacterRequest {
        owner_epoch: epoch,
        ..s.request()
    };
    let call = tokio::spawn(async move { registry.transfer_character(request).await });
    let deadline = tokio::time::Instant::now() + PATIENCE;
    loop {
        let waiting: i64 = sqlx::query_scalar(
            "SELECT count(*) FROM pg_stat_activity \
             WHERE datname = current_database() AND wait_event_type = 'Lock'",
        )
        .fetch_one(&s.env.pool)
        .await
        .unwrap();
        if waiting > 0 {
            break;
        }
        assert!(tokio::time::Instant::now() < deadline, "never blocked");
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    s.env.world.kill();
    assert!(call.await.unwrap().is_err());
    lock.rollback().await.unwrap();
    s.env.world.restart().await;
    wait_until("PostgreSQL is done with the orphaned update", async || {
        let busy: i64 = sqlx::query_scalar(
            "SELECT count(*) FROM pg_stat_activity WHERE datname = current_database() \
             AND pid <> pg_backend_pid() AND state = 'active'",
        )
        .fetch_one(&s.env.pool)
        .await
        .unwrap();
        busy == 0
    })
    .await;
    let row = s.row().await;
    let moved = row == at_target(epoch + 1);
    let stayed = (row.owner.as_deref(), row.epoch) == (Some("core-1"), epoch) && row.map == "town";
    assert!(moved || stayed, "{row:?}");
    s.assert_enters(&row.map).await;
}

#[sqlx::test(migrations = "../../migrations")]
async fn world_dies_after_the_transaction(pool: PgPool) {
    let mut s = Scene::new(pool).await;
    // Before the destination has loaded the character, and after.
    for (behaviour, loaded) in [(Behaviour::Hang, false), (Behaviour::DoAndHang, true)] {
        let epoch = s.row().await.epoch;
        s.meadow.set_admit(behaviour);
        let transfer = s.town.start_transfer(s.character, "meadow", TARGET);
        wait_until("the destination is asked", async || {
            s.meadow.was_asked_to_admit(s.character, epoch + 1)
        })
        .await;
        let deadline = tokio::time::Instant::now() + PATIENCE;
        while s.meadow.is_loaded(s.character) != loaded {
            assert!(tokio::time::Instant::now() < deadline);
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        s.env.world.kill();
        assert_eq!(transfer.await.unwrap(), Outcome::Lost);
        assert!(!s.town.is_loaded(s.character));
        assert_eq!(s.row().await, at_target(epoch + 1));
        s.meadow.set_admit(Behaviour::Normal);
        s.env.world.restart().await;
        s.assert_enters("meadow").await;

        // Back to town for the next round.
        let deadline = tokio::time::Instant::now() + PATIENCE;
        while !matches!(
            s.meadow.transfer(s.character, "town", (0.0, 0.0)).await,
            Outcome::Moved(_)
        ) {
            assert!(tokio::time::Instant::now() < deadline);
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    }
}

/// The core hangs up; world finishes the transfer all the same.
#[sqlx::test(migrations = "../../migrations")]
async fn cancelled_call_still_completes(pool: PgPool) {
    let s = Scene::new(pool).await;
    s.meadow.set_admit(Behaviour::Hang);
    let (mut registry, request) = (s.env.registry(), s.request());
    let call = tokio::spawn(async move { registry.transfer_character(request).await });
    s.wait_for_owner("core-2").await;
    assert_eq!(s.row().await, at_target(2));
    call.abort();
    assert!(call.await.unwrap_err().is_cancelled());
    wait_until("the transfer is undone", async || {
        s.row().await.owner.is_none()
    })
    .await;
    let row = s.row().await;
    assert_eq!((row.owner, row.epoch, row.map.as_str()), (None, 3, "town"));
    assert_eq!(row.at, (1.5, -30.0), "the position from the request");
}

/// World waits for the source core to evict the character while that core
/// waits for world to transfer it. Neither may wait for the other's limit.
#[sqlx::test(migrations = "../../migrations")]
async fn no_deadlock_with_an_eviction(pool: PgPool) {
    let s = Scene::new(pool).await;
    s.town.set_evict(Behaviour::Hang);
    let login = tokio::spawn(open_and_enter(s.env.client.clone(), s.account, s.character));
    wait_until("world waits for the core", async || {
        s.town.evict_calls() > 0
    })
    .await;
    let started = std::time::Instant::now();
    let outcome = s.town.transfer(s.character, "meadow", TARGET).await;
    assert_eq!(outcome, Outcome::Stayed);
    // World waits 12 s for the eviction and only 0.5 s in the transfer.
    assert!(
        started.elapsed() < Duration::from_secs(8),
        "{:?}",
        started.elapsed()
    );
    assert_eq!(login.await.unwrap().unwrap().core_id, "core-1");
}

#[sqlx::test(migrations = "../../migrations")]
async fn racing_a_second_login(pool: PgPool) {
    let s = Scene::new(pool).await;
    let (mut moved, mut rounds) = (0, 0);
    while rounds < 24 {
        let here = s.row().await;
        let (core, to) = match here.map.as_str() {
            "town" => (&s.town, "meadow"),
            _ => (&s.meadow, "town"),
        };
        let transfer = core.start_transfer(s.character, to, TARGET);
        // From "the login is first" to "the transfer is first".
        tokio::time::sleep(Duration::from_millis(rounds % 8)).await;
        let login = open_and_enter(s.env.client.clone(), s.account, s.character);
        let (outcome, entered) = tokio::join!(transfer, login);
        let entered = entered.unwrap();
        moved += u32::from(matches!(outcome.unwrap(), Outcome::Moved(_)));
        let row = s.row().await;
        assert_eq!(
            (row.owner.as_ref(), row.epoch, &row.map),
            (
                Some(&entered.core_id),
                entered.owner_epoch,
                &map_key(entered.map_id)
            )
        );
        assert!(row.epoch > here.epoch);
        let loaded = [&s.town, &s.meadow].map(|c| c.is_loaded(s.character));
        assert_eq!(loaded, [row.map == "town", row.map == "meadow"]);
        rounds += 1;
    }
    println!("{moved} of {rounds} transfers were first");
    assert_eq!(s.town.violations(), Vec::<String>::new());
    assert_eq!(s.meadow.violations(), Vec::<String>::new());
}

#[sqlx::test(migrations = "../../migrations")]
async fn racing_a_release(pool: PgPool) {
    let s = Scene::new(pool).await;
    for round in 0..20 {
        let before = s.row().await;
        let (core, to) = match before.owner.as_deref() {
            Some("core-1") => ("core-1", "meadow"),
            _ => ("core-2", "town"),
        };
        let request = TransferCharacterRequest {
            core_id: core.into(),
            owner_epoch: before.epoch,
            target_map_id: map_id(to),
            source_map_id: map_id(&before.map),
            ..s.request()
        };
        let release = ReleaseCharacterRequest {
            core_id: core.into(),
            character_id: s.character.to_string(),
            owner_epoch: before.epoch,
        };
        let (mut a, mut b) = (s.env.registry(), s.env.registry());
        let (transferred, released) = tokio::join!(a.transfer_character(request), async {
            tokio::time::sleep(Duration::from_micros(300 * (round % 5))).await;
            b.release_character(release).await
        });
        released.unwrap();
        let reply = transferred.unwrap().into_inner();
        let row = s.row().await;
        assert_eq!(row.epoch, before.epoch + 1, "exactly one of them counts");
        if reply.moved {
            assert_eq!(row.map, to);
            assert_eq!(
                (row.owner, row.epoch),
                (Some(reply.core_id), reply.owner_epoch)
            );
        } else {
            assert!(reply.still_owner, "nothing was changed by the transfer");
            assert_eq!((row.owner, &row.map), (None, &before.map));
        }
        s.env.enter_eventually(s.account, s.character).await;
    }
}

#[sqlx::test(migrations = "../../migrations")]
async fn two_transfers_at_once(pool: PgPool) {
    let s = Scene::new(pool).await;
    let _third = s.env.core("core-3", &["town", "meadow"]).await;
    for _ in 0..10 {
        let before = s.row().await;
        let request = |to: &str| TransferCharacterRequest {
            core_id: before.owner.clone().unwrap(),
            owner_epoch: before.epoch,
            target_map_id: map_id(to),
            source_map_id: map_id(&before.map),
            ..s.request()
        };
        let (mut a, mut b) = (s.env.registry(), s.env.registry());
        let (a, b) = tokio::join!(
            a.transfer_character(request("meadow")),
            b.transfer_character(request("town"))
        );
        let replies = [a.unwrap().into_inner(), b.unwrap().into_inner()];
        let row = s.row().await;
        assert_eq!(row.epoch, before.epoch + 1, "only one of them counts");
        let [won, lost] = match replies {
            [a, b] if a.moved => [a, b],
            [a, b] => [b, a],
        };
        assert!(won.moved, "one of them succeeds");
        assert!(!lost.moved && lost.still_owner);
        assert_eq!((row.owner, row.epoch), (Some(won.core_id), won.owner_epoch));
        s.env.enter_eventually(s.account, s.character).await;
    }
}
