//! Combat, monsters and loot with exact ticks and a database played by the
//! test. The same things over real gRPC and PostgreSQL are in gameplay.rs.

mod common;

use common::harness::*;
use common::{data_dir, input, item, Event};
use core_service::persistence::Job;
use core_service::sim::Control;
use gamedata::GameData;
use protocol::{
    ActionError, ActionKind, EnteredWorld, EntityId, EntityKind, GameEvent, GameRequest, ItemError,
    ItemId, ItemRequest, ServerMsg, Vec3,
};
use rules::Place;
use tokio::sync::oneshot;
use uuid::Uuid;

const DUMMY: Vec3 = Vec3::new(-60.0, 0.0, -60.0);
const OGRE: Vec3 = Vec3::new(60.0, 0.0, -60.0);
const WOLF: Vec3 = Vec3::new(60.0, 0.0, 60.0);
const SKILL: &str = "power_strike";

/// Everybody is on link 1; the session name of a player is given.
struct Arena {
    h: Harness,
}

impl Arena {
    fn new() -> Self {
        Self::with(|_| {})
    }

    fn with(change: impl FnOnce(&mut GameData)) -> Self {
        let mut data = GameData::load(data_dir()).unwrap();
        data.maps
            .retain(|map| map.key == "arena" || map.key == "meadow");
        change(&mut data);
        let mut h = Harness::with_data(&data);
        h.open_link(1, 1_000_000);
        Self { h }
    }

    fn enter(&mut self, session: &str, position: Vec3, hp: i32) -> Uuid {
        let character = Uuid::new_v4();
        self.h.db.insert(character, "arena", position, hp);
        self.h.join(1, session, character, 1);
        character
    }

    /// Runs ticks (with a working database) and returns what was sent.
    fn run(&mut self, ticks: usize) -> Vec<Event> {
        for _ in 0..ticks {
            self.h.tick();
            self.h.run_jobs();
        }
        self.h.events(1)
    }

    /// Runs until `check` finds something among the events of `session`.
    fn until<T>(
        &mut self,
        session: &str,
        limit: usize,
        check: impl Fn(&GameEvent) -> Option<T>,
    ) -> (usize, T) {
        for tick in 1..=limit {
            let events = self.run(1);
            if let Some(found) = game_events(&events, session).iter().find_map(&check) {
                return (tick, found);
            }
        }
        panic!("nothing happened in {limit} ticks");
    }

    fn attack(&mut self, character: Uuid, session: &str, target: EntityId) {
        self.h
            .game(character, session, GameRequest::StartAttack { target });
    }

    fn skill(&mut self, character: Uuid, session: &str, skill: &str, target: EntityId) {
        self.h.game(
            character,
            session,
            GameRequest::UseSkill {
                skill: common::skill(skill),
                target: Some(target),
            },
        );
    }

    /// Sends a request and returns why it was refused, if it was.
    fn refusal(
        &mut self,
        character: Uuid,
        session: &str,
        request: GameRequest,
    ) -> Option<(ActionKind, ActionError)> {
        self.h.events(1);
        self.h.game(character, session, request);
        self.h.run_jobs();
        game_events(&self.h.events(1), session)
            .iter()
            .find_map(|e| match e {
                GameEvent::ActionRejected { action, reason } => Some((*action, *reason)),
                _ => None,
            })
    }
}

fn near(p: Vec3, dx: f32) -> Vec3 {
    Vec3::new(p.x + dx, 0.0, p.z)
}

fn monster(events: &[Event], session: &str) -> EntityId {
    let is_monster = |s: &protocol::EntitySpawn| matches!(s.kind, EntityKind::Monster { .. });
    spawned(events, session)
        .into_iter()
        .find(is_monster)
        .expect("a monster in view")
        .id
}

fn loot(events: &[Event], session: &str) -> Vec<(EntityId, ItemId, bool)> {
    let pick = |s: protocol::EntitySpawn| match s.kind {
        EntityKind::Loot { item, yours } => Some((s.id, item, yours)),
        _ => None,
    };
    spawned(events, session)
        .into_iter()
        .filter_map(pick)
        .collect()
}

fn attacks(events: &[Event], session: &str, by: EntityId) -> Vec<(u32, u32)> {
    let pick = |e: GameEvent| match e {
        GameEvent::Attack {
            attacker,
            damage,
            target_hp,
            ..
        } if attacker == by => Some((damage, target_hp)),
        _ => None,
    };
    game_events(events, session)
        .into_iter()
        .filter_map(pick)
        .collect()
}

fn position_of(events: &[Event], session: &str, id: EntityId) -> Option<Vec3> {
    updates(events, session)
        .iter()
        .rev()
        .find_map(|u| u.entities.iter().find(|e| e.id == id).map(|e| e.position))
}

fn tough(data: &mut GameData) {
    data.monsters.by_key_mut("dummy").unwrap().max_hp = 100_000;
}

#[test]
fn auto_attack_keeps_its_interval_and_range() {
    let mut a = Arena::with(tough);
    let c = a.enter("a", near(DUMMY, 2.7), 100);
    let start = a.run(1);
    let (me, dummy) = (entered(&start, "a").you, monster(&start, "a"));
    a.attack(c, "a", dummy);
    assert!(
        attacks(&a.run(60), "a", me).is_empty(),
        "out of range just waits"
    );
    a.h.send_inputs(c, "a", vec![input(1, [-1.0, 0.0])]);
    let mut hits = Vec::new();
    for tick in 0..100 {
        for (damage, _) in attacks(&a.run(1), "a", me) {
            assert!((4..=6).contains(&damage), "5 x 0.85..1.15, rounded");
            hits.push(tick);
        }
    }
    assert_eq!(hits, [0, 24, 48, 72, 96], "every 1200 ms");
    // Stopping and starting again does not make it faster.
    for _ in 0..10 {
        a.h.game(c, "a", GameRequest::StopAttack);
        a.attack(c, "a", dummy);
        assert!(attacks(&a.run(1), "a", me).is_empty());
    }
    a.h.game(c, "a", GameRequest::StopAttack);
    assert!(attacks(&a.run(60), "a", me).is_empty());
}

#[test]
fn skill_cooldown_range_and_multiplier() {
    let mut a = Arena::with(tough);
    let c = a.enter("a", near(DUMMY, 2.0), 100);
    let far = a.enter("far", near(DUMMY, 3.0), 100);
    let start = a.run(1);
    let (me, dummy) = (entered(&start, "a").you, monster(&start, "a"));
    a.skill(c, "a", SKILL, dummy);
    let events = a.run(1);
    let hit = attacks(&events, "a", me);
    assert!(
        hit.len() == 1 && (11..=14).contains(&hit[0].0),
        "12.5 x 0.85..1.15: {hit:?}"
    );
    assert_eq!(attacks(&events, "far", me), hit, "bystanders see it too");
    let use_skill = |skill: &str| GameRequest::UseSkill {
        skill: common::skill(skill),
        target: Some(dummy),
    };
    let cooldown = Some((ActionKind::UseSkill, ActionError::OnCooldown));
    assert_eq!(a.refusal(c, "a", use_skill(SKILL)), cooldown);
    a.run(118);
    assert_eq!(a.refusal(c, "a", use_skill(SKILL)), cooldown);
    a.run(1);
    assert_eq!(
        a.refusal(c, "a", use_skill(SKILL)),
        None,
        "ready after 6000 ms"
    );
    let refused = |reason| Some((ActionKind::UseSkill, reason));
    assert_eq!(
        a.refusal(c, "a", use_skill("nonsense")),
        refused(ActionError::UnknownSkill)
    );
    assert_eq!(
        a.refusal(far, "far", use_skill(SKILL)),
        refused(ActionError::OutOfRange)
    );
    a.run(1);
}

#[test]
fn invalid_targets_and_states_are_refused() {
    let mut a = Arena::new();
    let c = a.enter("a", near(DUMMY, 2.0), 100);
    a.enter("b", near(DUMMY, 1.0), 100);
    let dead = a.enter("dead", near(DUMMY, 1.5), 0);
    let start = a.run(1);
    let (me, other, dummy) = (
        entered(&start, "a").you,
        entered(&start, "b").you,
        monster(&start, "a"),
    );
    let skill = |target| GameRequest::UseSkill {
        skill: common::skill(SKILL),
        target: Some(target),
    };
    for target in [
        me,
        other,
        EntityId(0),
        EntityId(999_999),
        EntityId(u32::MAX),
    ] {
        let invalid = |action| Some((action, ActionError::InvalidTarget));
        assert_eq!(
            a.refusal(c, "a", GameRequest::StartAttack { target }),
            invalid(ActionKind::StartAttack)
        );
        assert_eq!(
            a.refusal(c, "a", skill(target)),
            invalid(ActionKind::UseSkill)
        );
        assert_eq!(
            a.refusal(c, "a", GameRequest::PickUp { drop: target }),
            invalid(ActionKind::PickUp)
        );
    }
    let wrong = |action| Some((action, ActionError::WrongState));
    assert_eq!(
        a.refusal(c, "a", GameRequest::Respawn),
        wrong(ActionKind::Respawn),
        "alive"
    );
    assert_eq!(
        a.refusal(dead, "dead", GameRequest::StartAttack { target: dummy }),
        wrong(ActionKind::StartAttack)
    );
    assert_eq!(
        a.refusal(dead, "dead", skill(dummy)),
        wrong(ActionKind::UseSkill)
    );
    assert_eq!(
        a.refusal(dead, "dead", GameRequest::PickUp { drop: dummy }),
        wrong(ActionKind::PickUp)
    );
    // A monster too far away to be seen.
    let ogre = a.enter("c", near(OGRE, -40.0), 100);
    let ogre_id = monster(&a.run(1), "c");
    let unseen = GameRequest::StartAttack { target: ogre_id };
    assert_eq!(
        a.refusal(c, "a", unseen),
        Some((ActionKind::StartAttack, ActionError::InvalidTarget))
    );
    a.h.detach("c", ogre);
}

#[test]
fn a_kill_drops_loot_for_the_one_who_did_most() {
    let mut a = Arena::with(|d| d.monsters.by_key_mut("dummy").unwrap().max_hp = 25);
    let strong = a.enter("strong", near(DUMMY, 2.0), 100);
    let weak = a.enter("weak", near(DUMMY, -2.0), 100);
    let sword = a.h.db.give(strong, "wolf_fang_blade", Place::Equipped(0));
    a.h.detach("strong", strong);
    let killer = entered(&a.run(1), "weak").you;
    a.h.join(1, "strong", strong, 2);
    let start = a.run(1);
    let entry = entered(&start, "strong");
    assert_eq!((entry.items[0].id, entry.stats.attack), (sword, 20));
    let dummy = monster(&start, "strong");
    a.attack(strong, "strong", dummy); // 17..23
    a.run(1);
    a.attack(weak, "weak", dummy); // 4..6 per hit, the last one
    let mut events = Vec::new();
    a.h.game(strong, "strong", GameRequest::StopAttack);
    for _ in 0..80 {
        events.extend(a.run(1));
        if !loot(&events, "weak").is_empty() {
            break;
        }
    }
    let seen = game_events(&events, "strong");
    let died = seen
        .iter()
        .position(|e| {
            *e == GameEvent::Died {
                id: dummy,
                killer: Some(killer),
            }
        })
        .unwrap();
    let gone = seen
        .iter()
        .position(|e| *e == GameEvent::Despawn { id: dummy })
        .unwrap();
    assert!(matches!(seen[died - 1], GameEvent::Attack { target_hp: 0, .. }) && died < gone);
    let mut items: Vec<_> = loot(&events, "strong")
        .into_iter()
        .map(|l| (l.1, l.2))
        .collect();
    items.sort();
    assert_eq!(
        items,
        [(item("rusty_sword"), true), (item("wolf_pelt"), true)]
    );
    let drops = loot(&events, "weak");
    assert!(drops.len() == 2 && drops.iter().all(|l| !l.2), "not theirs");
    let pick_up = GameRequest::PickUp { drop: drops[0].0 };
    assert_eq!(
        a.refusal(weak, "weak", pick_up),
        Some((ActionKind::PickUp, ActionError::NotYours))
    );
}

/// Kills the dummy and returns the drops.
fn hunt(
    a: &mut Arena,
    character: Uuid,
    session: &str,
    dummy: EntityId,
) -> Vec<(EntityId, ItemId, bool)> {
    a.attack(character, session, dummy);
    let mut events = Vec::new();
    for _ in 0..120 {
        events.extend(a.run(1));
        let drops = loot(&events, session);
        if !drops.is_empty() {
            return drops;
        }
    }
    panic!("the dummy did not die");
}

#[test]
fn pick_up_only_after_the_commit_and_only_once() {
    let mut a = Arena::new();
    let c = a.enter("a", near(DUMMY, 2.0), 100);
    let dummy = monster(&a.run(1), "a");
    let drops = hunt(&mut a, c, "a", dummy);
    let (drop, ..) = drops[0];
    a.h.game(c, "a", GameRequest::PickUp { drop });
    a.h.game(c, "a", GameRequest::PickUp { drop });
    a.h.tick();
    let events = game_events(&a.h.events(1), "a");
    let busy = GameEvent::ActionRejected {
        action: ActionKind::PickUp,
        reason: ActionError::Busy,
    };
    assert_eq!(events, [busy], "nothing else before the commit");
    let Ok(Job::Write { write, .. }) = &a.h.jobs.try_recv() else {
        panic!("no write")
    };
    assert_eq!(write.items.len(), 1);
    assert_eq!(a.h.sim.inventory(c).unwrap().items().count(), 0);
}

#[test]
fn pick_up_range_expiry_and_a_full_bag() {
    let mut a = Arena::new();
    let c = a.enter("a", near(DUMMY, 2.0), 100);
    for slot in 0..29 {
        a.h.db.give(c, "wolf_pelt", Place::Bag(slot));
    }
    a.h.detach("a", c);
    a.run(1);
    a.h.join(1, "a", c, 2);
    let dummy = monster(&a.run(1), "a");
    let drops = hunt(&mut a, c, "a", dummy);
    // Take one, which fills the bag.
    a.h.game(c, "a", GameRequest::PickUp { drop: drops[0].0 });
    let events = game_events(&a.run(2), "a");
    let GameEvent::InventoryChanged { upserts, removed } = &events[0] else {
        panic!("{events:?}")
    };
    assert_eq!(
        (
            upserts.len(),
            upserts[0].slot,
            upserts[0].template,
            removed.len()
        ),
        (1, 29, drops[0].1, 0)
    );
    assert!(events.contains(&GameEvent::Despawn { id: drops[0].0 }));
    let other = GameRequest::PickUp { drop: drops[1].0 };
    assert_eq!(
        a.refusal(c, "a", other.clone()),
        Some((ActionKind::PickUp, ActionError::BagFull))
    );
    // Walk 4 metres away.
    for seq in 1..=16 {
        a.h.send_inputs(c, "a", vec![input(seq, [1.0, 0.0])]);
        a.run(1);
    }
    assert_eq!(
        a.refusal(c, "a", other.clone()),
        Some((ActionKind::PickUp, ActionError::OutOfRange))
    );
    // Drops live 6 seconds here.
    let (tick, ()) = a.until("a", 120, |e| {
        (*e == GameEvent::Despawn { id: drops[1].0 }).then_some(())
    });
    assert_eq!(tick + 2 + 16, 120);
    assert_eq!(
        a.refusal(c, "a", other),
        Some((ActionKind::PickUp, ActionError::InvalidTarget))
    );
}

#[test]
fn a_failed_pick_up_gives_the_drop_back() {
    let mut a = Arena::new();
    let c = a.enter("a", near(DUMMY, 2.0), 100);
    let dummy = monster(&a.run(1), "a");
    let (drop, ..) = hunt(&mut a, c, "a", dummy)[0];
    a.h.game(c, "a", GameRequest::PickUp { drop });
    let Ok(Job::Write {
        stays,
        write,
        drop: picked,
    }) = a.h.jobs.try_recv()
    else {
        panic!("no write")
    };
    // The database is slow: a drop being picked up does not expire.
    assert!(!game_events(&a.run(150), "a").contains(&GameEvent::Despawn { id: drop }));
    let failed = core_service::persistence::JobResult::Written {
        stays,
        op: write.op,
        drop: picked,
        result: Err(core_service::store::StoreError::Unavailable("down".into())),
    };
    a.h.sim
        .handle_control(core_service::sim::Control::Job(failed), a.h.now);
    let busy = GameEvent::ActionRejected {
        action: ActionKind::PickUp,
        reason: ActionError::Busy,
    };
    assert_eq!(game_events(&a.h.events(1), "a"), [busy]);
    a.h.game(c, "a", GameRequest::PickUp { drop });
    a.run(1);
    assert_eq!(a.h.sim.inventory(c).unwrap().items().count(), 1);
}

#[test]
fn a_monster_respawns_after_its_timer() {
    let mut a = Arena::new();
    let c = a.enter("a", near(DUMMY, 2.0), 100);
    let dummy = monster(&a.run(1), "a");
    assert_eq!(a.h.sim.monster_count(), 4);
    hunt(&mut a, c, "a", dummy);
    assert_eq!(a.h.sim.monster_count(), 3);
    let (tick, id) = a.until("a", 60, |e| match e {
        GameEvent::Spawn(s)
            if matches!(
                s.kind,
                EntityKind::Monster {
                    hp: 12,
                    max_hp: 12,
                    ..
                }
            ) =>
        {
            Some(s.id)
        }
        _ => None,
    });
    assert!(
        tick == 40 && id != dummy,
        "2 seconds, as a new entity: {tick}"
    );
}

#[test]
fn death_respawn_and_what_the_dead_cannot_do() {
    let mut a = Arena::new();
    let c = a.enter("a", near(OGRE, 5.0), 100);
    a.enter("b", near(OGRE, 30.0), 100);
    let start = a.run(1);
    let (me, ogre) = (entered(&start, "a").you, monster(&start, "a"));
    a.attack(c, "a", ogre);
    let mut events = Vec::new();
    while !game_events(&events, "a").contains(&GameEvent::Died {
        id: me,
        killer: Some(ogre),
    }) {
        events.extend(a.run(1));
    }
    let hits = attacks(&events, "a", ogre);
    assert!(
        hits.len() == 2 && hits[1].1 == 0 && (51..=69).contains(&hits[0].0),
        "{hits:?}"
    );
    assert!(game_events(&events, "b").contains(&GameEvent::Died {
        id: me,
        killer: Some(ogre)
    }));

    // Dead: no attacks, no movement, no regeneration, and the ogre leaves.
    let before = updates(&events, "a").last().unwrap().ack.unwrap().position;
    a.h.send_inputs(c, "a", vec![input(1, [1.0, 0.0])]);
    let events = a.run(300);
    assert!(attacks(&events, "a", me).is_empty() && attacks(&events, "a", ogre).is_empty());
    let ack = updates(&events, "a").last().unwrap().ack.unwrap();
    assert_eq!((ack.input_seq, ack.position), (1, before));
    assert!(!game_events(&events, "a")
        .iter()
        .any(|e| matches!(e, GameEvent::Health { id, .. } if *id == me)));

    assert_eq!(a.refusal(c, "a", GameRequest::Respawn), None);
    let events = a.run(1);
    let respawned = |session| {
        game_events(&events, session)
            .into_iter()
            .find_map(|e| match e {
                GameEvent::Respawned { id, position, hp } if id == me => Some((position, hp)),
                _ => None,
            })
    };
    let (position, hp) = respawned("a").unwrap();
    assert!(hp == 60 && collision::distance(position, Vec3::default()) <= 2.0);
    assert_eq!(
        respawned("b"),
        Some((position, hp)),
        "seen by those who saw the body"
    );
    assert_eq!(updates(&events, "a")[0].ack.unwrap().position, position);
    a.h.send_inputs(c, "a", vec![input(2, [1.0, 0.0])]);
    assert!(
        updates(&a.run(1), "a")[0].ack.unwrap().position.x > position.x,
        "can move again"
    );
}

#[test]
fn regeneration_starts_out_of_combat() {
    let mut a = Arena::with(tough);
    let c = a.enter("a", near(DUMMY, 2.0), 95);
    let start = a.run(1);
    let (me, dummy) = (entered(&start, "a").you, monster(&start, "a"));
    a.skill(c, "a", SKILL, dummy);
    let health = |e: &GameEvent| match e {
        GameEvent::Health {
            id,
            hp,
            max_hp: 100,
        } if *id == me => Some(*hp),
        _ => None,
    };
    assert_eq!(
        a.until("a", 200, health),
        (160, 97),
        "8 seconds after the last hit"
    );
    assert_eq!(a.until("a", 200, health), (100, 99), "then every 5 seconds");
    assert_eq!(
        a.until("a", 200, health),
        (100, 100),
        "not beyond the maximum"
    );
    assert!(!game_events(&a.run(300), "a")
        .iter()
        .any(|e| health(e).is_some()));
}

#[test]
fn a_wolf_chases_around_the_wall_and_never_through_it() {
    let mut a = Arena::new();
    let world = collision::CollisionWorld::new(&GameData::load(data_dir()).unwrap().maps["arena"]);
    // Right behind the wall, 8.5 m from the wolf.
    let c = a.enter("a", Vec3::new(60.0, 0.0, 51.5), 100);
    let start = a.run(1);
    let (me, wolf) = (entered(&start, "a").you, monster(&start, "a"));
    let mut last = spawned(&start, "a")
        .into_iter()
        .find(|s| s.id == wolf)
        .unwrap()
        .position;
    let mut bitten = None;
    for tick in 0..200 {
        let events = a.run(1);
        if let Some(p) = position_of(&events, "a", wolf) {
            assert!(world.is_free(p, 0.5), "in a wall: {p:?}");
            assert!(
                collision::distance(p, last) <= 4.5 * 0.05 + 1e-3,
                "too fast: {last:?} -> {p:?}"
            );
            last = p;
        }
        if !attacks(&events, "a", wolf).is_empty() {
            bitten = Some(tick);
            break;
        }
    }
    // Around the wall it is about 13 m, 3 seconds.
    assert!(bitten.is_some_and(|t| (40..100).contains(&t)), "{bitten:?}");
    // It faces its victim.
    let events = a.run(5);
    let entity = updates(&events, "a")
        .iter()
        .flat_map(|u| u.entities.clone())
        .rfind(|e| e.id == wolf);
    if let Some(e) = entity {
        let me_at = updates(&events, "a").last().unwrap().ack.unwrap().position;
        let wanted = (me_at.x - e.position.x).atan2(me_at.z - e.position.z);
        assert!(
            (e.yaw - wanted).abs() < 0.1,
            "{} instead of {wanted}",
            e.yaw
        );
    }
    a.h.detach("a", c);
    let _ = me;
}

#[test]
fn a_wolf_gives_up_goes_home_and_heals() {
    let mut a = Arena::new();
    let c = a.enter("a", Vec3::new(60.0, 0.0, 66.0), 100);
    let start = a.run(1);
    let (me, wolf) = (entered(&start, "a").you, monster(&start, "a"));
    a.attack(c, "a", wolf);
    // Fight a little, then run along x until it turns around.
    let mut seq = 0;
    let mut healed = None;
    let mut farthest: f32 = 0.0;
    let mut at = WOLF;
    for tick in 0..400 {
        if tick > 40 {
            seq += 1;
            // Slower than the wolf, so that it stays close and gets hurt.
            a.h.send_inputs(c, "a", vec![input(seq, [-0.7, 0.0])]);
        }
        let events = a.run(1);
        at = position_of(&events, "a", wolf).unwrap_or(at);
        farthest = farthest.max(collision::distance(at, WOLF));
        let full = GameEvent::Health {
            id: wolf,
            hp: 40,
            max_hp: 40,
        };
        if game_events(&events, "a").contains(&full) {
            healed = Some(tick);
            break;
        }
        if game_events(&events, "a")
            .iter()
            .any(|e| matches!(e, GameEvent::Died { .. }))
        {
            // Rolls differ; the wolf or the player may die first. Try again.
            return a_wolf_gives_up_goes_home_and_heals();
        }
    }
    assert!(
        healed.is_some() && (25.0..25.5).contains(&farthest),
        "{healed:?} at {farthest}"
    );
    // On the way home it cannot be hurt or provoked.
    let skill = GameRequest::UseSkill {
        skill: common::skill(SKILL),
        target: Some(wolf),
    };
    assert_eq!(
        a.refusal(c, "a", skill),
        Some((ActionKind::UseSkill, ActionError::InvalidTarget))
    );
    let mut events = Vec::new();
    for _ in 0..200 {
        let now = a.run(1);
        at = position_of(&now, "a", wolf).unwrap_or(at);
        events.extend(now);
    }
    assert!(attacks(&events, "a", wolf).is_empty() && attacks(&events, "a", me).is_empty());
    assert!(collision::distance(at, WOLF) < 0.1, "{at:?}");
}

#[test]
fn being_hit_provokes_and_a_leaving_target_is_forgotten() {
    // Aggro radius smaller than the reach of a player.
    let mut a = Arena::with(|d| d.monsters.by_key_mut("wolf").unwrap().aggro_radius = 1.0);
    let c = a.enter("a", near(WOLF, 2.4), 100);
    let start = a.run(1);
    let wolf = monster(&start, "a");
    a.enter("b", near(WOLF, 20.0), 100);
    assert!(
        attacks(&a.run(40), "a", wolf).is_empty(),
        "too far to notice"
    );
    a.skill(c, "a", SKILL, wolf);
    let bite = |e: &GameEvent| {
        matches!(e, GameEvent::Attack { attacker, .. } if *attacker == wolf).then_some(())
    };
    a.until("a", 40, bite);
    a.h.detach("a", c);
    let healed = |e: &GameEvent| {
        matches!(e, GameEvent::Health { id, hp: 40, .. } if *id == wolf).then_some(())
    };
    a.until("b", 5, healed);
}

#[test]
fn monsters_and_loot_respect_the_view_distance() {
    let mut a = Arena::new();
    let c = a.enter("a", near(DUMMY, 2.0), 100);
    let start = a.enter("edge", near(DUMMY, 47.0), 100);
    a.enter("out", near(DUMMY, 50.0), 100);
    let events = a.run(1);
    let dummy = monster(&events, "edge");
    assert!(spawned(&events, "out")
        .iter()
        .all(|s| !matches!(s.kind, EntityKind::Monster { .. })));
    a.attack(c, "a", dummy);
    let events = a.run(80);
    assert_eq!(loot(&events, "edge").len(), 2);
    assert!(loot(&events, "out").is_empty());
    let about_dummy = |e: &GameEvent| matches!(e, GameEvent::Died { id, .. } | GameEvent::Despawn { id } if *id == dummy);
    assert!(!game_events(&events, "out").iter().any(about_dummy));
    // They see the player "a", 48 m away, hitting something.
    assert!(game_events(&events, "out")
        .iter()
        .any(|e| matches!(e, GameEvent::Attack { .. })));
    // Walking away makes loot disappear.
    for seq in 1..=16 {
        a.h.send_inputs(start, "edge", vec![input(seq, [1.0, 0.0])]);
        a.h.tick();
    }
    let gone = game_events(&a.h.events(1), "edge");
    assert!(
        gone.iter()
            .filter(|e| matches!(e, GameEvent::Despawn { .. }))
            .count()
            >= 2,
        "{gone:?}"
    );
}

#[test]
fn item_requests_are_serialized_and_bounded() {
    let mut a = Arena::new();
    let c = a.enter("a", near(DUMMY, 2.0), 100);
    let item = a.h.db.give(c, "wolf_pelt", Place::Bag(0));
    a.h.detach("a", c);
    a.run(1);
    a.h.join(1, "a", c, 2);
    a.run(1);
    for req in 1..=20u16 {
        let op = ItemRequest::MoveInBag { item, to_slot: req };
        a.h.game(
            c,
            "a",
            GameRequest::Item {
                req: req.into(),
                op,
            },
        );
    }
    let results = |events: Vec<Event>| -> Vec<(u32, Result<(), ItemError>)> {
        let pick = |e: GameEvent| match e {
            GameEvent::ItemResult { req, result } => Some((req, result)),
            _ => None,
        };
        game_events(&events, "a")
            .into_iter()
            .filter_map(pick)
            .collect()
    };
    // One is being written, eight wait, the rest is refused at once.
    let busy: Vec<_> = (10..=20).map(|r| (r, Err(ItemError::Busy))).collect();
    assert_eq!(results(a.h.events(1)), busy);
    let first = a.h.jobs.try_recv().unwrap();
    assert!(a.h.jobs.try_recv().is_err(), "one at a time");
    let result = a.h.db.execute(first);
    a.h.sim
        .handle_control(core_service::sim::Control::Job(result), a.h.now);
    assert_eq!(results(a.h.events(1)), [(1, Ok(()))]);
    let rest: Vec<_> = (2..=9).map(|r| (r, Ok(()))).collect();
    assert_eq!(results(a.run(1)), rest);
    assert_eq!(
        a.h.sim.inventory(c).unwrap().get(item).unwrap().place,
        Place::Bag(9)
    );
}

#[test]
fn equipping_changes_stats_and_what_others_see() {
    let mut a = Arena::new();
    let c = a.enter("a", near(DUMMY, 2.0), 100);
    let blade = a.h.db.give(c, "wolf_fang_blade", Place::Bag(3));
    let pelt = a.h.db.give(c, "wolf_pelt", Place::Bag(4));
    a.h.detach("a", c);
    a.run(1);
    a.h.join(1, "a", c, 2);
    a.enter("b", near(DUMMY, 5.0), 100);
    let me = entered(&a.run(1), "a").you;
    a.h.game(
        c,
        "a",
        GameRequest::Item {
            req: 1,
            op: ItemRequest::Equip { item: blade },
        },
    );
    let events = a.run(2);
    let mine = game_events(&events, "a");
    assert!(
        matches!(&mine[0], GameEvent::InventoryChanged { upserts, .. } if upserts[0].id == blade)
    );
    assert!(matches!(mine[1], GameEvent::Stats(s) if s.attack == 20 && s.hp == 100));
    assert_eq!(
        mine[2],
        GameEvent::ItemResult {
            req: 1,
            result: Ok(())
        }
    );
    assert_eq!(mine.len(), 3);
    let weapon = |w: Option<&str>| GameEvent::Appearance {
        id: me,
        weapon: w.map(item),
    };
    assert_eq!(game_events(&events, "b"), [weapon(Some("wolf_fang_blade"))]);
    // A newcomer sees it at once.
    a.enter("c", near(DUMMY, 6.0), 100);
    let kind = spawned(&a.run(1), "c")
        .into_iter()
        .find(|s| s.id == me)
        .unwrap()
        .kind;
    assert!(
        matches!(kind, EntityKind::Player { weapon: Some(w), .. } if w == item("wolf_fang_blade"))
    );
    a.h.game(
        c,
        "a",
        GameRequest::Item {
            req: 2,
            op: ItemRequest::Unequip { item: blade },
        },
    );
    a.h.game(
        c,
        "a",
        GameRequest::Item {
            req: 3,
            op: ItemRequest::Equip { item: pelt },
        },
    );
    let events = a.run(2);
    assert!(game_events(&events, "b").contains(&weapon(None)));
    let refused = GameEvent::ItemResult {
        req: 3,
        result: Err(ItemError::NotEquippable),
    };
    assert!(game_events(&events, "a").contains(&refused));
    assert!(events.iter().any(
        |e| matches!(e, Event::Message(_, ServerMsg::Game(GameEvent::Stats(s))) if s.attack == 5)
    ));
}

impl Arena {
    /// Leaves the world and enters again as fast as the core allows.
    fn reenter(&mut self, character: Uuid, session: &str, epoch: i64) -> EnteredWorld {
        self.h.detach(session, character);
        self.h.run_jobs();
        self.h.events(1);
        self.h.join(1, session, character, epoch);
        entered(&self.h.events(1), session)
    }
}

#[test]
fn reentering_shortens_neither_cooldown_nor_swing_timer() {
    let mut a = Arena::with(tough);
    let c = a.enter("a", near(DUMMY, 2.0), 100);
    // Somebody else keeps the monster in the fight.
    let friend = a.enter("b", near(DUMMY, -2.0), 100);
    let start = a.run(1);
    let dummy = monster(&start, "a");
    a.attack(friend, "b", dummy);
    a.attack(c, "a", dummy);
    a.skill(c, "a", SKILL, dummy);
    let me = entered(&start, "a").you;
    assert_eq!(attacks(&a.run(1), "a", me).len(), 2, "one skill, one swing");

    let (mut swings, mut skills) = (Vec::new(), Vec::new());
    let mut me = me;
    for tick in 1..=125 {
        // Again and again, and once with a longer break.
        if tick % 5 == 0 {
            if tick == 50 {
                a.h.detach("a", c);
                a.run(4);
            }
            me = a.reenter(c, "a", i64::from(tick)).you;
        }
        let events = a.run(1);
        let hits = game_events(&events, "a");
        for event in &hits {
            match event {
                GameEvent::Attack {
                    attacker, skill, ..
                } if *attacker == me => {
                    if skill.is_some() {
                        skills.push(a.h.sim.current_tick())
                    } else {
                        swings.push(a.h.sim.current_tick())
                    }
                }
                _ => {}
            }
        }
        a.attack(c, "a", dummy);
        a.skill(c, "a", SKILL, dummy);
    }
    // The first swing and skill were in tick 2 (handled after tick 1).
    assert!(
        swings[0] >= 26 && swings.windows(2).all(|w| w[1] - w[0] >= 24),
        "{swings:?}"
    );
    assert!(swings.len() >= 4, "it does go on: {swings:?}");
    assert!(skills.len() == 1 && skills[0] >= 121, "{skills:?}");
}

#[test]
fn reentering_does_not_bring_regeneration_forward() {
    let mut a = Arena::with(tough);
    let c = a.enter("a", near(DUMMY, 2.0), 90);
    let dummy = monster(&a.run(1), "a");
    a.skill(c, "a", SKILL, dummy);
    a.run(1);
    let me = a.reenter(c, "a", 2).you;
    let health =
        |e: &GameEvent| matches!(e, GameEvent::Health { id, .. } if *id == me).then_some(());
    assert_eq!(
        a.until("a", 200, health).0,
        159,
        "8 seconds after the hit, as without leaving"
    );
}

#[test]
fn reentering_does_not_refill_the_movement_bank() {
    let mut a = Arena::new();
    let c = a.enter("a", Vec3::new(-20.0, 0.0, 0.0), 100);
    let start = a.h.sim.current_tick();
    let mut position = Vec3::new(-20.0, 0.0, 0.0);
    for epoch in 2..42 {
        let burst: Vec<_> = (1..=8).map(|seq| input(seq, [1.0, 0.0])).collect();
        for part in burst.chunks(4) {
            a.h.send_inputs(c, "a", part.to_vec());
        }
        a.run(1);
        position = a.reenter(c, "a", epoch).position;
    }
    let ticks = a.h.sim.current_tick() - start;
    let allowed = (ticks + 8) as f32 * 6.0 * 0.05;
    let travelled = position.x + 20.0;
    assert!(
        travelled <= allowed + 0.01,
        "{travelled} m in {ticks} ticks, allowed {allowed}"
    );
    assert!(
        travelled > allowed * 0.9,
        "and it is not slowed down: {travelled} of {allowed}"
    );
}

/// Disconnecting in the very tick of a hit, while an older save is still on
/// its way, saves the health after the hit; death included.
#[test]
fn leaving_does_not_undo_damage_death_or_movement() {
    let mut a = Arena::new();
    let c = a.enter("a", near(OGRE, 5.0), 100);
    let start = a.run(1);
    let (me, ogre) = (entered(&start, "a").you, monster(&start, "a"));
    let mut epoch = 1;
    let (mut me, mut hits) = (me, 0);
    let mut seq = 0;
    for _ in 0..400 {
        // Keep an outdated save under way at all times.
        let stale: Vec<Job> = std::iter::from_fn(|| a.h.jobs.try_recv().ok()).collect();
        seq += 1;
        a.h.send_inputs(c, "a", vec![input(seq, [0.1, 0.0])]);
        a.h.tick();
        let events = a.h.events(1);
        let hit = game_events(&events, "a").into_iter().find_map(|e| match e {
            GameEvent::Attack {
                target, target_hp, ..
            } if target == me => Some(target_hp),
            _ => None,
        });
        let at = updates(&events, "a").last().unwrap().ack.unwrap().position;
        let Some(hp) = hit else {
            for job in stale {
                let result = a.h.db.execute(job);
                a.h.sim.handle_control(Control::Job(result), a.h.now);
            }
            continue;
        };
        hits += 1;
        a.h.detach("a", c);
        // World waits for this answer before it lets the character in again.
        let (reply, mut evicted) = oneshot::channel();
        a.h.sim.handle_control(
            Control::Evict {
                character: c,
                reply,
            },
            a.h.now,
        );
        assert!(evicted.try_recv().is_err(), "not before the state is saved");
        for job in stale {
            let result = a.h.db.execute(job);
            a.h.sim.handle_control(Control::Job(result), a.h.now);
        }
        a.h.run_jobs();
        assert_eq!(evicted.try_recv(), Ok(true));
        epoch += 1;
        a.h.join(1, "a", c, epoch);
        let again = entered(&a.h.events(1), "a");
        assert_eq!(
            (again.stats.hp, again.dead, again.position),
            (hp, hp == 0, at)
        );
        (me, seq) = (again.you, 0);
        if hp == 0 {
            assert_eq!(hits, 2);
            return;
        }
    }
    panic!("the ogre {ogre:?} did not kill anybody");
}
