//! Leaving the world: the logout countdown, and characters whose client is
//! gone. With exact ticks and a database played by the test.

mod common;

use common::harness::*;
use common::stage::*;
use common::{input, Event};
use core_service::sim::{Control, FromLink};
use gamedata::GameData;
use protocol::{
    GameEvent, GameRequest, ItemRequest, LogoutCancel, LogoutEvent, TradeClosed, TradeEvent,
    TradeRequest,
};
use rpc::core::DropReason;
use rules::Place;
use tokio::sync::oneshot;
use uuid::Uuid;

const SECOND: usize = protocol::TICK_HZ as usize;

/// Leaving takes so long; combat lasts two seconds.
fn stage(seconds: u8) -> Stage {
    Stage::with(|data: &mut GameData| {
        data.game.logout.seconds = seconds;
        data.game.logout.combat_seconds = 2;
        data.monsters.by_key_mut("dummy").unwrap().max_hp = 100_000;
    })
}

fn logouts(events: &[Event], session: &str) -> Vec<LogoutEvent> {
    let pick = |e| match e {
        GameEvent::Logout(event) => Some(event),
        _ => None,
    };
    let events = game_events(events, session);
    events.into_iter().filter_map(pick).collect()
}

fn ask(s: &mut Stage, actor: Actor, request: GameRequest) -> Vec<LogoutEvent> {
    s.h.events(1);
    s.request(actor, request);
    logouts(&s.h.events(1), actor.session)
}

fn dropped(events: &[Event]) -> Vec<(String, DropReason)> {
    let pick = |e: &Event| match e {
        Event::Dropped(session, _, reason) => Some((session.clone(), *reason)),
        _ => None,
    };
    events.iter().filter_map(pick).collect()
}

fn cancelled(reason: LogoutCancel) -> Vec<LogoutEvent> {
    vec![LogoutEvent::Cancelled { reason }]
}

fn started(seconds: u8) -> Vec<LogoutEvent> {
    vec![LogoutEvent::Started { seconds }]
}

fn released(s: &mut Stage) -> Vec<Uuid> {
    std::iter::from_fn(|| s.h.releases.try_recv().ok())
        .map(|r| r.character)
        .collect()
}

fn is_here(s: &Stage, actor: Actor) -> bool {
    s.h.sim.gold(actor.character).is_some()
}

#[test]
fn logout_is_refused_in_combat() {
    let mut s = stage(1);
    let a = s.enter("a", near(DUMMY, 2.0));
    let target = s.monster(a);
    s.request(a, GameRequest::StartAttack { target });
    s.run(1);
    s.request(a, GameRequest::StopAttack);
    let refused = |seconds_left| vec![LogoutEvent::InCombat { seconds_left }];
    assert_eq!(ask(&mut s, a, GameRequest::Logout), refused(2));
    s.run(SECOND);
    assert_eq!(ask(&mut s, a, GameRequest::Logout), refused(1));
    s.run(SECOND - 1);
    assert_eq!(ask(&mut s, a, GameRequest::Logout), refused(1));
    s.run(1);
    assert_eq!(ask(&mut s, a, GameRequest::Logout), started(1));
}

#[test]
fn the_countdown_ends_with_a_saved_and_released_character() {
    let mut s = stage(2);
    let a = s.enter("a", near(MERCHANT, 2.0));
    assert_eq!(ask(&mut s, a, GameRequest::Logout), started(2));
    s.run(SECOND);
    // Asking again neither answers nor starts over.
    assert_eq!(ask(&mut s, a, GameRequest::Logout), []);
    s.walk(a, [1.0, 0.0], SECOND as u32 - 1);
    assert!(is_here(&s, a) && released(&mut s).is_empty());

    s.h.tick();
    assert!(!is_here(&s, a));
    assert_eq!(dropped(&s.h.events(1)), [], "not before it is saved");
    s.h.run_jobs();
    let told = dropped(&s.h.events(1));
    assert_eq!(told, [("a".to_owned(), DropReason::LoggedOut)]);
    assert_eq!(released(&mut s), [a.character]);
    assert_eq!(s.h.sim.character_count(), 0);
    let position = s.h.db.get(a.character).position;
    assert!(position.x > near(MERCHANT, 5.0).x, "{position:?}");
}

#[test]
fn the_dead_may_log_out() {
    let mut s = stage(1);
    let a = s.enter_as("a", "arena", MERCHANT, |c| c.hp = 0);
    assert_eq!(ask(&mut s, a, GameRequest::Logout), started(1));
    let told = dropped(&s.run(SECOND));
    assert_eq!(told, [("a".to_owned(), DropReason::LoggedOut)]);
    assert_eq!(s.h.db.get(a.character).hp, 0);
}

#[test]
fn dealing_or_receiving_damage_cancels_the_countdown() {
    let mut s = stage(3);
    let a = s.enter("a", near(DUMMY, 2.0));
    let target = s.monster(a);
    assert_eq!(ask(&mut s, a, GameRequest::Logout), started(3));
    s.request(a, GameRequest::StartAttack { target });
    let events = s.run(1);
    assert_eq!(logouts(&events, "a"), cancelled(LogoutCancel::Combat));

    // The ogre walks here and hits.
    let b = s.enter("b", near(OGRE, 8.0));
    assert_eq!(ask(&mut s, b, GameRequest::Logout), started(3));
    let events = s.run(2 * SECOND);
    assert_eq!(logouts(&events, "b"), cancelled(LogoutCancel::Combat));
    s.run(3 * SECOND);
    assert!(is_here(&s, a) && is_here(&s, b));
    assert!(released(&mut s).is_empty());
}

#[test]
fn a_countdown_can_be_cancelled() {
    let mut s = stage(1);
    let a = s.enter("a", MERCHANT);
    assert_eq!(ask(&mut s, a, GameRequest::CancelLogout), []);
    ask(&mut s, a, GameRequest::Logout);
    s.run(SECOND - 1);
    let answer = ask(&mut s, a, GameRequest::CancelLogout);
    assert_eq!(answer, cancelled(LogoutCancel::Requested));
    s.run(2 * SECOND);
    assert!(is_here(&s, a));
    // The next one takes the full time again.
    assert_eq!(ask(&mut s, a, GameRequest::Logout), started(1));
    s.run(SECOND - 1);
    assert!(is_here(&s, a));
    s.run(1);
    assert!(!is_here(&s, a));
}

#[test]
fn a_portal_cancels_the_countdown() {
    let mut s = stage(3);
    let a = s.enter("a", near(PORTAL, 5.0));
    assert_eq!(ask(&mut s, a, GameRequest::Logout), started(3));
    let events = s.walk(a, [-1.0, 0.0], 15);
    assert_eq!(logouts(&events, "a"), cancelled(LogoutCancel::MapChange));
    assert!(s.h.transfers.try_recv().is_ok());
    // On the way none can be started.
    let answer = ask(&mut s, a, GameRequest::Logout);
    assert_eq!(answer, cancelled(LogoutCancel::MapChange));
}

#[test]
fn a_disconnected_character_can_be_killed() {
    let mut s = stage(4);
    let a = s.enter("a", near(OGRE, 8.0));
    let witness = s.enter("w", near(OGRE, 30.0));
    s.h.detach("a", a.character);
    let events = s.run(4 * SECOND - 1);
    let died = |e: &GameEvent| matches!(e, GameEvent::Died { id, .. } if *id == a.id);
    assert!(game_events(&events, "w").iter().any(died));
    assert!(is_here(&s, a) && released(&mut s).is_empty());
    let events = s.run(2);
    assert_eq!(despawns(&events, witness.session), [a.id]);
    assert_eq!(s.h.db.get(a.character).hp, 0);
    assert_eq!(released(&mut s), [a.character]);
    // And is still dead on return.
    s.h.join(1, "a", a.character, 1);
    assert!(entered(&s.run(1), "a").dead);
}

#[test]
fn a_disconnected_character_stands_still_and_leaves_after_the_time() {
    let mut s = stage(2);
    let a = s.enter("a", near(DUMMY, 2.0));
    let witness = s.enter("w", near(DUMMY, 20.0));
    let target = s.monster(a);
    s.request(a, GameRequest::StartAttack { target });
    s.run(1);
    // In combat, attacking, about to walk and counting down for nothing.
    let inputs = (1..=5).map(|seq| input(seq, [1.0, 0.0])).collect();
    s.h.send_inputs(a.character, "a", inputs);
    s.h.detach("a", a.character);
    let mut events = s.run(2 * SECOND - 1);
    assert!(is_here(&s, a) && released(&mut s).is_empty());
    events.extend(s.run(1));
    assert!(!is_here(&s, a));
    let attacked =
        |e: &GameEvent| matches!(e, GameEvent::Attack { attacker, .. } if *attacker == a.id);
    assert!(!game_events(&events, witness.session).iter().any(attacked));
    assert_eq!(s.h.db.get(a.character).position, near(DUMMY, 2.0));
    assert_eq!(released(&mut s), [a.character]);
    assert_eq!(dropped(&events), [], "nobody is left to be told");
}

#[test]
fn a_disconnect_does_not_shorten_or_follow_a_countdown() {
    let mut s = stage(2);
    let a = s.enter("a", MERCHANT);
    ask(&mut s, a, GameRequest::Logout);
    s.run(SECOND);
    s.h.detach("a", a.character);
    s.run(2 * SECOND - 1);
    assert!(is_here(&s, a));
    s.run(1);
    assert!(!is_here(&s, a));
}

#[test]
fn an_attach_ends_the_wait() {
    let mut s = stage(1);
    let a = s.enter("a", MERCHANT);
    s.h.detach("a", a.character);
    s.run(SECOND / 2);
    s.h.attach(1, "again", a.character, 1);
    assert_eq!(entered(&s.run(1), "again").you, a.id);
    s.run(2 * SECOND);
    assert!(is_here(&s, a) && released(&mut s).is_empty());
}

#[test]
fn an_eviction_ends_the_wait_and_nothing_is_escaped() {
    let mut s = stage(5);
    let a = s.enter("a", near(DUMMY, 2.0));
    let target = s.monster(a);
    s.request(a, GameRequest::StartAttack { target });
    s.run(1);
    s.h.detach("a", a.character);
    s.run(1);
    let (reply, mut evicted) = oneshot::channel();
    let character = a.character;
    s.h.sim
        .handle_control(Control::Evict { character, reply }, s.h.now);
    assert!(evicted.try_recv().is_err(), "answered before the save");
    s.h.run_jobs();
    assert_eq!(evicted.try_recv(), Ok(true));
    assert_eq!(s.h.sim.character_count(), 0);
    assert!(released(&mut s).is_empty(), "world knows");
    // The player is back, and as much in combat as before.
    s.h.join(1, "a", character, 2);
    s.run(1);
    let answer = ask(&mut s, a, GameRequest::Logout);
    assert_eq!(answer, [LogoutEvent::InCombat { seconds_left: 2 }]);
}

#[test]
fn a_shutdown_does_not_wait() {
    let mut s = stage(60);
    let a = s.enter("a", MERCHANT);
    let b = s.enter("b", near(MERCHANT, 3.0));
    s.h.detach("a", a.character);
    ask(&mut s, b, GameRequest::Logout);
    s.h.sim.handle_control(Control::Shutdown, s.h.now);
    s.h.run_jobs();
    assert_eq!(s.h.sim.character_count(), 0);
    let told = dropped(&s.h.events(1));
    assert_eq!(told, [("b".to_owned(), DropReason::Shutdown)]);
}

#[test]
fn a_broken_link_is_a_disconnect_too() {
    // Longer than the time gateways have to come back.
    let mut s = stage(7);
    let a = s.enter("a", MERCHANT);
    s.h.sim.handle_link(FromLink::Closed { link: 1 }, s.h.now);
    s.h.open_link(1, 1000);
    s.run(7 * SECOND - 1);
    assert!(is_here(&s, a));
    s.run(1);
    assert_eq!(released(&mut s), [a.character]);
}

#[test]
fn a_disconnect_cancels_the_trade_at_once() {
    let mut s = stage(2);
    let a = s.enter("a", near(MERCHANT, 2.0));
    let b = s.enter("b", near(MERCHANT, 4.0));
    s.run(1);
    s.trade(a, TradeRequest::Invite { target: b.id });
    let opened = s.trade(b, TradeRequest::Accept { from: a.id });
    assert!(matches!(opened[0], TradeEvent::Opened { .. }));
    s.h.detach("a", a.character);
    let reason = TradeClosed::PartnerLeft;
    let told = trades(&game_events(&s.h.events(1), "b"));
    assert_eq!(told, [TradeEvent::Closed { reason }]);
    assert!(is_here(&s, a));
}

#[test]
fn a_write_under_way_is_finished_during_the_wait() {
    let mut s = stage(1);
    let a = s.enter("a", MERCHANT);
    let sword = s.h.db.give(a.character, "iron_sword", Place::Bag(0));
    s.h.detach("a", a.character);
    s.run(SECOND);
    s.h.join(1, "a", a.character, 1);
    let op = ItemRequest::Equip { item: sword };
    s.request(a, GameRequest::Item { req: 1, op });
    let job = s.h.jobs.try_recv().unwrap();
    s.h.detach("a", a.character);
    s.run(1);
    let result = s.h.db.execute(job);
    s.h.sim.handle_control(Control::Job(result), s.h.now);
    let place = |s: &Stage| {
        s.h.sim
            .inventory(a.character)
            .unwrap()
            .get(sword)
            .unwrap()
            .place
    };
    assert!(matches!(place(&s), Place::Equipped(_)));
    released(&mut s);
    s.run(SECOND);
    assert_eq!(released(&mut s), [a.character]);
}
