//! Social missing, going away and coming back; broken gateway links.

use std::time::{Duration, Instant};

use edge_link::fake_gateway::{Client, Edge, FakeGateway};
use protocol::{ChatChannel, ChatError, ChatScope, SocialRequest};
use sqlx::PgPool;
use tokio::time::sleep;
use uuid::Uuid;

use crate::support::*;

#[tokio::test(flavor = "multi_thread")]
async fn social_was_never_reachable() {
    // A port on which nobody listens.
    let free = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}", free.local_addr().unwrap());
    drop(free);
    let chat = start_chat(&url).await;
    assert!(svc_common::check_health(&chat.url()).await);
    let gateway = chat_gateway(&chat, "g1").await;
    let anna = Client::new(Uuid::new_v4(), "Anna");
    let bert = Client::new(Uuid::new_v4(), "Bert");
    gateway.online(&anna, "town").await;
    gateway.online(&bert, "town").await;

    let started = Instant::now();
    for (channel, scope) in [
        (ChatChannel::Global, ChatScope::Global),
        (ChatChannel::Map, ChatScope::Map),
        (whisper("Bert"), ChatScope::Whisper),
    ] {
        say(&gateway, &anna, channel, "hi").await;
        assert_eq!(gateway.next(&bert).await, heard(scope, &anna, "hi"));
        gateway.next(&anna).await;
    }
    assert!(started.elapsed() < Duration::from_secs(1), "nothing waits");
    for channel in [ChatChannel::Party, ChatChannel::Guild] {
        say(&gateway, &anna, channel, "hi").await;
        let refused = rejected(ChatError::Unavailable);
        assert_eq!(gateway.next(&anna).await, refused);
    }
}

#[sqlx::test(migrations = "../../migrations")]
async fn social_goes_away_and_comes_back(pool: PgPool) {
    use ChatChannel as To;
    let mut env = Env::new(pool).await;
    let anna = env.player("Anna", "town").await;
    let bert = env.player("Bert", "town").await;
    let cleo = env.player("Cleo", "town").await;
    env.team_up(&anna, &bert).await;
    env.ignore(&cleo, &anna).await;
    env.reaches(
        &bert,
        To::Party,
        ChatScope::Party,
        &[&anna, &bert],
        &[&cleo],
    )
    .await;

    // Everything goes on with what was known.
    env.social.kill();
    env.reaches(
        &bert,
        To::Party,
        ChatScope::Party,
        &[&anna, &bert],
        &[&cleo],
    )
    .await;
    env.reaches(
        &anna,
        To::Global,
        ChatScope::Global,
        &[&anna, &bert],
        &[&cleo],
    )
    .await;
    env.say(&anna, whisper("Cleo"), "psst").await;
    let refused = rejected(ChatError::NoSuchPlayer);
    assert_eq!(env.gateway.next(&anna).await, refused);
    // Also for someone who leaves and comes back meanwhile.
    env.gateway.offline(&anna).await;
    env.gateway.online(&anna, "town").await;
    env.reaches(
        &anna,
        To::Party,
        ChatScope::Party,
        &[&anna, &bert],
        &[&cleo],
    )
    .await;
    // Someone never seen before has no party yet.
    let dora = Client::new(Uuid::new_v4(), "Dora");
    env.gateway.online(&dora, "town").await;
    env.say(&dora, To::Party, "hi").await;
    let refused = rejected(ChatError::Unavailable);
    assert_eq!(env.gateway.next(&dora).await, refused);
    env.gateway.offline(&dora).await;

    // What changes before chat has reconnected is picked up afterwards.
    sqlx::query("DELETE FROM parties")
        .execute(&env.pool)
        .await
        .unwrap();
    sqlx::query("DELETE FROM ignores")
        .execute(&env.pool)
        .await
        .unwrap();
    env.restart_social().await;
    social_answers(&env.social.url()).await;
    sleep(Duration::from_secs(6)).await;
    env.say(&bert, To::Party, "hi").await;
    let refused = rejected(ChatError::NotInParty);
    assert_eq!(env.gateway.next(&bert).await, refused);
    let all = [&anna, &bert, &cleo];
    env.reaches(&anna, To::Global, ChatScope::Global, &all, &[])
        .await;

    // And changes are followed again.
    for client in all {
        env.enter(client, "town").await;
        assert_eq!(env.gateway.drain(client).await, []);
    }
    env.team_up(&bert, &cleo).await;
    env.reaches(
        &cleo,
        To::Party,
        ChatScope::Party,
        &[&bert, &cleo],
        &[&anna],
    )
    .await;
    env.social(&cleo, SocialRequest::PartyLeave).await;
    env.social_state(&cleo, |s| s.party.is_none()).await;
    env.say(&cleo, To::Party, "hi").await;
    let refused = rejected(ChatError::NotInParty);
    assert_eq!(env.gateway.next(&cleo).await, refused);
}

#[sqlx::test(migrations = "../../migrations")]
async fn a_gateway_reconnects_with_fewer_sessions(pool: PgPool) {
    let mut env = Env::new(pool).await;
    let anna = env.player("Anna", "town").await;
    let bert = env.player("Bert", "town").await;
    let observer = chat_gateway(&env.chat, "g2").await;
    let cleo = Client::new(Uuid::new_v4(), "Cleo");
    observer.online(&cleo, "town").await;

    env.gateway = chat_gateway(&env.chat, "g1").await;
    env.gateway.online(&anna, "town").await;
    env.say(&anna, ChatChannel::Global, "back").await;
    let event = heard(ChatScope::Global, &anna, "back");
    assert_eq!(env.gateway.next(&anna).await, event);
    assert_eq!(observer.next(&cleo).await, event);
    // Bert was not announced again.
    sleep(GRACE + Duration::from_millis(300)).await;
    say(&observer, &cleo, whisper("Bert"), "there?").await;
    let refused = rejected(ChatError::NoSuchPlayer);
    assert_eq!(observer.next(&cleo).await, refused);
    env.say(&bert, ChatChannel::Global, "me?").await;
    let refused = rejected(ChatError::NotInWorld);
    assert_eq!(env.gateway.next(&bert).await, refused);
    say(&observer, &cleo, whisper("Anna"), "there?").await;
    let event = env.gateway.next(&anna).await;
    assert_eq!(event, heard(ChatScope::Whisper, &cleo, "there?"));
}

#[sqlx::test(migrations = "../../migrations")]
async fn chat_restarts(pool: PgPool) {
    let mut env = Env::new(pool).await;
    let anna = env.player("Anna", "town").await;
    let bert = env.player("Bert", "town").await;
    env.team_up(&anna, &bert).await;
    env.chat.kill();
    // Social works without chat.
    env.guild("Owls", &anna, &[&bert]).await;
    env.chat = start_chat(&env.social.url()).await;
    env.gateway = chat_gateway(&env.chat, "g1").await;
    for client in [&anna, &bert] {
        env.gateway.online(client, "town").await;
    }
    let both = [&anna, &bert];
    for (channel, scope) in [
        (ChatChannel::Party, ChatScope::Party),
        (ChatChannel::Guild, ChatScope::Guild),
    ] {
        env.reaches(&anna, channel, scope, &both, &[]).await;
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn stops_when_asked_with_links_open() {
    let any = std::net::SocketAddr::from(([127, 0, 0, 1], 0));
    let config = chat_service::Config::new(any, "http://127.0.0.1:1".into(), SECRET.into());
    let chat = chat_service::Chat::bind(config).await.unwrap();
    let url = format!("http://{}", chat.grpc_addr().unwrap());
    let (stop, stopped) = tokio::sync::oneshot::channel::<()>();
    let service = tokio::spawn(chat.run(async { stopped.await.unwrap() }));
    let gateway = FakeGateway::connect(Edge::Chat, &url, "g1", SECRET).await;
    let anna = Client::new(Uuid::new_v4(), "Anna");
    gateway.online(&anna, "town").await;
    say(&gateway, &anna, ChatChannel::Global, "hi").await;
    gateway.next(&anna).await;
    stop.send(()).unwrap();
    let result = tokio::time::timeout(Duration::from_secs(4), service).await;
    result.expect("stops in time").unwrap().unwrap();
    assert!(gateway.is_closed());
}
