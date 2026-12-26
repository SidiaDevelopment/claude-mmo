//! What a larger view distance costs, on the real meadow with all its
//! monsters, and what happens at its edge.

mod common;

use std::time::{Duration, Instant};

use common::harness::*;
use common::{input, real_data_dir};
use gamedata::GameData;
use protocol::{MoveUpdate, Vec3};
use rpc::core::core_to_gateway::Msg;
use uuid::Uuid;

const PLAYERS: usize = 200;
/// The least that QUIC guarantees for a datagram, less some overhead.
const DATAGRAM: usize = 1162;

struct Cost {
    median: Duration,
    p99: Duration,
    entering: Duration,
    /// Spawns one player gets on entering, and their bytes.
    spawns: (usize, usize),
    /// Entities and bytes of one movement update: average and most.
    entities: (usize, usize),
    bytes: (usize, usize),
    reliable: usize,
}

/// 200 players all over the meadow, always walking, for ten seconds.
fn measure(view_distance: f32) -> Cost {
    const TICKS: usize = 200;
    let mut data = GameData::load(real_data_dir()).unwrap();
    data.game.world.view_distance = view_distance;
    data.maps.retain(|map| map.key == "meadow");
    data.maps.by_key_mut("meadow").unwrap().portal.clear();
    // Nobody dies: the dead do not move and would make it cheaper.
    data.game.player.max_hp = 1_000_000;
    let mut h = Harness::with_data(&data);
    h.open_link(1, 1_000_000);
    let players: Vec<(Uuid, String)> = (0..PLAYERS)
        .map(|i| {
            let character = Uuid::new_v4();
            let at = |n: usize, of: usize| (n as f32 + 0.5) / of as f32 * 120.0 - 60.0;
            let position = Vec3::new(at(i % 20, 20), 0.0, at(i / 20, 10));
            h.db.insert(character, "meadow", position, i32::MAX);
            let session = format!("p{i}");
            h.join(1, &session, character, 1);
            (character, session)
        })
        .collect();

    let take = |h: &mut Harness| {
        let (mut reliable, mut moves) = (Vec::new(), Vec::new());
        while let Ok(Ok(message)) = h.links.get_mut(&1).unwrap().0.try_recv() {
            match message.msg {
                Some(Msg::ToClient(m)) => reliable.push(m.payload.len()),
                Some(Msg::Move(m)) => moves.push(m.payload),
                other => panic!("{other:?}"),
            }
        }
        (reliable, moves)
    };
    take(&mut h);
    let start = Instant::now();
    h.tick();
    let entering = start.elapsed();
    let (spawns, _) = take(&mut h);

    let (mut times, mut entities, mut bytes) = (Vec::new(), Vec::new(), Vec::new());
    let mut reliable = 0;
    for seq in 1..=TICKS {
        let angle = seq as f32 * 0.05;
        for (n, (character, session)) in players.iter().enumerate() {
            let dir = [(angle + n as f32).cos(), (angle + n as f32).sin()];
            h.send_inputs(*character, session, vec![input(seq as u32, dir)]);
        }
        let start = Instant::now();
        h.tick();
        times.push(start.elapsed());
        let (events, moves) = take(&mut h);
        reliable += events.iter().sum::<usize>();
        for payload in moves {
            bytes.push(payload.len());
            entities.push(
                protocol::decode::<MoveUpdate>(&payload)
                    .unwrap()
                    .entities
                    .len(),
            );
        }
    }
    times.sort();
    let both = |v: &[usize]| (v.iter().sum::<usize>() / v.len(), *v.iter().max().unwrap());
    Cost {
        median: times[TICKS / 2],
        p99: times[TICKS * 99 / 100],
        entering,
        spawns: (
            spawns.len() / PLAYERS,
            spawns.iter().sum::<usize>() / PLAYERS,
        ),
        entities: both(&entities),
        bytes: both(&bytes),
        reliable: reliable / PLAYERS / TICKS,
    }
}

/// Somebody dancing on the edge of what another sees.
#[test]
fn nobody_flickers_at_the_edge() {
    let mut h = Harness::new();
    h.open_link(1, 100_000);
    h.enter(1, "a", 60.0, 10.0, 100);
    let b = h.enter(1, "b", 107.9, 10.0, 100);
    h.tick();
    let events = h.events(1);
    assert_eq!(spawns(&events, "a").len(), 1);
    let mut moves = 0;
    for seq in 1..=100 {
        // 47.9 m, 48.2 m, 47.9 m ...
        let dir = [if seq % 2 == 1 { 1.0 } else { -1.0 }, 0.0];
        h.send_inputs(b, "b", vec![input(seq, dir)]);
        h.tick();
        let events = h.events(1);
        for session in ["a", "b"] {
            assert!(spawns(&events, session).is_empty());
            assert!(despawns(&events, session).is_empty());
        }
        let updates = updates(&events, "a");
        moves += updates.iter().map(|u| u.entities.len()).sum::<usize>();
    }
    assert_eq!(moves, 100, "and its movement is still shown");
}

/// Prints what each view distance costs. Fails only far beyond what is
/// expected of any computer: the numbers are for reading.
#[test]
fn a_full_meadow_with_a_large_view_distance() {
    for view_distance in [48.0, 64.0, 80.0, 120.0, 182.0] {
        let cost = measure(view_distance);
        println!(
            "{view_distance} m: tick median {:?} p99 {:?}, all enter {:?} ({} spawns, {} B each); \
             per player and tick: entities {:?} of (average, most), {:?} B, reliable {} B",
            cost.median,
            cost.p99,
            cost.entering,
            cost.spawns.0,
            cost.spawns.1,
            cost.entities,
            cost.bytes,
            cost.reliable
        );
        assert!(cost.median < Duration::from_millis(25), "{:?}", cost.median);
        // Everything on the map is still only a handful of datagrams.
        assert!(cost.bytes.1 < 8 * DATAGRAM, "{} bytes", cost.bytes.1);
    }
}
