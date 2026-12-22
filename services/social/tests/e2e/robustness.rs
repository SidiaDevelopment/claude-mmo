//! Directory streams, restarts, broken links, hostile input, the secret.

use std::collections::HashMap;
use std::time::{Duration, Instant};

use crate::support::*;
use edge_link::fake_gateway::{Edge, FakeGateway, QUIET};
use protocol::{SocialError, SocialEvent, SocialNotice, SocialRequest, MAX_SOCIAL_FRAME};
use rpc::social::social_directory_client::SocialDirectoryClient;
use rpc::social::{
    party_update::Update, GetChatContextRequest, PartyUpdate, WatchChatContextsRequest,
    WatchPartiesRequest,
};
use sqlx::PgPool;
use tonic::{Code, Streaming};
use uuid::Uuid;

/// A core's picture of the parties, kept like the contract says.
struct Watcher {
    stream: Streaming<PartyUpdate>,
    parties: HashMap<String, String>,
    snapshots: usize,
}

impl Watcher {
    async fn new(env: &Env) -> Self {
        let request = WatchPartiesRequest {
            core_id: "core-1".into(),
        };
        let reply = within(async {
            loop {
                match env.directory().watch_parties(request.clone()).await {
                    Ok(reply) => return reply,
                    Err(_) => tokio::time::sleep(Duration::from_millis(50)).await,
                }
            }
        })
        .await;
        let mut watcher = Self {
            stream: reply.into_inner(),
            parties: HashMap::new(),
            snapshots: 0,
        };
        watcher.next().await;
        assert_eq!(watcher.snapshots, 1, "the snapshot comes first");
        watcher
    }

    async fn next(&mut self) {
        let update = within(self.stream.message()).await.unwrap().unwrap();
        match update.update.unwrap() {
            Update::Snapshot(snapshot) => {
                self.snapshots += 1;
                let members = snapshot.members.into_iter();
                self.parties = members.map(|m| (m.character_id, m.party_id)).collect();
            }
            Update::Membership(m) if m.party_id.is_empty() => {
                self.parties.remove(&m.character_id);
            }
            Update::Membership(m) => {
                self.parties.insert(m.character_id, m.party_id);
            }
        }
    }

    async fn until(&mut self, expected: &HashMap<String, String>) {
        while self.parties != *expected {
            self.next().await;
        }
    }
}

async fn stored_parties(pool: &PgPool) -> HashMap<String, String> {
    sqlx::query_as("SELECT character_id::text, party_id::text FROM party_members")
        .fetch_all(pool)
        .await
        .unwrap()
        .into_iter()
        .collect()
}

#[sqlx::test(migrations = "../../migrations")]
async fn cores_follow_parties(pool: PgPool) {
    let mut env = Env::new(pool).await;
    let mut p = Vec::new();
    for i in 0..4 {
        p.push(env.player(&format!("P{i}x")).await);
    }
    let mut early = Watcher::new(&env).await;
    assert!(early.parties.is_empty());
    env.team_up(&p[0], &p[1]).await;
    early.until(&stored_parties(&env.pool).await).await;
    assert_eq!(early.parties.len(), 2);
    env.team_up(&p[0], &p[2]).await;
    early.until(&stored_parties(&env.pool).await).await;
    assert_eq!(early.parties.len(), 3);

    // One that starts later sees the same, and both follow a kick and the
    // end of the party.
    let mut late = Watcher::new(&env).await;
    assert_eq!(late.parties, early.parties);
    env.ask(&p[0], party_kick(&p[1])).await;
    env.state(&p[1], |s| s.party.is_none()).await;
    for watcher in [&mut early, &mut late] {
        watcher.until(&stored_parties(&env.pool).await).await;
        assert_eq!(watcher.parties.len(), 2);
    }
    env.ask(&p[2], SocialRequest::PartyLeave).await;
    for watcher in [&mut early, &mut late] {
        watcher.until(&HashMap::new()).await;
        assert_eq!(watcher.snapshots, 1);
    }

    // After a restart the stream breaks; the new snapshot is complete.
    env.team_up(&p[3], &p[0]).await;
    env.kill();
    while let Ok(Some(_)) = within(late.stream.message()).await {}
    env.restart().await;
    let again = Watcher::new(&env).await;
    assert_eq!(again.parties, stored_parties(&env.pool).await);
    assert_eq!(again.parties.len(), 2);
}

#[sqlx::test(migrations = "../../migrations")]
async fn chat_contexts(pool: PgPool) {
    let env = Env::new(pool).await;
    let (a, b) = (env.player("Anna").await, env.player("Bert").await);
    let get = |id: &str| {
        let request = GetChatContextRequest {
            character_id: id.into(),
        };
        let mut directory = env.directory();
        async move { directory.get_chat_context(request).await }
    };
    let status = get(&Uuid::new_v4().to_string()).await.unwrap_err();
    assert_eq!(status.code(), Code::NotFound);
    let status = get("nonsense").await.unwrap_err();
    assert_eq!(status.code(), Code::InvalidArgument);
    let context = env.context(&a).await;
    assert_eq!(context.character_id, a.character.to_string());
    assert!(context.party_id.is_empty() && context.guild_id.is_empty());

    let watch = env
        .directory()
        .watch_chat_contexts(WatchChatContextsRequest {})
        .await;
    let mut changes = watch.unwrap().into_inner();
    let ids = [&a, &b].map(|c| c.character.to_string());
    let mut next = async |mut expected: Vec<String>| {
        while !expected.is_empty() {
            let change = within(changes.message()).await.unwrap().unwrap();
            let at = expected.iter().position(|id| *id == change.character_id);
            expected.remove(at.expect("an expected character"));
        }
    };
    env.team_up(&a, &b).await;
    next(ids.to_vec()).await;
    let (ca, cb) = (env.context(&a).await, env.context(&b).await);
    assert!(!ca.party_id.is_empty() && ca.party_id == cb.party_id);
    env.found_guild(&a, "Owls").await;
    next(vec![ids[0].clone()]).await;
    env.recruit(&a, &b, "Owls").await;
    next(vec![ids[1].clone()]).await;
    let (ca, cb) = (env.context(&a).await, env.context(&b).await);
    assert!(!ca.guild_id.is_empty() && ca.guild_id == cb.guild_id);
    env.ask(&b, ignore_add("Anna")).await;
    next(vec![ids[1].clone()]).await;
    assert_eq!(
        env.context(&b).await.ignored_character_ids,
        [ids[0].clone()]
    );
    env.ask(&b, ignore_remove("Anna")).await;
    next(vec![ids[1].clone()]).await;
    env.ask(&a, guild_kick(&b)).await;
    next(vec![ids[1].clone()]).await;
    env.ask(&b, SocialRequest::PartyLeave).await;
    next(ids.to_vec()).await;
    let context = env.context(&b).await;
    assert!(context.party_id.is_empty() && context.guild_id.is_empty());
}

#[sqlx::test(migrations = "../../migrations")]
async fn restart_keeps_everything_but_presence(pool: PgPool) {
    let mut env = Env::new(pool).await;
    let (a, b, c) = (
        env.player("Anna").await,
        env.player("Bert").await,
        env.player("Cleo").await,
    );
    env.team_up(&a, &b).await;
    env.found_guild(&b, "Owls").await;
    env.recruit(&b, &c, "Owls").await;
    env.ask(&a, friend_add("Cleo")).await;
    env.ask(&a, ignore_add("Bert")).await;
    env.state(&a, |s| !s.ignores.is_empty()).await;

    env.restart().await;
    // Before the gateway has announced it, nobody is in the world.
    env.refused(&a, SocialRequest::Refresh, SocialError::NotInWorld)
        .await;
    let state = env.enter(&a, "town").await;
    assert_eq!(state.friends, [off("Cleo")]);
    assert_eq!(state.ignores, ["Bert"]);
    let party = state.party.unwrap();
    assert_eq!(party.leader, "Anna");
    assert_eq!(party.members, [on("Anna", "town"), off("Bert")]);
    env.enter(&b, "town").await;
    let state = env.enter(&c, "meadow").await;
    let guild = state.guild.unwrap();
    assert_eq!(
        (guild.name.as_str(), guild.leader.as_str()),
        ("Owls", "Bert")
    );
    assert_eq!(guild.members, [on("Bert", "town"), on("Cleo", "meadow")]);
    let complete = |s: &protocol::SocialState| {
        s.friends == [on("Cleo", "meadow")]
            && s.party
                .as_ref()
                .is_some_and(|p| p.members[1] == on("Bert", "town"))
    };
    env.state(&a, complete).await;
    // And everything works as before.
    env.ask(&a, SocialRequest::PartyLeave).await;
    env.state(&a, |s| s.party.is_none()).await;
}

#[sqlx::test(migrations = "../../migrations")]
async fn a_broken_gateway_link(pool: PgPool) {
    let mut env = Env::new(pool).await;
    let watcher_gateway = connect(&env.config, "g2").await;
    let (stays, goes) = (env.player("Stays").await, env.player("Goes").await);
    let friend = env.character("Friend").await;
    watcher_gateway.online(&friend, "town").await;
    for name in ["Stays", "Goes"] {
        watcher_gateway.request(&friend, friend_add(name)).await;
    }
    watcher_gateway
        .next_where(
            &friend,
            |e| matches!(e, SocialEvent::State(s) if s.friends.len() == 2),
        )
        .await;

    // Reconnects with one session less.
    drop(std::mem::replace(
        &mut env.gateway,
        connect(&env.config, "g1").await,
    ));
    let back = Instant::now();
    env.enter(&stays, "town").await;
    env.refused(&goes, SocialRequest::Refresh, SocialError::NotInWorld)
        .await;
    let offline =
        |name: &str| SocialEvent::Notice(SocialNotice::FriendOffline { name: name.into() });
    let wanted = offline("Goes");
    watcher_gateway.next_where(&friend, |e| *e == wanted).await;
    assert!(back.elapsed() >= GRACE - Duration::from_millis(100));
    tokio::time::sleep(GRACE).await;
    let events = watcher_gateway.drain(&friend).await;
    assert!(
        matches!(&events[..], [SocialEvent::State(s)]
            if s.friends == [off("Goes"), on("Stays", "town")]),
        "nothing about Stays: {events:?}"
    );

    // Never comes back.
    drop(env.gateway);
    let wanted = offline("Stays");
    watcher_gateway.next_where(&friend, |e| *e == wanted).await;
    env.gateway = watcher_gateway;
}

#[sqlx::test(migrations = "../../migrations")]
async fn hostile_input(pool: PgPool) {
    let env = Env::new(pool).await;
    let (eve, bob) = (env.player("Eve").await, env.player("Bob").await);
    let session = eve.session.to_string();

    // Random bytes, from a fixed sequence.
    let mut seed = 0x9e37_79b9_7f4a_7c15u64;
    let mut random = || {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        seed
    };
    for _ in 0..3000 {
        let len = random() as usize % 40;
        // The first byte is mostly a valid request number.
        let mut bytes: Vec<u8> = (0..len).map(|_| random() as u8).collect();
        if let Some(first) = bytes.first_mut() {
            *first %= 20;
        }
        env.gateway.raw(&session, bytes).await;
    }
    env.gateway.raw(&session, vec![0xff; 100_000]).await;
    env.gateway.raw(&"x".repeat(100_000), vec![1]).await;
    env.gateway.raw("", vec![1]).await;

    // Valid requests with hostile strings.
    let names = [
        "x".repeat(MAX_SOCIAL_FRAME - 10),
        "x".repeat(100_000),
        "\0".into(),
        "'; DROP TABLE friends; --".into(),
        "\u{202e}\u{0}\n".into(),
        "%".into(),
        String::new(),
    ];
    for name in names {
        for request in [
            friend_add(&name),
            friend_remove(&name),
            ignore_add(&name),
            ignore_remove(&name),
            SocialRequest::PartyInvite { name: name.clone() },
            SocialRequest::PartyAccept { from: name.clone() },
            SocialRequest::PartyDecline { from: name.clone() },
            SocialRequest::PartyKick { name: name.clone() },
            SocialRequest::GuildCreate { name: name.clone() },
            SocialRequest::GuildInvite { name: name.clone() },
            SocialRequest::GuildAccept {
                guild: name.clone(),
            },
            SocialRequest::GuildDecline {
                guild: name.clone(),
            },
            SocialRequest::GuildKick { name: name.clone() },
            SocialRequest::Chat {
                channel: protocol::ChatChannel::Whisper { to: name.clone() },
                text: name.clone(),
            },
        ] {
            env.ask(&eve, request).await;
        }
    }
    env.gateway.drain(&eve).await;
    let groups = "SELECT (SELECT count(*) FROM parties) + (SELECT count(*) FROM guilds)
                       + (SELECT count(*) FROM friends) + (SELECT count(*) FROM ignores)";
    assert_eq!(env.count(groups).await, 0);

    // A session that is unknown, and one that names another gateway's.
    let other = connect(&env.config, "g2").await;
    other
        .request(
            &bob,
            SocialRequest::GuildCreate {
                name: "Stolen".into(),
            },
        )
        .await;
    let refused = SocialEvent::RequestFailed {
        error: SocialError::NotInWorld,
    };
    assert_eq!(other.next(&bob).await, refused);
    assert_eq!(env.count("SELECT count(*) FROM guilds").await, 0);

    // A flood is refused beyond the queue and does not disturb others.
    for _ in 0..3000 {
        env.ask(&eve, SocialRequest::Refresh).await;
    }
    let started = Instant::now();
    env.ask(&bob, SocialRequest::Refresh).await;
    env.state(&bob, |_| true).await;
    assert!(started.elapsed() < Duration::from_secs(3));
    let events = env.gateway.drain(&eve).await;
    let unavailable = SocialEvent::RequestFailed {
        error: SocialError::Unavailable,
    };
    assert!(events.contains(&unavailable));
    assert_eq!(env.gateway.drain(&bob).await, [], "Bob notices nothing");
    env.ask(&eve, SocialRequest::Refresh).await;
    env.state(&eve, |_| true).await;
}

#[sqlx::test(migrations = "../../migrations")]
async fn the_database_goes_away_and_comes_back(pool: PgPool) {
    let env = Env::new(pool).await;
    let (a, b) = (env.player("Anna").await, env.player("Bert").await);
    // As far as the service can tell, the tables are gone.
    let sql = |up: bool| {
        if up {
            "ALTER SCHEMA hidden RENAME TO public"
        } else {
            "ALTER SCHEMA public RENAME TO hidden"
        }
    };
    sqlx::query(sql(false)).execute(&env.pool).await.unwrap();
    env.refused(&a, friend_add("Bert"), SocialError::Unavailable)
        .await;
    env.refused(&a, SocialRequest::Refresh, SocialError::Unavailable)
        .await;
    env.gateway.online(&b, "meadow").await;
    tokio::time::sleep(QUIET).await;
    sqlx::query(sql(true)).execute(&env.pool).await.unwrap();
    // The states that could not be sent arrive by themselves.
    env.state(&b, |_| true).await;
    env.ask(&a, friend_add("Bert")).await;
    env.state(&a, |s| s.friends == [on("Bert", "meadow")]).await;
}

#[sqlx::test(migrations = "../../migrations")]
async fn every_call_needs_the_secret(pool: PgPool) {
    let env = Env::new(pool).await;
    let wrong = "wrong-secret-0123456789";
    let link = FakeGateway::try_connect(Edge::Social, &env.url(), "g9", wrong).await;
    assert_eq!(link.err().unwrap().code(), Code::Unauthenticated);

    let channel = svc_common::lazy_channel(&env.url()).unwrap();
    let mut none = SocialDirectoryClient::new(channel.clone());
    let secret = svc_common::AttachSecret::new(wrong).unwrap();
    let mut bad = SocialDirectoryClient::with_interceptor(channel, secret);
    let context = GetChatContextRequest::default();
    let codes = [
        none.watch_parties(WatchPartiesRequest::default())
            .await
            .err(),
        bad.watch_parties(WatchPartiesRequest::default())
            .await
            .err(),
        none.get_chat_context(context.clone()).await.err(),
        bad.get_chat_context(context).await.err(),
        none.watch_chat_contexts(WatchChatContextsRequest {})
            .await
            .err(),
        bad.watch_chat_contexts(WatchChatContextsRequest {})
            .await
            .err(),
    ]
    .map(|status| status.unwrap().code());
    assert_eq!(codes, [Code::Unauthenticated; 6]);
    assert!(svc_common::check_health(&env.url()).await, "health is open");
}

#[sqlx::test(migrations = "../../migrations")]
async fn stops_when_asked_with_streams_open(pool: PgPool) {
    let config = test_config();
    let social = social_service::Social::bind(config, pool.clone())
        .await
        .unwrap();
    let url = format!("http://{}", social.grpc_addr().unwrap());
    let (stop, stopped) = tokio::sync::oneshot::channel::<()>();
    let service = tokio::spawn(social.run(async { stopped.await.unwrap() }));
    let gateway = FakeGateway::connect(Edge::Social, &url, "g1", SECRET).await;
    let anna = create_character(&pool, "Anna").await;
    gateway.online(&anna, "town").await;
    gateway.next(&anna).await;
    let mut directory = SocialDirectoryClient::with_interceptor(
        svc_common::lazy_channel(&url).unwrap(),
        svc_common::AttachSecret::new(SECRET).unwrap(),
    );
    let parties = directory.watch_parties(WatchPartiesRequest::default());
    let _parties = parties.await.unwrap();
    let contexts = directory.watch_chat_contexts(WatchChatContextsRequest {});
    let _contexts = contexts.await.unwrap();
    stop.send(()).unwrap();
    let result = tokio::time::timeout(Duration::from_secs(4), service).await;
    result.expect("stops in time").unwrap().unwrap();
}
