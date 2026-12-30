//! One map on several cores: nobody notices where one ends, and nothing is lost or there twice.

mod common;

use common::realm::*;
use common::tale::{real_data, stay_put, story};
use common::{item, skill};
use core_service::sim::FromLink;
use gamedata::{GameData, MapDef};
use protocol::{
    ActionError, ActionKind, EntityId, EntityKind, GameEvent, GameRequest, ItemRequest,
    TradeClosed, TradeError, TradeEvent, TradeRequest,
};
use rpc::core::DropReason;
use rules::Place;
use story::{NodeId, Phase, Quest};

/// Areas of 200 m. The border between areas 0 and 1 is at x = 200, between 0 and 3 at z = 200.
const SIDE: f32 = 600.0;

fn wolf_world(at: [f32; 2]) -> GameData {
    let mut data = world(SIDE, vec![spawner("wolf", at)]);
    let loot = data.monsters["sack"].loot.clone();
    let wolf = data.monsters.by_key_mut("wolf").unwrap();
    (wolf.xp, wolf.gold, wolf.loot) = (30, [7, 7], loot);
    data
}

fn close(a: f32, b: f32) -> bool {
    (a - b).abs() < 0.02
}

#[test]
fn walking_across_a_border_goes_unnoticed() {
    let monsters = vec![
        spawner("dummy", [190.0, 105.0]),
        spawner("dummy", [210.0, 105.0]),
    ];
    let mut realm = Realm::new(world(SIDE, monsters), &[0, 1]);
    let walker = realm.enter(185.0, 100.0);
    let (west, east) = (realm.enter(192.0, 90.0), realm.enter(213.0, 90.0));
    realm.run(5);
    let seen = realm.clients[walker].seen.clone();
    assert_eq!(seen.len(), 4, "two monsters and two players: {seen:?}");
    let me = realm.clients[walker].me;

    realm.walk(walker, [1.0, 0.0]);
    // To the end of the overlap zone nothing happens, and then once.
    while realm.clients[walker].position.x < 219.9 {
        realm.run(1);
        assert_eq!(realm.owner(walker), (0, 1));
    }
    realm.run(8);
    assert_eq!(realm.owner(walker), (1, 2));
    realm.run(150 - realm.clients[walker].seq);
    realm.walk(walker, [0.0; 2]);
    realm.run(10);
    let client = &realm.clients[walker];
    assert_eq!((client.hand_overs, client.entered), (1, 1));
    assert_eq!(realm.owner(walker), (1, 2));
    assert!(
        close(client.position.x, 185.0 + 150.0 * STEP),
        "{:?}",
        client.position
    );
    assert_eq!(client.acked, client.seq, "every input was applied");
    assert!(
        client.longest_gap <= 4,
        "{} ticks without an update",
        client.longest_gap
    );
    assert!(client.despawns.is_empty() && client.spawns.values().all(|n| *n == 1));
    for watcher in [west, east] {
        let client = &realm.clients[watcher];
        assert!(client.despawns.is_empty() && client.spawns.values().all(|n| *n == 1));
        let (_, position) = &client.seen[&me];
        assert!(close(position.x, 230.0), "{position:?}");
        assert!(client.longest_gap <= 1);
    }

    // And back, although it has been here before.
    realm.walk(walker, [-1.0, 0.0]);
    realm.run(200);
    realm.walk(walker, [0.0; 2]);
    realm.run(10);
    let client = &realm.clients[walker];
    assert_eq!((client.hand_overs, client.me), (2, me));
    assert!(close(client.position.x, 170.0));
    assert!(client.despawns.is_empty());
    assert_eq!(realm.owner(walker), (0, 3));
    assert_eq!((realm.refused, realm.nowhere.values().max()), (0, Some(&0)));
}

#[test]
fn a_monster_behind_the_border_can_be_killed_and_looted() {
    let mut realm = Realm::new(wolf_world([203.0, 100.0]), &[0, 1]);
    // Near enough for it to notice, but on this side.
    let hunter = realm.enter(197.5, 100.0);
    realm.run(3);
    let wolf = realm.clients[hunter].monster().unwrap();
    realm.game(hunter, GameRequest::StartAttack { target: wolf });
    for _ in 0..600 {
        realm.run(1);
        if realm.clients[hunter].monster().is_none() {
            break;
        }
    }
    let client = &realm.clients[hunter];
    let me = client.me;
    let died = client.count(
        |e| matches!(e, GameEvent::Died { id, killer } if *id == wolf && *killer == Some(me)),
    );
    let dealt =
        client.count(|e| matches!(e, GameEvent::Attack { attacker, .. } if *attacker == me));
    let taken = client.count(|e| matches!(e, GameEvent::Attack { target, .. } if *target == me));
    assert!(
        died == 1 && dealt > 3 && taken > 3,
        "{died} {dealt} {taken}"
    );
    assert_eq!(client.hand_overs, 0);

    realm.run(5);
    let client = &realm.clients[hunter];
    assert_eq!(
        client.count(|e| matches!(e, GameEvent::XpGained { amount: 30 })),
        1
    );
    assert_eq!(
        client.count(|e| matches!(e, GameEvent::GoldLooted { amount: 7 })),
        1
    );
    let loot = client.loot().unwrap();
    for _ in 0..3 {
        realm.game(hunter, GameRequest::PickUp { drop: loot });
    }
    // There and back on the line.
    realm.run(10);
    let client = &realm.clients[hunter];
    assert_eq!(client.loot(), None);
    let character = client.character;
    let stored = realm.db.get(character);
    assert_eq!(stored.possessions.gold, 7);
    let items = &stored.possessions.items;
    assert!(items.len() == 1 && items[0].template == item("herb") && items[0].quantity == 1);
    assert_eq!(realm.refused, 0);
}

#[test]
fn a_monster_follows_across_the_border_and_goes_home() {
    let mut realm = Realm::new(wolf_world([204.0, 100.0]), &[0, 1]);
    let runner = realm.enter(196.5, 100.0);
    realm.run(6);
    let wolf = realm.clients[runner].monster().unwrap();
    realm.walk(runner, [-1.0, 0.0]);
    let mut farthest = f32::MAX;
    for _ in 0..500 {
        realm.run(1);
        let client = &mut realm.clients[runner];
        if client.position.x < 160.0 {
            client.walks = [0.0; 2];
        }
        farthest = farthest.min(client.seen[&wolf].1.x);
    }
    assert!(farthest < 185.0, "it came as far as {farthest}");
    let client = &realm.clients[runner];
    assert!((client.seen[&wolf].1.x - 204.0).abs() < 0.2, "it is home");
    assert!(client.despawns.is_empty() && client.spawns[&wolf] == 1);
}

#[test]
fn somebody_who_goes_to_the_monster_goes_on_fighting() {
    // It is handed over before the wolf notices it, with its target.
    let mut realm = Realm::new(wolf_world([234.0, 100.0]), &[0, 1]);
    let hunter = realm.enter(196.0, 100.0);
    realm.run(3);
    let wolf = realm.clients[hunter].monster().unwrap();
    realm.game(hunter, GameRequest::StartAttack { target: wolf });
    realm.walk(hunter, [1.0, 0.0]);
    realm.run(120);
    realm.walk(hunter, [0.0; 2]);
    realm.run(400);
    let client = &realm.clients[hunter];
    assert_eq!(client.hand_overs, 1);
    // The target came along: nobody had to begin again.
    let died = client.count(|e| matches!(e, GameEvent::Died { id, .. } if *id == wolf));
    let xp = client.count(|e| matches!(e, GameEvent::XpGained { amount: 30 }));
    assert_eq!((died, xp), (1, 1));
}

#[test]
fn skills_reach_over_the_border() {
    let mut realm = Realm::new(wolf_world([206.0, 100.0]), &[0, 1]);
    let caster = realm.enter(196.0, 100.0);
    realm.run(3);
    let wolf = realm.clients[caster].monster().unwrap();
    for (name, target) in [("fire_bolt", Some(wolf)), ("blast", Some(wolf))] {
        let request = GameRequest::UseSkill {
            skill: skill(name),
            target,
        };
        realm.game(caster, request);
    }
    realm.run(60);
    let client = &realm.clients[caster];
    let hits = |name: &str| {
        let skill = skill(name);
        client.count(|e| matches!(e, GameEvent::Attack { skill: Some(s), target, .. } if *s == skill && *target == wolf))
    };
    assert_eq!(hits("fire_bolt"), 1);
    let rejected = client.count(|e| matches!(e, GameEvent::ActionRejected { .. }));
    assert_eq!(rejected, 0, "{:?}", client.events);
}

#[test]
fn a_kill_is_shared_with_the_party_on_the_other_side() {
    let mut realm = Realm::new(wolf_world([203.0, 100.0]), &[0, 1]);
    let hunter = realm.enter(197.5, 100.0);
    let (friend, stranger) = (realm.enter(215.0, 100.0), realm.enter(185.0, 100.0));
    realm.party(&[hunter, friend]);
    realm.run(3);
    let wolf = realm.clients[hunter].monster().unwrap();
    realm.game(hunter, GameRequest::StartAttack { target: wolf });
    realm.run(500);
    let xp = |client: usize| {
        let events = realm.clients[client].events.iter();
        let gained = events.filter_map(|e| match e {
            GameEvent::XpGained { amount } => Some(*amount),
            _ => None,
        });
        gained.collect::<Vec<_>>()
    };
    // 30 and a tenth for the second, by two.
    assert_eq!(
        (xp(hunter), xp(friend), xp(stranger)),
        (vec![16], vec![16], vec![])
    );
}

/// Where four areas meet, for a minute.
#[test]
fn round_the_corner_of_four_areas_for_a_minute() {
    // Within the overlap zone nobody changes the core.
    assert_eq!(round_the_corner(6.0), 0);
    // Farther out it does so in every one of the four, a little more than once around.
    let times = round_the_corner(40.0);
    assert!((4..=6).contains(&times), "{times} times");
}

fn round_the_corner(radius: f32) -> u32 {
    let mut realm = Realm::new(world(SIDE, vec![]), &[0, 1, 3, 4]);
    realm.job_delay = 1;
    let walker = realm.enter(200.0 + radius, 200.0);
    let watcher = realm.enter(198.0, 198.0);
    let character = realm.clients[walker].character;
    let turn = STEP / radius;
    for n in 0..1200u32 {
        let angle = n as f32 * turn;
        realm.walk(walker, [-angle.sin(), angle.cos()]);
        realm.run(1);
        let at = realm.clients[walker].position;
        let off = (at.x - 200.0).hypot(at.z - 200.0);
        assert!(
            (off - radius).abs() < 3.0,
            "{off} m from the middle in tick {n}"
        );
    }
    realm.walk(walker, [0.0; 2]);
    realm.run(20);
    let client = &realm.clients[walker];
    assert_eq!((client.acked, client.entered), (client.seq, 1));
    assert!(client.longest_gap <= 4 && client.despawns.is_empty());
    assert!(realm.clients[watcher].despawns.is_empty());
    assert_eq!(realm.refused, 0);
    assert!(realm.nowhere.values().all(|n| *n == 0));
    // It was saved now and then, wherever it was.
    let saves = realm.db.get(character).last_save.id;
    assert!(saves > 0);
    realm.clients[walker].hand_overs
}

#[test]
fn wiggling_across_the_line_changes_nothing() {
    let mut realm = Realm::new(world(SIDE, vec![]), &[0, 1]);
    let (one, other) = (realm.enter(199.0, 100.0), realm.enter(201.0, 120.0));
    for n in 0..20 {
        // 18 m to the other side and back.
        let there = if n % 2 == 0 { 1.0 } else { -1.0 };
        realm.walk(one, [there, 0.0]);
        realm.walk(other, [-there, 0.0]);
        realm.run(60);
        assert_eq!((realm.owner(one), realm.owner(other)), ((0, 1), (1, 1)));
    }
    for client in [one, other] {
        let client = &realm.clients[client];
        assert_eq!((client.hand_overs, client.acked), (0, client.seq));
    }
}

/// So far inside of the next area that it was handed over there, and at once back into the zone.
#[test]
fn whoever_was_handed_over_stays_for_a_moment() {
    let mut data = world(SIDE, vec![]);
    data.game.player.move_speed = 16.0;
    let mut realm = Realm::new(data, &[0, 1]);
    let walker = realm.enter(199.0, 100.0);
    realm.walk(walker, [1.0, 0.0]);
    while realm.owner(walker).0 == 0 {
        realm.run(1);
    }
    let since = realm.tick;
    realm.walk(walker, [-1.0, 0.0]);
    while realm.clients[walker].position.x > 178.0 {
        realm.run(1);
    }
    assert!(realm.tick - since < 58);
    while realm.owner(walker).0 == 1 {
        realm.run(1);
        if realm.clients[walker].position.x < 176.0 {
            realm.walk(walker, [0.0; 2]);
        }
    }
    // The three seconds began when the state arrived, after the owner had changed.
    let after = realm.tick - since;
    assert!((60..70).contains(&after), "{after} ticks");
}

/// Around the mark at which it would be handed over, with a wolf after it all the time.
#[test]
fn nobody_is_handed_over_in_a_fight() {
    let mut data = wolf_world([222.0, 100.0]);
    let wolf = data.monsters.by_key_mut("wolf").unwrap();
    (wolf.max_hp, wolf.leash_radius, wolf.attack) = (1_000_000, 60.0, 1);
    let mut realm = Realm::new(data, &[0, 1]);
    let hunter = realm.enter(199.5, 100.0);
    let sees = realm.enter(199.5, 60.0);
    realm.run(3);
    let wolf = realm.clients[hunter].monster().unwrap();
    realm.game(hunter, GameRequest::StartAttack { target: wolf });
    realm.walk(hunter, [1.0, 0.0]);
    realm.run(60);
    for n in 0..16 {
        let there = if n % 2 == 0 { 1.0 } else { -1.0 };
        realm.walk(hunter, [there, 0.0]);
        realm.run(30);
        assert_eq!(realm.owner(hunter), (0, 1));
    }
    // Some metres beyond it, and the fight goes on.
    realm.walk(hunter, [1.0, 0.0]);
    realm.run(30);
    realm.walk(hunter, [0.0; 2]);
    realm.run(200);
    let at = realm.clients[hunter].position;
    assert!(at.x > 222.0 && at.x < 230.0, "{at:?}");
    assert_eq!(realm.owner(hunter), (0, 1));
    assert_eq!(realm.owner(sees), (0, 1));
    // Away from the wolf, which gives up at last.
    realm.walk(hunter, [1.0, 0.0]);
    while realm.owner(hunter).0 == 0 {
        realm.run(1);
        assert!(realm.clients[hunter].position.x < 262.0, "kept too long");
    }
    let at = realm.clients[hunter].position.x;
    assert!(
        at > 259.9,
        "the wolf was after it, but it was let go at {at}"
    );
    assert_eq!(realm.clients[hunter].hand_overs, 1);
}

/// The same without the wolf at the end: it is handed over when the fight is over.
#[test]
fn after_the_fight_one_is_handed_over() {
    let mut realm = Realm::new(wolf_world([224.0, 100.0]), &[0, 1]);
    let hunter = realm.enter(199.5, 100.0);
    realm.run(3);
    let wolf = realm.clients[hunter].monster().unwrap();
    realm.game(hunter, GameRequest::StartAttack { target: wolf });
    realm.walk(hunter, [1.0, 0.0]);
    realm.run(75);
    realm.walk(hunter, [0.0; 2]);
    while realm.clients[hunter].monster().is_some() {
        assert_eq!(realm.owner(hunter), (0, 1));
        realm.run(1);
    }
    realm.run(90);
    assert_eq!(realm.owner(hunter), (0, 1), "it may go on");
    realm.run(20);
    assert_eq!(realm.owner(hunter), (1, 2));
}

/// As deep in the next area as a fight can take somebody, it sees as far as anywhere.
#[test]
fn whoever_is_kept_sees_everything() {
    // View distance 48: one just within it from 58 m behind the border, one just not.
    let far = vec![
        spawner("dummy", [305.0, 100.0]),
        spawner("dummy", [307.0, 100.0]),
        spawner("ogre", [256.0, 104.0]),
    ];
    let mut data = world(SIDE, far);
    let ogre = data.monsters.by_key_mut("ogre").unwrap();
    (ogre.aggro_radius, ogre.leash_radius, ogre.attack) = (60.0, 90.0, 1);
    let mut realm = Realm::new(data, &[0, 1]);
    let walker = realm.enter(199.5, 100.0);
    realm.walk(walker, [1.0, 0.0]);
    while realm.clients[walker].position.x < 257.9 {
        realm.run(1);
    }
    realm.walk(walker, [0.0; 2]);
    realm.run(10);
    assert_eq!(realm.owner(walker), (0, 1), "the ogre is after it");
    let seen = realm.clients[walker].seen.values();
    let dummies = seen.filter(|(_, at)| at.x > 300.0).count();
    assert_eq!(dummies, 1);
}

#[test]
fn what_waits_to_be_written_goes_along() {
    let mut realm = Realm::new(wolf_world([350.0, 100.0]), &[0, 1]);
    let walker = realm.enter(199.5, 100.0);
    let character = realm.clients[walker].character;
    let sword = realm.db.give(character, "rusty_sword", Place::Bag(0));
    let herbs = realm.db.give_stack(character, "herb", Place::Bag(1), 5);
    // Again, now that it has them.
    realm.link(walker, |character, session| FromLink::Detach {
        character,
        session,
    });
    realm.run(3);
    realm.clients.clear();
    let walker = realm.join(character);
    realm.job_delay = 6;
    realm.walk(walker, [1.0, 0.0]);
    let mut requests = Vec::new();
    for slot in 2..8u16 {
        requests.push(ItemRequest::MoveInBag {
            item: sword,
            to_slot: slot,
        });
        requests.push(ItemRequest::MoveInBag {
            item: herbs,
            to_slot: slot + 10,
        });
    }
    requests.push(ItemRequest::Equip { item: sword });
    requests.push(ItemRequest::Destroy { item: herbs });
    for (req, op) in (0u32..).zip(&requests) {
        let op = op.clone();
        realm.game(walker, GameRequest::Item { req, op });
        realm.run(4);
    }
    realm.run(150);
    let client = &realm.clients[walker];
    assert_eq!(client.hand_overs, 1);
    let results = client.events.iter().filter_map(|e| match e {
        GameEvent::ItemResult { req, result } => Some((*req, *result)),
        _ => None,
    });
    let expected = (0..requests.len() as u32).map(|req| (req, Ok(())));
    assert_eq!(results.collect::<Vec<_>>(), expected.collect::<Vec<_>>());
    let items = &realm.db.get(character).possessions.items;
    assert!(items.len() == 1 && items[0].id == sword);
    assert!(matches!(items[0].place, Place::Equipped(_)));
    assert_eq!(realm.refused, 0);
}

#[test]
fn without_a_line_one_stays_and_plays_on() {
    let mut realm = Realm::new(world(SIDE, vec![]), &[0, 1]);
    let walker = realm.enter(195.0, 100.0);
    realm.shared.lock().unwrap().cut.insert((0, 1));
    realm.walk(walker, [1.0, 0.0]);
    realm.run(100);
    realm.walk(walker, [0.0; 2]);
    realm.run(5);
    let client = &realm.clients[walker];
    assert_eq!((client.hand_overs, realm.owner(walker)), (0, (0, 1)));
    assert!(close(client.position.x, 225.0) && client.longest_gap <= 1);
    realm.shared.lock().unwrap().cut.clear();
    realm.run(30);
    assert_eq!(realm.owner(walker), (1, 2));
    assert!(close(realm.clients[walker].position.x, 225.0));
}

#[test]
fn copies_of_a_dead_core_vanish() {
    let mut realm = Realm::new(wolf_world([215.0, 100.0]), &[0, 1]);
    let watcher = realm.enter(195.0, 100.0);
    realm.run(3);
    let wolf = realm.clients[watcher].monster().unwrap();
    realm.kill(1);
    realm.run(35);
    assert!(
        realm.clients[watcher].seen.contains_key(&wolf),
        "it may be only late"
    );
    realm.run(10);
    assert!(!realm.clients[watcher].seen.contains_key(&wolf));
    // Nobody is given to a core that is not there.
    realm.walk(watcher, [1.0, 0.0]);
    realm.run(100);
    assert_eq!(
        (realm.owner(watcher).0, realm.clients[watcher].dropped),
        (0, None)
    );
}

/// The gateway learns late that a character is elsewhere.
#[test]
fn what_reaches_the_old_core_counts_once() {
    let mut realm = Realm::new(wolf_world([231.0, 100.0]), &[0, 1]);
    realm.gateway_delay = 8;
    let walker = realm.enter(195.0, 100.0);
    realm.run(3);
    let wolf = realm.clients[walker].monster().unwrap();
    realm.walk(walker, [1.0, 0.0]);
    while realm.clients[walker].hand_overs == 0 {
        realm.run(1);
    }
    // Still through the old one.
    assert_eq!(realm.clients[walker].area, 0);
    realm.run(2);
    let request = GameRequest::UseSkill {
        skill: skill("fire_bolt"),
        target: Some(wolf),
    };
    realm.game(walker, request);
    realm.run(9);
    realm.walk(walker, [0.0; 2]);
    realm.run(20);
    let client = &realm.clients[walker];
    assert_eq!((client.area, client.acked), (1, client.seq));
    let expected = 195.0 + client.seq as f32 * STEP;
    assert!(
        close(client.position.x, expected),
        "{:?} {expected}",
        client.position
    );
    let used = client.count(|e| matches!(e, GameEvent::SkillUsed { .. }));
    let hit = client.count(|e| matches!(e, GameEvent::Attack { skill: Some(_), .. }));
    assert_eq!((used, hit), (1, 1));
}

/// Its client is gone while the old core has let go of it already.
#[test]
fn a_client_that_leaves_on_the_way_is_noticed() {
    let mut realm = Realm::new(world(SIDE, vec![]), &[0, 1]);
    realm.gateway_delay = 20;
    let walker = realm.enter(195.0, 100.0);
    realm.walk(walker, [1.0, 0.0]);
    while realm.clients[walker].hand_overs == 0 {
        realm.run(1);
    }
    realm.run(2);
    realm.link(walker, |character, session| FromLink::Detach {
        character,
        session,
    });
    let character = realm.clients[walker].character;
    realm.clients.clear();
    realm.run(5);
    assert!(realm.node(1).sim.inventory(character).is_none());
    // Saved by its new core.
    let position = realm.db.get(character).position;
    assert!(position.x > 220.0 && realm.refused == 0, "{position:?}");
}

#[test]
fn world_that_does_not_answer_changes_nothing() {
    let mut realm = Realm::new(world(SIDE, vec![]), &[0, 1]);
    // Unknown, and it did not happen.
    realm.shared.lock().unwrap().silent = vec![false];
    let walker = realm.enter(195.0, 100.0);
    realm.walk(walker, [1.0, 0.0]);
    realm.run(94);
    assert_eq!(
        (realm.owner(walker), realm.clients[walker].dropped),
        ((0, 1), None)
    );
    realm.run(40);
    assert_eq!(realm.owner(walker), (1, 2), "tried again");
    assert_eq!(realm.clients[walker].dropped, None);

    // Unknown, but it did: nobody has the live character, the database has everything else.
    realm.shared.lock().unwrap().silent = vec![true];
    let character = realm.clients[walker].character;
    let sword = realm.db.give(character, "rusty_sword", Place::Bag(0));
    realm.walk(walker, [-1.0, 0.0]);
    realm.run(230);
    assert_eq!(
        realm.clients[walker].dropped,
        Some(DropReason::TransferFailed)
    );
    realm.clients.clear();
    let again = realm.join(character);
    realm.run(3);
    assert_eq!(realm.clients[again].dropped, None);
    assert_eq!(realm.db.get(character).possessions.items[0].id, sword);
}

/// The database has given the character away, but the line is down.
#[test]
fn a_character_waits_for_the_line_and_is_let_go_of_without_one() {
    for (wait, arrives) in [(40, true), (140, false)] {
        let mut realm = Realm::new(world(SIDE, vec![]), &[0, 1]);
        realm.shared.lock().unwrap().world_delay = 3;
        let walker = realm.enter(195.0, 100.0);
        realm.walk(walker, [1.0, 0.0]);
        while realm.clients[walker].position.x <= 220.0 {
            realm.run(1);
        }
        realm.run(2);
        realm.shared.lock().unwrap().cut.insert((0, 1));
        realm.run(wait);
        assert_eq!(realm.owner(walker), (1, 2));
        realm.shared.lock().unwrap().cut.clear();
        realm.run(30);
        let client = &realm.clients[walker];
        if arrives {
            assert_eq!((client.dropped, client.acked), (None, client.seq));
            assert_eq!(client.hand_overs, 1);
        } else {
            assert_eq!(client.dropped, Some(DropReason::TransferFailed));
        }
    }
}

/// The old core dies after the database has given the character away.
#[test]
fn a_core_that_dies_on_the_way_loses_nothing_that_is_stored() {
    let mut realm = Realm::new(world(SIDE, vec![]), &[0, 1]);
    let walker = realm.enter(195.0, 100.0);
    let character = realm.clients[walker].character;
    let sword = realm.db.give(character, "rusty_sword", Place::Bag(0));
    realm.shared.lock().unwrap().cut.insert((0, 1));
    realm
        .shared
        .lock()
        .unwrap()
        .owners
        .insert(character, (1, 2));
    realm.kill(0);
    realm.clients.clear();
    realm.run(5);
    // World sends it to where it is stored; the new epoch shuts everybody else out.
    realm.db.get(character).position.x = 205.0;
    let again = realm.join(character);
    assert_eq!(realm.owner(again), (1, 3));
    assert_eq!(
        realm
            .node(1)
            .sim
            .inventory(character)
            .unwrap()
            .items()
            .count(),
        1
    );
    assert_eq!(realm.db.get(character).possessions.items[0].id, sword);
}

#[test]
fn whoever_dies_far_away_wakes_up_on_the_core_of_the_spawn() {
    let mut data = world(SIDE, vec![spawner("ogre", [300.0, 100.0])]);
    data.maps.by_key_mut("world").unwrap().spawn = [60.0, 570.0];
    let mut realm = Realm::new(data, &[1, 6]);
    let hero = realm.enter(297.0, 100.0);
    realm.run(100);
    let me = realm.clients[hero].me;
    let died = |e: &GameEvent| matches!(e, GameEvent::Died { id, .. } if *id == me);
    assert_eq!(realm.clients[hero].count(died), 1);
    realm.game(hero, GameRequest::Respawn);
    realm.run(10);
    let client = &realm.clients[hero];
    assert_eq!((client.area, client.hand_overs, client.me), (6, 1, me));
    assert!((client.position.x - 60.0).abs() < 3.0 && (client.position.z - 570.0).abs() < 3.0);
    realm.walk(hero, [1.0, 0.0]);
    realm.run(20);
    assert!(realm.clients[hero].position.x > 60.0);
}

#[test]
fn trades_end_when_one_is_handed_over() {
    let mut realm = Realm::new(world(SIDE, vec![]), &[0, 1]);
    let (one, other) = (realm.enter(197.5, 100.0), realm.enter(198.0, 100.0));
    let across = realm.enter(201.0, 100.0);
    realm.run(3);
    let ids = [one, other, across].map(|c| realm.clients[c].me);
    let trade = |request| GameRequest::Trade(request);
    let events = |realm: &Realm, client: usize| -> Vec<TradeEvent> {
        let events = realm.clients[client].events.iter();
        let trades = events.filter_map(|e| match e {
            GameEvent::Trade(event) => Some(event.clone()),
            _ => None,
        });
        trades.collect()
    };
    realm.game(one, trade(TradeRequest::Invite { target: ids[2] }));
    realm.run(1);
    let reason = TradeError::OutOfRange;
    assert_eq!(events(&realm, one), [TradeEvent::Rejected { reason }]);
    let told = |e: &GameEvent| matches!(e, GameEvent::Notice { .. });
    assert_eq!(realm.clients[one].count(told), 1);

    realm.game(one, trade(TradeRequest::Invite { target: ids[1] }));
    realm.game(other, trade(TradeRequest::Accept { from: ids[0] }));
    // Both go on trading behind the border.
    realm.walk(one, [1.0, 0.0]);
    realm.walk(other, [1.0, 0.0]);
    realm.run(65);
    assert_eq!(realm.owner(one), (0, 1));
    let closes = |e: &TradeEvent| matches!(e, TradeEvent::Closed { .. });
    assert!(!events(&realm, one).iter().any(closes));
    realm.run(20);
    let closed = |reason| TradeEvent::Closed { reason };
    let last = |client| events(&realm, client).last().cloned();
    assert_eq!(last(one), Some(closed(TradeClosed::PartnerLeft)));
    assert_eq!(last(other), Some(closed(TradeClosed::Cancelled)));
}

#[test]
fn loot_is_picked_up_by_one_only_and_not_by_others() {
    // Whatever is on its way at the moment that the hunter crosses.
    for round in 0..40u8 {
        pick_up_while_crossing(218.6 + f32::from(round % 8) * STEP);
    }
}

fn pick_up_while_crossing(from: f32) {
    let mut data = wolf_world([221.0, 100.0]);
    data.monsters.by_key_mut("wolf").unwrap().aggro_radius = 0.5;
    let mut realm = Realm::new(data, &[0, 1]);
    // The wolf falls where the overlap zone ends: in reach for somebody who is handed over.
    let hunter = realm.enter(199.5, 100.0);
    let thief = realm.enter(198.5, 100.0);
    realm.walk(hunter, [1.0, 0.0]);
    realm.run(65);
    realm.walk(hunter, [0.0; 2]);
    let wolf = realm.clients[hunter].monster().unwrap();
    realm.game(hunter, GameRequest::StartAttack { target: wolf });
    while realm.clients[hunter].loot().is_none() {
        realm.run(1);
    }
    // Nobody is handed over in a fight.
    realm.run(100);
    let drop = realm.clients[hunter].loot().unwrap();
    realm.game(thief, GameRequest::PickUp { drop });
    realm.run(2);
    let (action, reason) = (ActionKind::PickUp, ActionError::NotYours);
    let refused = GameEvent::ActionRejected { action, reason };
    assert!(realm.clients[thief].events.contains(&refused));
    // Asked for on this side, a moment before the hunter goes to the other: the drop comes
    // here while he goes there.
    realm.walk(hunter, [1.0, 0.0]);
    while realm.clients[hunter].position.x < from {
        realm.run(1);
    }
    realm.game(hunter, GameRequest::PickUp { drop });
    while realm.clients[hunter].position.x < 220.8 {
        realm.run(1);
    }
    realm.walk(hunter, [0.0; 2]);
    realm.run(40);
    assert_eq!(realm.owner(hunter), (1, 2));
    let character = realm.clients[hunter].character;
    let items = realm.db.get(character).possessions.items.len();
    let left = realm.clients[thief].loot();
    let refused = realm.clients[hunter].count(|e| matches!(e, GameEvent::ActionRejected { .. }));
    let events = &realm.clients[hunter].events;
    assert_eq!(
        (items, left, refused),
        (1, None, 0),
        "from {from}: {events:?}"
    );
}

#[test]
fn the_debug_view_tells_who_owns_what() {
    let mut realm = Realm::new(wolf_world([238.0, 100.0]), &[0, 1]);
    let walker = realm.enter(195.0, 100.0);
    realm.run(3);
    let (me, wolf) = {
        let client = &realm.clients[walker];
        (client.me, client.monster().unwrap())
    };
    assert!(realm.clients[walker].owners.is_empty(), "not asked for");
    let on = |character, session| FromLink::DebugCores {
        character,
        session,
        on: true,
    };
    realm.link(walker, on);
    realm.run(1);
    let owners = &realm.clients[walker].owners;
    assert_eq!((owners[&me], owners[&wolf]), (0, 1));
    realm.walk(walker, [1.0, 0.0]);
    realm.run(95);
    // The gateway says it again.
    realm.link(walker, on);
    realm.run(1);
    let owners = &realm.clients[walker].owners;
    assert_eq!((owners[&me], owners[&wolf]), (1, 1));
}

/// 50 players and 100 monsters in reach of one border, everybody moving.
#[test]
fn what_a_crowded_border_costs() {
    crowded_border(100, 4.0, 8_000);
}

/// Everybody spread as deep as copies reach: what it costs that they reach so far.
#[test]
fn what_a_deep_crowded_border_costs() {
    crowded_border(240, 24.0, 16_000);
}

/// `apart`: metres between the players.
fn crowded_border(count: u16, apart: f32, most_bytes: u64) {
    let mut monsters = Vec::new();
    let columns = count / 10;
    for n in 0..count {
        let place = [
            205.0 + f32::from(n % columns) * 5.0,
            60.0 + f32::from(n / columns) * 8.0,
        ];
        monsters.push(spawner("sparring", place));
    }
    let mut data = world(SIDE, monsters);
    data.game.player.max_hp = 1_000_000;
    // All of them are after somebody all the time.
    let monster = data.monsters.by_key_mut("sparring").unwrap();
    (monster.aggro_radius, monster.leash_radius) = (40.0, 60.0);
    let mut realm = Realm::new(data, &[0, 1]);
    for n in 0..50u16 {
        let x = 200.0 + (f32::from(n % 10) - 5.0) * apart;
        realm.enter(x, 60.0 + f32::from(n / 10) * 16.0);
    }
    const TICKS: u32 = 400;
    realm.shared.lock().unwrap().bytes.clear();
    for node in realm.nodes.iter_mut().flatten() {
        node.spent.clear();
    }
    for n in 0..TICKS {
        for client in 0..50 {
            let angle = (n / 20 + client as u32) as f32;
            realm.walk(client, [angle.sin(), angle.cos()]);
        }
        realm.run(1);
    }
    let shared = realm.shared.lock().unwrap();
    for (line, bytes) in &shared.bytes {
        println!("{line:?}: {} bytes per tick", bytes / u64::from(TICKS));
        assert!(bytes / u64::from(TICKS) < most_bytes);
    }
    println!("{} hand-overs", shared.hand_overs);
    drop(shared);
    for (area, node) in realm.nodes.iter_mut().enumerate() {
        let Some(node) = node else { continue };
        node.spent.sort();
        let at = |share: usize| node.spent[(node.spent.len() - 1) * share / 100];
        println!(
            "area {area}: tick median {:?}, p99 {:?}, longest {:?}",
            at(50),
            at(99),
            at(100)
        );
    }
    assert_eq!(realm.refused, 0);
    assert!(realm
        .clients
        .iter()
        .all(|c| c.dropped.is_none() && c.entered == 1));
}

/// All nine cores of a map as large as the real one, and players who go all over it.
#[test]
fn nine_cores_and_wanderers() {
    let mut monsters = Vec::new();
    for x in 0..24u8 {
        for z in 0..24u8 {
            let place = [f32::from(x) * 64.0 + 32.0, f32::from(z) * 64.0 + 32.0];
            monsters.push(spawner("sparring", place));
        }
    }
    let mut data = world(1536.0, monsters);
    data.game.player.max_hp = 1_000_000;
    let start = std::time::Instant::now();
    let mut realm = Realm::new(data, &[0, 1, 2, 3, 4, 5, 6, 7, 8]);
    println!("nine cores started in {:?}", start.elapsed());
    for n in 0..36u8 {
        // Around the four corners of the middle area.
        let corner = [
            512.0 + f32::from(n % 2) * 512.0,
            512.0 + f32::from(n / 2 % 2) * 512.0,
        ];
        let angle = f32::from(n);
        realm.enter(
            corner[0] + angle.sin() * 40.0,
            corner[1] + angle.cos() * 40.0,
        );
    }
    for n in 0..1200u32 {
        if n % 100 == 0 {
            for client in 0..36 {
                let angle = fastrand::f32() * 7.0;
                realm.walk(client, [angle.sin(), angle.cos()]);
            }
        }
        realm.run(1);
    }
    for client in 0..36 {
        realm.walk(client, [0.0; 2]);
    }
    realm.run(20);
    let crossed = realm.shared.lock().unwrap().hand_overs;
    println!("{crossed} hand-overs");
    assert!(crossed > 10 && realm.refused == 0);
    for client in &realm.clients {
        assert_eq!((client.dropped, client.entered), (None, 1));
        assert_eq!(client.acked, client.seq);
        assert!(client.longest_gap <= 4, "{}", client.longest_gap);
    }
    // Everybody has as much gold as it was told.
    for client in 0..36 {
        let (character, events) = {
            let client = &realm.clients[client];
            (client.character, &client.events)
        };
        let told = events.iter().map(|e| match e {
            GameEvent::GoldLooted { amount } => i64::from(*amount),
            _ => 0,
        });
        let told: i64 = told.sum();
        assert_eq!(realm.db.get(character).possessions.gold, told);
    }
}

// ------------------------------------------------- people and their stories ---

/// The people of the town whom stories need, with the real stories, on an empty map of nine
/// areas. The quay is in area 1, from x = 250.
fn town_world(places: &[(&str, [f32; 2])]) -> GameData {
    let mut data = real_data();
    stay_put(&mut data);
    data.game.world.view_distance = 48.0;
    let town = data.maps["town"].clone();
    let quay = town.area.iter().find(|area| area.key == "quay").unwrap();
    let mut quay = serde_json::to_value(quay).unwrap();
    quay["shape"] =
        serde_json::json!({ "polygon": [[250, 80], [280, 80], [280, 120], [250, 120]] });
    let empty = world(SIDE, vec![]).maps["world"].clone();
    let map = MapDef {
        id: town.id,
        area: vec![serde_json::from_value(quay).unwrap()],
        ..empty
    };
    let people = data.people.get_mut(town.id).unwrap();
    people
        .persons
        .retain(|p| places.iter().any(|(key, _)| p.key == *key));
    for (key, at) in places {
        let person = people.persons.by_key(key).unwrap();
        let spot = person.day[0].spot.spot().unwrap();
        let spot = people.spots.get_mut(spot).unwrap();
        (spot.step, spot.places) = (*at, vec![*at]);
    }
    data.maps.retain(|map| map.key != "town");
    data.maps.insert(map);
    data
}

fn in_stage(stage: u16) -> Quest {
    Quest {
        phase: Phase::Active,
        stage: Some(NodeId(stage)),
        counts: vec![0],
        deadline: None,
    }
}

/// Somebody who has to bring the clerk to the quay.
fn enter_with_escort(realm: &mut Realm, x: f32, z: f32) -> usize {
    let character = uuid::Uuid::new_v4();
    let position = protocol::Vec3::new(x, 0.0, z);
    realm.db.insert(character, "meadow", position, 100);
    let row = realm.db.get(character);
    row.map = realm.data.maps["world"].id;
    row.stories.quests = vec![(story("men"), in_stage(67))];
    realm.join(character)
}

fn stage(realm: &mut Realm, client: usize) -> u16 {
    let (character, (area, _)) = (realm.clients[client].character, realm.owner(client));
    let quest = realm.node(area).sim.quest(character, story("men"));
    quest.unwrap().stage.unwrap().0
}

/// The only person that a player sees.
fn person(realm: &Realm, client: usize) -> EntityId {
    let is_person = |kind: &EntityKind| matches!(kind, EntityKind::Townsperson { .. });
    realm.clients[client].sees(is_person).unwrap()
}

fn place(realm: &Realm, client: usize, id: EntityId) -> protocol::Vec3 {
    realm.clients[client].seen[&id].1
}

fn go_to(realm: &mut Realm, client: usize, x: f32) {
    let step = realm.data.game.player.move_speed / 20.0;
    loop {
        let left = x - realm.clients[client].position.x;
        if left.abs() < step {
            break;
        }
        realm.walk(client, [left.signum(), 0.0]);
        realm.run(1);
    }
    realm.walk(client, [0.0; 2]);
    realm.run(8);
}

fn notices(realm: &Realm, client: usize) -> Vec<&str> {
    let events = realm.clients[client].events.iter();
    let texts = events.filter_map(|e| match e {
        GameEvent::Notice { text } => Some(text.as_str()),
        _ => None,
    });
    texts.collect()
}

/// What somebody was seen to begin, in order.
fn doings(realm: &Realm, client: usize, who: EntityId) -> Vec<protocol::ActivityId> {
    let events = realm.clients[client].events.iter();
    let doings = events.filter_map(|e| match e {
        GameEvent::Doing { id, doing } if *id == who => Some(*doing),
        _ => None,
    });
    doings.collect()
}

const LOST: &str = "You have lost Emmerich Quill. He goes back to the town hall.";

#[test]
fn a_conversation_goes_on_behind_the_border() {
    // The first one is on the core that the guest is handed over to, the second one stays
    // somebody of another core.
    for baker in [[221.5, 100.0], [199.0, 100.0]] {
        let stays = baker[0] < 200.0;
        let mut realm = Realm::new(town_world(&[("baker", baker)]), &[0, 1]);
        let talking = realm.data.game.townsfolk.talking;
        let guest = realm.enter(if stays { 201.0 } else { 195.0 }, 100.0);
        if !stays {
            go_to(&mut realm, guest, 219.0);
        }
        realm.run(5);
        let target = person(&realm, guest);
        assert_eq!(realm.owner(guest).0, u8::from(stays));
        let is_line = |e: &GameEvent| matches!(e, GameEvent::TalkLine { .. });
        let is_choice = |e: &GameEvent| matches!(e, GameEvent::TalkOptions { .. });
        let is_end = |e: &GameEvent| matches!(e, GameEvent::TalkEnded { .. });

        realm.game(guest, GameRequest::Talk { target });
        realm.run(20);
        let client = &realm.clients[guest];
        assert_eq!((client.count(is_choice), client.count(is_end)), (1, 0));
        assert_eq!(
            doings(&realm, guest, target),
            [talking],
            "stops and listens"
        );
        realm.run(60);
        assert_eq!(
            doings(&realm, guest, target),
            [talking],
            "goes on listening"
        );

        if !stays {
            go_to(&mut realm, guest, 220.7);
            assert_eq!(realm.owner(guest), (1, 2));
        }
        realm.run(60);
        assert_eq!(realm.clients[guest].count(is_end), 0);
        assert_eq!(doings(&realm, guest, target), [talking]);
        let lines = realm.clients[guest].count(is_line);
        realm.game(guest, GameRequest::TalkChoose { option: 0 });
        realm.run(5);
        assert!(
            realm.clients[guest].count(is_line) > lines,
            "it was understood"
        );

        // By walking away it ends, as always, and the baker goes back to work.
        let away = if stays { 206.0 } else { 228.0 };
        go_to(&mut realm, guest, away);
        realm.run(10);
        assert_eq!(realm.clients[guest].count(is_end), 1);
        assert_eq!(doings(&realm, guest, target).len(), 2);
        assert_ne!(doings(&realm, guest, target)[1], talking);
    }
}

#[test]
fn whoever_follows_comes_along() {
    let hall = [195.0, 100.0];
    let mut realm = Realm::new(town_world(&[("clerk", hall)]), &[0, 1]);
    let guide = enter_with_escort(&mut realm, 197.0, 100.0);
    let watcher = realm.enter(215.0, 112.0);
    realm.run(5);
    let clerk = person(&realm, guide);
    realm.game(guide, GameRequest::Talk { target: clerk });
    realm.run(5);
    go_to(&mut realm, guide, 247.0);
    assert_eq!(realm.owner(guide), (1, 2));
    realm.run(60);
    let apart = |realm: &Realm| {
        collision::distance(place(realm, guide, clerk), realm.clients[guide].position)
    };
    assert!(apart(&realm) < 4.0, "{} m apart", apart(&realm));
    assert_eq!(stage(&mut realm, guide), 67);
    go_to(&mut realm, guide, 255.0);
    realm.run(100);
    assert_eq!(stage(&mut realm, guide), 21);
    let safe = "Emmerich Quill is safe at the quay, and so are the purses.";
    assert_eq!(notices(&realm, guide), [safe]);
    // To whoever saw it nothing jumped, and there was only ever one of them.
    for client in [guide, watcher] {
        let client = &realm.clients[client];
        assert!(client.despawns.is_empty(), "{:?}", client.despawns);
        assert_eq!(client.spawns[&clerk], 1);
    }

    // He walks back to the town hall, on the core where he lives.
    realm.run(1600);
    let back = place(&realm, watcher, clerk);
    let left = collision::distance(back, protocol::Vec3::new(hall[0], 0.0, hall[1]));
    assert!(left < 0.5, "{left} m from the town hall");
    assert_eq!(person(&realm, watcher), clerk);
}

#[test]
fn somebody_of_another_core_begins_to_follow_and_is_with_one_only() {
    let hall = [203.0, 100.0];
    let mut realm = Realm::new(town_world(&[("clerk", hall)]), &[0, 1]);
    let first = enter_with_escort(&mut realm, 199.0, 100.0);
    let second = enter_with_escort(&mut realm, 204.0, 102.0);
    realm.run(5);
    let clerk = person(&realm, first);
    realm.game(first, GameRequest::Talk { target: clerk });
    realm.run(10);
    realm.game(second, GameRequest::Talk { target: clerk });
    realm.run(10);
    let busy = "Emmerich Quill is out with somebody else. Ask him again when he is back.";
    assert_eq!(notices(&realm, second), [busy]);
    go_to(&mut realm, first, 180.0);
    realm.run(60);
    let left = collision::distance(place(&realm, first, clerk), realm.clients[first].position);
    assert!(left < 4.0, "{left} m apart");
    assert_eq!(
        (stage(&mut realm, first), stage(&mut realm, second)),
        (67, 67)
    );

    // Whoever leaves the game loses him; he goes home over the border.
    realm.link(first, |character, session| FromLink::Detach {
        character,
        session,
    });
    realm.run(900);
    let back = place(&realm, second, clerk);
    let left = collision::distance(back, protocol::Vec3::new(hall[0], 0.0, hall[1]));
    assert!(left < 0.5, "{left} m from the town hall");
    // And can be asked again.
    realm.game(second, GameRequest::Talk { target: clerk });
    realm.run(5);
    go_to(&mut realm, second, 215.0);
    realm.run(60);
    let left = collision::distance(place(&realm, second, clerk), realm.clients[second].position);
    assert!(left < 4.0, "{left} m apart");
}

#[test]
fn nobody_is_gone_for_good_with_a_core() {
    let hall = [195.0, 100.0];
    let mut realm = Realm::new(town_world(&[("clerk", hall)]), &[0, 1]);
    let guide = enter_with_escort(&mut realm, 197.0, 100.0);
    let watcher = realm.enter(190.0, 105.0);
    realm.run(5);
    let clerk = person(&realm, guide);
    realm.game(guide, GameRequest::Talk { target: clerk });
    realm.run(5);
    go_to(&mut realm, guide, 235.0);
    realm.run(60);
    assert_eq!(realm.owner(guide).0, 1);
    realm.clients.remove(guide);
    realm.kill(1);
    let watcher = watcher - 1;
    realm.run(200);
    let again = person(&realm, watcher);
    let left = collision::distance(
        place(&realm, watcher, again),
        protocol::Vec3::new(hall[0], 0.0, hall[1]),
    );
    assert!(left < 0.5, "{left} m from the town hall");
}

#[test]
fn if_the_home_core_dies_he_goes_on_following_and_vanishes_afterwards() {
    let mut realm = Realm::new(town_world(&[("clerk", [195.0, 100.0])]), &[0, 1]);
    let guide = enter_with_escort(&mut realm, 197.0, 100.0);
    realm.run(5);
    let clerk = person(&realm, guide);
    realm.game(guide, GameRequest::Talk { target: clerk });
    realm.run(5);
    go_to(&mut realm, guide, 240.0);
    realm.run(60);
    realm.kill(0);
    realm.run(200);
    go_to(&mut realm, guide, 255.0);
    realm.run(100);
    assert_eq!(stage(&mut realm, guide), 21);
    assert!(!notices(&realm, guide).contains(&LOST));
    assert!(!realm.clients[guide].seen.contains_key(&clerk));
}

#[test]
fn the_party_is_asked_behind_the_border_too() {
    let mut realm = Realm::new(town_world(&[("captain", [198.0, 100.0])]), &[0, 1]);
    let done = Quest {
        phase: Phase::Done,
        ..Quest::default()
    };
    let mut clients = Vec::new();
    // The last one is too far away.
    for x in [196.0, 204.0, 240.0] {
        let character = uuid::Uuid::new_v4();
        let position = protocol::Vec3::new(x, 0.0, 100.0);
        realm.db.insert(character, "meadow", position, 100);
        let row = realm.db.get(character);
        row.map = realm.data.maps["world"].id;
        row.xp = 1_000_000;
        row.stories.quests = vec![(story("pelt"), done.clone())];
        clients.push(realm.join(character));
    }
    let [one, friend, far] = clients[..] else {
        unreachable!()
    };
    realm.party(&clients);
    realm.run(5);
    let quest = |realm: &mut Realm, client: usize| {
        let (character, (area, _)) = (realm.clients[client].character, realm.owner(client));
        let sim = &realm.node(area).sim;
        sim.quest(character, story("men")).and_then(|q| q.stage)
    };
    let captain = person(&realm, one);
    realm.game(one, GameRequest::Talk { target: captain });
    realm.run(1);
    for _ in 0..12 {
        if quest(&mut realm, one).is_some() {
            break;
        }
        realm.game(one, GameRequest::TalkChoose { option: 0 });
        realm.game(one, GameRequest::TalkContinue);
        realm.run(1);
    }
    let begun = quest(&mut realm, one);
    assert!(begun.is_some());
    realm.run(5);
    assert_eq!(realm.owner(friend).0, 1);
    let is_offer = |e: &GameEvent| matches!(e, GameEvent::QuestOffered { .. });
    let offers = [one, friend, far].map(|c| realm.clients[c].count(is_offer));
    assert_eq!(offers, [0, 1, 0]);
    let answer = GameRequest::AnswerQuest {
        story: story("men"),
        accept: true,
    };
    realm.game(friend, answer);
    realm.run(2);
    assert_eq!(quest(&mut realm, friend), begun);
}
