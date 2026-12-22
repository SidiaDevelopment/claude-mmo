//! One part of the backend fails; the rest keeps working.

use std::time::Duration;

use protocol::*;
use sqlx::PgPool;
use uuid::Uuid;

use crate::fake_core::Behaviour;
use crate::support::*;

async fn saved_state(env: &Env, character: Uuid) -> (String, f32, f32, i32) {
    sqlx::query_as("SELECT map_key, pos_x, pos_z, hp FROM characters WHERE id = $1")
        .bind(character)
        .fetch_one(&env.pool)
        .await
        .unwrap()
}

#[sqlx::test(migrations = "../../migrations")]
async fn core_refuses_or_ignores_the_character(pool: PgPool) {
    let (env, core) = Env::with_core(pool).await;
    let (mut alice, character) = env.player("Alice").await;
    let before = saved_state(&env, character).await;
    for behaviour in [Behaviour::Refuse, Behaviour::Hang] {
        core.set_admit(behaviour);
        assert_eq!(alice.request_enter(character).await, unavailable());
        assert_eq!(env.owner(character).await.0, None);
    }
    assert_eq!(saved_state(&env, character).await, before);
    core.set_admit(Behaviour::Normal);

    // Admitted, but the attach is never answered.
    core.set_attach(Behaviour::Hang);
    assert_eq!(alice.request_enter(character).await, unavailable());
    core.set_attach(Behaviour::Normal);
    alice.enter(character).await;
    alice.check_playing(1).await;
    assert_eq!(core.violations(), Vec::<String>::new());
}

#[sqlx::test(migrations = "../../migrations")]
async fn core_dies_and_comes_back(pool: PgPool) {
    let (env, mut core) = Env::with_core(pool).await;
    let (mut alice, hers) = env.player_in_world("Alice").await;
    let (mut bob, his) = env.player_in_world("Bob").await;
    let port = core.addr.port();
    core.kill();
    for client in [&mut alice, &mut bob] {
        assert_eq!(
            client.recv().await,
            ServerMsg::LeftWorld {
                reason: LeaveReason::CoreUnavailable
            }
        );
        client.check_alive().await;
    }
    assert_eq!(alice.request_enter(hers).await, unavailable());

    let new = env.core("core-1", &["town"], port).await;
    assert_ne!(new.boot_id, core.boot_id);
    assert_eq!(
        env.owner(his).await.0,
        None,
        "a new boot_id clears the old ownership"
    );
    alice.enter_eventually(hers).await;
    bob.enter_eventually(his).await;
    alice.check_playing(1).await;
    bob.check_playing(2).await;
}

#[sqlx::test(migrations = "../../migrations")]
async fn world_restarts(pool: PgPool) {
    let (mut env, core) = Env::with_core(pool).await;
    let (mut alice, hers) = env.player_in_world("Alice").await;
    let (mut bob, his) = env.player("Bob").await;
    let ticket = env.ticket("Alice").await;
    env.world.kill();

    alice.check_playing(1).await;
    bob.send(&ClientMsg::ListCharacters).await;
    assert_eq!(bob.recv().await, unavailable());
    bob.send(&ClientMsg::CreateCharacter {
        name: "Bobby".into(),
    })
    .await;
    assert_eq!(bob.recv().await, unavailable());
    assert_eq!(bob.request_enter(his).await, unavailable());
    let mut newcomer = TestClient::connect(env.gateway.addr).await;
    newcomer.hello(ticket).await;
    newcomer
        .expect_farewell(ServerMsg::HelloRejected {
            reason: HelloReject::Unavailable,
        })
        .await;
    alice.check_playing(2).await;

    env.world.restart().await;
    // Works only once the gateway has reported Bob's session again.
    bob.enter_eventually(his).await;
    bob.check_playing(3).await;
    alice.check_playing(4).await;
    assert!(core.is_loaded(hers), "Alice never left the world");
    assert_eq!(env.owner(hers).await, (Some("core-1".into()), 1));

    // World knows Alice's old session again: a new login replaces it.
    let mut again = env.log_in("Alice").await;
    alice
        .expect_farewell(kicked(KickReason::LoggedInElsewhere))
        .await;
    again.enter_eventually(hers).await;
    assert_eq!(core.violations(), Vec::<String>::new());
}

#[sqlx::test(migrations = "../../migrations")]
async fn login_goes_down(pool: PgPool) {
    let (mut env, _core) = Env::with_core(pool).await;
    let (mut alice, character) = env.player("Alice").await;
    let ticket = env.ticket("Alice").await;
    env.login.kill();
    let mut newcomer = TestClient::connect(env.gateway.addr).await;
    newcomer.hello(ticket).await;
    newcomer
        .expect_farewell(ServerMsg::HelloRejected {
            reason: HelloReject::Unavailable,
        })
        .await;
    alice.enter(character).await;
    alice.check_playing(1).await;
    alice.send(&ClientMsg::ListCharacters).await;
    assert!(matches!(alice.recv().await, ServerMsg::Characters { list } if list.len() == 1));
}

#[tokio::test]
async fn gateway_runs_without_any_other_service() {
    // Nothing listens on this port.
    let nowhere = std::net::SocketAddr::from(([127, 0, 0, 1], 1));
    let gateway = GatewayProcess::start(
        "g1",
        nowhere,
        std::array::from_fn(|_| format!("http://{nowhere}")),
    )
    .await;
    let health = format!("http://{}", gateway.grpc);
    assert!(svc_common::check_health(&health).await);
    let mut client = TestClient::connect(gateway.addr).await;
    client.hello("A".repeat(43)).await;
    client
        .expect_farewell(ServerMsg::HelloRejected {
            reason: HelloReject::Unavailable,
        })
        .await;
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert!(svc_common::check_health(&health).await);
}
