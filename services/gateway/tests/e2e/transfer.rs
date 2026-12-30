//! Portals: the character changes cores, the client stays connected.

use std::time::Duration;

use protocol::*;
use rpc::core::DropReason;
use sqlx::PgPool;

use crate::fake_core::{map_key, Behaviour, Event, Outcome};
use crate::support::*;

const TARGET: (f32, f32) = (0.0, 8.0);

fn left(reason: LeaveReason) -> ServerMsg {
    ServerMsg::LeftWorld { reason }
}

fn marker() -> GameEvent {
    GameEvent::GoldLooted { amount: 666 }
}

#[sqlx::test(migrations = "../../migrations")]
async fn client_stays_connected_and_plays_on_the_other_core(pool: PgPool) {
    let (env, town, meadow) = Env::with_two_maps(pool).await;
    let (mut witness, _) = env.player_in_world("Witness").await;
    let (mut alice, character) = env.player_in_world("Alice").await;
    alice.check_playing(1).await;

    let mut epoch = 1;
    for round in 0..3 {
        for (from, to, map) in [(&town, &meadow, "meadow"), (&meadow, &town, "town")] {
            let line = from.line(character).unwrap();
            from.clear_events();
            to.clear_events();
            let outcome = from.transfer(character, map, TARGET).await;
            assert!(matches!(outcome, Outcome::Moved(_)), "{outcome:?}");
            // What the old core still had under way.
            line.game(marker()).await;
            line.movement(9999).await;
            line.dropped(DropReason::Shutdown).await;

            let entered = alice.expect_entered(character).await;
            assert_eq!(map_key(entered.map), map);
            assert_eq!((entered.position.x, entered.position.z), TARGET);
            line.game(marker()).await;
            line.movement(9999).await;
            line.dropped(DropReason::Evicted).await;
            line.transferred("http://127.0.0.1:1", 99, "town").await;

            alice.check_playing(10 + round).await;
            // Fails if one of the old core's updates (number 9999) comes.
            alice.echo_move(1 + round).await;
            witness.check_playing(round).await;
            alice.check_playing(20 + round).await;

            epoch += 1;
            assert_eq!(env.owner(character).await.1, epoch);
            let session = &line.session;
            let events = to.events();
            assert!(
                matches!(&events[..], [
                    Event::Admit { epoch: a, .. },
                    rest @ ..,
                ] if *a == epoch && rest.iter().any(|e| matches!(e,
                    Event::Attach { epoch: b, session: s, .. } if b == a && s == session))),
                "{events:?}"
            );
            assert!(events.contains(&Event::Move(move_input(1 + round))));
            let from_alice = |e: &Event| {
                matches!(
                    e,
                    Event::Move(_) | Event::Detach { .. } | Event::Attach { .. }
                )
            };
            assert!(!from.events().iter().any(from_alice), "{:?}", from.events());
        }
    }
    assert_eq!(town.violations(), Vec::<String>::new());
    assert_eq!(meadow.violations(), Vec::<String>::new());
    alice.send(&ClientMsg::LeaveWorld).await;
    assert_eq!(alice.recv().await, left(LeaveReason::Requested));
    env.wait_unowned(character).await;
}

#[sqlx::test(migrations = "../../migrations")]
async fn between_maps_of_one_core(pool: PgPool) {
    let env = Env::new(pool).await;
    let core = env.core("core-1", &["town", "meadow"], 0).await;
    let (mut alice, character) = env.player_in_world("Alice").await;
    for (i, map) in ["meadow", "town", "meadow"].into_iter().enumerate() {
        let outcome = core.transfer(character, map, TARGET).await;
        assert!(matches!(outcome, Outcome::Moved(_)), "{outcome:?}");
        assert_eq!(map_key(alice.expect_entered(character).await.map), map);
        alice.check_playing(i as u32).await;
    }
    assert_eq!(core.violations(), Vec::<String>::new());
}

#[sqlx::test(migrations = "../../migrations")]
async fn destination_does_not_take_the_client(pool: PgPool) {
    let (env, town, meadow) = Env::with_two_maps(pool).await;
    let (mut alice, character) = env.player_in_world("Alice").await;
    let meadow_url = format!("http://{}", meadow.addr);

    // Refused (wrong epoch), nobody there, not even an address.
    for addr in [&meadow_url, "http://127.0.0.1:1", "", "no address", "\0"] {
        let line = town.line(character).unwrap();
        line.transferred(addr, 77, "meadow").await;
        assert_eq!(
            alice.recv().await,
            left(LeaveReason::TransferFailed),
            "{addr:?}"
        );
        alice.check_alive().await;
        alice.enter(character).await;
        alice.check_playing(1).await;
    }

    // A real transfer whose attach is never answered.
    meadow.set_attach(Behaviour::Hang);
    let started = std::time::Instant::now();
    let outcome = town.transfer(character, "meadow", TARGET).await;
    assert!(matches!(outcome, Outcome::Moved(_)));
    assert_eq!(alice.recv().await, left(LeaveReason::TransferFailed));
    let elapsed = started.elapsed();
    assert!(
        (ATTACH_TIMEOUT * 9 / 10..ATTACH_TIMEOUT * 4).contains(&elapsed),
        "{elapsed:?}"
    );
    meadow.set_attach(Behaviour::Normal);
    // The transfer itself had succeeded, so the character is on the new map.
    alice.enter(character).await;
    alice.check_playing(2).await;
    assert!(meadow.is_loaded(character) && !town.is_loaded(character));
}

#[sqlx::test(migrations = "../../migrations")]
async fn transfer_fails_at_the_source(pool: PgPool) {
    let (env, town, meadow) = Env::with_two_maps(pool).await;
    let (mut alice, character) = env.player_in_world("Alice").await;
    // Nothing happened: the client does not even notice.
    let outcome = town.transfer(character, "atlantis", TARGET).await;
    assert_eq!(outcome, Outcome::Stayed);
    alice.check_playing(1).await;

    meadow.set_admit(Behaviour::Refuse);
    let outcome = town.transfer(character, "meadow", TARGET).await;
    assert_eq!(outcome, Outcome::Lost);
    assert_eq!(alice.recv().await, left(LeaveReason::TransferFailed));
    alice.enter(character).await;
    alice.check_playing(2).await;
    assert!(town.is_loaded(character));
    meadow.set_admit(Behaviour::Normal);
    let outcome = town.transfer(character, "meadow", TARGET).await;
    assert!(matches!(outcome, Outcome::Moved(_)));
    alice.expect_entered(character).await;
    alice.check_playing(3).await;
}

#[sqlx::test(migrations = "../../migrations")]
async fn a_core_dies_during_the_transfer(pool: PgPool) {
    let (env, mut town, mut meadow) = Env::with_two_maps(pool).await;
    let (mut alice, character) = env.player_in_world("Alice").await;
    // The source, while world waits for the destination.
    meadow.set_admit(Behaviour::Hang);
    let _transfer = town.start_transfer(character, "meadow", TARGET);
    wait_until("the destination is asked", async || {
        meadow.was_asked_to_admit(character, 2)
    })
    .await;
    assert_eq!(env.owner(character).await, (Some("core-2".into()), 2));
    town.kill();
    assert_eq!(alice.recv().await, left(LeaveReason::CoreUnavailable));
    meadow.set_admit(Behaviour::Normal);
    let port = town.addr.port();
    let town = env.core("core-1", &["town"], port).await;
    alice.enter_eventually(character).await;
    alice.check_playing(1).await;
    assert!(town.is_loaded(character), "world put it back");

    // The destination, while the gateway waits for its answer.
    meadow.set_attach(Behaviour::Hang);
    let outcome = town.transfer(character, "meadow", TARGET).await;
    assert!(matches!(outcome, Outcome::Moved(_)));
    wait_until("the attach arrives", async || {
        let events = meadow.events();
        events.iter().any(|e| matches!(e, Event::Attach { .. }))
    })
    .await;
    meadow.kill();
    assert_eq!(alice.recv().await, left(LeaveReason::TransferFailed));
    let port = meadow.addr.port();
    let meadow = env.core("core-2", &["meadow"], port).await;
    alice.enter_eventually(character).await;
    alice.check_playing(2).await;
    assert!(meadow.is_loaded(character));
}

#[sqlx::test(migrations = "../../migrations")]
async fn requests_between_the_maps(pool: PgPool) {
    let (env, town, meadow) = Env::with_two_maps(pool).await;
    let (mut alice, character) = env.player_in_world("Alice").await;
    meadow.set_attach(Behaviour::Late);
    town.transfer(character, "meadow", TARGET).await;
    wait_until("the attach arrives", async || {
        let events = meadow.events();
        events.iter().any(|e| matches!(e, Event::Attach { .. }))
    })
    .await;
    // Not in either world: ignored, like before entering.
    alice.send(&ClientMsg::Game(GameRequest::StopAttack)).await;
    alice.send_move(3);
    alice.check_alive().await;
    let again = alice.request_enter(character).await;
    let error = WorldError::AlreadyInWorld;
    assert_eq!(again, ServerMsg::WorldRequestFailed { error });
    // The wish to leave, and nothing else, waits for the new core.
    alice.send(&ClientMsg::LeaveWorld).await;
    alice.check_alive().await;
    meadow.set_attach(Behaviour::Normal);
    alice.expect_entered(character).await;
    assert_eq!(alice.recv().await, left(LeaveReason::Requested));
    alice.enter(character).await;
    alice.check_playing(1).await;

    // A second login takes over in the middle of a transfer.
    town.set_attach(Behaviour::Hang);
    meadow.transfer(character, "town", TARGET).await;
    let mut second = env.log_in("Alice").await;
    alice
        .expect_farewell(kicked(KickReason::LoggedInElsewhere))
        .await;
    town.set_attach(Behaviour::Normal);
    second.enter(character).await;
    second.check_playing(2).await;
    let games = |events: Vec<Event>| {
        let game = |e: &&Event| matches!(e, Event::Game(GameRequest::StopAttack) | Event::Move(_));
        events.iter().filter(game).count()
    };
    assert_eq!(games(town.events()) + games(meadow.events()), 0);
    assert_eq!(town.violations(), Vec::<String>::new());
    assert_eq!(meadow.violations(), Vec::<String>::new());
}

/// Input numbers start again on the new map; late inputs of the old one must
/// not get there.
#[sqlx::test(migrations = "../../migrations")]
async fn old_inputs_do_not_reach_the_new_map(pool: PgPool) {
    let (env, town, meadow) = Env::with_two_maps(pool).await;
    let (mut alice, character) = env.player_in_world("Alice").await;
    let mut maps = [(&town, "meadow"), (&meadow, "town")];
    for attempt in 0.. {
        assert!(attempt < 20, "the machine is too slow for this test");
        let [(from, map), (to, _)] = maps;
        // Until the gate of the attempt before is open again.
        tokio::time::sleep(Duration::from_millis(1100)).await;
        for seq in [80, 85, 90] {
            alice.echo_move(seq).await;
        }
        to.clear_events();
        from.transfer(character, map, TARGET).await;
        let started = std::time::Instant::now();
        alice.expect_entered(character).await;
        for seq in [91, 92, 93] {
            alice.send_move(seq);
        }
        alice.check_playing(1).await;
        alice.send_move(94);
        alice.check_playing(2).await;
        maps.swap(0, 1);
        // The gateway refuses old numbers for one second. If this took longer
        // nothing can be said about it.
        if started.elapsed() > Duration::from_millis(900) {
            continue;
        }
        for seq in 1..4 {
            alice.echo_move(seq).await;
        }
        let old = |e: &Event| matches!(e, Event::Move(m) if m.inputs[0].seq > 90);
        assert!(!to.events().iter().any(old), "{:?}", to.events());
        return;
    }
}

// ------------------------------------- the areas of one map: no EnteredWorld ---

#[sqlx::test(migrations = "../../migrations")]
async fn walking_over_a_border_is_not_noticed(pool: PgPool) {
    let (env, a, b) = Env::with_two_maps(pool).await;
    let (mut alice, character) = env.player_in_world("Alice").await;
    alice.check_playing(1).await;
    alice.echo_move(1).await;
    let mut seq = 1;
    let mut epoch = 1;
    // The second round finds the links open already, and a session that has been
    // on that core before.
    for round in 0..3 {
        for (from, to) in [(&a, &b), (&b, &a)] {
            from.clear_events();
            to.clear_events();
            let (old, new_epoch) = from.hand_over(character, to, TARGET).await;
            epoch += 1;
            assert_eq!(new_epoch, epoch);
            // Said by the old core at the last moment.
            old.game(marker()).await;
            assert_eq!(alice.recv().await, ServerMsg::Game(marker()));
            // Not for the client: only the core that has the character decides.
            old.dropped(DropReason::Shutdown).await;
            old.transferred("http://127.0.0.1:1", 99, "town").await;

            // Requests and input go to the new core; input numbers go on.
            alice.check_playing(10 + round).await;
            seq += 1;
            alice.echo_move(seq).await;
            assert_eq!(env.owner(character).await.1, epoch);
            let events = to.events();
            assert!(
                events.iter().any(|e| matches!(e,
                    Event::Attach { epoch: at, session, .. }
                        if *at == epoch && *session == old.session)),
                "{events:?}"
            );
            assert!(events.contains(&Event::Move(move_input(seq))));

            // Now the new core knows better where everybody is, and later the
            // old one has nothing to say at all.
            old.movement(9999).await;
            tokio::time::sleep(Duration::from_millis(700)).await;
            old.game(marker()).await;
            alice.check_playing(20 + round).await;
            seq += 1;
            alice.echo_move(seq).await;
        }
    }
    assert_eq!(a.violations(), Vec::<String>::new());
    assert_eq!(b.violations(), Vec::<String>::new());
    alice.send(&ClientMsg::LeaveWorld).await;
    assert_eq!(alice.recv().await, left(LeaveReason::Requested));
    env.wait_unowned(character).await;
}

#[sqlx::test(migrations = "../../migrations")]
async fn what_the_player_does_during_the_switch_arrives(pool: PgPool) {
    let (env, a, b) = Env::with_two_maps(pool).await;
    let (mut alice, character) = env.player_in_world("Alice").await;
    alice.send(&ClientMsg::DebugCores(true)).await;
    let info = |core: &str| ServerMsg::CoreInfo {
        area: 0,
        core: core.into(),
    };
    assert_eq!(alice.recv().await, info("core-1"));
    // The gateway has no connection to the other core yet.
    let (old, _) = a.hand_over(character, &b, TARGET).await;
    // Until the new core speaks, the picture of the old one goes on.
    old.movement(7).await;
    // The debug view stays on, and all requests arrive once and in order.
    assert_eq!(alice.recv().await, info("core-2"));
    for req in 100..130 {
        alice.check_playing(req).await;
    }
    assert_eq!(a.violations(), Vec::<String>::new());
    assert_eq!(b.violations(), Vec::<String>::new());
}

#[sqlx::test(migrations = "../../migrations")]
async fn a_border_core_that_is_not_there_costs_the_place(pool: PgPool) {
    let (env, a, b) = Env::with_two_maps(pool).await;
    let (mut alice, character) = env.player_in_world("Alice").await;
    let unknown = |addr: String| {
        rpc::core::core_to_gateway::Msg::HandedOver(rpc::core::HandedOver {
            session_id: a.line(character).unwrap().session,
            character_id: character.to_string(),
            core_grpc_addr: addr,
            owner_epoch: 77,
            area: 1,
        })
    };
    // Nobody there, no address, and a core that does not have the character.
    for (addr, reason) in [
        ("http://127.0.0.1:1".into(), LeaveReason::CoreUnavailable),
        ("no address".into(), LeaveReason::CoreUnavailable),
        (format!("http://{}", b.addr), LeaveReason::Removed),
    ] {
        a.line(character).unwrap().send(unknown(addr)).await;
        assert_eq!(alice.recv().await, left(reason));
        alice.check_alive().await;
        alice.enter(character).await;
        alice.check_playing(1).await;
    }
}
