//! Portals with exact ticks and a world and a database played by the test:
//! what a character on its way can and cannot do, and every order in which
//! answers can arrive. Real cores and databases are in transfer.rs.

mod common;

use std::time::Duration;

use common::harness::*;
use common::stage::*;
use common::{input, map, map_key_of, skill, Event};
use core_service::persistence::{Job, JobResult, StayId};
use core_service::sim::{Control, FromLink};
use core_service::store::StoreError;
use core_service::world::{TransferCall, TransferOutcome};
use protocol::{
    ActionError, GameEvent, GameRequest, ItemError, ItemRequest, MapId, ShopError, ShopRequest,
    Vec3,
};
use rpc::core::DropReason;
use rules::Place;
use tokio::sync::oneshot;
use uuid::Uuid;

fn moved(epoch: i64) -> TransferOutcome {
    TransferOutcome::Moved {
        core_grpc_addr: "http://elsewhere".into(),
        epoch,
    }
}

fn dropped(events: &[Event]) -> Option<DropReason> {
    events.iter().find_map(|e| match e {
        Event::Dropped(_, _, reason) => Some(*reason),
        _ => None,
    })
}

fn sent_on(events: &[Event]) -> Option<(String, i64, String)> {
    events.iter().find_map(|e| match e {
        Event::Transferred(t) => Some((
            t.core_grpc_addr.clone(),
            t.owner_epoch,
            map_key_of(t.map_id),
        )),
        _ => None,
    })
}

/// Somebody who has just stepped into the portal, with a potion.
fn in_portal(s: &mut Stage) -> (Actor, Uuid) {
    let a = s.enter_as("a", "arena", near(PORTAL, 2.2), |c| c.possessions.gold = 50);
    let potion =
        s.h.db
            .give_stack(a.character, "health_potion", Place::Bag(0), 3);
    s.h.detach("a", a.character);
    s.h.run_jobs();
    s.h.join(1, "a", a.character, 1);
    let id = entered(&s.run(1), "a").you;
    s.h.events(1);
    while s.h.releases.try_recv().is_ok() {}
    (Actor { id, ..a }, potion)
}

fn step_in(s: &mut Stage, a: Actor) {
    for seq in 1..=2 {
        let step = input(seq, [-1.0, 0.0]);
        s.h.send_inputs(a.character, a.session, vec![step]);
        s.h.tick();
    }
}

/// Steps in and lets the save succeed.
fn calling(s: &mut Stage, a: Actor) -> TransferCall {
    step_in(s, a);
    s.h.run_jobs();
    s.h.transfers.try_recv().expect("world is asked")
}

#[test]
fn a_transfer_saves_first_and_then_asks_world() {
    let mut s = Stage::new();
    let (a, _) = in_portal(&mut s);
    step_in(&mut s, a);
    assert!(s.h.transfers.try_recv().is_err(), "not before the save");
    let Ok(Job::Save { save, stay }) = s.h.jobs.try_recv() else {
        panic!("no save")
    };
    assert!((save.position.x - (PORTAL.x + 1.9)).abs() < 1e-3);
    let result = s.h.db.execute(Job::Save { save, stay });
    s.h.sim.handle_control(Control::Job(result), s.h.now);
    let call = s.h.transfers.try_recv().unwrap();
    assert_eq!(
        (call.source_map, call.target_map),
        (map("arena"), map("haven"))
    );
    assert_eq!((call.target, call.epoch), ([0.0, 0.0], 1));
    s.h.events(1);
    s.h.transferred(call.stay, moved(2));
    let to = ("http://elsewhere".into(), 2, "haven".into());
    assert_eq!(sent_on(&s.h.events(1)), Some(to));
    assert_eq!(s.h.sim.character_count(), 0);
    assert!(s.h.jobs.try_recv().is_err(), "nothing is written any more");
    assert!(s.h.releases.try_recv().is_err(), "and nothing released");
}

/// Everything refused with WrongState, and nothing happens to it.
#[test]
fn on_the_way_nothing_can_be_done() {
    let mut s = Stage::with(|d| {
        // An ogre beside the portal.
        let spawner = &mut d.maps.by_key_mut("arena").unwrap().spawner;
        let ogre = spawner
            .iter_mut()
            .find(|s| s.monster == common::monster("ogre"))
            .unwrap();
        ogre.center = [PORTAL.x, PORTAL.z + 6.0];
        d.monsters.by_key_mut("ogre").unwrap().aggro_radius = 0.1;
    });
    let (a, item) = in_portal(&mut s);
    let ogre = s.monster(a);
    let call = calling(&mut s, a);
    let wrong = ActionError::WrongState;
    let action = |events: Vec<GameEvent>| match &events[..] {
        [GameEvent::ActionRejected { reason, .. }] => Some(*reason),
        other => panic!("{other:?}"),
    };
    let requests = [
        GameRequest::StartAttack { target: ogre },
        GameRequest::UseSkill {
            skill: skill("mend"),
            target: None,
        },
        GameRequest::PickUp { drop: ogre },
        GameRequest::Respawn,
    ];
    for request in requests {
        assert_eq!(action(s.ask(a, request)), Some(wrong));
    }
    let ops = [
        ItemRequest::Use { item },
        ItemRequest::Destroy { item },
        ItemRequest::MoveInBag { item, to_slot: 4 },
    ];
    for op in ops {
        assert_eq!(s.item(a, op).0, Err(ItemError::WrongState));
    }
    let op = ShopRequest::Sell {
        npc: ogre,
        item,
        quantity: 1,
    };
    assert_eq!(s.shop(a, op).0, Err(ShopError::WrongState));

    // The ogre is provoked by somebody else, but leaves this one alone.
    let b = s.enter("b", Vec3::new(PORTAL.x, 0.0, PORTAL.z + 8.0));
    s.request(b, GameRequest::StartAttack { target: ogre });
    let events = s.walk(a, [1.0, 0.0], 100);
    let hurt = |e: &GameEvent| matches!(e, GameEvent::Attack { target, .. } if *target == a.id);
    assert!(!game_events(&events, "a").iter().any(hurt));
    let acks: Vec<_> = updates(&events, "a").iter().filter_map(|u| u.ack).collect();
    assert_eq!(
        acks[0].position,
        acks.last().unwrap().position,
        "stands still"
    );

    // Refused by world: everything works again, with nothing changed.
    s.h.transferred(call.stay, TransferOutcome::StillOwner);
    let (result, _) = s.item(a, ItemRequest::MoveInBag { item, to_slot: 4 });
    assert_eq!(result, Ok(()));
    assert_eq!(s.h.sim.gold(a.character), Some(50));
}

#[test]
fn a_refused_player_is_asked_for_again_after_three_seconds() {
    let mut s = Stage::new();
    let (a, _) = in_portal(&mut s);
    let call = calling(&mut s, a);
    s.h.transferred(call.stay, TransferOutcome::StillOwner);
    s.run(58);
    assert!(s.h.transfers.try_recv().is_err());
    s.run(5);
    assert!(s.h.transfers.try_recv().is_ok());
}

#[test]
fn pending_operations_finish_before_the_save() {
    let mut s = Stage::new();
    let (a, item) = in_portal(&mut s);
    for (req, to_slot) in [(1, 5), (2, 6)] {
        let op = ItemRequest::MoveInBag { item, to_slot };
        s.request(a, GameRequest::Item { req, op });
    }
    step_in(&mut s, a);
    for slot in [5, 6] {
        let asked = s.h.asked();
        assert_eq!(asked.len(), 1);
        assert!(s.h.jobs.try_recv().is_err() && s.h.transfers.is_empty());
        s.h.keep(asked);
        let place =
            s.h.sim
                .inventory(a.character)
                .unwrap()
                .get(item)
                .unwrap()
                .place;
        assert_eq!(place, Place::Bag(slot));
    }
    assert!(matches!(s.h.jobs.try_recv(), Ok(Job::Save { .. })));
}

/// The keeper does not answer: after 10 seconds the player goes on.
#[test]
fn a_transfer_is_given_up_when_operations_hang() {
    let mut s = Stage::new();
    let (a, item) = in_portal(&mut s);
    let op = ItemRequest::MoveInBag { item, to_slot: 5 };
    s.request(a, GameRequest::Item { req: 1, op });
    step_in(&mut s, a);
    let asked = s.h.asked();
    (0..198).for_each(|_| s.h.tick());
    let failed = GameEvent::ItemResult {
        req: 1,
        result: Err(ItemError::Failed),
    };
    assert!(game_events(&s.h.events(1), "a").contains(&failed));
    let heal = GameRequest::UseSkill {
        skill: skill("mend"),
        target: None,
    };
    s.request(a, heal.clone());
    let refused = game_events(&s.h.events(1), "a");
    assert_eq!(refused.len(), 1, "still refused");
    (0..3).for_each(|_| s.h.tick());
    s.h.events(1);
    s.request(a, heal);
    assert_eq!(game_events(&s.h.events(1), "a"), [], "free again");
    // It was done all the same.
    s.h.keep(asked);
    let place = s.h.sim.inventory(a.character).unwrap().get(item);
    assert_eq!(place.unwrap().place, Place::Bag(5));
}

#[test]
fn a_failed_save_keeps_the_player_here() {
    let mut s = Stage::new();
    let (a, _) = in_portal(&mut s);
    step_in(&mut s, a);
    let Ok(Job::Save { stay, .. }) = s.h.jobs.try_recv() else {
        panic!("no save")
    };
    let result = Err(StoreError::Unavailable("down".into()));
    let failed = Control::Job(JobResult::Saved { stay, result });
    s.h.sim.handle_control(failed, s.h.now);
    assert!(s.h.transfers.try_recv().is_err());
    let start = updates(&s.run(1), "a")[0].ack.unwrap().position;
    let events = s.walk(a, [0.0, 0.0], 1);
    assert_eq!(updates(&events, "a")[0].ack.unwrap().position, start);
    s.h.send_inputs(a.character, "a", vec![input(9, [1.0, 0.0])]);
    let after = updates(&s.run(1), "a")[0].ack.unwrap().position;
    assert!(after.x > start.x, "it can move");
}

/// While world is asked, nothing may be written: the row could belong to
/// another core already.
#[test]
fn no_periodic_save_while_world_is_asked() {
    let mut s = Stage::new();
    let (a, _) = in_portal(&mut s);
    calling(&mut s, a);
    for _ in 0..100 {
        s.h.now += Duration::from_secs(100);
        s.h.tick();
    }
    assert!(s.h.jobs.try_recv().is_err());
}

#[test]
fn without_an_answer_the_database_decides() {
    for owned in [true, false] {
        let mut s = Stage::new();
        let (a, _) = in_portal(&mut s);
        let call = calling(&mut s, a);
        s.h.events(1);
        s.h.transferred(call.stay, TransferOutcome::Unknown);
        // The first attempt to ask fails.
        let Ok(Job::Owns { stay, .. }) = s.h.jobs.try_recv() else {
            panic!("nobody was asked")
        };
        let result = Err(StoreError::Unavailable("down".into()));
        let failed = Control::Job(JobResult::Owns { stay, result });
        s.h.sim.handle_control(failed, s.h.now);
        if !owned {
            s.h.db.disowned.insert(a.character);
        }
        assert_eq!(s.h.sim.character_count(), 1, "frozen until it is certain");
        let events = s.run(30);
        let gone = (!owned).then_some(DropReason::TransferFailed);
        assert_eq!(dropped(&events), gone);
        assert_eq!(s.h.sim.character_count(), usize::from(owned));
    }
}

#[test]
fn a_lost_character_is_dropped_without_a_save() {
    let mut s = Stage::new();
    let (a, _) = in_portal(&mut s);
    let call = calling(&mut s, a);
    s.h.events(1);
    s.h.transferred(call.stay, TransferOutcome::Lost);
    let reason = dropped(&s.h.events(1));
    assert_eq!(reason, Some(DropReason::TransferFailed));
    assert!(s.h.jobs.try_recv().is_err() && s.h.sim.character_count() == 0);
}

fn admit(
    s: &mut Stage,
    character: Uuid,
    epoch: i64,
) -> oneshot::Receiver<Result<MapId, core_service::sim::AdmitError>> {
    let (reply, answer) = oneshot::channel();
    let admit = Control::Admit {
        character,
        epoch,
        reply,
    };
    s.h.sim.handle_control(admit, s.h.now);
    answer
}

/// Both maps are on this core: it is asked to admit the character while it
/// still has the frozen copy, before world answers.
#[test]
fn a_core_can_hand_a_character_over_to_itself() {
    for outcome in [moved(2), TransferOutcome::Lost, TransferOutcome::Unknown] {
        let mut s = Stage::new();
        let (a, _) = in_portal(&mut s);
        let call = calling(&mut s, a);
        let row = s.h.db.get(a.character);
        (row.map, row.position) = (map("haven"), Vec3::default());
        s.h.events(1);
        let mut admitted = admit(&mut s, a.character, 2);
        s.h.run_jobs();
        assert!(admitted.try_recv().unwrap().is_ok());
        assert_eq!(s.h.events(1), [], "the client is not dropped");
        let success = outcome == moved(2);
        s.h.transferred(call.stay, outcome);
        let events = s.h.events(1);
        if success {
            assert_eq!(sent_on(&events).unwrap().1, 2);
            s.h.attach(1, "a", a.character, 2);
            let w = entered(&s.run(1), "a");
            assert_eq!((w.map, w.position), (map("haven"), Vec3::default()));
            assert_eq!((w.items.len(), w.stats.gold), (1, 50));
        } else {
            assert_eq!(dropped(&events), Some(DropReason::TransferFailed));
        }
        assert_eq!(s.h.sim.character_count(), 1);
    }
}

#[test]
fn a_client_that_leaves_during_a_handover_is_told_nothing() {
    let mut s = Stage::new();
    let (a, _) = in_portal(&mut s);
    let call = calling(&mut s, a);
    let _admitted = admit(&mut s, a.character, 2);
    s.h.run_jobs();
    s.h.events(1);
    s.h.detach("a", a.character);
    s.h.transferred(call.stay, moved(2));
    assert_eq!(s.h.events(1), []);
}

/// Admitted again after a transfer that was never answered.
#[test]
fn a_newer_admission_replaces_a_frozen_copy() {
    let mut s = Stage::new();
    let (a, _) = in_portal(&mut s);
    let call = calling(&mut s, a);
    s.h.transferred(call.stay, TransferOutcome::Unknown);
    s.h.events(1);
    let mut admitted = admit(&mut s, a.character, 2);
    let reason = dropped(&s.h.events(1));
    assert_eq!(reason, Some(DropReason::TransferFailed));
    s.h.run_jobs();
    assert!(admitted.try_recv().unwrap().is_ok());
    // Late answers about the old copy change nothing.
    s.h.transferred(call.stay, moved(2));
    s.h.transferred(call.stay, TransferOutcome::Lost);
    assert_eq!(s.h.sim.character_count(), 1);
    s.h.attach(1, "a", a.character, 2);
    entered(&s.run(1), "a");
}

/// World wants the character while it is asked for a transfer: it is saved
/// at the old epoch, which the database refuses if it has been moved.
#[test]
fn eviction_during_a_transfer_is_answered() {
    let mut s = Stage::new();
    let (a, _) = in_portal(&mut s);
    let call = calling(&mut s, a);
    let (reply, mut evicted) = oneshot::channel();
    let character = a.character;
    let evict = Control::Evict { character, reply };
    s.h.sim.handle_control(evict, s.h.now);
    assert!(evicted.try_recv().is_err());
    let Ok(Job::Save { stay, .. }) = s.h.jobs.try_recv() else {
        panic!("no save")
    };
    let result = Err(StoreError::NotOwner);
    let refused = Control::Job(JobResult::Saved { stay, result });
    s.h.sim.handle_control(refused, s.h.now);
    assert!(evicted.try_recv().is_ok());
    s.h.transferred(call.stay, moved(2));
    assert_eq!(s.h.sim.character_count(), 0);
}

#[test]
fn a_link_that_breaks_during_a_transfer() {
    let mut s = Stage::new();
    let (a, _) = in_portal(&mut s);
    let call = calling(&mut s, a);
    let link = FromLink::Closed { link: 1 };
    s.h.sim.handle_link(link, s.h.now);
    s.h.transferred(call.stay, moved(2));
    assert_eq!(s.h.sim.character_count(), 0);
}

#[test]
fn the_dead_and_the_disconnected_stay() {
    let mut s = Stage::new();
    s.enter_as("dead", "arena", PORTAL, |c| c.hp = 0);
    let a = s.enter("a", near(PORTAL, 5.0));
    s.run(5);
    assert!(s.h.transfers.try_recv().is_err());
    let _ = a;
}

// ---------------------------------------------------------------- timers ---

/// Two cores with one database, ticking together.
struct Cores {
    stages: [Stage; 2],
    here: usize,
    epoch: i64,
    clock: u32,
    saved_at: u32,
    character: Uuid,
}

impl Cores {
    fn new() -> Self {
        let mut stages = [Stage::new(), Stage::new()];
        let character = Uuid::new_v4();
        let db = &mut stages[0].h.db;
        db.insert(character, "arena", Vec3::new(-20.0, 0.0, 0.0), 100);
        db.get(character).xp = 10_000_000;
        stages[0].h.join(1, "a", character, 1);
        Self {
            stages,
            here: 0,
            epoch: 1,
            clock: 0,
            saved_at: 0,
            character,
        }
    }

    fn run(&mut self, ticks: u32) -> Vec<Event> {
        let mut events = Vec::new();
        for _ in 0..ticks {
            self.clock += 1;
            for (n, stage) in self.stages.iter_mut().enumerate() {
                let new = stage.run(1);
                if n == self.here {
                    events.extend(new);
                }
            }
        }
        events
    }

    /// Goes to the other core, `delay` ticks after being saved.
    fn change(&mut self, delay: u32) {
        let from = &mut self.stages[self.here].h;
        from.detach("a", self.character);
        from.run_jobs();
        self.saved_at = self.clock;
        let mut row = from.db.get(self.character).clone();
        self.run(delay);
        // What the database would say.
        row.last_save.id += 1000 * (self.epoch + 1);
        row.last_save.age = Some((self.clock - self.saved_at) * Duration::from_millis(50));
        self.here = 1 - self.here;
        self.epoch += 1;
        let to = &mut self.stages[self.here].h;
        to.db.characters.insert(self.character, row);
        to.join(1, "a", self.character, self.epoch);
    }

    fn position(&mut self) -> Vec3 {
        let stage = &mut self.stages[self.here];
        stage.h.events(1);
        stage.h.attach(1, "a", self.character, self.epoch);
        entered(&stage.h.events(1), "a").position
    }
}

/// Going back and forth between cores, a skill is never ready earlier than
/// for somebody who stays.
#[test]
fn changing_cores_does_not_shorten_cooldowns() {
    let mut c = Cores::new();
    c.run(1);
    let mut used = Vec::new();
    for step in 0..2500 {
        let skill = skill("mend");
        let request = GameRequest::UseSkill {
            skill,
            target: None,
        };
        let stage = &mut c.stages[c.here];
        stage.h.game(c.character, "a", request);
        let events = game_events(&c.run(1), "a");
        if events
            .iter()
            .any(|e| matches!(e, GameEvent::SkillUsed { .. }))
        {
            used.push(c.clock);
        }
        // Changing all the time would keep every timer at its maximum.
        if fastrand::u32(..400) == 0 || step == 20 {
            c.change(fastrand::u32(..10));
        }
    }
    assert!(used.len() >= 3, "{used:?}");
    assert!(used.windows(2).all(|w| w[1] - w[0] >= 300), "{used:?}");
}

#[test]
fn changing_cores_does_not_refill_the_movement_bank() {
    let mut c = Cores::new();
    for _ in 0..40 {
        let burst: Vec<_> = (1..=8).map(|seq| input(seq, [1.0, 0.0])).collect();
        let stage = &mut c.stages[c.here];
        for part in burst.chunks(4) {
            stage.h.send_inputs(c.character, "a", part.to_vec());
        }
        c.run(1);
        c.change(fastrand::u32(..3));
    }
    let travelled = c.position().x + 20.0;
    let allowed = (c.clock + 8) as f32 * 0.3;
    assert!(
        travelled <= allowed + 0.01,
        "{travelled} m in {} ticks, allowed {allowed}",
        c.clock
    );
    assert!(travelled > 5.0, "{travelled}");
}

/// Coming back to a core that still knows the timers does not help either,
/// if the character has been elsewhere since.
#[test]
fn old_timers_are_not_used_after_a_visit_elsewhere() {
    let mut c = Cores::new();
    c.run(1);
    c.change(0);
    c.run(310);
    let request = || GameRequest::UseSkill {
        skill: skill("mend"),
        target: None,
    };
    let used = |events: &[Event]| {
        let events = game_events(events, "a");
        events
            .iter()
            .any(|e| matches!(e, GameEvent::SkillUsed { .. }))
    };
    let character = c.character;
    c.stages[1].h.game(character, "a", request());
    assert!(used(&c.run(1)));
    c.change(0);
    c.stages[0].h.game(character, "a", request());
    assert!(!used(&c.run(1)), "the first core never saw it being used");
    c.run(300);
    c.stages[0].h.game(character, "a", request());
    assert!(used(&c.run(1)));
}

/// A stay id is all that ties an answer to a character.
#[test]
fn answers_for_unknown_stays_are_ignored() {
    let mut s = Stage::new();
    let (a, _) = in_portal(&mut s);
    let call = calling(&mut s, a);
    for (character, instance) in [
        (Uuid::new_v4(), call.stay.instance),
        (a.character, call.stay.instance + 1),
    ] {
        let stay = StayId {
            character,
            instance,
        };
        s.h.transferred(stay, moved(9));
        s.h.transferred(stay, TransferOutcome::Lost);
    }
    assert_eq!(s.h.sim.character_count(), 1);
}
