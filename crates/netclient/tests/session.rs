mod support;

use std::future::Future;
use std::time::Duration;

use netclient::{connect, CloseReason, ConnectError, Event, SendError, Session, TrustedCa};
use protocol::*;
use support::{certs_dir, FakeGateway, FakePeer, ServerCert};
use tokio::sync::mpsc;
use tokio::time::timeout;

const LIMIT: Duration = Duration::from_secs(5);

fn dev_ca() -> TrustedCa {
    TrustedCa::from_file(certs_dir().join("ca.pem")).unwrap()
}

async fn try_connect(gateway: &FakeGateway) -> Result<Session, ConnectError> {
    connect(&dev_ca(), &gateway.address(), "the-ticket", LIMIT).await
}

/// A session with a gateway that accepts Hello and then runs `behaviour`.
async fn session_with<F>(
    behaviour: impl Fn(FakePeer) -> F + Send + Sync + Copy + 'static,
) -> (FakeGateway, Session)
where
    F: Future<Output = ()> + Send + 'static,
{
    let gateway = FakeGateway::start(ServerCert::dev(), move |mut peer| async move {
        assert_eq!(peer.accept_hello().await, "the-ticket");
        behaviour(peer).await;
    })
    .await;
    let session = try_connect(&gateway).await.unwrap();
    (gateway, session)
}

async fn next(session: &mut Session) -> Event {
    timeout(LIMIT, session.next_event())
        .await
        .expect("no event in time")
        .expect("already closed")
}

/// Drains the session and returns the messages before the close, and why.
async fn until_closed(session: &mut Session) -> (Vec<Event>, CloseReason) {
    let mut events = Vec::new();
    loop {
        match next(session).await {
            Event::Closed(reason) => {
                assert_eq!(
                    session.next_event().await,
                    None,
                    "Closed must be the last event"
                );
                assert_eq!(session.close_reason(), Some(reason.clone()));
                return (events, reason);
            }
            other => events.push(other),
        }
    }
}

fn update(tick: u32) -> MoveUpdate {
    MoveUpdate {
        tick,
        ack: Some(MoveAck {
            input_seq: tick,
            position: Vec3::new(1.0, 0.0, 2.0),
        }),
        entities: vec![EntityMove {
            id: EntityId(7),
            position: Vec3::new(3.0, 0.0, 4.0),
            yaw: 0.5,
        }],
    }
}

fn input(seq: u32) -> MoveInput {
    MoveInput {
        seq,
        dir: [0.0, 1.0],
        yaw: 0.0,
    }
}

async fn stay_open(peer: FakePeer) {
    peer.conn.closed().await;
}

// ---------------------------------------------------------------- hello ---

#[tokio::test]
async fn hello_rejections_are_reported_with_their_reason() {
    for reason in [
        HelloReject::BadTicket,
        HelloReject::Unavailable,
        HelloReject::VersionMismatch { server_version: 9 },
    ] {
        let sent = reason.clone();
        let gateway = FakeGateway::start(ServerCert::dev(), move |mut peer| {
            let reason = sent.clone();
            async move {
                peer.read().await;
                peer.write(&ServerMsg::HelloRejected { reason }).await;
                peer.close(1, "rejected").await;
            }
        })
        .await;
        assert_eq!(
            try_connect(&gateway).await.unwrap_err(),
            ConnectError::Rejected(reason)
        );
    }
}

#[tokio::test]
async fn odd_answers_to_hello_are_errors() {
    async fn error_for<F>(behaviour: impl Fn(FakePeer) -> F + Send + Sync + 'static) -> ConnectError
    where
        F: Future<Output = ()> + Send + 'static,
    {
        let gateway = FakeGateway::start(ServerCert::dev(), behaviour).await;
        try_connect(&gateway).await.unwrap_err()
    }
    let error = error_for(|mut peer| async move {
        peer.write(&ServerMsg::Pong { nonce: 1 }).await;
        stay_open(peer).await;
    });
    assert!(matches!(
        error.await,
        ConnectError::Closed(CloseReason::BadServerData(_))
    ));

    let error = error_for(|peer| peer.close(5, "go away"));
    let expected = CloseReason::ServerClosed {
        code: 5,
        reason: "go away".into(),
    };
    assert_eq!(error.await, ConnectError::Closed(expected));

    let error = error_for(|mut peer| async move {
        peer.write(&ServerMsg::Kicked {
            reason: KickReason::ServerShutdown,
        })
        .await;
        peer.close(0, "").await;
    });
    let expected = CloseReason::Kicked {
        reason: KickReason::ServerShutdown,
        server_closed: true,
    };
    assert_eq!(error.await, ConnectError::Closed(expected));
}

#[tokio::test]
async fn silence_ends_in_a_timeout() {
    let gateway = FakeGateway::start(ServerCert::dev(), stay_open).await;
    let short = Duration::from_millis(500);
    let result = connect(&dev_ca(), &gateway.address(), "t", short).await;
    assert!(
        matches!(
            result,
            Err(ConnectError::Timeout("waiting for the answer to Hello"))
        ),
        "{result:?}"
    );

    // A UDP port where nobody answers.
    let mute = std::net::UdpSocket::bind("127.0.0.1:0").unwrap();
    let result = connect(
        &dev_ca(),
        &mute.local_addr().unwrap().to_string(),
        "t",
        short,
    )
    .await;
    assert!(
        matches!(result, Err(ConnectError::Timeout("connecting"))),
        "{result:?}"
    );
}

#[tokio::test]
async fn untrusted_servers_are_refused() {
    let must_not_run = |_| async { panic!("the client must not get as far as opening a stream") };
    let gateway = FakeGateway::start(ServerCert::from_other_ca(), must_not_run).await;
    let error = try_connect(&gateway).await.unwrap_err();
    assert!(
        matches!(&error, ConnectError::Tls(why) if why.contains("UnknownIssuer")),
        "{error:?}"
    );

    let (cert, ca) = ServerCert::signed_by_new_ca(&["elsewhere.test"]);
    let gateway = FakeGateway::start(cert, must_not_run).await;
    let ca = TrustedCa::from_pem(ca.as_bytes()).unwrap();
    let error = connect(&ca, &gateway.address(), "t", LIMIT)
        .await
        .unwrap_err();
    assert!(matches!(&error, ConnectError::Tls(_)), "{error:?}");

    let gateway =
        FakeGateway::start_with_alpn(ServerCert::dev(), b"other-protocol", must_not_run).await;
    let error = try_connect(&gateway).await.unwrap_err();
    assert!(matches!(&error, ConnectError::Tls(_)), "{error:?}");
}

#[tokio::test]
async fn bad_addresses_and_oversized_tickets_are_refused_locally() {
    for addr in ["localhost", "localhost:x", "", ":1"] {
        assert!(
            matches!(
                connect(&dev_ca(), addr, "t", LIMIT).await,
                Err(ConnectError::BadAddress(_))
            ),
            "{addr:?}"
        );
    }
    let huge = "t".repeat(MAX_CLIENT_FRAME + 1);
    assert!(connect(&dev_ca(), "127.0.0.1:1", &huge, LIMIT)
        .await
        .is_err());
}

// ------------------------------------------------------------- messages ---

#[tokio::test]
async fn messages_arrive_in_both_directions() {
    let (_gateway, mut session) = session_with(|mut peer| async move {
        // Echoes Ping as Pong; everything else is a failure.
        while let Some(ClientMsg::Ping { nonce }) = peer.read().await {
            peer.write(&ServerMsg::Pong { nonce }).await;
        }
    })
    .await;
    for nonce in 0..200 {
        session.send(&ClientMsg::Ping { nonce }).unwrap();
    }
    for nonce in 0..200 {
        assert_eq!(
            next(&mut session).await,
            Event::Msg(ServerMsg::Pong { nonce })
        );
    }
}

#[tokio::test]
async fn frames_are_reassembled_however_they_are_split() {
    let (_gateway, mut session) = session_with(|mut peer| async move {
        let list = |name: &str| ServerMsg::Characters {
            list: vec![CharacterSummary {
                id: uuid::Uuid::nil(),
                name: name.into(),
                map: MapId(2),
            }],
        };
        // One frame in many small writes.
        for byte in encode_frame(&list("Slow")).unwrap() {
            peer.write_raw(&[byte]).await;
            tokio::time::sleep(Duration::from_millis(2)).await;
        }
        // Several frames in one write, the last one incomplete.
        let mut bytes = Vec::new();
        for nonce in 0..5 {
            bytes.extend(encode_frame(&ServerMsg::Pong { nonce }).unwrap());
        }
        let last = encode_frame(&list("Last")).unwrap();
        bytes.extend(&last[..10]);
        peer.write_raw(&bytes).await;
        tokio::time::sleep(Duration::from_millis(50)).await;
        peer.write_raw(&last[10..]).await;
        stay_open(peer).await;
    })
    .await;
    let name = |event| match event {
        Event::Msg(ServerMsg::Characters { list }) => list[0].name.clone(),
        other => panic!("unexpected {other:?}"),
    };
    assert_eq!(name(next(&mut session).await), "Slow");
    for nonce in 0..5 {
        assert_eq!(
            next(&mut session).await,
            Event::Msg(ServerMsg::Pong { nonce })
        );
    }
    assert_eq!(name(next(&mut session).await), "Last");
}

#[tokio::test]
async fn too_large_messages_are_not_sent() {
    let (_gateway, session) = session_with(stay_open).await;
    let msg = ClientMsg::CreateCharacter {
        name: "x".repeat(MAX_CLIENT_FRAME),
    };
    assert!(matches!(
        session.send(&msg),
        Err(SendError::TooLarge {
            max: MAX_CLIENT_FRAME,
            ..
        })
    ));
}

#[tokio::test]
async fn a_slow_reader_loses_no_messages_and_only_old_moves() {
    const COUNT: u32 = 5000; // Well over the internal queue limits.
    let (_gateway, mut session) = session_with(|mut peer| async move {
        for tick in 1..=1000 {
            peer.conn
                .send_datagram(encode(&ServerDatagram::Move(update(tick))).unwrap().into())
                .unwrap();
            // In small groups, so that no buffer on the way overflows.
            if tick % 20 == 0 {
                tokio::time::sleep(Duration::from_millis(1)).await;
            }
        }
        for nonce in 0..COUNT {
            peer.write(&ServerMsg::Pong { nonce }).await;
        }
        peer.close(3, "done").await;
    })
    .await;
    tokio::time::sleep(Duration::from_secs(3)).await;
    assert!(session.moves_dropped() > 0);
    assert_eq!(
        session.close_reason(),
        None,
        "unread messages must hold back the end of the stream"
    );
    let (events, reason) = until_closed(&mut session).await;
    assert_eq!(
        reason,
        CloseReason::ServerClosed {
            code: 3,
            reason: "done".into()
        }
    );
    let pongs = events.iter().filter_map(|e| match e {
        Event::Msg(ServerMsg::Pong { nonce }) => Some(*nonce),
        _ => None,
    });
    assert!(pongs.eq(0..COUNT));
    let ticks: Vec<u32> = events
        .iter()
        .filter_map(|e| {
            if let Event::Move(m) = e {
                Some(m.tick)
            } else {
                None
            }
        })
        .collect();
    assert!(
        ticks.len() <= 256 && ticks.last() > Some(&900),
        "kept {} moves, last {:?}",
        ticks.len(),
        ticks.last()
    );
}

// ------------------------------------------------------------ datagrams ---

#[tokio::test]
async fn datagrams_arrive_in_both_directions() {
    let (seen_tx, mut seen) = mpsc::unbounded_channel();
    let gateway = FakeGateway::start(ServerCert::dev(), move |mut peer| {
        let seen = seen_tx.clone();
        async move {
            peer.accept_hello().await;
            while let Ok(bytes) = peer.conn.read_datagram().await {
                let ClientDatagram::Move(moves) = decode(&bytes).unwrap();
                seen.send(moves.inputs).unwrap();
                peer.conn
                    .send_datagram(encode(&ServerDatagram::Move(update(42))).unwrap().into())
                    .unwrap();
            }
        }
    })
    .await;
    let mut session = try_connect(&gateway).await.unwrap();
    let inputs: Vec<MoveInput> = (1..=6).map(input).collect();
    session.send_moves(&inputs[..2]).unwrap();
    assert_eq!(
        timeout(LIMIT, seen.recv()).await.unwrap().unwrap(),
        &inputs[..2]
    );
    assert_eq!(next(&mut session).await, Event::Move(update(42)));
    // Only the newest inputs, oldest first.
    session.send_moves(&inputs).unwrap();
    assert_eq!(
        timeout(LIMIT, seen.recv()).await.unwrap().unwrap(),
        &inputs[2..]
    );
}

// ------------------------------------------------------ hostile servers ---

#[tokio::test]
async fn malformed_stream_data_closes_with_a_clear_reason() {
    async fn reason_for(bytes: Vec<u8>) -> CloseReason {
        let gateway = FakeGateway::start(ServerCert::dev(), move |mut peer| {
            let bytes = bytes.clone();
            async move {
                peer.accept_hello().await;
                peer.write_raw(&bytes).await;
                stay_open(peer).await;
            }
        })
        .await;
        let mut session = try_connect(&gateway).await.unwrap();
        let (events, reason) = until_closed(&mut session).await;
        assert_eq!(events, vec![]);
        assert_eq!(
            session.send(&ClientMsg::ListCharacters),
            Err(SendError::Closed)
        );
        reason
    }
    let oversized = (MAX_SERVER_FRAME as u32 + 1).to_le_bytes().to_vec();
    let garbage = [&8u32.to_le_bytes()[..], &[0xff; 8]].concat();
    let empty = 0u32.to_le_bytes().to_vec();
    let trailing = [&3u32.to_le_bytes()[..], &[0, 0, 0]].concat();
    let not_finite = encode_frame(&ServerMsg::Game(GameEvent::Respawned {
        id: EntityId(1),
        position: Vec3::new(f32::NAN, 0.0, 0.0),
        hp: 1,
    }))
    .unwrap();
    let second_hello = encode_frame(&ServerMsg::HelloOk).unwrap();
    for bytes in [
        oversized,
        garbage,
        empty,
        trailing,
        not_finite,
        second_hello,
    ] {
        let reason = reason_for(bytes.clone()).await;
        assert!(
            matches!(reason, CloseReason::BadServerData(_)),
            "{bytes:?}: {reason:?}"
        );
    }
}

#[tokio::test]
async fn malformed_datagrams_close_with_a_clear_reason() {
    let mut nan = update(1);
    nan.entities[0].position.z = f32::INFINITY;
    for bytes in [
        vec![],
        vec![0xff; 50],
        vec![0, 1],
        encode(&ServerDatagram::Move(nan)).unwrap(),
    ] {
        let shown = format!("{bytes:?}");
        let gateway = FakeGateway::start(ServerCert::dev(), move |mut peer| {
            let bytes = bytes.clone();
            async move {
                peer.accept_hello().await;
                peer.conn.send_datagram(bytes.into()).unwrap();
                stay_open(peer).await;
            }
        })
        .await;
        let mut session = try_connect(&gateway).await.unwrap();
        let (_, reason) = until_closed(&mut session).await;
        assert!(
            matches!(&reason, CloseReason::BadServerData(what) if what.contains("datagram")),
            "{shown}: {reason:?}"
        );
    }
}

// -------------------------------------------------------------- closing ---

#[tokio::test]
async fn a_close_by_the_server_is_reported_with_its_reason() {
    let (_gateway, mut session) = session_with(|mut peer| async move {
        peer.write(&ServerMsg::Pong { nonce: 1 }).await;
        peer.close(77, "maintenance").await;
    })
    .await;
    let (events, reason) = until_closed(&mut session).await;
    assert_eq!(events, vec![Event::Msg(ServerMsg::Pong { nonce: 1 })]);
    assert_eq!(
        reason,
        CloseReason::ServerClosed {
            code: 77,
            reason: "maintenance".into()
        }
    );
    assert_eq!(
        session.send(&ClientMsg::ListCharacters),
        Err(SendError::Closed)
    );
    assert_eq!(session.send_moves(&[input(1)]), Err(SendError::Closed));
}

#[tokio::test]
async fn a_kick_is_reported_whether_or_not_the_server_closes() {
    let kick = ServerMsg::Kicked {
        reason: KickReason::LoggedInElsewhere,
    };
    let (_gateway, mut session) = session_with(|mut peer| async move {
        peer.write(&ServerMsg::Kicked {
            reason: KickReason::LoggedInElsewhere,
        })
        .await;
        peer.close(1, "kicked").await;
    })
    .await;
    let (events, reason) = until_closed(&mut session).await;
    assert_eq!(events, vec![Event::Msg(kick.clone())]);
    assert_eq!(
        reason,
        CloseReason::Kicked {
            reason: KickReason::LoggedInElsewhere,
            server_closed: true
        }
    );

    let (_gateway, mut session) = session_with(|mut peer| async move {
        peer.write(&ServerMsg::Kicked {
            reason: KickReason::LoggedInElsewhere,
        })
        .await;
        stay_open(peer).await;
    })
    .await;
    let (events, reason) = until_closed(&mut session).await;
    assert_eq!(events, vec![Event::Msg(kick)]);
    assert_eq!(
        reason,
        CloseReason::Kicked {
            reason: KickReason::LoggedInElsewhere,
            server_closed: false
        }
    );
}

#[tokio::test]
async fn an_ended_stream_is_reported() {
    let (_gateway, mut session) = session_with(|mut peer| async move {
        peer.send.finish().unwrap();
        peer.conn.closed().await;
    })
    .await;
    assert_eq!(until_closed(&mut session).await.1, CloseReason::StreamEnded);
}

#[tokio::test]
async fn closing_locally_tells_the_server_at_once() {
    let (closed_tx, mut closed) = mpsc::unbounded_channel();
    let gateway = FakeGateway::start(ServerCert::dev(), move |mut peer| {
        let closed = closed_tx.clone();
        async move {
            peer.accept_hello().await;
            closed.send(peer.conn.closed().await).unwrap();
        }
    })
    .await;
    let told = Duration::from_secs(2); // Much less than the idle timeout.

    let mut session = try_connect(&gateway).await.unwrap();
    session.disconnect();
    assert_eq!(until_closed(&mut session).await.1, CloseReason::Local);
    timeout(told, closed.recv())
        .await
        .expect("disconnect must tell the server");

    try_connect(&gateway).await.unwrap().close().await;
    timeout(told, closed.recv())
        .await
        .expect("close must tell the server");

    drop(try_connect(&gateway).await.unwrap());
    timeout(told, closed.recv())
        .await
        .expect("dropping must tell the server");
}

#[test]
fn a_server_that_vanishes_is_noticed() {
    let server = tokio::runtime::Runtime::new().unwrap();
    let gateway = server.block_on(FakeGateway::start(
        ServerCert::dev(),
        |mut peer| async move {
            peer.accept_hello().await;
            stay_open(peer).await;
        },
    ));
    tokio::runtime::Runtime::new().unwrap().block_on(async {
        let mut session = try_connect(&gateway).await.unwrap();
        // Like a killed process: no close message.
        server.shutdown_background();
        let event = timeout(Duration::from_secs(15), session.next_event())
            .await
            .expect("not noticed");
        assert_eq!(event, Some(Event::Closed(CloseReason::TimedOut)));
    });
}

// --------------------------------------------------------------- social ---

fn whisper(text: &str) -> SocialRequest {
    SocialRequest::Chat {
        channel: ChatChannel::Whisper { to: "Bob".into() },
        text: text.into(),
    }
}

fn said(text: String) -> SocialEvent {
    SocialEvent::Chat {
        scope: ChatScope::Global,
        from: "Bob".into(),
        text,
    }
}

#[tokio::test]
async fn the_first_social_request_opens_the_stream() {
    let (_gateway, mut session) = session_with(|mut peer| async move {
        let early = timeout(Duration::from_millis(300), peer.accept_social()).await;
        assert!(early.is_err(), "a stream was opened without a request");
        peer.write(&ServerMsg::Pong { nonce: 1 }).await;
        let mut social = peer.accept_social().await.unwrap();
        assert_eq!(social.read().await, Some(SocialRequest::Refresh));
        assert_eq!(social.read().await, Some(whisper("hi")));
        let state = SocialEvent::State(Box::default());
        social.write(&state).await;
        social.write(&said("hello".into())).await;
        stay_open(peer).await;
    })
    .await;
    assert_eq!(
        next(&mut session).await,
        Event::Msg(ServerMsg::Pong { nonce: 1 })
    );
    session.send_social(&SocialRequest::Refresh).unwrap();
    session.send_social(&whisper("hi")).unwrap();
    assert_eq!(
        next(&mut session).await,
        Event::Social(SocialEvent::State(Box::default()))
    );
    assert_eq!(
        next(&mut session).await,
        Event::Social(said("hello".into()))
    );
}

#[tokio::test]
async fn the_game_goes_on_when_the_social_stream_ends_and_the_next_request_reopens_it() {
    let (_gateway, mut session) = session_with(|mut peer| async move {
        for round in 0..3 {
            let mut social = peer.accept_social().await.unwrap();
            assert_eq!(
                social.read().await,
                Some(whisper(&round.to_string())),
                "round {round}"
            );
            social.write(&said(round.to_string())).await;
            if round == 1 {
                // Abruptly; the other time politely, by dropping.
                let _ = social.recv.stop(9u32.into());
            }
            let _ = social.send.finish();
            let _ = social.send.stopped().await;
            drop(social);
            peer.write(&ServerMsg::Pong { nonce: round }).await;
        }
        stay_open(peer).await;
    })
    .await;
    for round in 0..3 {
        session.send_social(&whisper(&round.to_string())).unwrap();
        let mut events = [next(&mut session).await, next(&mut session).await];
        // The two streams have no order between them.
        events.sort_by_key(|e| matches!(e, Event::Msg(_)));
        assert_eq!(events[0], Event::Social(said(round.to_string())));
        assert_eq!(events[1], Event::Msg(ServerMsg::Pong { nonce: round }));
        // Give the client's side time to notice the end of the stream.
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    assert_eq!(session.close_reason(), None);
}

#[tokio::test]
async fn refused_social_streams_do_not_cause_a_loop() {
    let (_gateway, mut session) = session_with(|mut peer| async move {
        let mut opened = 0;
        while let Ok(Some(mut social)) =
            timeout(Duration::from_millis(500), peer.accept_social()).await
        {
            opened += 1;
            let _ = social.send.reset(5u32.into());
            let _ = social.recv.stop(5u32.into());
        }
        peer.write(&ServerMsg::Pong { nonce: opened }).await;
        stay_open(peer).await;
    })
    .await;
    session.send_social(&SocialRequest::Refresh).unwrap();
    let Event::Msg(ServerMsg::Pong { nonce }) = next(&mut session).await else {
        panic!("expected only the count of streams");
    };
    assert!((1..=2).contains(&nonce), "{nonce} streams for one request");
}

#[tokio::test]
async fn unread_chat_never_holds_up_the_game() {
    const COUNT: u32 = 2000; // Far more than the queue of social events.
    let (_gateway, mut session) = session_with(|mut peer| async move {
        let mut social = peer.accept_social().await.unwrap();
        tokio::spawn(async move {
            for n in 0..COUNT {
                social.write(&said(n.to_string())).await;
            }
            std::future::pending::<()>().await;
        });
        tokio::time::sleep(Duration::from_millis(500)).await;
        for nonce in 0..500 {
            peer.write(&ServerMsg::Pong { nonce }).await;
        }
        stay_open(peer).await;
    })
    .await;
    session.send_social(&SocialRequest::Refresh).unwrap();
    // Nothing is read for a while, so the social queue is full.
    tokio::time::sleep(Duration::from_secs(1)).await;
    let (mut texts, mut pongs, mut chat_before_last_pong) = (Vec::new(), 0, 0);
    while texts.len() < COUNT as usize {
        match next(&mut session).await {
            Event::Social(SocialEvent::Chat { text, .. }) => texts.push(text),
            Event::Msg(ServerMsg::Pong { nonce }) => {
                assert_eq!(nonce, pongs);
                pongs += 1;
                chat_before_last_pong = texts.len();
            }
            other => panic!("unexpected {other:?}"),
        }
    }
    assert_eq!(pongs, 500);
    assert!(
        chat_before_last_pong < 1000,
        "the game waited for {chat_before_last_pong} chat messages"
    );
    assert!(texts.iter().map(String::as_str).eq((0..COUNT)
        .map(|n| n.to_string())
        .collect::<Vec<_>>()
        .iter()
        .map(String::as_str)));
}

#[tokio::test]
async fn too_large_social_requests_are_not_sent() {
    let (_gateway, session) = session_with(stay_open).await;
    let max = MAX_SOCIAL_FRAME;
    assert!(matches!(
        session.send_social(&whisper(&"x".repeat(max))),
        Err(SendError::TooLarge { max: m, .. }) if m == max
    ));
}

#[tokio::test]
async fn malformed_social_data_closes_with_a_clear_reason() {
    let (_gateway, mut session) = session_with(|peer| async move {
        let mut social = peer.accept_social().await.unwrap();
        // One frame whose body is no SocialEvent.
        let _ = social.send.write_all(&[1, 0, 0, 0, 0xff]).await;
        stay_open(peer).await;
    })
    .await;
    session.send_social(&SocialRequest::Refresh).unwrap();
    let (events, reason) = until_closed(&mut session).await;
    assert!(events.is_empty());
    assert!(
        matches!(&reason, CloseReason::BadServerData(what) if what.starts_with("social event")),
        "{reason:?}"
    );
    assert_eq!(
        session.send_social(&SocialRequest::Refresh),
        Err(SendError::Closed)
    );
}

// ----------------------------------------------------------- map change ---

fn entered(map: MapId, next_input_seq: u32) -> ServerMsg {
    ServerMsg::EnteredWorld(Box::new(EnteredWorld {
        character_id: uuid::Uuid::from_u128(1),
        map,
        you: EntityId(next_input_seq),
        position: Vec3::new(0.0, 0.0, 8.0),
        yaw: 0.0,
        stats: SelfStats {
            hp: 1,
            max_hp: 100,
            mana: 0,
            max_mana: 50,
            attack: 5,
            defense: 0,
            level: 1,
            xp: 0,
            xp_next: 100,
            gold: 0,
        },
        dead: false,
        items: Vec::new(),
        next_input_seq,
        world_time_at_tick_zero: 1.8e9,
    }))
}

/// A portal is a second `EnteredWorld` without `LeftWorld`, after which input
/// numbers start again. The session must stay out of the way: same
/// connection, same social stream, lower numbers accepted.
#[tokio::test]
async fn a_map_change_keeps_the_session_and_restarts_the_inputs() {
    let (_gateway, mut session) = session_with(|mut peer| async move {
        let mut social = peer.accept_social().await.unwrap();
        for (map, first_seq) in [(MapId(1), 70), (MapId(2), 1)] {
            assert_eq!(social.read().await, Some(whisper(&map.to_string())));
            peer.write(&entered(map, first_seq)).await;
            let bytes = peer.conn.read_datagram().await.unwrap();
            let ClientDatagram::Move(moves) = decode(&bytes).unwrap();
            assert_eq!(moves.inputs[0].seq, first_seq);
        }
        social.write(&said("still here".into())).await;
        stay_open(peer).await;
    })
    .await;
    for (map, first_seq) in [(MapId(1), 70), (MapId(2), 1)] {
        session.send_social(&whisper(&map.to_string())).unwrap();
        assert_eq!(
            next(&mut session).await,
            Event::Msg(entered(map, first_seq))
        );
        session.send_moves(&[input(first_seq)]).unwrap();
    }
    assert_eq!(
        next(&mut session).await,
        Event::Social(said("still here".into()))
    );
}
