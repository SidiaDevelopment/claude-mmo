//! What stories do with the world around them: areas, objects, time limits,
//! people who follow, regard, marks, quests for a party, and stories that are
//! read again. Played with the real maps and the real stories.

mod common;

use std::sync::Arc;

use common::harness::*;
use common::tale::*;
use common::*;
use core_service::reload::Watcher;
use core_service::sim::Control;
use gamedata::GameData;
use protocol::{
    EntityId, EntityKind, GameEvent, GameRequest, Mark, ObjectId, QuestPhase, StoryId, Vec3,
};
use story::{NodeId, Phase, Quest};
use uuid::Uuid;

const MEN: &str = "men";
const FIRE: [f32; 2] = [9.0, -43.0];

fn in_stage(stage: u16, counts: &[u16]) -> Quest {
    Quest {
        phase: Phase::Active,
        stage: Some(NodeId(stage)),
        counts: counts.to_vec(),
        deadline: None,
    }
}

/// Enters again in a stage of "The men behind the wolves".
fn begin_at(t: &mut Tale, map: &str, at: [f32; 2], stage: Quest) {
    let map = t.data.maps[map].id;
    t.enter_again(|row| {
        row.map = map;
        row.position = Vec3::new(at[0], 0.0, at[1]);
        row.stories.quests = vec![(story(MEN), stage)];
    });
}

fn fire(t: &Tale) -> ObjectId {
    t.data.maps["meadow"].object[0].id
}

fn seconds(t: &mut Tale, seconds: usize) {
    t.run(seconds * 20);
}

fn time_left(events: &[GameEvent]) -> Option<u32> {
    let left = |e: &GameEvent| match e {
        GameEvent::Quest { time_left, .. } => Some(*time_left),
        _ => None,
    };
    events.iter().rev().find_map(left).flatten()
}

fn notices(events: &[GameEvent]) -> Vec<&str> {
    let mut texts = Vec::new();
    for event in events {
        if let GameEvent::Notice { text } = event {
            texts.push(text.as_str());
        }
    }
    texts
}

// ----------------------------------------------------- areas, objects, time ---

#[test]
fn the_camp_is_found_and_the_fire_is_scattered_in_time() {
    let mut t = Tale::new();
    begin_at(&mut t, "meadow", [0.0, -30.0], in_stage(59, &[0]));
    seconds(&mut t, 1);
    assert_eq!(t.quest(MEN).unwrap().1, 59, "not there yet");
    t.heard();
    t.run_along(&[Vec3::new(0.0, 0.0, -38.0)]);
    t.run(5);
    let mut told = t.heard();
    assert_eq!(t.quest(MEN), Some((QuestPhase::Active, 61, vec![0])));
    assert_eq!(time_left(&told), Some(90));
    let seen = "They have seen you! One of them runs to the signal fire.";
    assert_eq!(notices(&told), [seen]);
    seconds(&mut t, 1);
    told.extend(t.heard());
    let useful = GameEvent::Useful {
        objects: vec![fire(&t)],
    };
    assert!(told.contains(&useful), "known from far away");

    let use_fire = GameRequest::Use { object: fire(&t) };
    // Too far away; somewhere else; nothing at all.
    for object in [fire(&t), ObjectId(1), ObjectId(999)] {
        assert!(t.ask(GameRequest::Use { object }).is_empty());
    }
    assert_eq!(t.quest(MEN).unwrap().1, 61);
    t.run_along(&[Vec3::new(FIRE[0] - 1.8, 0.0, FIRE[1])]);
    let told = t.ask(use_fire.clone());
    assert_eq!(
        notices(&told),
        ["The wood is scattered. Nobody will be warned."]
    );
    assert_eq!(t.quest(MEN).unwrap().1, 8);
    assert_eq!(t.regard("captain"), 10);
    seconds(&mut t, 1);
    assert!(t.heard().contains(&GameEvent::Useful { objects: vec![] }));
    assert!(t.ask(use_fire).is_empty(), "it is of no use any more");
    // It is stored, and the time limit with it is gone.
    t.enter_again(|row| {
        assert_eq!(row.stories.quests[0].1.deadline, None);
        assert_eq!(row.stories.regards.len(), 1);
    });
    assert_eq!(t.regard("captain"), 10);
}

#[test]
fn the_time_goes_on_while_the_player_is_away_and_the_core_is_down() {
    // Over while the player stands there.
    let mut t = Tale::with(MIDNIGHT + 9.0 * HOUR, town_of_statues(), eager());
    begin_at(&mut t, "meadow", [0.0, -50.0], in_stage(59, &[0]));
    seconds(&mut t, 1);
    assert_eq!(t.quest(MEN).unwrap().1, 61, "whoever stands there has come");
    seconds(&mut t, 87);
    assert_eq!(t.quest(MEN).unwrap().1, 61);
    t.heard();
    seconds(&mut t, 4);
    assert_eq!(t.quest(MEN).unwrap().1, 8);
    let burns = "The fire burns, and now all of them know that you are here.";
    assert!(notices(&t.heard()).contains(&burns));
    assert_eq!(t.regard("captain"), 0);

    // The core dies: what is left counts on, and it is over once only.
    begin_at(&mut t, "meadow", [0.0, -50.0], in_stage(59, &[0]));
    seconds(&mut t, 40);
    t.trouble = Some((0, Trouble::DieAfter));
    t.enter_again(|_| {});
    assert!(t.crashed);
    let told = t.heard();
    let left = time_left(&told).unwrap();
    assert!((40..=52).contains(&left), "{left}");
    // Away until long after it.
    t.enter_again(|row| {
        let deadline = row.stories.quests[0].1.deadline.as_mut().unwrap();
        *deadline -= 1000;
    });
    assert_eq!(t.quest(MEN).unwrap().1, 8);
    assert_eq!(notices(&t.heard()), [burns]);
}

fn town_of_statues() -> GameData {
    let mut data = real_data();
    stay_put(&mut data);
    data.maps.by_key_mut("meadow").unwrap().spawner.clear();
    data
}

#[test]
fn a_run_waits_and_is_forgotten_by_leaving() {
    let howl = "A howl, close behind you.";
    let mut t = Tale::new();
    for leaves in [false, true] {
        begin_at(&mut t, "meadow", [50.0, 50.0], in_stage(8, &[0, 0]));
        t.run(6);
        assert_eq!(
            notices(&t.heard()),
            ["Bones, and a broken chain. Something big lives here."]
        );
        seconds(&mut t, 3);
        assert!(notices(&t.heard()).is_empty());
        if leaves {
            t.go_to("meadow", 0.0, 0.0);
        }
        seconds(&mut t, 2);
        assert_eq!(notices(&t.heard()).contains(&howl), !leaves);
    }
}

#[test]
fn objects_take_no_nonsense() {
    let mut t = Tale::new();
    let use_fire = GameRequest::Use { object: fire(&t) };
    let beside = [FIRE[0] - 1.0, FIRE[1]];
    // Without the quest it is wood.
    t.go_to("meadow", beside[0], beside[1]);
    seconds(&mut t, 1);
    assert!(t.ask(use_fire.clone()).is_empty());
    // On another map, at the same place.
    begin_at(&mut t, "town", beside, in_stage(61, &[0]));
    assert!(t.ask(use_fire.clone()).is_empty());
    // The dead do nothing.
    begin_at(&mut t, "meadow", beside, in_stage(61, &[0]));
    t.enter_again(|row| row.hp = 0);
    assert!(t.ask(use_fire.clone()).is_empty());
    assert_eq!(t.quest(MEN).unwrap().1, 61);
    // As fast as anybody can: counted once.
    t.enter_again(|row| row.hp = 100);
    for _ in 0..200 {
        t.h.game(t.character, SESSION, use_fire.clone());
    }
    t.run(1);
    assert_eq!(t.regard("captain"), 10);
}

// ------------------------------------------------------------- the escort ---

fn clerk(t: &Tale) -> Vec3 {
    t.seen[&t.somebody("clerk")].1
}

fn apart(t: &Tale) -> f32 {
    collision::distance(clerk(t), t.position)
}

fn at_the_hall(t: &mut Tale, stage: Quest) {
    let [x, z] = spot(t, "hall_door");
    begin_at(t, "town", [x, z], stage);
}

fn spot(t: &Tale, key: &str) -> [f32; 2] {
    let people = &t.data.people["town"];
    people.spots.by_key(key).unwrap().step
}

const QUAY: [f32; 2] = [0.0, 32.0];

#[test]
fn the_clerk_walks_along_to_the_quay_and_back() {
    let mut t = Tale::new();
    at_the_hall(&mut t, in_stage(67, &[0]));
    let home = clerk(&t);
    seconds(&mut t, 3);
    assert_eq!(
        clerk(&t),
        home,
        "after a restart nobody follows by themselves"
    );
    t.talk("clerk");
    let way = t.way("town", QUAY);
    let mut farthest = 0.0f32;
    for place in way {
        let before = clerk(&t);
        let ticks = t.h.sim.current_tick();
        t.run_along(&[place]);
        let ticks = (t.h.sim.current_tick() - ticks) as f32;
        let walked = collision::distance(before, clerk(&t));
        assert!(
            walked <= 5.4 * 0.05 * (ticks + 2.0) + 0.1,
            "{walked} m in {ticks}"
        );
        farthest = farthest.max(apart(&t));
    }
    assert!(farthest < 12.0, "{farthest}");
    seconds(&mut t, 6);
    let told = t.heard();
    assert_eq!(t.quest(MEN).unwrap().1, 21, "{} m apart", apart(&t));
    let safe = "Emmerich Quill is safe at the quay, and so are the purses.";
    assert_eq!(notices(&told), [safe]);
    // And back to the day: at the door of the town hall.
    seconds(&mut t, 120);
    let left = collision::distance(clerk(&t), home);
    assert!(left < 0.1, "{left} m from the door of the town hall");
}

const LOST: &str = "You have lost Emmerich Quill. He goes back to the town hall.";

#[test]
fn leaving_the_game_loses_the_clerk_and_he_can_be_asked_again() {
    let mut t = Tale::new();
    at_the_hall(&mut t, in_stage(67, &[0]));
    t.talk("clerk");
    t.enter_again(|row| {
        let stage = row.stories.quests[0].1.stage;
        assert_eq!(stage, Some(NodeId(70)), "it is stored");
    });
    assert_eq!(t.quest(MEN).unwrap().1, 70);
    let stands = clerk(&t);
    t.talk("clerk");
    t.run(1);
    assert_eq!(t.quest(MEN).unwrap().1, 67);
    // And he follows at once.
    let way = t.way("town", [stands.x + 8.0, stands.z + 8.0]);
    t.run_along(&way);
    seconds(&mut t, 2);
    assert!(collision::distance(clerk(&t), stands) > 2.0);
    assert!(apart(&t) < 4.0);
}

#[test]
fn whoever_runs_away_loses_the_clerk() {
    let mut data = town_of_statues();
    data.game.townsfolk.follow_speed = 1.5;
    let mut t = Tale::with(MIDNIGHT + 9.0 * HOUR, data, timings());
    at_the_hall(&mut t, in_stage(67, &[0]));
    let home = clerk(&t);
    t.talk("clerk");
    let way = t.way("town", QUAY);
    t.run_along(&way);
    // On the way they were not too far apart for long yet.
    assert!(apart(&t) > 30.0);
    assert_eq!(t.quest(MEN).unwrap().1, 67);
    let way = t.way("town", spot(&t, "gate_arch"));
    t.run_along(&way);
    seconds(&mut t, 20);
    assert_eq!(t.quest(MEN).unwrap().1, 70);
    assert!(notices(&t.heard()).contains(&LOST));
    seconds(&mut t, 150);
    let left = collision::distance(clerk(&t), home);
    assert!(left < 0.1, "{left} m from the door of the town hall");
}

#[test]
fn one_player_at_a_time_and_the_others_are_told() {
    let mut t = Tale::new();
    let friend = Uuid::new_v4();
    let [x, z] = spot(&t, "hall_door");
    t.h.db
        .insert(friend, "town", Vec3::new(x + 1.0, 0.0, z), 100);
    t.h.db.get(friend).stories.quests = vec![(story(MEN), in_stage(67, &[0]))];
    t.h.join(1, "friend", friend, 1);
    at_the_hall(&mut t, in_stage(67, &[0]));
    t.talk("clerk");
    let target = t.somebody("clerk");
    t.h.game(friend, "friend", GameRequest::Talk { target });
    let events = game_events(&t.h.events(1), "friend");
    let busy = "Emmerich Quill is out with somebody else. Ask him again when he is back.";
    assert!(notices(&events).contains(&busy), "{events:?}");
    // The friend can talk as long as they like: he goes with the first.
    let way = t.way("town", QUAY);
    t.run_along(&way);
    seconds(&mut t, 6);
    assert_eq!(t.quest(MEN).unwrap().1, 21);
    assert_eq!(
        t.h.sim.quest(friend, story(MEN)).unwrap().stage,
        Some(NodeId(67))
    );
}

// ------------------------------------------------------------------ marks ---

fn mark_of(t: &Tale, marks: &[GameEvent], who: &str) -> Option<Mark> {
    let id = t.somebody(who);
    let of = |e: &GameEvent| match e {
        GameEvent::Marks { marks } => marks.iter().find(|m| m.0 == id).map(|m| m.1),
        _ => None,
    };
    marks.iter().rev().find_map(of)
}

#[test]
fn marks_say_who_has_something_and_are_told_when_they_change() {
    let mut t = Tale::new();
    seconds(&mut t, 2);
    let told = t.heard();
    assert_eq!(mark_of(&t, &told, "baker"), Some(Mark::New));
    seconds(&mut t, 5);
    let is_mark = |e: &GameEvent| matches!(e, GameEvent::Marks { .. });
    assert!(!t.heard().iter().any(is_mark), "nothing has changed");
    // The purses are in the bag: the clerk takes them.
    let purse = t.data.items.by_key("stolen_coin_purse").unwrap().id;
    at_the_hall(&mut t, in_stage(10, &[0]));
    seconds(&mut t, 2);
    let told = t.heard();
    assert_eq!(mark_of(&t, &told, "clerk"), Some(Mark::Talk));
    t.enter_again(|row| {
        row.possessions.items.push(rules::Item {
            id: Uuid::new_v4(),
            template: purse,
            place: rules::Place::Bag(0),
            quantity: 2,
        });
    });
    seconds(&mut t, 2);
    let told = t.heard();
    assert_eq!(mark_of(&t, &told, "clerk"), Some(Mark::Step));
}

// ----------------------------------------------------------------- offers ---

/// The player at the captain, and a friend of the same party somewhere.
fn with_a_friend(at: [f32; 2]) -> (Tale, Uuid) {
    let mut t = Tale::new();
    let done = Quest {
        phase: Phase::Done,
        ..Quest::default()
    };
    let friend = Uuid::new_v4();
    t.h.db
        .insert(friend, "town", Vec3::new(at[0], 0.0, at[1]), 100);
    let row = t.h.db.get(friend);
    row.stories.quests = vec![(story("pelt"), done.clone())];
    row.xp = 1_000_000;
    t.h.join(1, "friend", friend, 1);
    t.has_done(&["pelt"]);
    t.enter_again(|row| row.xp = 1_000_000);
    t.go_to_person("captain");
    t.h.party(&[t.character, friend]);
    t.run(1);
    (t, friend)
}

/// Begins the quest, and what the friend hears of it.
fn accept(t: &mut Tale) -> Vec<GameEvent> {
    t.talk("captain");
    for _ in 0..12 {
        if t.quest(MEN).is_some() {
            break;
        }
        t.choose(0);
        t.go_on();
    }
    assert_eq!(t.quest(MEN).unwrap().1, 59);
    t.h.events(1);
    t.h.tick();
    let events = t.h.events(1);
    game_events(&events, "friend")
}

#[test]
fn the_party_is_asked_and_can_join_once() {
    let place = {
        let t = Tale::new();
        spot(&t, "harbour_look")
    };
    let (mut t, friend) = with_a_friend([place[0] + 2.0, place[1]]);
    let has = |t: &Tale| t.h.sim.quest(friend, story(MEN)).cloned();
    let answer = |story: StoryId, accept| GameRequest::AnswerQuest { story, accept };
    // Offers that were never made.
    for id in [story(MEN), story("flour"), StoryId(12345)] {
        t.h.game(friend, "friend", answer(id, true));
    }
    t.run(1);
    assert!(has(&t).is_none());
    let heard = accept(&mut t);
    let offer = GameEvent::QuestOffered {
        story: story(MEN),
        from: "Robin".into(),
        seconds: 30,
    };
    assert!(heard.contains(&offer), "{heard:?}");
    // The one who began it is not asked, and cannot answer.
    t.h.game(t.character, SESSION, answer(story(MEN), true));
    t.h.game(friend, "friend", answer(story("flour"), true));
    assert!(has(&t).is_none());
    t.h.game(friend, "friend", answer(story(MEN), true));
    assert_eq!(has(&t).unwrap().stage, Some(NodeId(59)));
    t.h.game(friend, "friend", answer(story(MEN), true));
    t.run(1);
    assert_eq!(has(&t).unwrap().counts, [0]);
}

#[test]
fn offers_are_declined_expire_and_are_checked_again() {
    let place = {
        let t = Tale::new();
        spot(&t, "harbour_look")
    };
    for case in ["declined", "too late", "no longer possible", "too far"] {
        let far = if case == "too far" { 40.0 } else { 2.0 };
        let (mut t, friend) = with_a_friend([place[0], place[1] - far]);
        let heard = accept(&mut t);
        let is_offer = |e: &GameEvent| matches!(e, GameEvent::QuestOffered { .. });
        assert_eq!(heard.iter().any(is_offer), case != "too far", "{case}");
        let mut answer = |accept| {
            let answer = GameRequest::AnswerQuest {
                story: story(MEN),
                accept,
            };
            t.h.game(friend, "friend", answer);
        };
        match case {
            "declined" => answer(false),
            "too late" => seconds(&mut t, 31),
            // Leaving and entering again is the simplest that changes something.
            "no longer possible" => {
                t.h.detach("friend", friend);
                t.run(2);
                t.h.join(1, "friend", friend, 2);
            }
            _ => {}
        }
        let answer = GameRequest::AnswerQuest {
            story: story(MEN),
            accept: true,
        };
        t.h.game(friend, "friend", answer);
        t.run(1);
        assert!(t.h.sim.quest(friend, story(MEN)).is_none(), "{case}");
    }
}

// ----------------------------------------------------------------- reload ---

/// The real stories, one of them with some text put in place of another.
fn changed(data: &GameData, key: &str, texts: &[(&str, &str)]) -> Arc<GameData> {
    let (_, mut files) = GameData::load_with_story_files(real_data_dir()).unwrap();
    let path = real_data_dir().join(format!("stories/{key}.json"));
    let mut text = std::fs::read_to_string(path).unwrap();
    for (from, to) in texts {
        assert!(text.contains(from), "{from}");
        text = text.replace(from, to);
    }
    let file = story::file::parse(key, &text);
    let at = files.keys.iter().position(|k| k == key).unwrap();
    files.files[at] = file;
    let mut data = data.clone();
    data.stories = files.compile().unwrap();
    Arc::new(data)
}

#[test]
fn stories_are_swapped_while_people_play() {
    let mut t = Tale::new();
    let at = spot(&t, "hall_door");
    begin_at(&mut t, "town", at, in_stage(67, &[0]));
    t.talk("clerk");
    t.heard();
    t.go_to_person("baker");
    t.talk("baker");
    t.heard();
    let name = [("\"last_var\": 3", "\"last_var\": 4")];
    let data = changed(&t.data, "the_men_behind_the_wolves", &name);
    let swap = |t: &mut Tale, data: &Arc<GameData>| {
        t.heard();
        let control = Control::Stories(data.clone());
        t.h.sim.handle_control(control, t.h.now);
        t.run(2);
        t.heard()
    };
    let mut told = swap(&mut t, &data);
    let at = |wanted: &GameEvent| told.iter().position(|e| e == wanted).unwrap();
    let ended = at(&GameEvent::TalkEnded { shop: None });
    let reloaded = at(&GameEvent::StoriesReloaded);
    assert!(ended < reloaded);
    let is_quest =
        |e: &GameEvent| matches!(e, GameEvent::Quest { story: s, .. } if *s == story(MEN));
    assert!(told[reloaded..].iter().any(is_quest), "{told:?}");
    seconds(&mut t, 1);
    told.extend(t.heard());
    assert_eq!(
        mark_of(&t, &told, "baker"),
        Some(Mark::New),
        "all marks again"
    );

    // The stage that the player is in is gone: it has another number.
    assert_eq!(t.quest(MEN).unwrap().1, 70, "he was lost by leaving");
    let other = [
        ("\"next\": 70", "\"next\": 85"),
        ("\"id\": 70", "\"id\": 85"),
        ("\"last_node\": 84", "\"last_node\": 85"),
    ];
    let data = changed(&t.data, "the_men_behind_the_wolves", &other);
    let told = swap(&mut t, &data);
    let again = "The quest \"The men behind the wolves\" has changed. Begin it again.";
    assert_eq!(notices(&told), [again]);
    assert!(!told.iter().any(is_quest));
    assert!(t.quest(MEN).is_none());
    // And it stays gone.
    t.enter_again(|row| assert!(row.stories.quests.is_empty()));
}

#[test]
fn the_watcher_takes_what_is_right_and_keeps_what_was() {
    let dir = std::env::temp_dir().join(format!("mmo-stories-{}", Uuid::new_v4()));
    copy(&real_data_dir(), &dir);
    let data = GameData::load(&dir).unwrap();
    let mut watcher = Watcher::new(&dir, &data);
    assert!(watcher.check().is_none(), "nothing has changed");
    let file = dir.join("stories/flour_for_the_baker.json");
    let text = std::fs::read_to_string(&file).unwrap();
    std::fs::write(&file, &text[..text.len() / 2]).unwrap();
    assert!(watcher.check().unwrap().is_err());
    assert!(watcher.check().is_none(), "said once");
    let other = text.replacen("\"name\": \"", "\"name\": \"The other ", 1);
    std::fs::write(&file, other).unwrap();
    let new = watcher.check().unwrap().unwrap();
    let name = |data: &GameData| data.stories.get(story("flour")).unwrap().name.clone();
    assert_eq!(name(&new), format!("The other {}", name(&data)));
    // Pieces count too.
    let piece = dir.join("stories/pieces/pay_for_it.json");
    let text = std::fs::read_to_string(&piece).unwrap();
    std::fs::write(&piece, format!("{text}\n")).unwrap();
    assert!(watcher.check().unwrap().is_ok());
    // Also in another file in a folder of its own: it is still the same piece.
    std::fs::create_dir(dir.join("stories/pieces/trade")).unwrap();
    std::fs::rename(&piece, dir.join("stories/pieces/trade/pay.json")).unwrap();
    assert!(watcher.check().unwrap().is_ok());
    std::fs::remove_dir_all(&dir).unwrap();
}

/// The data files alone, without the art.
fn copy(from: &std::path::Path, to: &std::path::Path) {
    std::fs::create_dir_all(to).unwrap();
    for entry in std::fs::read_dir(from).unwrap() {
        let entry = entry.unwrap();
        let (path, target) = (entry.path(), to.join(entry.file_name()));
        if path.is_dir() {
            copy(&path, &target);
        } else {
            std::fs::copy(&path, &target).unwrap();
        }
    }
}

/// Everything a hostile client could say, in any order, at once.
#[test]
fn a_flood_of_nonsense_changes_nothing() {
    let mut t = Tale::new();
    at_the_hall(&mut t, in_stage(67, &[0]));
    for n in 0..400u16 {
        for request in [
            GameRequest::Use {
                object: ObjectId(n % 5),
            },
            GameRequest::AnswerQuest {
                story: StoryId(n),
                accept: n % 2 == 0,
            },
            GameRequest::Talk {
                target: EntityId(u32::from(n)),
            },
        ] {
            t.h.game(t.character, SESSION, request);
        }
        if n % 50 == 0 {
            t.run(1);
        }
    }
    t.run(5);
    assert_eq!(t.quest(MEN).unwrap().1, 67);
    assert!(t
        .seen
        .values()
        .any(|s| matches!(s.0, EntityKind::Townsperson { .. })));
}
