//! Tickets, Hello, and one session per account.

use std::sync::atomic::{AtomicU32, Ordering};
use std::time::Duration;

use protocol::*;
use sqlx::PgPool;

use crate::fake_core::{Behaviour, Event};
use crate::support::*;

fn rejected(reason: HelloReject) -> ServerMsg {
    ServerMsg::HelloRejected { reason }
}

#[sqlx::test(migrations = "../../migrations")]
async fn tickets_work_once(pool: PgPool) {
    let env = Env::new(pool).await;
    env.register("Alice").await;
    let ticket = env.ticket("Alice").await;
    let mut first = TestClient::connect(env.gateway.addr).await;
    first.hello(ticket.clone()).await;
    assert_eq!(first.recv().await, ServerMsg::HelloOk);
    let mut second = TestClient::connect(env.gateway.addr).await;
    second.hello(ticket).await;
    second
        .expect_farewell(rejected(HelloReject::BadTicket))
        .await;
    first.check_alive().await;

    let expired = env.ticket("Alice").await;
    sqlx::query("UPDATE session_tickets SET expires_at = now() - interval '1 second'")
        .execute(&env.pool)
        .await
        .unwrap();
    for bad in [
        expired,
        String::new(),
        "nonsense".into(),
        "A".repeat(43),
        "x".repeat(2000),
    ] {
        let mut client = TestClient::connect(env.gateway.addr).await;
        client.hello(bad).await;
        client
            .expect_farewell(rejected(HelloReject::BadTicket))
            .await;
    }
    first.check_alive().await;
}

#[sqlx::test(migrations = "../../migrations")]
async fn concurrent_use_of_one_ticket_has_one_winner(pool: PgPool) {
    let env = Env::new(pool).await;
    env.register("Alice").await;
    for _ in 0..5 {
        let ticket = env.ticket("Alice").await;
        let attempt = async || {
            let mut client = TestClient::connect(env.gateway.addr).await;
            client.hello(ticket.clone()).await;
            client.recv().await
        };
        let (a, b, c) = tokio::join!(attempt(), attempt(), attempt());
        let answers = [a, b, c];
        assert_eq!(
            answers.iter().filter(|m| **m == ServerMsg::HelloOk).count(),
            1,
            "{answers:?}"
        );
        assert_eq!(
            answers
                .iter()
                .filter(|m| **m == rejected(HelloReject::BadTicket))
                .count(),
            2,
            "{answers:?}"
        );
    }
}

#[sqlx::test(migrations = "../../migrations")]
async fn wrong_protocol_version(pool: PgPool) {
    let env = Env::new(pool).await;
    env.register("Alice").await;
    let ticket = env.ticket("Alice").await;
    for version in [0, PROTOCOL_VERSION + 1, u16::MAX] {
        let mut client = TestClient::connect(env.gateway.addr).await;
        client
            .send(&ClientMsg::Hello {
                protocol_version: version,
                ticket: ticket.clone(),
            })
            .await;
        client
            .expect_farewell(rejected(HelloReject::VersionMismatch {
                server_version: PROTOCOL_VERSION,
            }))
            .await;
    }
    // The refusals did not consume the ticket.
    let mut client = TestClient::connect(env.gateway.addr).await;
    client.hello(ticket).await;
    assert_eq!(client.recv().await, ServerMsg::HelloOk);
}

#[sqlx::test(migrations = "../../migrations")]
async fn no_hello_in_time_closes_the_connection(pool: PgPool) {
    let env = Env::new(pool).await;
    let started = std::time::Instant::now();
    // No stream at all; a stream with half a frame; a slow drip.
    let (_endpoint, silent) = quic_connect(env.gateway.addr).await;
    let mut half = TestClient::connect(env.gateway.addr).await;
    half.stream().write_all(&[30, 0, 0, 0, 0]).await.unwrap();
    let mut drip = TestClient::connect(env.gateway.addr).await;
    let dripping = async {
        for byte in [60u8, 0, 0, 0].into_iter().chain(std::iter::repeat(0)) {
            if drip.stream().write_all(&[byte]).await.is_err() {
                break;
            }
            tokio::time::sleep(Duration::from_millis(300)).await;
        }
    };
    tokio::join!(
        async { silent.closed().await },
        half.expect_closed(),
        async {
            tokio::time::timeout(PATIENCE, dripping)
                .await
                .expect("closed in time")
        },
    );
    let elapsed = started.elapsed();
    assert!(
        (HELLO_TIMEOUT * 9 / 10..HELLO_TIMEOUT * 6).contains(&elapsed),
        "{elapsed:?}"
    );
}

#[sqlx::test(migrations = "../../migrations")]
async fn second_login_replaces_the_first(pool: PgPool) {
    let (env, core) = Env::with_core(pool).await;
    let (mut first, character) = env.player_in_world("Alice").await;
    let mut second = env.log_in("Alice").await;
    // Evicted (and saved) first, then kicked.
    assert_eq!(
        first.recv().await,
        ServerMsg::LeftWorld {
            reason: LeaveReason::Removed
        }
    );
    first
        .expect_farewell(kicked(KickReason::LoggedInElsewhere))
        .await;
    let evicted = core.events().iter().any(|e| {
        *e == Event::Evict {
            character,
            was_loaded: true,
        }
    });
    assert!(evicted, "{:?}", core.events());
    assert!(!core.is_loaded(character));

    second.enter(character).await;
    second.check_playing(1).await;
    assert_eq!(core.violations(), Vec::<String>::new());
    let (owner, epoch) = env.owner(character).await;
    assert_eq!(owner.as_deref(), Some("core-1"));
    assert!(epoch > 1);
}

#[sqlx::test(migrations = "../../migrations")]
async fn second_login_through_another_gateway(pool: PgPool) {
    let (env, _core) = Env::with_core(pool).await;
    let other = env.gateway("g2").await;
    let (mut first, character) = env.player_in_world("Alice").await;
    let ticket = env.ticket("Alice").await;
    let mut second = TestClient::connect(other.addr).await;
    second.hello(ticket).await;
    assert_eq!(second.recv().await, ServerMsg::HelloOk);
    first
        .expect_farewell(kicked(KickReason::LoggedInElsewhere))
        .await;
    second.enter(character).await;
    second.check_playing(1).await;
}

#[sqlx::test(migrations = "../../migrations")]
async fn simultaneous_logins_leave_one_session(pool: PgPool) {
    let (env, core) = Env::with_core(pool).await;
    let (mut old, character) = env.player_in_world("Alice").await;
    let mut last_epoch = env.owner(character).await.1;
    for round in 0..5 {
        let [a, b, c] = [
            env.ticket("Alice").await,
            env.ticket("Alice").await,
            env.ticket("Alice").await,
        ];
        let ended = AtomicU32::new(0);
        // Each logs in and enters at once, then listens until kicked.
        let attempt = async |ticket: String| {
            let mut client = TestClient::connect(env.gateway.addr).await;
            client.hello(ticket).await;
            // May fail if the kick is faster.
            let enter = encode_frame(&ClientMsg::EnterWorld {
                character_id: character,
            })
            .unwrap();
            let _ = client.stream().write_all(&enter).await;
            let mut messages = Vec::new();
            let deadline = tokio::time::Instant::now() + PATIENCE;
            loop {
                match tokio::time::timeout(Duration::from_millis(100), client.try_recv()).await {
                    Ok(Some(msg)) => messages.push(msg),
                    Ok(None) => {
                        ended.fetch_add(1, Ordering::Relaxed);
                        return (None, messages);
                    }
                    // The one that remains is done once it is in the world.
                    Err(_) => {
                        let entered = matches!(messages.last(), Some(ServerMsg::EnteredWorld(_)));
                        if entered && ended.load(Ordering::Relaxed) == 2 {
                            return (Some(client), messages);
                        }
                    }
                }
                assert!(tokio::time::Instant::now() < deadline, "{messages:?}");
            }
        };
        let (a, b, c) = tokio::join!(attempt(a), attempt(b), attempt(c));
        old.expect_farewell(kicked(KickReason::LoggedInElsewhere))
            .await;

        let mut survivor = None;
        for (client, messages) in [a, b, c] {
            assert_eq!(messages.first(), Some(&ServerMsg::HelloOk));
            match client {
                Some(client) => {
                    assert!(survivor.is_none(), "round {round}: two sessions survived");
                    assert!(
                        matches!(messages.last(), Some(ServerMsg::EnteredWorld(_))),
                        "{messages:?}"
                    );
                    survivor = Some(client);
                }
                None => assert_eq!(
                    messages.last(),
                    Some(&kicked(KickReason::LoggedInElsewhere)),
                    "{messages:?}"
                ),
            }
        }
        old = survivor.expect("one session survives");
        old.check_playing(round).await;
        let (owner, epoch) = env.owner(character).await;
        assert_eq!(owner.as_deref(), Some("core-1"));
        assert!(epoch > last_epoch);
        last_epoch = epoch;
    }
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

/// The second login arrives while the first is still entering the world.
#[sqlx::test(migrations = "../../migrations")]
async fn login_while_the_other_session_is_entering(pool: PgPool) {
    let (env, core) = Env::with_core(pool).await;
    let (mut first, character) = env.player("Alice").await;
    core.set_attach(Behaviour::Hang);
    first
        .send(&ClientMsg::EnterWorld {
            character_id: character,
        })
        .await;
    wait_until("the attach arrives", async || {
        core.events()
            .iter()
            .any(|e| matches!(e, Event::Attach { .. }))
    })
    .await;
    core.set_attach(Behaviour::Normal);
    let mut second = env.log_in("Alice").await;
    first
        .expect_farewell(kicked(KickReason::LoggedInElsewhere))
        .await;
    second.enter(character).await;
    second.check_playing(1).await;
    assert_eq!(core.violations(), Vec::<String>::new());
}
