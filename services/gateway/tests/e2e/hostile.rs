//! Clients that break the rules. The gateway must kick them, and nobody else
//! may notice.

use std::time::Duration;

use protocol::*;
use sqlx::PgPool;

use crate::support::*;

fn frame(body: &[u8]) -> Vec<u8> {
    let mut out = (body.len() as u32).to_le_bytes().to_vec();
    out.extend_from_slice(body);
    out
}

fn random(len: usize) -> Vec<u8> {
    let mut bytes = vec![0; len];
    getrandom::fill(&mut bytes).unwrap();
    bytes
}

#[sqlx::test(migrations = "../../migrations")]
async fn malformed_frames_are_kicked(pool: PgPool) {
    let (env, _core) = Env::with_core(pool).await;
    let (mut witness, _) = env.player_in_world("Witness").await;
    env.register("Mallory").await;

    let mut trailing = encode(&ClientMsg::ListCharacters).unwrap();
    trailing.push(0);
    let hello = ClientMsg::Hello {
        protocol_version: PROTOCOL_VERSION,
        ticket: "again".into(),
    };
    let mut bad: Vec<(&str, Vec<u8>)> = vec![
        ("empty frame", frame(&[])),
        ("unknown variant", frame(&[200])),
        (
            "truncated body",
            frame(
                &encode(&ClientMsg::CreateCharacter {
                    name: "Alice".into(),
                })
                .unwrap()[..3],
            ),
        ),
        ("trailing bytes", frame(&trailing)),
        (
            "absurd string length",
            frame(&[2, 0xff, 0xff, 0xff, 0xff, 0x0f, b'a']),
        ),
        ("invalid UTF-8", frame(&[2, 3, 0xff, 0xfe, 0xfd])),
        (
            "just oversized",
            (MAX_CLIENT_FRAME as u32 + 1).to_le_bytes().to_vec(),
        ),
        ("hugely oversized", u32::MAX.to_le_bytes().to_vec()),
        ("oversized with body", frame(&vec![0; 10_000])),
        ("second hello", encode_frame(&hello).unwrap()),
    ];
    while bad.len() < 40 {
        let body = random(1 + bad.len() * 7);
        if decode::<ClientMsg>(&body).is_err() {
            bad.push(("random body", frame(&body)));
        }
    }
    for (i, (what, bytes)) in bad.iter().enumerate() {
        // Before Hello.
        if *what != "second hello" {
            let mut stranger = TestClient::connect(env.gateway.addr).await;
            let _ = stranger.stream().write_all(bytes).await;
            assert_eq!(
                stranger.try_recv().await,
                Some(kicked(KickReason::ProtocolViolation)),
                "{what}"
            );
            stranger.expect_closed().await;
        }
        // After Hello.
        let mut mallory = env.log_in("Mallory").await;
        let _ = mallory.stream().write_all(bytes).await;
        assert_eq!(
            mallory.try_recv().await,
            Some(kicked(KickReason::ProtocolViolation)),
            "{what}"
        );
        mallory.expect_closed().await;
        witness.check_playing(i as u32).await;
    }

    // A frame cut off by the end of the stream.
    let mut mallory = env.log_in("Mallory").await;
    mallory
        .stream()
        .write_all(&[50, 0, 0, 0, 1, 2])
        .await
        .unwrap();
    mallory.stream().finish().unwrap();
    mallory
        .expect_farewell(kicked(KickReason::ProtocolViolation))
        .await;
    witness.check_playing(1000).await;
}

#[sqlx::test(migrations = "../../migrations")]
async fn unframed_garbage_and_extra_streams(pool: PgPool) {
    let (env, _core) = Env::with_core(pool).await;
    let (mut witness, _) = env.player_in_world("Witness").await;
    let mut attackers = Vec::new();
    for _ in 0..30 {
        let mut stranger = TestClient::connect(env.gateway.addr).await;
        let _ = stranger.stream().write_all(&random(5000)).await;
        attackers.push(stranger);
    }
    for stranger in &attackers {
        stranger.expect_closed().await;
    }
    // The gameplay stream and one other: opening more never succeeds.
    let (greedy, _) = env.player("Greedy").await;
    let _second = greedy.conn.open_bi().await.unwrap();
    let more = tokio::time::timeout(Duration::from_millis(300), greedy.conn.open_bi()).await;
    assert!(more.is_err());
    let uni = tokio::time::timeout(Duration::from_millis(300), greedy.conn.open_uni()).await;
    assert!(uni.is_err());
    witness.check_playing(1).await;
}

#[sqlx::test(migrations = "../../migrations")]
async fn malformed_datagrams_are_dropped(pool: PgPool) {
    let (env, core) = Env::with_core(pool).await;
    let (mut witness, _) = env.player_in_world("Witness").await;
    let (mut mallory, _) = env.player_in_world("Mallory").await;
    core.clear_events();

    let input = MoveInput {
        seq: 1,
        dir: [0.0, 0.0],
        yaw: 0.0,
    };
    let inputs = |n: usize| {
        encode(&ClientDatagram::Move(MoveInputs {
            inputs: vec![input; n],
        }))
        .unwrap()
    };
    let mut bad = vec![
        vec![],
        vec![0],
        vec![9, 9, 9],
        inputs(0),
        inputs(MAX_INPUTS_PER_DATAGRAM + 1),
        inputs(60),
        inputs(2)[..10].to_vec(),
        vec![0, 0xff, 0xff, 0xff, 0xff, 0x0f],
        random(MAX_CLIENT_DATAGRAM + 1),
    ];
    while bad.len() < 60 {
        let garbage = random(bad.len() * 5);
        if decode::<ClientDatagram>(&garbage).is_err() {
            bad.push(garbage);
        }
    }
    for datagram in bad {
        mallory.conn.send_datagram(datagram.into()).unwrap();
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    mallory.check_playing(1).await;
    mallory.echo_move(5).await;
    let expected = move_input(5);
    // Values the core has to deal with pass through unchanged.
    let odd = MoveInputs {
        inputs: vec![MoveInput {
            seq: u32::MAX,
            dir: [f32::INFINITY, -1e30],
            yaw: 1.0,
        }],
    };
    wait_until("the odd input arrives", async || {
        let datagram = encode(&ClientDatagram::Move(odd.clone())).unwrap();
        mallory.conn.send_datagram(datagram.into()).unwrap();
        tokio::time::sleep(Duration::from_millis(100)).await;
        let arrived = crate::fake_core::Event::Move(odd.clone());
        core.events().contains(&arrived)
    })
    .await;
    let mut moves: Vec<_> = core
        .events()
        .into_iter()
        .filter_map(|e| {
            if let crate::fake_core::Event::Move(m) = e {
                Some(m)
            } else {
                None
            }
        })
        .collect();
    // Each may have been sent more than once.
    moves.dedup();
    assert_eq!(
        moves,
        [expected, odd],
        "no malformed datagram reached the core"
    );
    witness.check_playing(2).await;
}

#[sqlx::test(migrations = "../../migrations")]
async fn floods_are_kicked(pool: PgPool) {
    let (env, _core) = Env::with_core(pool).await;
    let (mut witness, _) = env.player_in_world("Witness").await;

    let (mut stream_flood, _) = env.player_in_world("StreamFlood").await;
    let burst = encode_frame(&ClientMsg::Game(GameRequest::StopAttack))
        .unwrap()
        .repeat(200);
    let mut tx = stream_flood.tx.take().unwrap();
    let flood = tokio::spawn(async move { while tx.write_all(&burst).await.is_ok() {} });
    witness.check_playing(1).await;
    stream_flood
        .expect_farewell(kicked(KickReason::RateLimited))
        .await;
    tokio::time::timeout(PATIENCE, flood)
        .await
        .expect("the flood ends")
        .unwrap();

    let (mut datagram_flood, _) = env.player_in_world("DatagramFlood").await;
    let conn = datagram_flood.conn.clone();
    let flood = tokio::spawn(async move {
        let input = MoveInput {
            seq: 1,
            dir: [1.0, 0.0],
            yaw: 0.0,
        };
        let datagram = encode(&ClientDatagram::Move(MoveInputs {
            inputs: vec![input],
        }))
        .unwrap();
        // In batches, because a short sleep takes about 15 ms on Windows.
        while conn
            .send_datagram_wait(datagram.clone().into())
            .await
            .is_ok()
        {
            for _ in 0..10 {
                let _ = conn.send_datagram(datagram.clone().into());
            }
            tokio::time::sleep(Duration::from_millis(1)).await;
        }
    });
    witness.check_playing(2).await;
    datagram_flood
        .expect_farewell(kicked(KickReason::RateLimited))
        .await;
    tokio::time::timeout(PATIENCE, flood)
        .await
        .expect("the flood ends")
        .unwrap();
    witness.check_playing(3).await;
}

#[sqlx::test(migrations = "../../migrations")]
async fn normal_rates_are_not_limited(pool: PgPool) {
    let (env, _core) = Env::with_core(pool).await;
    let (mut alice, _) = env.player_in_world("Alice").await;
    for i in 0..60 {
        alice.check_playing(i).await;
        alice.echo_move(i).await;
        tokio::time::sleep(Duration::from_millis(45)).await;
    }
}

/// A client that stops reading loses its connection; the stream it shares
/// with other players on the same core keeps flowing.
#[sqlx::test(migrations = "../../migrations")]
async fn client_that_does_not_read_is_disconnected(pool: PgPool) {
    let (env, core) = Env::with_core(pool).await;
    let (mut witness, _) = env.player_in_world("Witness").await;
    let (lazy, character) = env.player_in_world("Lazy").await;
    let event = GameEvent::Spawn(EntitySpawn {
        id: EntityId(1),
        position: Vec3::default(),
        yaw: 0.0,
        kind: EntityKind::Portal {
            name: "x".repeat(8000),
            target_map: MapId(1),
        },
    });
    let payload = encode(&ServerMsg::Game(event)).unwrap();
    let mut sent = 0;
    // Once the gateway gives up, it detaches the character.
    while lazy.conn.close_reason().is_none() && core.is_loaded(character) {
        let Some(line) = core.line(character) else {
            break;
        };
        line.raw(payload.clone()).await;
        sent += 1;
        assert!(sent < 20_000, "never disconnected");
        if sent % 100 == 0 {
            witness.check_playing(sent).await;
            tokio::time::sleep(Duration::from_millis(40)).await;
        }
    }
    lazy.expect_closed().await;
    witness.check_playing(1).await;
    env.wait_unowned(character).await;
}
