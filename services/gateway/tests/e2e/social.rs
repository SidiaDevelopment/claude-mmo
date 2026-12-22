//! The social stream and the links to chat and social.

use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use protocol::*;
use sqlx::PgPool;

use crate::fake_core::Behaviour;
use crate::fake_edge::{EdgeEvent, FakeEdge};
use crate::support::*;

fn chat(text: &str) -> SocialRequest {
    SocialRequest::Chat {
        channel: ChatChannel::Global,
        text: text.into(),
    }
}

fn said(text: &str) -> SocialEvent {
    SocialEvent::Chat {
        scope: ChatScope::Global,
        from: "echo".into(),
        text: text.into(),
    }
}

fn state() -> SocialEvent {
    SocialEvent::State(Box::default())
}

fn chat_error(reason: ChatError) -> SocialEvent {
    SocialEvent::ChatRejected { reason }
}

fn social_error(error: SocialError) -> SocialEvent {
    SocialEvent::RequestFailed { error }
}

async fn wait_online(env: &Env, name: &str) {
    wait_until("both services know the player", async || {
        env.chat.is_online(name) && env.social.is_online(name)
    })
    .await;
}

#[sqlx::test(migrations = "../../migrations")]
async fn every_request_goes_to_its_service(pool: PgPool) {
    let (env, _core) = Env::with_core(pool).await;
    let (mut alice, _) = env.player_in_world("Alice").await;
    alice.open_social().await;
    let name = || "Bob".to_owned();
    let guild = || "The Guild".to_owned();
    let to_chat: Vec<SocialRequest> = [
        ChatChannel::Global,
        ChatChannel::Map,
        ChatChannel::Party,
        ChatChannel::Guild,
        ChatChannel::Whisper { to: name() },
    ]
    .into_iter()
    .map(|channel| SocialRequest::Chat {
        channel,
        text: "hello".into(),
    })
    .collect();
    let to_social = vec![
        SocialRequest::Refresh,
        SocialRequest::FriendAdd { name: name() },
        SocialRequest::FriendRemove { name: name() },
        SocialRequest::IgnoreAdd { name: name() },
        SocialRequest::IgnoreRemove { name: name() },
        SocialRequest::PartyInvite { name: name() },
        SocialRequest::PartyAccept { from: name() },
        SocialRequest::PartyDecline { from: name() },
        SocialRequest::PartyLeave,
        SocialRequest::PartyKick { name: name() },
        SocialRequest::GuildCreate { name: guild() },
        SocialRequest::GuildInvite { name: name() },
        SocialRequest::GuildAccept { guild: guild() },
        SocialRequest::GuildDecline { guild: guild() },
        SocialRequest::GuildLeave,
        SocialRequest::GuildKick { name: name() },
    ];
    for request in to_chat.iter().chain(&to_social) {
        alice.social_send(request).await;
        let expected = match request {
            SocialRequest::Chat { text, .. } => said(text),
            _ => state(),
        };
        assert_eq!(alice.social_recv().await, expected);
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert_eq!(env.chat.requests(), to_chat);
    assert_eq!(env.social.requests(), to_social);
    let session = env.chat.session_of("Alice");
    assert!(env.chat.events().iter().all(|e| match e {
        EdgeEvent::Request(s, _) => *s == session,
        _ => true,
    }));
}

#[sqlx::test(migrations = "../../migrations")]
async fn events_reach_only_their_session(pool: PgPool) {
    let (env, _core) = Env::with_core(pool).await;
    let (mut alice, _) = env.player_in_world("Alice").await;
    let (mut bob, _) = env.player_in_world("Bob").await;
    wait_online(&env, "Alice").await;
    wait_online(&env, "Bob").await;
    // Sent before the client has opened its stream: kept for it.
    env.chat.send_to("Alice", &state()).await;
    alice.open_social().await;
    bob.open_social().await;
    for (from, to) in [(&env.chat, "Alice"), (&env.social, "Bob")] {
        from.send_to(to, &said(to)).await;
        // Unknown, malformed and oversized: nobody gets them, nothing breaks.
        let nobody = uuid::Uuid::new_v4().to_string();
        let payload = encode(&said("nobody")).unwrap();
        from.send_raw(to, nobody, payload.clone()).await;
        from.send_raw(to, "nonsense".into(), payload).await;
        let too_large = vec![0; MAX_SERVER_FRAME + 1];
        from.send_raw(to, from.session_of(to), too_large).await;
    }
    // Both links work in both directions afterwards.
    alice.social_send(&chat("from Alice")).await;
    bob.social_send(&SocialRequest::Refresh).await;
    assert_eq!(alice.social_recv().await, state());
    assert_eq!(alice.social_recv().await, said("Alice"));
    assert_eq!(alice.social_recv().await, said("from Alice"));
    assert_eq!(bob.social_recv().await, said("Bob"));
    assert_eq!(bob.social_recv().await, state());
    alice.check_playing(1).await;
    bob.check_playing(2).await;
}

#[sqlx::test(migrations = "../../migrations")]
async fn online_and_offline_are_announced(pool: PgPool) {
    let (env, town, meadow) = Env::with_two_maps(pool).await;
    let (mut alice, character) = env.player("Alice").await;
    alice.check_alive().await;
    let both = [&env.chat, &env.social];
    let hello = EdgeEvent::Hello("g1".into());
    wait_until("the links are up", async || {
        both.iter().all(|e| e.events() == [hello.clone()])
    })
    .await;

    // Waits until both services were told exactly this, and forgets it.
    let told = async |what: &str, expected: &[EdgeEvent]| {
        for edge in both {
            wait_until(what, async || edge.events().len() >= expected.len()).await;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
        for edge in both {
            assert_eq!(edge.events(), expected, "{what}");
            edge.clear_events();
        }
    };
    let online = |map: &str| EdgeEvent::Online {
        session: env.chat.session_of("Alice"),
        character: character.to_string(),
        name: "Alice".into(),
        map: map.into(),
    };
    both.iter().for_each(|e| e.clear_events());

    alice.enter(character).await;
    wait_online(&env, "Alice").await;
    let session = env.chat.session_of("Alice");
    let offline = EdgeEvent::Offline(session.clone());
    told("entered", &[online("town")]).await;

    town.transfer(character, "meadow", (0.0, 8.0)).await;
    alice.expect_entered(character).await;
    told("changed map", &[online("meadow")]).await;

    alice.send(&ClientMsg::LeaveWorld).await;
    alice.recv().await;
    told("left", std::slice::from_ref(&offline)).await;

    // Entering that fails is never announced.
    meadow.set_attach(Behaviour::Hang);
    assert_eq!(alice.request_enter(character).await, unavailable());
    meadow.set_attach(Behaviour::Normal);
    told("failed to enter", &[]).await;

    alice.enter(character).await;
    wait_online(&env, "Alice").await;
    told("entered again", &[online("meadow")]).await;
    town.set_admit(Behaviour::Refuse);
    meadow.transfer(character, "town", (0.0, 0.0)).await;
    alice.recv().await;
    told("transfer failed", std::slice::from_ref(&offline)).await;
    town.set_admit(Behaviour::Normal);

    alice.enter(character).await;
    wait_online(&env, "Alice").await;
    told("entered once more", &[online("meadow")]).await;
    let mut second = env.log_in("Alice").await;
    alice
        .expect_farewell(kicked(KickReason::LoggedInElsewhere))
        .await;
    told("kicked", &[offline]).await;

    second.enter(character).await;
    wait_online(&env, "Alice").await;
    let second_session = env.chat.session_of("Alice");
    assert_ne!(second_session, session);
    told("the second login entered", &[online("meadow")]).await;
    drop(second);
    told("disconnected", &[EdgeEvent::Offline(second_session)]).await;
}

#[sqlx::test(migrations = "../../migrations")]
async fn everyone_is_announced_again_after_a_reconnect(pool: PgPool) {
    let (mut env, town, _meadow) = Env::with_two_maps(pool).await;
    let (mut alice, hers) = env.player_in_world("Alice").await;
    let (_bob, _) = env.player_in_world("Bob").await;
    let (mut carol, _) = env.player_in_world("Carol").await;
    let (_selecting, _) = env.player("Dave").await;
    alice.open_social().await;
    wait_online(&env, "Carol").await;
    env.chat.kill();
    // Changes while the link is down.
    town.transfer(hers, "meadow", (0.0, 8.0)).await;
    alice.expect_entered(hers).await;
    carol.send(&ClientMsg::LeaveWorld).await;
    carol.recv().await;
    let (_eve, _) = env.player_in_world("Eve").await;
    alice.check_playing(1).await;

    env.chat.restart().await;
    wait_until("announced again", async || env.chat.announced().len() >= 3).await;
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert_eq!(env.chat.events()[0], EdgeEvent::Hello("g1".into()));
    let mut announced = env.chat.announced();
    announced.sort();
    let expected = [("Alice", "meadow"), ("Bob", "town"), ("Eve", "town")];
    assert_eq!(announced, expected.map(|(n, m)| (n.into(), m.into())));
    assert_eq!(env.chat.events().len(), 4, "nothing else");
    alice.social_send(&chat("back")).await;
    assert_eq!(alice.social_recv().await, said("back"));

    // The other service kept its link and saw every change once.
    let hellos = |edge: &FakeEdge| {
        let hello = |e: &&EdgeEvent| matches!(e, EdgeEvent::Hello(_));
        edge.events().iter().filter(hello).count()
    };
    assert_eq!(hellos(&env.social), 1);
    wait_until("Eve is announced", async || env.social.is_online("Eve")).await;
    assert_eq!(env.social.announced().len(), 5);
}

#[sqlx::test(migrations = "../../migrations")]
async fn requests_that_cannot_be_served_are_answered_at_once(pool: PgPool) {
    let (mut env, _core) = Env::with_core(pool).await;
    let (mut alice, character) = env.player("Alice").await;
    alice.open_social().await;
    let ask = async |client: &mut TestClient, request: &SocialRequest| {
        let started = Instant::now();
        client.social_send(request).await;
        let answer = client.social_recv().await;
        // No time limit was involved; the shortest one is 5 s.
        assert!(started.elapsed() < Duration::from_secs(3));
        answer
    };
    let refresh = SocialRequest::Refresh;
    let not_in_world = [
        chat_error(ChatError::NotInWorld),
        social_error(SocialError::NotInWorld),
    ];
    assert_eq!(ask(&mut alice, &chat("x")).await, not_in_world[0]);
    assert_eq!(ask(&mut alice, &refresh).await, not_in_world[1]);

    alice.enter(character).await;
    assert_eq!(ask(&mut alice, &chat("x")).await, said("x"));
    env.chat.kill();
    // The gateway may need a moment to notice; requests it still sends into
    // the broken link are lost. Then it answers by itself.
    let noticed = async |client: &mut TestClient, request: &SocialRequest| {
        for _ in 0..12 {
            client.social_send(request).await;
            let answer = client.social_recv();
            if let Ok(answer) = tokio::time::timeout(Duration::from_secs(5), answer).await {
                return answer;
            }
        }
        panic!("never answered")
    };
    let answer = noticed(&mut alice, &chat("x")).await;
    assert_eq!(answer, chat_error(ChatError::Unavailable));
    for _ in 0..5 {
        let answer = ask(&mut alice, &chat("x")).await;
        assert_eq!(answer, chat_error(ChatError::Unavailable));
        assert_eq!(ask(&mut alice, &refresh).await, state());
        alice.check_playing(1).await;
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
    env.social.kill();
    let answer = noticed(&mut alice, &refresh).await;
    assert_eq!(answer, social_error(SocialError::Unavailable));

    // Something accepts connections there but never answers.
    let port = env.chat.addr.port();
    let mute = tokio::net::TcpListener::bind(("127.0.0.1", port)).await;
    let mute = mute.unwrap();
    let hold = tokio::spawn(async move {
        let mut open = Vec::new();
        while let Ok((stream, _)) = mute.accept().await {
            open.push(stream);
        }
    });
    tokio::time::sleep(Duration::from_secs(2)).await;
    let answer = ask(&mut alice, &chat("x")).await;
    assert_eq!(answer, chat_error(ChatError::Unavailable));
    alice.check_playing(2).await;
    hold.abort();
    let _ = hold.await;

    env.chat.restart().await;
    env.social.restart().await;
    for edge in [&env.chat, &env.social] {
        wait_until("announced again", async || edge.is_online("Alice")).await;
    }
    assert_eq!(ask(&mut alice, &chat("y")).await, said("y"));
    assert_eq!(ask(&mut alice, &refresh).await, state());
    alice.send(&ClientMsg::LeaveWorld).await;
    alice.recv().await;
    assert_eq!(ask(&mut alice, &chat("x")).await, not_in_world[0]);
    assert_eq!(ask(&mut alice, &refresh).await, not_in_world[1]);
}

/// Round trip to the core and movement echo.
async fn round_trip(client: &mut TestClient, seq: u32) -> Duration {
    let started = Instant::now();
    client.check_playing(seq).await;
    // A datagram may be lost on a busy machine; the time goes on.
    let echo = async || {
        client.send_move(seq);
        while client.recv_move().await.0.tick != seq {}
    };
    while tokio::time::timeout(Duration::from_millis(100), echo())
        .await
        .is_err()
    {}
    started.elapsed()
}

/// Players on a gateway in trouble, and one on a gateway without any. Both
/// share the core and the machine, so whatever slows down the second one is
/// not the trouble.
struct Comparison {
    troubled: Vec<TestClient>,
    control: TestClient,
    seq: u32,
}

impl Comparison {
    /// 20 rounds per second for two seconds. Returns (median, worst) of the
    /// troubled players and of the control.
    async fn measure(&mut self) -> [(Duration, Duration); 2] {
        let (mut troubled, mut control) = (Vec::new(), Vec::new());
        for _ in 0..40 {
            self.seq += 1;
            for client in &mut self.troubled {
                troubled.push(round_trip(client, self.seq).await);
            }
            control.push(round_trip(&mut self.control, self.seq).await);
            tokio::time::sleep(Duration::from_millis(45)).await;
        }
        [troubled, control].map(|mut times| {
            times.sort();
            (times[times.len() / 2], times[times.len() - 1])
        })
    }

    /// The machine may stall one side and not the other, so a comparison may
    /// be repeated. A real delay would be there every time.
    async fn assert_undisturbed(&mut self, what: &str) {
        for _ in 0..5 {
            let [(median, worst), (control_median, control_worst)] = self.measure().await;
            println!(
                "{what}: median {median:?}, worst {worst:?}; \
                 control: median {control_median:?}, worst {control_worst:?}"
            );
            if median < control_median + Duration::from_millis(50)
                && worst < control_worst + Duration::from_millis(500)
            {
                return;
            }
        }
        panic!("{what}: gameplay is delayed");
    }
}

/// The rule of this phase: whatever chat and social do, combat goes on.
#[sqlx::test(migrations = "../../migrations")]
async fn trouble_with_chat_and_social_does_not_delay_gameplay(pool: PgPool) {
    let (env, _core) = Env::with_core(pool).await;
    let (mut alice, _) = env.player_in_world("Alice").await;
    let (witness, _) = env.player_in_world("Witness").await;
    alice.open_social().await;
    // The gateway learns about the stream with its first frame.
    alice.social_send(&SocialRequest::Refresh).await;
    assert_eq!(alice.social_recv().await, state());

    // Its chat and social links lead nowhere.
    let nowhere = || "http://127.0.0.1:1".to_owned();
    let urls = [env.world.url(), nowhere(), nowhere()];
    let calm = GatewayProcess::start("g2", env.login_grpc, urls).await;
    let (selecting, character) = env.player("Control").await;
    drop(selecting);
    let ticket = env.ticket("Control").await;
    let mut control = TestClient::connect(calm.addr).await;
    control.hello(ticket).await;
    assert_eq!(control.recv().await, ServerMsg::HelloOk);
    control.enter(character).await;
    let mut players = Comparison {
        troubled: vec![alice, witness],
        control,
        seq: 0,
    };
    players.assert_undisturbed("normal").await;

    // Neither service reads or answers, while everybody talks.
    let mut talkers = Vec::new();
    for i in 0..8 {
        let (mut talker, _) = env.player_in_world(&format!("Talker{i}")).await;
        talker.open_social().await;
        talkers.push(tokio::spawn(async move {
            let text = "x".repeat(MAX_CHAT_LEN);
            loop {
                talker.social_send(&chat(&text)).await;
                talker.social_send(&SocialRequest::Refresh).await;
                tokio::time::sleep(Duration::from_millis(220)).await;
            }
        }));
    }
    for edge in [&env.chat, &env.social] {
        edge.set_reading(false);
    }
    players.assert_undisturbed("stalled").await;
    for edge in [&env.chat, &env.social] {
        edge.set_reading(true);
    }
    talkers.iter().for_each(|t| t.abort());

    // The services flood Alice, who does not read her social stream.
    let session = env.chat.session_of("Alice");
    let sent = AtomicU64::new(0);
    let flood = async {
        let event = encode(&said(&"y".repeat(8000))).unwrap();
        loop {
            tokio::join!(
                env.chat.send_raw("Alice", session.clone(), event.clone()),
                env.social.send_raw("Alice", session.clone(), event.clone()),
            );
            if sent.fetch_add(2, Ordering::Relaxed).is_multiple_of(1000) {
                tokio::time::sleep(Duration::from_millis(1)).await;
            }
        }
    };
    let measurement = async {
        loop {
            players.assert_undisturbed("flooded, not reading").await;
            if sent.load(Ordering::Relaxed) > 5000 {
                return;
            }
        }
    };
    tokio::select! {
        () = measurement => {}
        () = flood => unreachable!(),
    }
    println!("{} events of 8 kB", sent.load(Ordering::Relaxed));

    // When she reads again, the newest events are there: the last one of at
    // least one of the services, which send independently of each other.
    let last = [said("last of chat"), said("last of social")];
    env.chat.send_to("Alice", &last[0]).await;
    env.social.send_to("Alice", &last[1]).await;
    let alice = &mut players.troubled[0];
    while !last.contains(&alice.social_recv().await) {}
    players.troubled[1].check_playing(1000).await;
}

#[sqlx::test(migrations = "../../migrations")]
async fn social_rate_limit(pool: PgPool) {
    let (env, _core) = Env::with_core(pool).await;
    let (mut witness, _) = env.player_in_world("Witness").await;
    let (mut alice, _) = env.player_in_world("Alice").await;
    alice.open_social().await;
    // The normal rate is never limited.
    for i in 0..30 {
        alice.social_send(&chat(&i.to_string())).await;
        assert_eq!(alice.social_recv().await, said(&i.to_string()));
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    // A burst above it is trimmed, silently.
    env.chat.clear_events();
    tokio::time::sleep(Duration::from_millis(2100)).await;
    let started = Instant::now();
    for _ in 0..40 {
        alice.social_send(&chat("burst")).await;
    }
    // Room for one more, which tells that the burst has been dealt with.
    tokio::time::sleep(Duration::from_millis(300)).await;
    alice.social_send(&chat("end")).await;
    while alice.social_recv().await != said("end") {}
    let allowed = 21 + (started.elapsed().as_secs_f64() * 10.0) as usize;
    let accepted = env.chat.requests().len() - 1;
    println!("{accepted} of 40 accepted, {allowed} allowed");
    assert!((20..=allowed).contains(&accepted), "{accepted}");
    // More is a kick.
    let flood = async { while alice.try_social_send(&chat("flood")).await.is_ok() {} };
    tokio::time::timeout(PATIENCE, flood)
        .await
        .expect("the flood is ended");
    alice.expect_farewell(kicked(KickReason::RateLimited)).await;
    witness.check_playing(1).await;
    wait_until("offline", async || !env.chat.is_online("Alice")).await;
}

#[sqlx::test(migrations = "../../migrations")]
async fn garbage_on_the_social_stream(pool: PgPool) {
    let (env, _core) = Env::with_core(pool).await;
    let (mut witness, _) = env.player_in_world("Witness").await;
    env.register("Mallory").await;
    let frame = |body: &[u8]| {
        let mut out = (body.len() as u32).to_le_bytes().to_vec();
        out.extend_from_slice(body);
        out
    };
    let mut trailing = encode(&SocialRequest::Refresh).unwrap();
    trailing.push(0);
    let mut bad = vec![
        ("empty", frame(&[])),
        ("unknown variant", frame(&[99])),
        ("trailing bytes", frame(&trailing)),
        ("absurd length", frame(&[2, 0xff, 0xff, 0xff, 0xff, 0x0f])),
        ("invalid UTF-8", frame(&[2, 2, 0xff, 0xfe])),
        (
            "just oversized",
            (MAX_SOCIAL_FRAME as u32 + 1).to_le_bytes().to_vec(),
        ),
        ("hugely oversized", u32::MAX.to_le_bytes().to_vec()),
        ("oversized with body", frame(&[0; 9000])),
    ];
    while bad.len() < 20 {
        let mut body = vec![0; 1 + bad.len() * 11];
        getrandom::fill(&mut body).unwrap();
        if decode::<SocialRequest>(&body).is_err() {
            bad.push(("random", frame(&body)));
        }
    }
    for (what, bytes) in &bad {
        let mut mallory = env.log_in("Mallory").await;
        mallory.open_social().await;
        let _ = mallory.social().tx.write_all(bytes).await;
        mallory
            .expect_farewell(kicked(KickReason::ProtocolViolation))
            .await;
        witness.check_playing(1).await;
        println!("{what}: kicked");
    }
    // Cut off by the end of the stream.
    let mut mallory = env.log_in("Mallory").await;
    mallory.open_social().await;
    let social = mallory.social();
    social.tx.write_all(&[9, 0, 0, 0, 1]).await.unwrap();
    social.tx.finish().unwrap();
    mallory
        .expect_farewell(kicked(KickReason::ProtocolViolation))
        .await;

    // The largest frame is fine for the gateway; its content is up to chat.
    let (mut alice, _) = env.player_in_world("Alice").await;
    alice.open_social().await;
    let text = "z".repeat(MAX_SOCIAL_FRAME - 4);
    assert_eq!(encode(&chat(&text)).unwrap().len(), MAX_SOCIAL_FRAME);
    alice.social_send(&chat(&text)).await;
    assert_eq!(alice.social_recv().await, said(&text));
}

#[sqlx::test(migrations = "../../migrations")]
async fn closing_and_opening_social_streams(pool: PgPool) {
    let (env, _core) = Env::with_core(pool).await;
    let (mut witness, _) = env.player_in_world("Witness").await;
    let (mut alice, _) = env.player_in_world("Alice").await;
    // One that ends does not end the game, and there can be a new one.
    for i in 0..4 {
        alice.open_social().await;
        alice.social_send(&chat("hi")).await;
        assert_eq!(alice.social_recv().await, said("hi"));
        let more = tokio::time::timeout(Duration::from_millis(200), alice.conn.open_bi()).await;
        assert!(more.is_err(), "never two at a time");
        if i % 2 == 0 {
            alice.social().tx.finish().unwrap();
        } else {
            alice.social().tx.reset(7u32.into()).unwrap();
        }
        alice.check_playing(i).await;
    }

    // Opening them over and over again is a flood.
    let conn = alice.conn.clone();
    let opener = tokio::spawn(async move {
        while let Ok((mut tx, _rx)) = conn.open_bi().await {
            let _ = tx.write_all(&[0]).await;
            let _ = tx.reset(0u32.into());
        }
    });
    witness.check_playing(1).await;
    alice.expect_farewell(kicked(KickReason::RateLimited)).await;
    tokio::time::timeout(PATIENCE, opener)
        .await
        .expect("the flood ends")
        .unwrap();
    witness.check_playing(2).await;
}

#[sqlx::test(migrations = "../../migrations")]
async fn shutdown_announces_everyone_offline(pool: PgPool) {
    let (mut env, _core) = Env::with_core(pool).await;
    let (_alice, _) = env.player_in_world("Alice").await;
    let (_bob, _) = env.player_in_world("Bob").await;
    wait_online(&env, "Bob").await;
    env.gateway.request_stop();
    env.gateway.wait_stopped().await;
    for edge in [&env.chat, &env.social] {
        wait_until("both are offline", async || {
            !edge.is_online("Alice") && !edge.is_online("Bob")
        })
        .await;
    }
}
