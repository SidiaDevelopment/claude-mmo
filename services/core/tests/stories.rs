//! The stories of the game against the simulation: conversations and what ends
//! them, the quests from beginning to end, and rewards that are given exactly
//! once whatever goes wrong. Those at the end need `DATABASE_URL`.

mod common;

use std::time::Duration;

use common::harness::*;
use common::tale::*;
use common::*;
use core_service::persistence::Job;
use core_service::sim::Control;
use core_service::store::{CharacterSave, PgStore, Store, StoreError};
use core_service::world::TransferOutcome;
use gamedata::Spawner;
use keeper_service::ledger::Ledger;
use keeper_service::write::{Owner, Write, WriteError};
use keeping::{Progress, StoredStories};
use protocol::{
    EntityId, EntityKind, GameEvent, GameRequest, QuestPhase, ShopRequest, TradeRequest, Vec3,
};
use rules::Place;
use sqlx::PgPool;
use story::{NodeId, Phase, Quest, VarId, Who};
use uuid::Uuid;

const END: &str = "(end)";

// ------------------------------------------------------------- the stories ---

#[test]
fn the_baker_remembers_whom_he_has_met() {
    let mut t = Tale::at(10.0, |_| {});
    t.go_to_person("baker");
    assert_eq!(
        t.talk("baker"),
        ["[0] Do you need a hand?", "[1] Something else."]
    );
    let hello = "baker: A new face! Osric Crumb, baker, as you can smell. And who might you be?";
    assert_eq!(t.choose(1), [hello]);
    assert_eq!(t.go_on(), ["me: Robin. Pleased to meet you."]);
    assert_eq!(t.var("greetings", 1), 1);
    let welcome =
        "baker: Then welcome to Stonebridge, Robin. The market opens at eight, and so do I.";
    assert_eq!(t.go_on(), [welcome]);
    assert_eq!(t.go_on(), [END]);
    assert!(t.go_on().is_empty(), "it is over");

    t.go_to_person("baker");
    assert_eq!(t.var("greetings", 1), 1, "stored");
    t.talk("baker");
    assert!(!t.choose(1).contains(&hello.to_owned()));
}

/// Up to the exchange that gives the reward.
fn bring_the_flour(t: &mut Tale) {
    t.go_to_person("baker");
    t.talk("baker");
    t.choose(0);
    let options = t.go_on();
    assert_eq!(options[0], "[0] I will fetch them.");
    assert_eq!(t.choose(0), [END]);
    assert_eq!(t.quest("flour"), Some((QuestPhase::Active, 6, vec![0])));
    t.go_to_person("miller");
    t.talk("miller");
    let there = "miller: Mind your back, Robin. And keep them dry!";
    assert!(t.go_on().contains(&there.to_owned()));
    assert_eq!(t.count("flour_sack"), 2);
    assert_eq!(t.quest("flour"), Some((QuestPhase::Active, 8, vec![])));
    t.go_to_person("baker");
}

#[test]
fn flour_for_the_baker() {
    let mut t = Tale::new();
    bring_the_flour(&mut t);
    assert_eq!(
        t.talk("baker"),
        ["[0] I have your flour.", "[1] Something else."]
    );
    t.choose(0);
    let mut events = t.ask(GameRequest::TalkContinue);
    t.run(1);
    events.extend(t.heard());
    let done = GameEvent::Quest {
        story: story("flour"),
        phase: QuestPhase::Done,
        stage: None,
        counts: vec![],
        values: vec![],
        time_left: None,
    };
    assert!(events.contains(&done), "{events:?}");
    assert!(events.contains(&GameEvent::TalkEnded { shop: None }));
    let gained = |e: &GameEvent| matches!(e, GameEvent::XpGained { amount: 80, .. });
    assert!(events.iter().any(gained), "{events:?}");
    assert_eq!((t.count("flour_sack"), t.count("health_potion")), (0, 3));
    assert_eq!(t.h.sim.gold(t.character), Some(40));

    // All of it is stored, and it cannot be begun again.
    t.go_to_person("baker");
    let row = t.h.db.get(t.character);
    assert_eq!((row.xp, row.possessions.gold), (80, 40));
    assert!(t.told.contains(&done), "told on entering");
    assert_eq!(
        t.talk("baker"),
        ["[0] How is the bread?", "[1] Something else."]
    );
}

/// The answers of a choice do not go away by asking, and "no" is an answer.
#[test]
fn a_choice_can_come_again_and_be_declined() {
    let mut t = Tale::new();
    t.go_to_person("baker");
    t.talk("baker");
    t.choose(0);
    t.go_on();
    let price = t.choose(1);
    assert!(price[0].starts_with("baker: Forty gold"), "{price:?}");
    assert_eq!(t.go_on().len(), 3);
    assert_eq!(t.choose(2), [END]);
    assert_eq!(t.quest("flour"), None);
}

#[test]
fn a_full_bag_gets_nothing_and_loses_nothing() {
    let mut t = Tale::new();
    bring_the_flour(&mut t);
    let sword = t.data.items.by_key("rusty_sword").unwrap().id;
    let cap = t.data.items.by_key("leather_cap").unwrap().id;
    // Everywhere but in the last place, which the flour leaves for the potions.
    t.enter_again(|row| {
        let items = &mut row.possessions.items;
        let mut free = (0..30).filter(|s| *s != 0);
        items[0].place = Place::Bag(0);
        items[0].quantity = 3;
        items.extend(free.by_ref().map(|slot| rules::Item {
            id: Uuid::new_v4(),
            template: if slot % 2 == 0 { sword } else { cap },
            place: Place::Bag(slot),
            quantity: 1,
        }));
    });
    t.talk("baker");
    t.choose(0);
    let answer = t.go_on();
    assert!(
        answer[0].starts_with("baker: Your bag is too full"),
        "{answer:?}"
    );
    assert_eq!(t.go_on(), [END]);
    assert_eq!((t.count("flour_sack"), t.count("health_potion")), (3, 0));
    assert_eq!(t.h.sim.gold(t.character), Some(0));
    assert_eq!(t.quest("flour"), Some((QuestPhase::Active, 8, vec![])));
    // With some room it works.
    t.enter_again(|row| {
        row.possessions.items.pop();
    });
    t.talk("baker");
    t.choose(0);
    t.go_on();
    assert_eq!((t.count("flour_sack"), t.count("health_potion")), (1, 3));
}

/// Up to the first wolf.
fn accept_the_hunt(t: &mut Tale) {
    // Without that she speaks of no hunt.
    t.has_done(&["flour"]);
    t.go_to_person("guard");
    t.talk("guard");
    t.go_on();
    t.go_on();
    assert_eq!(t.choose(0), [END]);
    assert_eq!(t.quest("wolves"), Some((QuestPhase::Active, 8, vec![0])));
    t.go_to_person("watchman");
    // To speak to him is what the stage wants; he already answers for the next.
    let answer = t.talk("watchman");
    assert_eq!(answer[0], "! Hunt the wolves in the Meadow.");
    assert!(
        answer[1].starts_with("watchman: Eyes, Robin."),
        "{answer:?}"
    );
    assert_eq!(t.go_on(), ["me: Then that is when I will go."]);
    assert_eq!(t.go_on(), [END]);
    assert_eq!(t.quest("wolves"), Some((QuestPhase::Active, 10, vec![0])));
}

fn wolves_from(hour: f64) -> Tale {
    let mut t = Tale::at(hour, |_| {});
    accept_the_hunt(&mut t);
    for killed in 1..=8 {
        t.kill_wolf();
        if killed < 8 {
            let expected = Some((QuestPhase::Active, 10, vec![killed]));
            assert_eq!(t.quest("wolves"), expected);
        }
    }
    let texts = t.read(&t.told.clone());
    assert!(texts.contains(&"! The pack is broken.".to_owned()));
    assert_eq!(t.quest("wolves"), Some((QuestPhase::Active, 12, vec![0])));
    t
}

#[test]
fn wolves_at_the_gate_by_day() {
    let mut t = wolves_from(9.0);
    assert_eq!(t.var("wolves", 1), 0);
    // In sight of the guard, but not at her post.
    let [x, z] = t.data.people["town"]
        .spots
        .by_key("gate_post")
        .unwrap()
        .step;
    t.go_to("town", x, z + 3.5);
    t.run(20);
    assert_eq!(t.quest("wolves"), Some((QuestPhase::Active, 12, vec![0])));
    let not_here = t.talk("guard");
    assert!(
        not_here.contains(&"[1] The hunt is over.".to_owned()),
        "{not_here:?}"
    );

    // The place is looked at every few ticks, so the notice may already
    // come while the character arrives.
    t.heard();
    t.go_to_person("guard");
    t.run(6);
    let told = t.heard();
    assert_eq!(t.read(&told), ["! You are at the gate. Report to Berta."]);
    assert_eq!(t.quest("wolves"), Some((QuestPhase::Active, 12, vec![1])));
    let gold = t.h.sim.gold(t.character).unwrap();
    assert_eq!(
        t.talk("guard"),
        ["[0] The wolves are dead.", "[1] I am giving up the hunt."]
    );
    t.choose(0);
    assert_eq!(t.go_on(), [END]);
    assert_eq!(t.quest("wolves"), Some((QuestPhase::Done, 0, vec![])));
    assert_eq!(t.h.sim.gold(t.character), Some(gold + 60));
    assert_eq!(t.count("iron_helm"), 0);
}

#[test]
fn wolves_at_the_gate_by_night() {
    let mut t = wolves_from(22.0);
    // The last one ends the stage, but its own story comes before that.
    assert_eq!(t.var("wolves", 1), 8);
    t.go_to_person("guard");
    t.run(6);
    // Many by night, but without a pelt: both are asked for.
    t.talk("guard");
    let doubt = t.choose(0);
    assert!(doubt[0].ends_with("but I see no pelt."), "{doubt:?}");
    let bring_one = "[0] I will bring you one.".to_owned();
    assert!(t.go_on().contains(&bring_one));
    assert_eq!(t.choose(0), [END]);
    assert_eq!(t.quest("wolves").unwrap().0, QuestPhase::Active);

    t.is_given("wolf_pelt", 1);
    t.run(6);
    t.talk("guard");
    let praise = t.choose(0);
    assert!(
        praise[0].starts_with("guard: 8 of them in the dark?"),
        "{praise:?}"
    );
    assert!(praise[0].contains("That makes 160 gold."), "{praise:?}");
    let gold = t.h.sim.gold(t.character).unwrap();
    assert_eq!(t.go_on(), [END]);
    assert_eq!(t.count("iron_helm"), 1);
    assert_eq!(t.h.sim.gold(t.character), Some(gold + 160));
}

#[test]
fn a_hunt_can_be_given_up_and_begun_again() {
    let mut t = Tale::new();
    accept_the_hunt(&mut t);
    t.go_to_person("guard");
    t.talk("guard");
    assert_eq!(t.choose(0), [END]);
    assert_eq!(t.quest("wolves"), Some((QuestPhase::Failed, 0, vec![])));
    accept_the_hunt(&mut t);
}

/// Speaks to somebody about the first topic there is. The captain also has the
/// bounty of these tests to speak about.
fn first_topic(t: &mut Tale, who: &str) -> Vec<String> {
    let answer = t.talk(who);
    match answer[0].starts_with("[0]") {
        true => t.choose(0),
        false => answer,
    }
}

/// `requires`: who offers a quest does so only when the one before is done.
#[test]
fn one_quest_after_the_other() {
    let mut t = Tale::new();
    t.go_to_person("guard");
    let hint = "guard: Stay inside the walls, Robin,";
    assert!(t.talk("guard")[0].starts_with(hint));
    // Not done either, only begun.
    bring_the_flour(&mut t);
    t.go_to_person("guard");
    assert!(t.talk("guard")[0].starts_with(hint));

    let offers = [
        ("flour", "guard", "guard: For you?"),
        ("wolves", "guard", "guard: You have seen it too, Robin?"),
        ("pelt", "captain", "captain: Two waves and a hook."),
    ];
    for (done, who, says) in offers {
        t.go_to_person(who);
        assert!(!first_topic(&mut t, who).concat().contains(says), "{says}");
        t.has_done(&[done]);
        t.go_to_person(who);
        let offer = first_topic(&mut t, who);
        assert!(offer[0].starts_with(says), "{offer:?}");
    }
}

fn in_stage(stage: u16, counts: &[u16]) -> Quest {
    Quest {
        phase: Phase::Active,
        stage: Some(NodeId(stage)),
        counts: counts.to_vec(),
        deadline: None,
    }
}

/// From the tanner to the guard, with the exchanges on the way.
#[test]
fn the_scarred_pelt() {
    for purse in [false, true] {
        let mut t = Tale::new();
        t.has_done(&["flour", "wolves"]);
        t.enter_again(|row| row.stories.quests.push((story("pelt"), in_stage(7, &[0]))));
        t.go_to_person("tanner");
        // The same person, before and after the stage is ready.
        assert!(t.talk("tanner")[0].starts_with("tanner: Then bring me one."));
        t.is_given("wolf_pelt", 1);
        assert!(t.talk("tanner")[0].starts_with("tanner: Give it here."));
        t.go_on();
        // A roll: the tanner pays what he says.
        let says = t.choose(1);
        assert!(says[0].starts_with("tanner: Ask Hake Birch"));
        t.go_on();
        let gold = t.h.sim.gold(t.character).unwrap();
        assert!((6..=9).contains(&gold), "{gold}");
        let offer = format!(" {gold} gold for it.");
        assert!(says[0].ends_with(&offer), "{says:?}");
        assert_eq!(t.quest("pelt"), Some((QuestPhase::Active, 15, vec![])));
        assert_eq!(t.count("wolf_pelt"), 0);

        t.go_to_person("woodcutter");
        t.talk("woodcutter");
        // Some gold is missing for the other answer.
        assert_eq!(t.go_on(), ["[0] Berta Pike sends me. She needs it."]);
        t.choose(0);
        t.go_on();
        assert_eq!(t.count("broken_trap"), 1);
        assert_eq!(t.quest("pelt"), Some((QuestPhase::Active, 26, vec![1])));

        // Either all clues, or a purse as a proof.
        if purse {
            t.is_given("stolen_coin_purse", 1);
        }
        t.go_to_person("guard");
        let says = t.talk("guard");
        let convinced = says[0].starts_with("guard: So there are men in the Meadow.");
        assert_eq!(convinced, purse, "{says:?}");
        t.go_on();
        assert_eq!(t.quest("pelt"), Some((QuestPhase::Done, 0, vec![])));
        let pay = if purse { 90 } else { 50 };
        assert_eq!(t.h.sim.gold(t.character), Some(gold + pay));
        assert_eq!(t.count("broken_trap"), 0);
    }
}

/// The captain asks how many have been killed already.
#[test]
fn conditions_can_ask_for_the_count_of_an_objective() {
    let mut t = Tale::new();
    t.has_done(&["flour", "wolves", "pelt"]);
    for (killed, says) in [(2, "captain: They camp"), (3, "captain: Robin! I hear")] {
        let quest = (story("men"), in_stage(8, &[killed, 0]));
        t.enter_again(|row| {
            row.stories.quests.retain(|(id, _)| *id != quest.0);
            row.stories.quests.push(quest);
        });
        t.go_to_person("captain");
        let answer = first_topic(&mut t, "captain");
        assert!(answer[0].starts_with(says), "{killed}: {answer:?}");
    }
}

#[test]
fn the_shop_opens_at_the_end_of_the_story() {
    let mut t = Tale::new();
    let [x, z] = t.data.maps["town"].npc[0].position;
    t.go_to("town", x, z + 2.0);
    let greeting = "merchant: Looking costs nothing, Robin. And I buy what you do not need.";
    assert_eq!(t.talk("merchant"), [greeting]);
    assert_eq!(t.go_on(), ["(shop of merchant)"]);
}

#[test]
fn a_party_shares_its_kills() {
    let mut t = Tale::new();
    let wolves = |stage| Quest {
        phase: Phase::Active,
        stage: Some(NodeId(stage)),
        counts: vec![0],
        deadline: None,
    };
    t.enter_again(|row| row.stories.quests = vec![(story("wolves"), wolves(10))]);
    let friend = Uuid::new_v4();
    t.h.db.insert(friend, "town", Vec3::default(), 100);
    let mut row = t.h.db.get(friend).clone();
    row.stories.quests = vec![(story("wolves"), wolves(10))];
    // Within sharing range of all wolves on the way; both stay in the Meadow.
    t.data.game.party.share_range = 1000.0;
    row.map = t.data.maps["meadow"].id;
    row.position = Vec3::new(0.0, 0.0, 0.0);
    *t.h.db.get(friend) = row;
    // The range is read by the simulation when it starts.
    let (db, character) = (std::mem::take(&mut t.h.db), t.character);
    let mut t = Tale::with(MIDNIGHT + 9.0 * HOUR, t.data.clone(), timings());
    let own = t.character;
    let mine = db.characters[&character].clone();
    t.h.db.characters.extend(db.characters);
    t.enter_again(|row| row.stories = mine.of_core.stories);
    t.h.join(1, "friend", friend, 1);
    t.h.party(&[own, friend]);
    t.run(1);
    t.kill_wolf();
    assert_eq!(t.quest("wolves").unwrap().2, [1]);
    let counts = |c| t.h.sim.quest(c, story("wolves")).unwrap().counts.clone();
    assert_eq!(counts(friend), [1]);
}

// --------------------------------------------------- what ends a conversation ---

/// Somebody to whom the baker has just said something.
fn talking(change: impl FnOnce(&mut gamedata::GameData)) -> Tale {
    let mut t = Tale::at(10.0, change);
    t.go_to_person("baker");
    t.talk("baker");
    assert_eq!(t.choose(0).len(), 1);
    t
}

fn walk(t: &mut Tale, seqs: std::ops::Range<u32>, dir: [f32; 2]) {
    for seq in seqs {
        t.h.send_inputs(t.character, SESSION, vec![input(seq, dir)]);
        t.run(1);
    }
}

#[test]
fn a_conversation_ends_when_the_player_goes() {
    let mut t = talking(|_| {});
    let events = t.ask(GameRequest::TalkLeave);
    assert_eq!(t.read(&events), [END]);
    assert!(t.ask(GameRequest::TalkLeave).is_empty());

    let mut t = talking(|_| {});
    // 0.3 metres a tick, from a quarter of a metre beside him.
    walk(&mut t, 1..19, [0.0, -1.0]);
    let told = t.heard();
    assert!(t.read(&told).is_empty(), "six metres are not too far");
    walk(&mut t, 19..23, [0.0, -1.0]);
    let told = t.heard();
    assert_eq!(t.read(&told), [END]);
    assert!(t.talk("baker").is_empty(), "too far to begin another");

    let mut t = talking(|d| d.game.logout.seconds = 5);
    let events = t.ask(GameRequest::Logout);
    assert_eq!(t.read(&events), [END]);
    assert!(t.talk("baker").is_empty(), "about to leave");
}

#[test]
fn a_conversation_ends_after_a_minute_of_silence() {
    let mut t = talking(|_| {});
    t.run(1000);
    assert_eq!(t.go_on().len(), 3, "still there");
    // Walking about is no answer.
    walk(&mut t, 1..4, [0.0, -1.0]);
    t.run(1195);
    assert!(t
        .heard()
        .iter()
        .all(|e| !matches!(e, GameEvent::TalkEnded { .. })));
    t.run(3);
    let told = t.heard();
    assert_eq!(t.read(&told), [END]);
}

#[test]
fn a_conversation_ends_when_the_player_is_hit() {
    let mut t = talking(|d| {
        let wolf = d.monsters.by_key_mut("wolf").unwrap();
        (wolf.attack, wolf.max_hp) = (1, 1000);
        let id = wolf.id;
        let [x, z] = d.people["town"].spots.by_key("sell_bread").unwrap().step;
        let town = d.maps.by_key_mut("town").unwrap();
        // Where it is safe monsters leave everybody alone.
        town.safe = false;
        town.spawner.push(Spawner {
            monster: id,
            center: [x, z - 7.5],
            radius: 0.1,
            count: 1,
        });
    });
    t.run(200);
    let told = t.heard();
    let hit = |e: &GameEvent| matches!(e, GameEvent::Attack { target, .. } if *target == t.me);
    assert!(told.iter().any(hit), "nobody hit the player");
    assert_eq!(t.read(&told), [END]);
}

#[test]
fn a_new_session_begins_without_a_conversation() {
    let mut t = talking(|_| {});
    t.h.attach(1, SESSION, t.character, 2);
    t.run(1);
    assert!(t.go_on().is_empty());
    assert!(t.choose(0).is_empty());
    assert_eq!(t.talk("baker").len(), 2);
}

/// Whoever changes the map takes the quests along, and nothing is lost.
#[test]
fn a_quest_goes_through_a_portal() {
    let mut data = real_data();
    stay_put(&mut data);
    let portals = gamedata::GameData::load(real_data_dir()).unwrap();
    let portal = portals.maps["town"].portal.clone();
    let [x, z] = portal[0].center;
    data.maps.by_key_mut("town").unwrap().portal = portal;
    let mut t = Tale::with(MIDNIGHT + 9.0 * HOUR, data, timings());
    accept_the_hunt(&mut t);
    t.go_to("town", x + 3.0, z);
    walk(&mut t, 1..8, [-1.0, 0.0]);
    let call = t.h.transfers.try_recv().expect("world is asked");
    let row = t.h.db.get(t.character);
    assert_eq!(row.stories.quests.len(), 2, "saved before: {row:?}");
    let to = TransferOutcome::Moved {
        core_grpc_addr: "http://elsewhere".into(),
        epoch: 9,
    };
    t.h.transferred(call.stay, to);
    let meadow = t.data.maps["meadow"].id;
    t.h.db.get(t.character).map = meadow;
    t.h.db.get(t.character).position = Vec3::default();
    t.h.join(1, SESSION, t.character, 9);
    t.run(1);
    t.kill_wolf();
    assert_eq!(t.quest("wolves"), Some((QuestPhase::Active, 10, vec![1])));
}

// ------------------------------------------------------------- townspeople ---

fn baker(t: &Tale) -> (EntityKind, Vec3) {
    t.seen[&t.somebody("baker")].clone()
}

#[test]
fn whoever_is_spoken_to_stands_and_faces_the_player() {
    let mut data = real_data();
    // Alone in the town, so that nobody else makes him wait.
    let town = data.maps["town"].id;
    for person in data.people.get_mut(town).unwrap().persons.iter_mut() {
        (person.rain, person.storm_at_night) = (None, None);
    }
    // On the way from the stall at two in the afternoon.
    let mut t = Tale::with(MIDNIGHT + 14.0 * HOUR - 1.0, data, eager());
    let mut last = Vec3::default();
    t.run(200);
    let (_, at) = baker(&t);
    t.go_to("town", at.x + 1.0, at.z + 1.0);
    for _ in 0..3 {
        last = baker(&t).1;
        t.run(1);
    }
    assert!(collision::distance(last, baker(&t).1) > 0.01, "he walks");
    assert_eq!(t.talk("baker").len(), 2);
    t.told.clear();
    t.run(2);
    let chat = activity(&t.data, "chat");
    let baker_id = t.somebody("baker");
    let says_so = t
        .told
        .iter()
        .any(|e| matches!(e, GameEvent::Doing { id, doing } if *id == baker_id && *doing == chat));
    assert!(says_so, "{:?}", t.told);
    let stands = baker(&t).1;
    t.run(400);
    assert_eq!(baker(&t).1, stands);
    // He has to go on: the conversation lasts a minute at most, even though
    // the player answers all the time.
    let mut ticks = 402;
    t.told.clear();
    while !t
        .told
        .iter()
        .any(|e| matches!(e, GameEvent::TalkEnded { .. }))
    {
        t.h.game(t.character, SESSION, GameRequest::TalkChoose { option: 0 });
        t.h.game(t.character, SESSION, GameRequest::TalkContinue);
        t.h.game(t.character, SESSION, GameRequest::TalkChoose { option: 1 });
        t.run(1);
        ticks += 1;
        assert!(ticks < 1300);
    }
    assert!((1195..=1205).contains(&ticks), "{ticks}");
    assert!(t.talk("baker").is_empty(), "in a hurry now");
    t.run(60);
    assert!(collision::distance(stands, baker(&t).1) > 1.0, "he goes on");
}

#[test]
fn two_players_can_speak_to_the_same_person() {
    let mut t = talking(|_| {});
    let other = Uuid::new_v4();
    let at = t.h.db.get(t.character).position;
    t.h.db.insert(other, "town", at, 100);
    t.h.join(1, "b", other, 1);
    t.run(1);
    let target = t.somebody("baker");
    t.h.events(1);
    t.h.game(other, "b", GameRequest::Talk { target });
    let events = game_events(&t.h.events(1), "b");
    assert!(events
        .iter()
        .any(|e| matches!(e, GameEvent::TalkOptions { .. })));
    assert_eq!(t.go_on().len(), 3, "and the first one goes on");
}

// --------------------------------------------------------- hostile messages ---

#[test]
fn what_does_not_fit_has_no_effect() {
    let mut t = Tale::new();
    t.go_to_person("baker");
    t.run(1);
    for request in [
        GameRequest::TalkContinue,
        GameRequest::TalkChoose { option: 0 },
        GameRequest::TalkChoose { option: 255 },
        GameRequest::TalkLeave,
        GameRequest::Talk {
            target: EntityId(0),
        },
        GameRequest::Talk {
            target: EntityId(u32::MAX),
        },
        GameRequest::Talk { target: t.me },
        // In view, but at the mill.
        GameRequest::Talk {
            target: t.somebody("miller"),
        },
    ] {
        assert!(t.ask(request.clone()).is_empty(), "{request:?}");
    }
    t.talk("baker");
    assert!(t.go_on().is_empty(), "there is something to choose");
    assert!(t.choose(2).is_empty());
    assert!(t.choose(255).is_empty());
    t.choose(0);
    assert!(t.choose(0).is_empty(), "there is nothing to choose");
    t.go_on();
    assert!(t.choose(3).is_empty());
    assert_eq!(t.choose(0), [END]);
    assert!(t.choose(0).is_empty());
    assert_eq!(t.quest("flour"), Some((QuestPhase::Active, 6, vec![0])));
}

#[test]
fn the_dead_and_those_who_trade_do_not_talk() {
    let mut t = Tale::new();
    t.go_to_person("baker");
    let at = t.h.db.get(t.character).position;
    let other = Uuid::new_v4();
    t.h.db.insert(other, "town", at, 100);
    t.h.join(1, "b", other, 1);
    t.run(1);
    let is_other = |k: &EntityKind| matches!(k, EntityKind::Player { .. });
    let player = *t
        .seen
        .iter()
        .find(|(id, s)| is_other(&s.0) && **id != t.me)
        .unwrap()
        .0;
    let asked = t.ask(GameRequest::Trade(TradeRequest::Invite { target: player }));
    assert!(asked.is_empty(), "{asked:?}");
    let me = t.me;
    t.h.game(
        other,
        "b",
        GameRequest::Trade(TradeRequest::Accept { from: me }),
    );
    t.run(1);
    assert!(t.talk("baker").is_empty());
    t.ask(GameRequest::Trade(TradeRequest::Cancel));
    assert_eq!(t.talk("baker").len(), 2);

    t.enter_again(|row| row.hp = 0);
    assert!(t.talk("baker").is_empty());
}

#[test]
fn any_order_of_messages_is_harmless() {
    let mut t = Tale::with(MIDNIGHT + 9.0 * HOUR, flat_town(), eager());
    let random = &mut fastrand::Rng::with_seed(7);
    t.go_to_person("baker");
    let sword = t.data.items.by_key("rusty_sword").unwrap().id;
    let merchant = t.somebody("merchant");
    for step in 0..20_000 {
        let people = ["baker", "miller", "guard", "watchman", "merchant"];
        let request = match random.u8(0..12) {
            0..2 => GameRequest::Talk {
                target: t.somebody(people[random.usize(0..5)]),
            },
            2..6 => GameRequest::TalkContinue,
            6..9 => GameRequest::TalkChoose {
                option: random.u8(0..4),
            },
            9 => GameRequest::TalkLeave,
            _ => GameRequest::Shop {
                req: step,
                op: ShopRequest::Buy {
                    npc: merchant,
                    item: sword,
                    quantity: 1,
                },
            },
        };
        t.h.game(t.character, SESSION, request);
        if random.u8(0..4) == 0 {
            t.run(1);
        }
    }
    t.run(5);
    // The reward of the flour was given at most once.
    let gold = t.h.sim.gold(t.character).unwrap();
    let swords = t.count("rusty_sword") * t.data.items.get(sword).unwrap().value;
    assert_eq!(t.quest("flour").unwrap().0, QuestPhase::Done);
    assert_eq!(gold + u64::from(swords), 40);
    assert_eq!((t.count("health_potion"), t.count("flour_sack")), (3, 0));
}

/// All those with a story stand within reach of the baker's stall.
fn flat_town() -> gamedata::GameData {
    let mut data = real_data();
    stay_put(&mut data);
    let town = data.maps["town"].id;
    let people = data.people.get_mut(town).unwrap();
    let [x, z] = people.spots.by_key("sell_bread").unwrap().step;
    for (i, spot) in ["mill_sacks", "gate_post", "gate_arch"].iter().enumerate() {
        let spot = people.spots.by_key_mut(spot).unwrap();
        spot.step = [x + i as f32, z - 1.0];
        spot.places = vec![spot.step];
    }
    data.maps.by_key_mut("town").unwrap().npc[0].position = [x - 1.0, z - 1.0];
    data
}

// ------------------------------------------------------------- exactly once ---

/// Does what is next in the quest of the flour, wherever that is, without
/// expecting anything. False when it is done.
fn next_step(t: &mut Tale) -> bool {
    match t.quest("flour") {
        None => {
            t.go_to_person("baker");
            t.talk("baker");
            t.choose(0);
            t.go_on();
            t.choose(0);
        }
        Some((QuestPhase::Active, 6, _)) => {
            t.go_to_person("miller");
            t.talk("miller");
            t.go_on();
            t.go_on();
        }
        Some((QuestPhase::Active, ..)) => {
            t.go_to_person("baker");
            t.talk("baker");
            t.choose(0);
            t.go_on();
        }
        Some(_) => return false,
    }
    // Long enough for another try, and for a save.
    t.run(110);
    true
}

/// Plays a quest over and over, with one save or write after the other going
/// wrong in every way, until one time all of it goes well.
fn with_every_trouble(
    start: impl Fn(&mut Tale),
    next: impl Fn(&mut Tale) -> bool,
    check: impl Fn(&mut Tale, &str),
) {
    let mut data = real_data();
    stay_put(&mut data);
    let timings = core_service::config::Timings {
        save_interval: Duration::from_secs(2),
        ..timings()
    };
    for trouble in [
        Trouble::DieBefore,
        Trouble::DieAfter,
        Trouble::Fail,
        Trouble::LoseWrite,
        Trouble::LoseAnswer,
        Trouble::KeeperDiesBefore,
        Trouble::KeeperDiesAfter,
    ] {
        for at in 0.. {
            let what = format!("{trouble:?} at {at}");
            let mut t = Tale::with(MIDNIGHT + 9.0 * HOUR, data.clone(), timings.clone());
            start(&mut t);
            t.trouble = Some((at, trouble));
            let mut steps = 0;
            while next(&mut t) {
                steps += 1;
                assert!(steps < 12, "{what} does not come to an end");
            }
            let went_well = t.trouble.take().is_some();
            t.enter_again(|_| {});
            check(&mut t, &what);
            if went_well {
                assert!(at > 4, "{what}: too little was tried");
                break;
            }
        }
    }
}

#[test]
fn the_reward_is_given_once_whatever_goes_wrong() {
    with_every_trouble(
        |_| {},
        next_step,
        |t, what| {
            assert_eq!(t.h.sim.gold(t.character), Some(40), "{what}");
            assert_eq!(t.count("health_potion"), 3, "{what}");
            assert_eq!(t.count("flour_sack"), 0, "{what}");
            assert_eq!(t.h.db.get(t.character).xp, 80, "{what}");
            assert_eq!(t.quest("flour").unwrap().0, QuestPhase::Done, "{what}");
        },
    );
}

/// The same for a reward that follows from a kill: whoever loses what had
/// begun with the stage has to complete it again, and is paid once.
#[test]
fn a_reward_without_a_conversation_is_given_once() {
    let hunt = in_stage(3, &[0]);
    with_every_trouble(
        |t| t.enter_again(|row| row.stories.quests = vec![(story("bounty"), hunt.clone())]),
        |t| {
            if t.quest("bounty").unwrap().0 == QuestPhase::Done {
                return false;
            }
            t.kill_wolf();
            t.run(110);
            true
        },
        |t, what| {
            // What was paid and what the story says was paid.
            let paid = u64::try_from(t.var("bounty", 1)).unwrap();
            assert!(paid > 0, "{what}");
            assert_eq!(t.h.sim.gold(t.character), Some(paid), "{what}");
            assert_eq!(t.regard("captain"), 7, "{what}: with the reward, once");
            let xp = t.h.db.get(t.character).xp;
            assert_eq!(xp % 20, 5, "{what}: {xp}");
        },
    );
}

/// The amounts of a reward are worked out once: another try to write it is
/// about the same ones.
#[test]
fn another_try_gives_the_same_amounts() {
    for trouble in [Trouble::Fail, Trouble::LoseWrite, Trouble::LoseAnswer] {
        let mut t = Tale::new();
        let hunt = (story("bounty"), in_stage(3, &[0]));
        t.enter_again(|row| row.stories.quests = vec![hunt]);
        t.h.keeper.writes.clear();
        (t.trouble, t.spare_saves) = (Some((0, trouble)), true);
        t.kill_wolf();
        t.run(250);
        assert_eq!(t.trouble, None, "nothing was written");
        assert_eq!(t.quest("bounty").unwrap().0, QuestPhase::Done);
        let of = |write: &Write| {
            let (_, progress) = write.progress.clone().unwrap();
            let vars = progress.stories.unwrap().vars;
            (write.gold.clone(), progress.xp, vars)
        };
        let first = of(&t.h.keeper.writes[0]);
        assert!(
            t.h.keeper.writes.iter().all(|write| of(write) == first),
            "{trouble:?}"
        );
        if trouble == Trouble::Fail {
            assert!(
                t.h.keeper.writes.len() > 1,
                "{trouble:?} was not tried again"
            );
        }
        let paid = u64::try_from(t.var("bounty", 1)).unwrap();
        assert_eq!(t.h.sim.gold(t.character), Some(paid));
    }
}

/// The player leaves while the reward is being written. Whichever arrives
/// first, the save or the reward, it is given exactly once.
#[test]
fn leaving_during_an_exchange() {
    for reward_first in [true, false] {
        let mut t = Tale::new();
        bring_the_flour(&mut t);
        t.talk("baker");
        t.choose(0);
        t.h.game(t.character, SESSION, GameRequest::TalkContinue);
        let reward = t.h.asked();
        assert_eq!(reward.len(), 1);
        t.h.detach(SESSION, t.character);
        t.h.tick();
        let save = t.h.jobs.try_recv().unwrap();
        assert!(matches!(save, Job::Save { .. }), "{save:?}");
        if reward_first {
            t.h.keep(reward.clone());
        }
        let result = t.h.db.execute(save);
        t.h.sim.handle_control(Control::Job(result), t.h.now);
        if !reward_first {
            t.h.keep(reward);
        }
        t.enter_again(|_| {});
        let phase = t.quest("flour").unwrap().0;
        if reward_first {
            assert_eq!(phase, QuestPhase::Done);
        } else {
            assert_eq!(phase, QuestPhase::Active, "as if it had not been asked for");
            t.talk("baker");
            t.choose(0);
            t.go_on();
        }
        t.enter_again(|_| {});
        assert_eq!(t.h.sim.gold(t.character), Some(40));
        assert_eq!((t.count("flour_sack"), t.count("health_potion")), (0, 3));
        assert_eq!(t.h.db.get(t.character).xp, 80);
    }
}

/// The player does not wait for the answer, but goes on speaking.
#[test]
fn leaving_the_conversation_during_an_exchange() {
    let mut t = Tale::new();
    bring_the_flour(&mut t);
    t.talk("baker");
    t.choose(0);
    t.h.game(t.character, SESSION, GameRequest::TalkContinue);
    t.h.game(t.character, SESSION, GameRequest::TalkContinue);
    let target = t.somebody("baker");
    t.h.game(t.character, SESSION, GameRequest::Talk { target });
    t.told.clear();
    t.settle();
    t.listen();
    let told = t.heard();
    // The new conversation begins when the reward is there, and knows of it.
    let read = t.read(&told);
    assert_eq!(read, [END, "[0] How is the bread?", "[1] Something else."]);
    assert_eq!(t.h.sim.gold(t.character), Some(40));
}

// --------------------------------------------------------- what is stored ---

#[test]
fn a_stage_that_no_longer_exists_ends_the_quest() {
    let mut t = Tale::new();
    let removed = Quest {
        phase: Phase::Active,
        stage: Some(NodeId(99)),
        counts: vec![1],
        deadline: None,
    };
    let unknown = protocol::StoryId(777);
    t.enter_again(|row| {
        row.stories.quests = vec![
            (story("flour"), removed.clone()),
            (unknown, removed.clone()),
        ];
        row.stories.vars = vec![(story("flour"), VarId(5), 3)];
    });
    let told = t.heard();
    let notice = "! The quest \"Flour for the baker\" has changed. Begin it again.";
    assert_eq!(t.read(&told), [notice]);
    let quests = told.iter().filter(|e| matches!(e, GameEvent::Quest { .. }));
    assert_eq!(quests.count(), 0);
    assert_eq!(t.quest("flour"), None);
    t.enter_again(|_| {});
    let stored = t.h.db.get(t.character).stories.clone();
    assert_eq!(stored.quests, [(unknown, removed)], "not ours to forget");
    assert_eq!(stored.vars.len(), 1);
    assert!(t
        .heard()
        .iter()
        .all(|e| !matches!(e, GameEvent::Notice { .. })));
    bring_the_flour(&mut t);
}

/// A stage asks for less than when it was stored: it is complete then.
#[test]
fn a_stage_that_asks_for_less_goes_on() {
    let mut t = Tale::new();
    let hunt = Quest {
        phase: Phase::Active,
        stage: Some(NodeId(10)),
        counts: vec![9],
        deadline: None,
    };
    t.enter_again(|row| row.stories.quests = vec![(story("wolves"), hunt)]);
    assert_eq!(t.quest("wolves"), Some((QuestPhase::Active, 12, vec![0])));
}

// -------------------------------------------------------- the real database ---

fn progress(rev: i64, xp: u64, quests: &[(u16, Quest)]) -> Progress {
    let quests = quests
        .iter()
        .map(|(id, q)| (protocol::StoryId(*id), q.clone()));
    Progress {
        rev,
        level: 1,
        xp,
        stories: Some(StoredStories {
            quests: quests.collect(),
            vars: vec![(protocol::StoryId(3), VarId(1), rev as i32)],
            regards: vec![(Who::Person(protocol::PersonId(1)), -(rev as i32))],
        }),
    }
}

#[sqlx::test(migrations = "../../migrations")]
async fn only_what_is_newer_is_written(pool: PgPool) {
    let character = create_character(&pool, "Robin", Vec3::default(), 1).await;
    let store = PgStore::new(pool.clone(), CORE_ID);
    let mut ledger = Ledger::new((*pool.connect_options()).clone());
    let loaded = store.load(character, 1).await.unwrap();
    assert_eq!(
        (loaded.progress_rev, loaded.stories),
        (0, Default::default())
    );
    let active = Quest {
        phase: Phase::Active,
        stage: Some(NodeId(10)),
        counts: vec![3, 0, 7],
        deadline: Some(4_000_000_000),
    };
    let done = Quest {
        phase: Phase::Done,
        ..Quest::default()
    };
    let save = |progress, uncertain| CharacterSave {
        character,
        epoch: 1,
        map: loaded.map,
        position: loaded.position,
        yaw: 0.0,
        hp: 50,
        mana: 0,
        progress,
        uncertain,
    };
    let write = |progress| Write {
        op: Uuid::new_v4(),
        owners: vec![(
            character,
            Owner {
                core: CORE_ID.into(),
                epoch: 1,
            },
        )],
        items: vec![],
        gold: vec![],
        progress: Some((character, progress)),
    };
    let stored = async || {
        let row = store.load(character, 1).await.unwrap();
        (row.progress_rev, row.xp, row.stories)
    };
    let expected = |p: &Progress| (p.rev, p.xp as i64, p.stories.clone().unwrap());

    let first = progress(1, 10, &[(2, active.clone()), (3, active.clone())]);
    store.save(save(first.clone(), None)).await.unwrap();
    assert_eq!(stored().await, expected(&first));

    // A reward that is nothing but experience.
    let reward = progress(2, 90, &[(2, done.clone())]);
    ledger.write(&[write(reward.clone())]).await.unwrap();
    assert_eq!(stored().await, expected(&reward));

    // The same again, one from before, and a save from before.
    for old in [reward.clone(), first.clone()] {
        let refused = ledger.write(&[write(old)]).await;
        assert!(matches!(refused, Err(WriteError::Outdated)));
    }
    store.save(save(first.clone(), None)).await.unwrap();
    assert_eq!(stored().await, expected(&reward));
    // A save that did not know of it.
    let unaware = progress(3, 20, &[(2, active.clone())]);
    store.save(save(unaware.clone(), Some(2))).await.unwrap();
    assert_eq!(stored().await, expected(&reward));
    // The other way round: the exchange was not written before the save, and
    // cannot be any more.
    let later = progress(5, 30, &[(2, active.clone())]);
    store.save(save(later.clone(), Some(4))).await.unwrap();
    let late = ledger.write(&[write(progress(4, 999, &[]))]).await;
    assert!(matches!(late, Err(WriteError::Outdated)));
    assert_eq!(stored().await, expected(&later));

    // Another core has the character.
    sqlx::query("UPDATE characters SET owner_epoch = 2")
        .execute(&pool)
        .await
        .unwrap();
    let newest = progress(9, 1000, &[]);
    let refused = store.save(save(newest.clone(), None)).await;
    assert!(matches!(refused, Err(StoreError::NotOwner)));
    let refused = ledger.write(&[write(newest)]).await;
    assert!(matches!(refused, Err(WriteError::NotOwner)));
    let (rev, xp): (i64, i64) =
        sqlx::query_as("SELECT progress_rev, xp FROM characters WHERE id = $1")
            .bind(character)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!((rev, xp), (5, 30));
}

/// The quest of the flour in the real tables, with every write in trouble
/// once.
#[sqlx::test(migrations = "../../migrations")]
async fn flour_in_the_real_database(pool: PgPool) {
    let data = flat_town();
    let [x, z] = data.people["town"].spots.by_key("sell_bread").unwrap().step;
    let character = create_character(&pool, "Robin", Vec3::new(x, 0.0, z), 1).await;
    sqlx::query("UPDATE characters SET map_id = $1")
        .bind(i32::from(data.maps["town"].id))
        .execute(&pool)
        .await
        .unwrap();
    let store = TestStore::new(&pool);
    let mut h = Harness::with_timings(MIDNIGHT + 9.0 * HOUR, &data, timings());
    h.open_link(1, 1_000_000);
    let enter = async |h: &mut Harness| {
        let (reply, _answer) = tokio::sync::oneshot::channel();
        let epoch = 1;
        let admit = Control::Admit {
            character,
            epoch,
            reply,
        };
        h.sim.handle_control(admit, h.now);
        h.run_jobs_on(&store).await;
        h.attach(1, SESSION, character, epoch);
        h.tick();
        h.events(1)
    };
    let events = enter(&mut h).await;
    let person = |key: &str| {
        let id = data.people["town"].persons.by_key(key).unwrap().id;
        let is_it =
            |k: &EntityKind| matches!(k, EntityKind::Townsperson { person, .. } if *person == id);
        let found = spawned(&events, SESSION);
        found.into_iter().find(|s| is_it(&s.kind)).unwrap().id
    };
    let (baker, miller) = (person("baker"), person("miller"));
    let choose = |option| GameRequest::TalkChoose { option };
    let turns = [
        vec![
            GameRequest::Talk { target: baker },
            choose(0),
            GameRequest::TalkContinue,
            choose(0),
        ],
        vec![
            GameRequest::Talk { target: miller },
            GameRequest::TalkContinue,
        ],
        vec![
            GameRequest::Talk { target: baker },
            choose(0),
            GameRequest::TalkContinue,
        ],
    ];
    for (requests, fault) in
        turns
            .into_iter()
            .zip([Fault::None, Fault::LoseOneWrite, Fault::LoseAnswer])
    {
        for request in requests {
            h.game(character, SESSION, request);
        }
        store.set(fault);
        h.run_jobs_on(&store).await;
        store.set(Fault::None);
        // Another try is made after some seconds.
        for _ in 0..150 {
            h.tick();
            h.run_jobs_on(&store).await;
        }
    }
    assert_eq!(gold_of(&pool, character).await, 40);
    h.detach(SESSION, character);
    for _ in 0..3 {
        h.tick();
        h.run_jobs_on(&store).await;
    }
    let row = store.load(character, 1).await.unwrap();
    let done = Quest {
        phase: Phase::Done,
        ..Quest::default()
    };
    assert_eq!(row.stories.quests, [(story("flour"), done)]);
    assert_eq!((row.xp, gold_of(&pool, character).await), (80, 40));
    let items = stack_rows(&pool, character).await;
    let items: Vec<_> = items.values().map(|(.., quantity)| *quantity).collect();
    assert_eq!(items, [3], "three potions, and no flour");
    assert_audit_clean(&pool).await;
}
