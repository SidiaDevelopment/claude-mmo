//! Skills, mana, experience, equipment, potions, gold and the shop, with
//! exact ticks and a database played by the test.

mod common;

use common::harness::*;
use common::skill;
use common::stage::*;
use protocol::{
    ActionError, ActionKind, EntityId, EntityKind, GameEvent, GameRequest, ItemError, ItemRequest,
    ShopError, ShopRequest, Vec3,
};
use rules::Place;
use uuid::Uuid;

fn refused(events: &[GameEvent]) -> Option<ActionError> {
    events.iter().find_map(|e| match e {
        GameEvent::ActionRejected {
            action: ActionKind::UseSkill,
            reason,
        } => Some(*reason),
        _ => None,
    })
}

fn hits(events: &[GameEvent], by: EntityId) -> Vec<(EntityId, u32)> {
    let pick = |e: &GameEvent| match e {
        GameEvent::Attack {
            attacker,
            target,
            damage,
            ..
        } if *attacker == by => Some((*target, *damage)),
        _ => None,
    };
    events.iter().filter_map(pick).collect()
}

fn tough(data: &mut gamedata::GameData) {
    data.monsters.by_key_mut("dummy").unwrap().max_hp = 100_000;
}

// ---------------------------------------------------------------- skills ---

/// Each check hides the ones after it: WrongState, UnknownSkill, SafeZone,
/// InvalidTarget, OnCooldown, NotEnoughMana, OutOfRange.
#[test]
fn skill_refusals_in_their_order() {
    let mut s = Stage::with(tough);
    let dead = s.enter_as("dead", "arena", near(DUMMY, 3.0), |c| c.hp = 0);
    let events = s.skill(dead, "nonsense", None);
    assert_eq!(refused(&events), Some(ActionError::WrongState));

    let safe = s.enter_as("safe", "haven", Vec3::default(), |_| {});
    let events = s.skill(safe, "nonsense", None);
    assert_eq!(refused(&events), Some(ActionError::UnknownSkill));
    for skill in ["power_strike", "whirlwind", "fire_bolt"] {
        let events = s.skill(safe, skill, None);
        assert_eq!(refused(&events), Some(ActionError::SafeZone), "{skill}");
    }
    assert_eq!(refused(&s.skill(safe, "mend", None)), None, "allowed");
    let events = s.ask(safe, GameRequest::StartAttack { target: safe.id });
    let attack = GameEvent::ActionRejected {
        action: ActionKind::StartAttack,
        reason: ActionError::SafeZone,
    };
    assert_eq!(events, [attack]);

    let a = s.enter("a", near(DUMMY, 5.0));
    let dummy = s.monster(a);
    // Out of mana, out of range and without a target.
    let poor = s.enter_as("poor", "arena", near(DUMMY, 6.0), |c| {
        c.last_save.age = Some(std::time::Duration::from_secs(60));
        c.mana = 1;
    });
    for target in [None, Some(poor.id), Some(EntityId(77_777))] {
        let events = s.skill(poor, "power_strike", target);
        assert_eq!(refused(&events), Some(ActionError::InvalidTarget));
    }
    let events = s.skill(poor, "power_strike", Some(dummy));
    assert_eq!(refused(&events), Some(ActionError::NotEnoughMana));
    let events = s.skill(poor, "mend", None);
    assert_eq!(refused(&events), Some(ActionError::NotEnoughMana));
    let events = s.skill(a, "power_strike", Some(dummy));
    assert_eq!(refused(&events), Some(ActionError::OutOfRange));

    // On cooldown and too poor at the same time: 14 + 18 + 14 of 50 mana.
    assert_eq!(refused(&s.skill(a, "fire_bolt", Some(dummy))), None);
    assert_eq!(refused(&s.skill(a, "whirlwind", None)), None);
    s.run(80);
    assert_eq!(refused(&s.skill(a, "fire_bolt", Some(dummy))), None);
    let events = s.skill(a, "fire_bolt", Some(dummy));
    assert_eq!(refused(&events), Some(ActionError::OnCooldown));
    let events = s.skill(a, "mend", None);
    assert_eq!(refused(&events), Some(ActionError::NotEnoughMana));
}

#[test]
fn a_refused_skill_costs_nothing() {
    let mut s = Stage::with(tough);
    let a = s.enter("a", near(DUMMY, 5.0));
    let dummy = s.monster(a);
    s.skill(a, "power_strike", Some(dummy));
    assert_eq!(stats(&game_events(&s.run(5), "a")), None);
    s.walk(a, [-1.0, 0.0], 10);
    assert_eq!(refused(&s.skill(a, "power_strike", Some(dummy))), None);
}

/// Strikes the place, not the target, and only when its time has come.
#[test]
fn a_blast_strikes_later_and_everybody_sees_where() {
    let mut s = Stage::with(|d| {
        tough(d);
        let spawner = &mut d.maps.by_key_mut("arena").unwrap().spawner[0];
        (spawner.count, spawner.radius) = (4, 1.5);
    });
    let a = s.enter("a", near(DUMMY, 12.0));
    s.enter("b", near(DUMMY, 14.0));
    let dummy = s.monster(a);
    assert_eq!(
        refused(&s.skill(a, "blast", None)),
        Some(ActionError::InvalidTarget)
    );
    s.skill(a, "blast", Some(dummy));
    let seen = game_events(&s.run(1), "b");
    let GameEvent::SkillUsed { at: Some(at), .. } = seen[0] else {
        panic!("{seen:?}");
    };
    assert!((at.x - DUMMY.x).abs() < 2.0 && (at.z - DUMMY.z).abs() < 2.0);
    assert_eq!(hits(&game_events(&s.run(38), "b"), a.id), [], "not yet");
    let mut struck = hits(&game_events(&s.run(3), "b"), a.id);
    struck.dedup_by_key(|h| h.0);
    assert_eq!(struck.len(), 4, "everybody around the place, once");
    assert_eq!(hits(&game_events(&s.run(60), "b"), a.id), [], "only once");
}

#[test]
fn what_each_skill_does() {
    let mut s = Stage::with(|d| {
        tough(d);
        let spawner = &mut d.maps.by_key_mut("arena").unwrap().spawner[0];
        (spawner.count, spawner.radius) = (4, 1.5);
    });
    let a = s.enter_as("a", "arena", near(DUMMY, 2.0), |c| c.hp = 30);
    let b = s.enter("b", near(DUMMY, 10.0));
    let dummy = s.monster(a);

    s.skill(a, "fire_bolt", Some(dummy));
    let seen = game_events(&s.run(1), "b");
    let used = GameEvent::SkillUsed {
        caster: a.id,
        skill: skill("fire_bolt"),
        at: None,
    };
    assert_eq!(seen[0], used, "bystanders see it, before the hit");
    let bolt = hits(&seen, a.id);
    assert!(
        matches!(bolt[..], [(t, 8..=10)] if t == dummy),
        "5 x 1.8 = 9: {bolt:?}"
    );

    s.skill(a, "whirlwind", None);
    let events = game_events(&s.run(1), "a");
    let mut struck = hits(&events, a.id);
    struck.dedup_by_key(|h| h.0);
    assert_eq!(struck.len(), 4, "every monster within 4 m, once");
    assert!(struck.iter().all(|h| (6..=8).contains(&h.1)), "{struck:?}");
    assert_eq!(stats(&events).unwrap().mana, 50 - 14 - 18);

    s.skill(b, "mend", None);
    let healed = game_events(&s.run(1), "a");
    let health = GameEvent::Health {
        id: b.id,
        hp: 100,
        max_hp: 100,
    };
    assert!(healed.contains(&health), "also at full health");
    let c = s.enter_as("c", "arena", near(DUMMY, 12.0), |c| c.hp = 30);
    s.skill(c, "mend", None);
    let healed = game_events(&s.run(1), "b");
    let health = GameEvent::Health {
        id: c.id,
        hp: 75,
        max_hp: 100,
    };
    assert!(healed.contains(&health), "{healed:?}");
}

#[test]
fn area_damage_needs_nobody_to_hit() {
    let mut s = Stage::new();
    let a = s.enter("a", Vec3::default());
    assert_eq!(refused(&s.skill(a, "whirlwind", None)), None);
    let events = game_events(&s.run(1), "a");
    assert_eq!(stats(&events).unwrap().mana, 32);
    let events = s.skill(a, "whirlwind", Some(EntityId(3)));
    assert_eq!(refused(&events), Some(ActionError::OnCooldown));
}

#[test]
fn mana_comes_back_also_in_combat() {
    let mut s = Stage::with(tough);
    let a = s.enter("a", near(DUMMY, 2.0));
    let dummy = s.monster(a);
    s.request(a, GameRequest::StartAttack { target: dummy });
    s.skill(a, "power_strike", Some(dummy));
    let mut mana = Vec::new();
    for _ in 0..320 {
        let events = game_events(&s.run(1), "a");
        mana.extend(stats(&events).map(|s| (s.mana, s.hp)));
    }
    let mut mana: Vec<u32> = mana.into_iter().map(|m| m.0).collect();
    mana.dedup();
    assert_eq!(mana, [40, 44, 48, 50], "4 every 5 s up to the maximum");
}

// ------------------------------------------------------------ experience ---

#[test]
fn a_kill_gives_experience_gold_and_a_level() {
    let mut s = Stage::new();
    // 80 of 100 needed; a sack is worth 20.
    let a = s.enter_as("a", "arena", near(SACK, 2.0), |c| (c.xp, c.hp) = (80, 40));
    let b = s.enter("b", near(SACK, 5.0));
    let sack = s.look(
        b,
        |k| matches!(k, EntityKind::Monster { monster, .. } if *monster == common::monster("sack")),
    );
    let events = s.kill(a);
    let mine = game_events(&events, "a");
    let at = |wanted: &GameEvent| mine.iter().position(|e| e == wanted).expect("told");
    let died = GameEvent::Died {
        id: sack,
        killer: Some(a.id),
    };
    let level = GameEvent::LevelUp { id: a.id, level: 2 };
    let health = GameEvent::Health {
        id: a.id,
        hp: 115,
        max_hp: 115,
    };
    let order = [
        at(&died),
        at(&GameEvent::XpGained { amount: 20 }),
        at(&level),
        at(&health),
        at(&GameEvent::GoldLooted { amount: 5 }),
    ];
    assert!(order.is_sorted(), "{order:?} in {mine:?}");
    let last = stats(&mine).unwrap();
    assert_eq!((last.level, last.xp, last.xp_next), (2, 0, 220));
    assert_eq!((last.hp, last.max_hp), (115, 115));
    assert_eq!((last.mana, last.max_mana), (58, 58));
    assert_eq!((last.attack, last.gold), (7, 5));
    let theirs = game_events(&events, "b");
    assert!(theirs.contains(&level) && theirs.contains(&health));
    let private = |e: &GameEvent| {
        matches!(
            e,
            GameEvent::XpGained { .. } | GameEvent::GoldLooted { .. } | GameEvent::Stats(_)
        )
    };
    assert!(!theirs.iter().any(private), "{theirs:?}");
    let kind = |k: &EntityKind| matches!(k, EntityKind::Player { level: 2, .. });
    s.look(b, kind);

    // It is saved and comes back.
    s.h.detach("a", a.character);
    s.h.run_jobs();
    let stored = s.h.db.get(a.character);
    assert_eq!((stored.xp, stored.hp, stored.mana), (100, 115, 58));
    assert_eq!(stored.possessions.gold, 5);
}

#[test]
fn level_ten_is_the_end() {
    let mut s = Stage::new();
    let all: i64 = [100, 220, 380, 600, 900, 1300, 1800, 2400, 3200]
        .iter()
        .sum();
    let a = s.enter_as("a", "arena", near(SACK, 2.0), |c| c.xp = all - 20);
    s.kill(a);
    s.h.detach("a", a.character);
    s.h.run_jobs();
    s.h.join(1, "a", a.character, 2);
    let end = entered(&s.run(1), "a").stats;
    assert_eq!((end.level, end.xp, end.xp_next), (10, 0, 0));
    assert_eq!(
        (end.max_hp, end.max_mana, end.attack),
        (100 + 9 * 15, 50 + 9 * 8, 5 + 9 * 2)
    );
    s.run(40);
    s.h.attach(1, "a", a.character, 2);
    let target = spawned(&s.run(1), "a")
        .into_iter()
        .find(|s| matches!(s.kind, EntityKind::Monster { .. }))
        .unwrap()
        .id;
    s.request(a, GameRequest::StartAttack { target });
    let events = game_events(&s.run(40), "a");
    assert!(events.contains(&GameEvent::XpGained { amount: 20 }));
    let leveled = |e: &GameEvent| matches!(e, GameEvent::LevelUp { .. });
    assert!(!events.iter().any(leveled));
    let end = stats(&events).unwrap();
    assert_eq!((end.level, end.xp, end.xp_next), (10, 0, 0));
}

fn gained(events: &[common::Event], session: &str) -> Option<u32> {
    game_events(events, session).iter().find_map(|e| match e {
        GameEvent::XpGained { amount } => Some(*amount),
        _ => None,
    })
}

#[test]
fn a_party_shares_experience_but_not_gold() {
    let mut s = Stage::with(|d| {
        d.monsters.by_key_mut("sack").unwrap().xp = 21;
        d.game.world.view_distance = 60.0;
    });
    let a = s.enter("a", near(SACK, 2.0));
    let near_by = s.enter("near", near(SACK, 39.0));
    let far = s.enter("far", near(SACK, 41.0));
    let elsewhere = s.enter_as("elsewhere", "haven", Vec3::default(), |_| {});
    let dead = s.enter_as("dead", "arena", near(SACK, 3.0), |c| c.hp = 0);
    s.enter("stranger", near(SACK, 4.0));

    // Social has never been reached.
    let events = s.kill(a);
    assert_eq!(gained(&events, "a"), Some(21));
    assert_eq!(gained(&events, "near"), None);

    let members = [a, near_by, far, elsewhere, dead].map(|m| m.character);
    s.h.party(&members);
    s.run(40);
    let events = s.kill(a);
    // 21 + 10 % = 23.1, halved and rounded down.
    assert_eq!(gained(&events, "a"), Some(11));
    assert_eq!(gained(&events, "near"), Some(11));
    for session in ["far", "elsewhere", "dead", "stranger"] {
        assert_eq!(gained(&events, session), None, "{session}");
    }
    let gold = GameEvent::GoldLooted { amount: 5 };
    assert!(game_events(&events, "a").contains(&gold));
    assert!(!game_events(&events, "near").contains(&gold));

    // Leaving the party counts at once.
    let left = core_service::social::PartyChange::One {
        character: near_by.character,
        party: None,
    };
    let left = core_service::sim::Control::Parties(left);
    s.h.sim.handle_control(left, s.h.now);
    s.run(40);
    let events = s.kill(a);
    assert_eq!(gained(&events, "a"), Some(21));
}

// ------------------------------------------------------------- equipment ---

#[test]
fn four_slots_and_what_they_do() {
    let mut s = Stage::new();
    let mut items = Vec::new();
    let character = Uuid::new_v4();
    s.h.db.insert(character, "arena", near(OGRE, 40.0), 100);
    for (slot, key) in ["iron_sword", "leather_cap", "leather_vest", "vigor_ring"]
        .into_iter()
        .enumerate()
    {
        let place = Place::Bag(slot as u16);
        items.push(s.h.db.give(character, key, place));
    }
    s.h.join(1, "a", character, 1);
    let id = entered(&s.run(1), "a").you;
    let a = Actor {
        character,
        session: "a",
        id,
    };
    s.enter("b", near(OGRE, 38.0));
    for item in &items {
        let (result, events) = s.item(a, ItemRequest::Equip { item: *item });
        assert_eq!(result, Ok(()));
        assert!(stats(&events).is_some());
    }
    let all = game_events(&s.run(1), "b");
    let health = |hp, max_hp| GameEvent::Health { id, hp, max_hp };
    assert!(all.contains(&health(100, 125)), "the ring: {all:?}");
    let places: Vec<_> = items
        .iter()
        .map(|i| s.h.sim.inventory(character).unwrap().get(*i).unwrap().place)
        .collect();
    assert_eq!(places, [0, 1, 2, 3].map(Place::Equipped));
    s.h.attach(1, "a", character, 1);
    let worn = entered(&s.run(1), "a").stats;
    assert_eq!((worn.attack, worn.defense, worn.max_hp), (14, 6, 125));

    // Health does not stay above the maximum.
    s.skill(a, "mend", None);
    s.run(1);
    let (_, events) = s.item(a, ItemRequest::Unequip { item: items[3] });
    let after = stats(&events).unwrap();
    assert_eq!((after.hp, after.max_hp), (100, 100));
    assert!(game_events(&s.run(1), "b").contains(&health(100, 100)));
}

#[test]
fn defense_takes_the_edge_off_but_never_all() {
    for (defense, expected) in [(0, 51..=69), (50, 1..=19), (1000, 1..=1)] {
        let mut s = Stage::with(|d| d.items.by_key_mut("leather_vest").unwrap().defense = defense);
        let character = Uuid::new_v4();
        s.h.db.insert(character, "arena", near(OGRE, 3.0), 100);
        s.h.db.give(character, "leather_vest", Place::Equipped(2));
        s.h.join(1, "a", character, 1);
        let events = s.run(40);
        let me = entered(&events, "a").you;
        let damage = game_events(&events, "a").iter().find_map(|e| match e {
            GameEvent::Attack { target, damage, .. } if *target == me => Some(*damage),
            _ => None,
        });
        assert!(expected.contains(&damage.unwrap()), "{defense}: {damage:?}");
    }
}

// --------------------------------------------------------------- potions ---

#[test]
fn potions_share_a_cooldown_and_are_used_up() {
    let mut s = Stage::new();
    let character = Uuid::new_v4();
    s.h.db.insert(character, "arena", Vec3::default(), 40);
    let health =
        s.h.db
            .give_stack(character, "health_potion", Place::Bag(0), 2);
    let mana =
        s.h.db
            .give_stack(character, "mana_potion", Place::Bag(1), 1);
    let sword = s.h.db.give(character, "iron_sword", Place::Bag(2));
    s.h.join(1, "a", character, 1);
    let id = entered(&s.run(1), "a").you;
    let a = Actor {
        character,
        session: "a",
        id,
    };
    let use_item = |item| ItemRequest::Use { item };
    assert_eq!(s.item(a, use_item(sword)).0, Err(ItemError::NotUsable));
    let unknown = use_item(Uuid::new_v4());
    assert_eq!(s.item(a, unknown).0, Err(ItemError::NoSuchItem));

    let (result, _) = s.item(a, use_item(health));
    assert_eq!(result, Ok(()));
    let healed = GameEvent::Health {
        id,
        hp: 90,
        max_hp: 100,
    };
    assert!(game_events(&s.run(1), "a").contains(&healed));
    assert_eq!(s.item(a, use_item(mana)).0, Err(ItemError::OnCooldown));
    s.run(158);
    assert_eq!(s.item(a, use_item(mana)).0, Err(ItemError::OnCooldown));
    s.skill(a, "whirlwind", None);
    s.run(1);
    let (result, events) = s.item(a, use_item(mana));
    assert_eq!(result, Ok(()), "8 seconds later");
    let gone = |e: &GameEvent| matches!(e, GameEvent::InventoryChanged { removed, .. } if removed == &[mana]);
    assert!(events.iter().any(gone), "the last one: {events:?}");
    assert_eq!(stats(&game_events(&s.run(1), "a")).unwrap().mana, 50);
    let left = s.h.sim.inventory(character).unwrap().get(health).unwrap();
    assert_eq!(left.quantity, 1);

    // Leaving and entering again does not help.
    s.h.detach("a", character);
    s.h.run_jobs();
    s.h.join(1, "a", character, 2);
    s.run(1);
    assert_eq!(s.item(a, use_item(health)).0, Err(ItemError::OnCooldown));
}

#[test]
fn the_dead_do_not_drink() {
    let mut s = Stage::new();
    let character = Uuid::new_v4();
    s.h.db.insert(character, "arena", Vec3::default(), 0);
    let item = s.h.db.give(character, "health_potion", Place::Bag(0));
    s.h.join(1, "a", character, 1);
    let id = entered(&s.run(1), "a").you;
    let a = Actor {
        character,
        session: "a",
        id,
    };
    let (result, _) = s.item(a, ItemRequest::Use { item });
    assert_eq!(result, Err(ItemError::WrongState));
}

// ---------------------------------------------------------------- stacks ---

#[test]
fn loot_goes_onto_a_stack_with_room() {
    let mut s = Stage::new();
    let character = Uuid::new_v4();
    s.h.db.insert(character, "arena", near(SACK, 2.0), 100);
    let stack = s.h.db.give_stack(character, "herb", Place::Bag(4), 4);
    s.h.join(1, "a", character, 1);
    let id = entered(&s.run(1), "a").you;
    let a = Actor {
        character,
        session: "a",
        id,
    };
    for expected in [vec![5], vec![1, 5]] {
        s.kill(a);
        let drop = s.look(a, |k| matches!(k, EntityKind::Loot { yours: true, .. }));
        s.ask(a, GameRequest::PickUp { drop });
        let gone = game_events(&s.run(1), "a");
        assert!(gone.contains(&GameEvent::Despawn { id: drop }));
        let inventory = s.h.sim.inventory(character).unwrap();
        let mut herbs: Vec<_> = inventory.items().map(|i| i.quantity).collect();
        herbs.sort();
        assert_eq!(herbs, expected);
        assert_eq!(inventory.get(stack).unwrap().quantity, 5);
        s.run(40);
    }
}

// ------------------------------------------------------------------ shop ---

fn buy(npc: EntityId, item: &str, quantity: u16) -> ShopRequest {
    let item = common::item(item);
    ShopRequest::Buy {
        npc,
        item,
        quantity,
    }
}

#[test]
fn buying_and_selling() {
    let mut s = Stage::new();
    let a = s.enter_as("a", "arena", near(MERCHANT, 3.0), |c| {
        c.possessions.gold = 325
    });
    let npc = s.npc(a, "merchant");
    let (result, events) = s.shop(a, buy(npc, "health_potion", 30));
    assert_eq!(result, Ok(()));
    let GameEvent::InventoryChanged { upserts, .. } = &events[0] else {
        panic!("{events:?}")
    };
    let mut stacks: Vec<_> = upserts.iter().map(|i| (i.slot, i.quantity)).collect();
    stacks.sort();
    assert_eq!(stacks, [(0, 20), (1, 10)]);
    assert_eq!(stats(&events[1..2]).unwrap().gold, 25);
    assert!(matches!(events[2], GameEvent::ShopResult { .. }));
    let first = upserts.iter().find(|i| i.slot == 0).unwrap().id;

    // A quarter of 10, rounded down, for each.
    let sell = |item, quantity| ShopRequest::Sell {
        npc,
        item,
        quantity,
    };
    assert_eq!(s.shop(a, sell(first, 5)).0, Ok(()));
    assert_eq!(s.h.sim.gold(a.character), Some(35));
    let rest = s.h.sim.inventory(a.character).unwrap().get(first).unwrap();
    assert_eq!(rest.quantity, 15);
    assert_eq!(s.shop(a, sell(first, 15)).0, Ok(()));
    assert_eq!(s.h.sim.gold(a.character), Some(65));
    assert!(s.h.sim.inventory(a.character).unwrap().get(first).is_none());
}

#[test]
fn every_way_a_shop_refuses() {
    let mut s = Stage::new();
    let character = Uuid::new_v4();
    s.h.db.insert(character, "arena", near(MERCHANT, 3.0), 100);
    s.h.db.get(character).possessions.gold = 1000;
    let mut give = |key, place| s.h.db.give(character, key, place);
    let relic = give("relic", Place::Bag(0));
    let worn = give("iron_sword", Place::Equipped(0));
    let pelt = give("wolf_pelt", Place::Bag(1));
    for slot in 2..29 {
        give("wolf_pelt", Place::Bag(slot));
    }
    s.h.join(1, "a", character, 1);
    let id = entered(&s.run(1), "a").you;
    let a = Actor {
        character,
        session: "a",
        id,
    };
    let npc = s.npc(a, "merchant");
    let guard = s.npc(a, "guard");
    let sell = |npc, item, quantity| ShopRequest::Sell {
        npc,
        item,
        quantity,
    };
    let cases = [
        (buy(guard, "health_potion", 1), ShopError::InvalidNpc),
        (buy(id, "health_potion", 1), ShopError::InvalidNpc),
        (
            buy(EntityId(u32::MAX), "health_potion", 1),
            ShopError::InvalidNpc,
        ),
        (sell(guard, pelt, 1), ShopError::InvalidNpc),
        (buy(npc, "iron_sword", 1), ShopError::NotSold),
        (buy(npc, common::GONE, 0), ShopError::NotSold),
        (buy(npc, "health_potion", 0), ShopError::InvalidQuantity),
        (buy(npc, "health_potion", 100), ShopError::InvalidQuantity),
        (
            buy(npc, "health_potion", u16::MAX),
            ShopError::InvalidQuantity,
        ),
        (buy(npc, "leather_vest", 21), ShopError::NotEnoughGold),
        (buy(npc, "leather_vest", 2), ShopError::BagFull),
        (sell(npc, relic, 1), ShopError::InvalidItem),
        (sell(npc, worn, 1), ShopError::InvalidItem),
        (sell(npc, Uuid::new_v4(), 1), ShopError::InvalidItem),
        (sell(npc, pelt, 0), ShopError::InvalidQuantity),
        (sell(npc, pelt, 2), ShopError::InvalidQuantity),
    ];
    for (request, error) in cases {
        let (result, events) = s.shop(a, request.clone());
        assert_eq!(result, Err(error), "{request:?}");
        assert_eq!(events.len(), 1);
    }
    assert_eq!(s.h.sim.gold(character), Some(1000));
    assert_eq!(s.shop(a, sell(npc, pelt, 1)).0, Ok(()));
    assert_eq!(s.h.sim.gold(character), Some(1001), "at least 1");

    s.walk(a, [1.0, 0.0], 5);
    let (result, _) = s.shop(a, buy(npc, "health_potion", 1));
    assert_eq!(result, Err(ShopError::OutOfRange));
    let dead = s.enter_as("dead", "arena", near(MERCHANT, 3.0), |c| c.hp = 0);
    let (result, _) = s.shop(dead, buy(npc, "health_potion", 1));
    assert_eq!(result, Err(ShopError::WrongState));
}

#[test]
fn shop_requests_wait_for_each_other() {
    let mut s = Stage::new();
    let a = s.enter_as("a", "arena", near(MERCHANT, 3.0), |c| {
        c.possessions.gold = 25
    });
    let npc = s.npc(a, "merchant");
    for req in 1..=20 {
        let op = buy(npc, "health_potion", 1);
        s.request(a, GameRequest::Shop { req, op });
    }
    s.h.run_jobs();
    let mut results = Vec::new();
    for event in game_events(&s.h.events(1), "a") {
        if let GameEvent::ShopResult { result, .. } = event {
            results.push(result);
        }
    }
    let count = |wanted| results.iter().filter(|r| **r == wanted).count();
    assert_eq!(
        (
            count(Err(ShopError::Busy)),
            count(Ok(())),
            count(Err(ShopError::NotEnoughGold))
        ),
        (11, 2, 7)
    );
    assert_eq!(s.h.sim.gold(a.character), Some(5));
}
