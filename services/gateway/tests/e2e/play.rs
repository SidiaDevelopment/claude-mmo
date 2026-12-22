//! Entering the world, relaying, leaving.

use std::time::Duration;

use protocol::*;
use sqlx::PgPool;

use crate::fake_core::Event;
use crate::support::*;

#[sqlx::test(migrations = "../../migrations")]
async fn enter_play_and_leave(pool: PgPool) {
    let (env, core) = Env::with_core(pool).await;
    let (mut alice, character) = env.player("Alice").await;

    // Out of the world, game messages and movement go nowhere.
    alice.send(&ClientMsg::Game(GameRequest::StopAttack)).await;
    alice.send_move(1);
    alice.send(&ClientMsg::LeaveWorld).await;
    assert_eq!(
        alice.recv().await,
        ServerMsg::WorldRequestFailed {
            error: WorldError::NotInWorld
        }
    );

    alice.enter(character).await;
    assert_eq!(env.owner(character).await, (Some("core-1".into()), 1));
    let events = core.events();
    let [Event::Admit {
        character: admitted,
        epoch: 1,
    }, Event::LinkHello { gateway }, Event::Attach {
        character: attached,
        epoch: 1,
        ..
    }] = &events[..]
    else {
        panic!("{events:?}")
    };
    assert_eq!(
        (admitted, attached, gateway.as_str()),
        (&character, &character, "g1")
    );

    assert_eq!(
        alice.request_enter(character).await,
        ServerMsg::WorldRequestFailed {
            error: WorldError::AlreadyInWorld
        }
    );

    core.clear_events();
    alice.check_playing(1).await;
    let requests = [
        GameRequest::StartAttack {
            target: EntityId(9),
        },
        GameRequest::UseSkill {
            skill: "strike".into(),
            target: Some(EntityId(9)),
        },
        GameRequest::Respawn,
    ];
    for request in &requests {
        alice.send(&ClientMsg::Game(request.clone())).await;
    }
    let update = alice.echo_move(41).await;
    assert_eq!(
        update.ack,
        Some(MoveAck {
            input_seq: 41,
            position: Vec3::new(41.0, 0.0, 0.0)
        })
    );
    assert_eq!(update.entities.len(), 3);
    wait_until("the core has everything", async || {
        core.events().contains(&Event::Game(GameRequest::Respawn))
    })
    .await;
    let events = core.events();
    let games: Vec<_> = events
        .iter()
        .filter_map(|e| {
            if let Event::Game(g) = e {
                Some(g)
            } else {
                None
            }
        })
        .collect();
    assert_eq!(games[1..], requests.iter().collect::<Vec<_>>());
    assert!(events.contains(&Event::Move(move_input(41))));

    core.clear_events();
    alice.send(&ClientMsg::LeaveWorld).await;
    assert_eq!(
        alice.recv().await,
        ServerMsg::LeftWorld {
            reason: LeaveReason::Requested
        }
    );
    env.wait_unowned(character).await;
    assert_eq!(env.owner(character).await, (None, 2));
    // The core decides when; the gateway never detaches by itself.
    assert_eq!(core.events(), [Event::Game(GameRequest::Logout)]);
    alice.check_alive().await;
    alice.enter(character).await;
    assert_eq!(core.violations(), Vec::<String>::new());
}

#[sqlx::test(migrations = "../../migrations")]
async fn large_move_update_is_split(pool: PgPool) {
    let (env, core) = Env::with_core(pool).await;
    let (alice, _) = env.player_in_world("Alice").await;
    core.set_entities(400);
    // The burst of datagrams can overflow a busy socket's buffer; try again
    // until all parts of one update have arrived.
    let mut attempts = 0;
    let parts = loop {
        attempts += 1;
        assert!(attempts <= 20, "never complete");
        alice.send_move(attempts);
        let mut ids = Vec::new();
        let mut parts = 0;
        let collect = async {
            while ids.len() < 400 {
                let (update, size) = alice.recv_move().await;
                assert!(size <= alice.conn.max_datagram_size().unwrap());
                if update.tick != attempts {
                    continue;
                }
                assert_eq!(update.ack.unwrap().input_seq, attempts);
                ids.extend(update.entities.iter().map(|e| e.id.0));
                parts += 1;
            }
        };
        if tokio::time::timeout(Duration::from_secs(3), collect)
            .await
            .is_ok()
        {
            ids.sort();
            assert_eq!(ids, (1000..1400).collect::<Vec<_>>());
            break parts;
        }
    };
    assert!(parts >= 4, "{parts} datagrams");
}

/// Leftovers of the previous visit must never end or disturb the next one.
#[sqlx::test(migrations = "../../migrations")]
async fn leaving_and_entering_in_quick_succession(pool: PgPool) {
    let (env, core) = Env::with_core(pool).await;
    let (mut alice, character) = env.player("Alice").await;
    for i in 0..25 {
        // All at once: leave is requested before the enter is answered.
        alice
            .send(&ClientMsg::EnterWorld {
                character_id: character,
            })
            .await;
        alice.send(&ClientMsg::LeaveWorld).await;
        assert!(
            matches!(alice.recv().await, ServerMsg::EnteredWorld(_)),
            "round {i}"
        );
        assert_eq!(
            alice.recv().await,
            ServerMsg::LeftWorld {
                reason: LeaveReason::Requested
            }
        );
        // Below the message rate limit.
        tokio::time::sleep(Duration::from_millis(60)).await;
    }
    alice.enter(character).await;
    alice.check_playing(1).await;
    assert_eq!(core.violations(), Vec::<String>::new());
    assert_eq!(env.owner(character).await.0.as_deref(), Some("core-1"));
}

/// The core keeps a character whose connection is gone in the world for some
/// time. Its player may come back before that.
#[sqlx::test(migrations = "../../migrations")]
async fn coming_back_while_the_character_waits_on_the_core(pool: PgPool) {
    let (env, core) = Env::with_core(pool).await;
    let (alice, character) = env.player_in_world("Alice").await;
    core.set_lingering(true);
    alice.conn.close(0u32.into(), b"");
    let detached = |e: &Event| matches!(e, Event::Detach { .. });
    wait_until("the core is told", async || {
        core.events().iter().any(detached)
    })
    .await;
    assert!(core.is_loaded(character));
    assert_eq!(env.owner(character).await, (Some("core-1".into()), 1));

    let mut again = env.log_in("Alice").await;
    again.enter(character).await;
    let evicted = Event::Evict {
        character,
        was_loaded: true,
    };
    assert!(core.events().contains(&evicted), "{:?}", core.events());
    // A release of the earlier visit that was under way all the time.
    let (owner, epoch) = env.owner(character).await;
    assert!(epoch > 1);
    core.release(character, 1).await;
    assert_eq!(env.owner(character).await, (owner, epoch));
    again.check_playing(1).await;
    assert_eq!(core.violations(), Vec::<String>::new());
}

#[sqlx::test(migrations = "../../migrations")]
async fn disconnecting_detaches_and_closes_the_session(pool: PgPool) {
    let (env, core) = Env::with_core(pool).await;
    let (alice, character) = env.player_in_world("Alice").await;
    alice.conn.close(0u32.into(), b"");
    env.wait_unowned(character).await;
    assert!(core
        .events()
        .iter()
        .any(|e| matches!(e, Event::Detach { character: c, .. } if *c == character)));

    // The other ways to go: the client just drops everything.
    let mut again = env.log_in("Alice").await;
    again.enter(character).await;
    drop(again);
    env.wait_unowned(character).await;
}

#[sqlx::test(migrations = "../../migrations")]
async fn several_cores_and_players(pool: PgPool) {
    let (env, town) = Env::with_core(pool).await;
    let mut meadow = env.core("core-2", &["meadow"], 0).await;
    let (mut alice, hers) = env.player_in_world("Alice").await;
    let (mut bob, his) = env.player("Bob").await;
    sqlx::query("UPDATE characters SET map_key = 'meadow' WHERE id = $1")
        .bind(his)
        .execute(&env.pool)
        .await
        .unwrap();
    bob.enter(his).await;
    let (mut carol, _) = env.player_in_world("Carol").await;
    assert!(town.is_loaded(hers) && meadow.is_loaded(his));
    let links = town
        .events()
        .iter()
        .filter(|e| matches!(e, Event::LinkHello { .. }))
        .count();
    assert_eq!(links, 1, "all players of a core share one stream");

    for i in 0..5 {
        alice.check_playing(i).await;
        bob.check_playing(100 + i).await;
        carol.check_playing(200 + i).await;
    }
    meadow.kill();
    assert_eq!(
        bob.recv().await,
        ServerMsg::LeftWorld {
            reason: LeaveReason::CoreUnavailable
        }
    );
    alice.check_playing(50).await;
    carol.check_playing(51).await;
}

#[sqlx::test(migrations = "../../migrations")]
async fn shutdown_says_goodbye_and_detaches(pool: PgPool) {
    let (mut env, core) = Env::with_core(pool).await;
    let (mut alice, character) = env.player_in_world("Alice").await;
    env.register("Bob").await;
    let mut bob = env.log_in("Bob").await;
    let (_endpoint, _silent) = quic_connect(env.gateway.addr).await;
    assert!(svc_common::check_health(&format!("http://{}", env.gateway.grpc)).await);

    let started = std::time::Instant::now();
    env.gateway.request_stop();
    alice
        .expect_farewell(kicked(KickReason::ServerShutdown))
        .await;
    bob.expect_farewell(kicked(KickReason::ServerShutdown))
        .await;
    env.gateway.wait_stopped().await;
    // The limits of the shutdown add up to about 8 s; without them it would
    // wait for the silent client for ever.
    assert!(
        started.elapsed() < Duration::from_secs(20),
        "{:?}",
        started.elapsed()
    );
    env.wait_unowned(character).await;
    assert!(
        core.events()
            .iter()
            .any(|e| matches!(e, Event::Detach { .. })),
        "detached, not just cut off"
    );
}
