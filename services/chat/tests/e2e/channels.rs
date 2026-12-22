//! Who receives what, limits and refusals.

use std::time::Duration;

use edge_link::fake_gateway::{Edge, FakeGateway};
use protocol::{ChatChannel, ChatError, ChatScope, SocialEvent, SocialRequest, MAX_CHAT_LEN};
use sqlx::PgPool;
use tokio::time::{sleep, Instant};
use tonic::Code;
use uuid::Uuid;

use crate::support::*;

const WINDOW: Duration = Duration::from_millis(5100);

#[sqlx::test(migrations = "../../migrations")]
async fn every_channel_reaches_exactly_the_right_players(pool: PgPool) {
    use ChatChannel as To;
    let env = Env::new(pool).await;
    // Two gateways: chat does not care who is connected where.
    let anna = env.player("Anna", "town").await;
    let bert = env.player("Bert", "town").await;
    let cleo = env.player("Cleo", "meadow").await;
    let dora = env.player("Dora", "meadow").await;
    let all = [&anna, &bert, &cleo, &dora];
    env.reaches(&anna, To::Global, ChatScope::Global, &all, &[])
        .await;
    let (town, meadow) = ([&anna, &bert], [&cleo, &dora]);
    env.reaches(&anna, To::Map, ChatScope::Map, &town, &meadow)
        .await;

    // A map change is known as soon as the gateway announces it.
    env.gateway.online(&bert, "meadow").await;
    let meadow = [&bert, &cleo, &dora];
    env.reaches(&bert, To::Map, ChatScope::Map, &meadow, &[&anna])
        .await;

    // Not in a group; then in different ones.
    for (channel, reason) in [
        (To::Party, ChatError::NotInParty),
        (To::Guild, ChatError::NotInGuild),
    ] {
        env.say(&dora, channel, "hello?").await;
        assert_eq!(env.gateway.next(&dora).await, rejected(reason));
    }
    env.team_up(&anna, &cleo).await;
    env.team_up(&bert, &dora).await;
    env.guild("Owls", &anna, &[&bert]).await;
    env.guild("Bears", &cleo, &[&dora]).await;
    env.reaches(
        &cleo,
        To::Party,
        ChatScope::Party,
        &[&anna, &cleo],
        &[&bert, &dora],
    )
    .await;
    env.reaches(
        &bert,
        To::Party,
        ChatScope::Party,
        &[&bert, &dora],
        &[&anna, &cleo],
    )
    .await;
    env.reaches(
        &anna,
        To::Guild,
        ChatScope::Guild,
        &[&anna, &bert],
        &[&cleo, &dora],
    )
    .await;
    env.reaches(
        &cleo,
        To::Guild,
        ChatScope::Guild,
        &[&cleo, &dora],
        &[&anna, &bert],
    )
    .await;

    // After a kick the member neither hears nor speaks.
    let name = "Bert".to_owned();
    env.social(&anna, SocialRequest::GuildKick { name }).await;
    env.social_state(&bert, |s| s.guild.is_none()).await;
    env.reaches(
        &anna,
        To::Guild,
        ChatScope::Guild,
        &[&anna],
        &[&bert, &cleo, &dora],
    )
    .await;
    env.say(&bert, To::Guild, "still here?").await;
    let refused = rejected(ChatError::NotInGuild);
    assert_eq!(env.gateway.next(&bert).await, refused);
    assert_eq!(env.gateway.drain(&anna).await, []);
}

/// A player who sees its new party can use the channel at once.
#[sqlx::test(migrations = "../../migrations")]
async fn a_new_party_can_talk_immediately(pool: PgPool) {
    let env = Env::new(pool).await;
    let anna = env.player("Anna", "town").await;
    for i in 0..15 {
        let other = env.player(&format!("Other{i}"), "town").await;
        env.team_up(&anna, &other).await;
        env.say(&other, ChatChannel::Party, "hi").await;
        for client in [&anna, &other] {
            let event = env.gateway.next(client).await;
            assert_eq!(event, heard(ChatScope::Party, &other, "hi"), "round {i}");
        }
        env.social(&other, SocialRequest::PartyLeave).await;
        env.social_state(&other, |s| s.party.is_none()).await;
        env.say(&other, ChatChannel::Party, "bye").await;
        let refused = rejected(ChatError::NotInParty);
        assert_eq!(env.gateway.next(&other).await, refused);
        env.social_state(&anna, |s| s.party.is_none()).await;
    }
    assert_eq!(env.gateway.drain(&anna).await, []);
}

#[sqlx::test(migrations = "../../migrations")]
async fn whispers(pool: PgPool) {
    let env = Env::new(pool).await;
    let anna = env.player("Anna", "town").await;
    let bert = env.player("Bert", "meadow").await;
    let cleo = env.player("Cleo", "town").await;
    env.say(&anna, whisper("bERT"), "psst").await;
    let event = env.gateway.next(&bert).await;
    assert_eq!(event, heard(ChatScope::Whisper, &anna, "psst"));
    let to = "Bert".to_owned();
    let event = env.gateway.next(&anna).await;
    assert_eq!(event, heard(ChatScope::WhisperTo { to }, &anna, "psst"));
    for client in [&anna, &bert, &cleo] {
        assert_eq!(env.gateway.drain(client).await, []);
    }

    // Unknown, offline and ignoring look exactly the same.
    env.ignore(&bert, &anna).await;
    env.gateway.offline(&cleo).await;
    for name in ["Nobody", "Cleo", "Bert"] {
        env.say(&anna, whisper(name), "psst").await;
        let events = env.gateway.drain(&anna).await;
        assert_eq!(events, [rejected(ChatError::NoSuchPlayer)], "{name}");
    }
    assert_eq!(env.gateway.drain(&bert).await, []);
}

#[sqlx::test(migrations = "../../migrations")]
async fn ignored_players_are_not_heard_on_any_channel(pool: PgPool) {
    use ChatChannel as To;
    let env = Env::new(pool).await;
    let anna = env.player("Anna", "town").await;
    let bert = env.player("Bert", "town").await;
    env.team_up(&anna, &bert).await;
    env.guild("Owls", &anna, &[&bert]).await;
    env.ignore(&bert, &anna).await;
    let channels = [
        (To::Global, ChatScope::Global),
        (To::Map, ChatScope::Map),
        (To::Party, ChatScope::Party),
        (To::Guild, ChatScope::Guild),
    ];
    // Anna sees her own messages as always; Bert's still reach her.
    for (channel, scope) in channels {
        env.reaches(&anna, channel.clone(), scope.clone(), &[&anna], &[&bert])
            .await;
        env.reaches(&bert, channel, scope, &[&anna, &bert], &[])
            .await;
    }
    let name = "Anna".to_owned();
    env.social(&bert, SocialRequest::IgnoreRemove { name })
        .await;
    env.social_state(&bert, |s| s.ignores.is_empty()).await;
    sleep(WINDOW).await;
    env.reaches(&anna, To::Global, ChatScope::Global, &[&anna, &bert], &[])
        .await;
}

#[sqlx::test(migrations = "../../migrations")]
async fn text_rules_and_rate_limit(pool: PgPool) {
    let env = Env::new(pool).await;
    let anna = env.player("Anna", "town").await;
    let bert = env.player("Bert", "town").await;
    let global = |text: &str| SocialRequest::Chat {
        channel: ChatChannel::Global,
        text: text.into(),
    };
    let too_long = "x".repeat(MAX_CHAT_LEN + 1);
    // 201 bytes, but fewer characters.
    let too_many_bytes = "\u{e4}".repeat(100) + "x";
    let bad = [
        "",
        " ",
        " \u{3000} ",
        "a\nb",
        "a\u{0}b",
        "a\u{1b}[31mb",
        "a\u{85}b",
        &too_long,
        &too_many_bytes,
    ];
    for text in bad {
        env.gateway.request(&anna, global(text)).await;
        let event = env.gateway.next(&anna).await;
        assert_eq!(event, rejected(ChatError::InvalidText), "{text:?}");
    }
    assert_eq!(env.gateway.drain(&bert).await, []);

    // Refused texts did not count. The longest text is fine.
    let started = Instant::now();
    let longest = "x".repeat(MAX_CHAT_LEN);
    env.gateway.request(&anna, global(&longest)).await;
    for _ in 0..30 {
        env.gateway.request(&anna, global("spam")).await;
    }
    let events = env.gateway.drain(&anna).await;
    let limited = rejected(ChatError::RateLimited);
    assert_eq!(events[0], heard(ChatScope::Global, &anna, &longest));
    assert_eq!(events.iter().filter(|e| **e == limited).count(), 26);
    assert_eq!(env.gateway.drain(&bert).await.len(), 5);
    // The limit is per character and holds on every channel.
    env.say(&anna, whisper("Bert"), "psst").await;
    assert_eq!(env.gateway.next(&anna).await, limited);
    env.say(&bert, ChatChannel::Global, "calm down").await;
    env.gateway.next(&anna).await;

    // Leaving and coming back with a new session does not reset it.
    env.gateway.offline(&anna).await;
    let mut again = anna.clone();
    again.session = Uuid::new_v4();
    env.gateway.online(&again, "town").await;
    env.say(&again, ChatChannel::Global, "spam").await;
    assert_eq!(env.gateway.next(&again).await, limited);

    sleep(WINDOW.saturating_sub(started.elapsed())).await;
    env.gateway.drain(&bert).await;
    env.say(&again, ChatChannel::Global, "sorry").await;
    let event = env.gateway.next(&bert).await;
    assert_eq!(event, heard(ChatScope::Global, &anna, "sorry"));
}

#[sqlx::test(migrations = "../../migrations")]
async fn hostile_input(pool: PgPool) {
    let env = Env::new(pool).await;
    let eve = env.player("Eve", "town").await;
    let bert = env.player("Bert", "town").await;
    let session = eve.session.to_string();
    let mut seed = 0x2545_f491_4f6c_dd1du64;
    let mut random = || {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        seed
    };
    for _ in 0..3000 {
        let len = random() as usize % 40;
        let mut bytes: Vec<u8> = (0..len).map(|_| random() as u8).collect();
        // Mostly chat requests with a valid channel.
        for (byte, limit) in bytes.iter_mut().zip([2, 6]) {
            *byte %= limit;
        }
        env.gateway.raw(&session, bytes).await;
    }
    env.gateway.raw(&session, vec![0; 100_000]).await;
    env.gateway.raw("no uuid", vec![0, 0, 1, b'x']).await;
    env.say(&eve, whisper(&"x".repeat(100_000)), "x").await;
    env.say(&eve, whisper("\u{0}\u{202e}"), &"x".repeat(900))
        .await;
    // Requests that are not chat are ignored.
    env.gateway.request(&eve, SocialRequest::PartyLeave).await;
    let events = env.gateway.drain(&eve).await;
    let delivered = |e: &&SocialEvent| matches!(e, SocialEvent::Chat { .. });
    assert!(events.iter().filter(delivered).count() <= 10);
    assert!(env.gateway.drain(&bert).await.len() <= 10);

    // Unknown sessions, and sessions of another gateway, say nothing.
    let other = chat_gateway(&env.chat, "g2").await;
    let refused = rejected(ChatError::NotInWorld);
    say(&other, &bert, ChatChannel::Global, "I am Bert").await;
    assert_eq!(other.next(&bert).await, refused);
    let mut ghost = bert.clone();
    ghost.session = Uuid::new_v4();
    env.say(&ghost, ChatChannel::Global, "boo").await;
    assert_eq!(env.gateway.next(&ghost).await, refused);
    assert_eq!(env.gateway.drain(&bert).await, []);

    // Still working.
    env.say(&bert, ChatChannel::Global, "fine").await;
    let event = env.gateway.next(&eve).await;
    assert_eq!(event, heard(ChatScope::Global, &bert, "fine"));

    let url = env.chat.url();
    let wrong = "wrong-secret-0123456789";
    let link = FakeGateway::try_connect(Edge::Chat, &url, "g9", wrong).await;
    assert_eq!(link.err().unwrap().code(), Code::Unauthenticated);
    assert!(svc_common::check_health(&url).await);
}
