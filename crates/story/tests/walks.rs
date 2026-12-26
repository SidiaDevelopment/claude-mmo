//! The walk-through: small stories with one thing wrong each.

mod common;

use common::{ask, compare, names, node, quest, stories, FLOUR, PELT, WOLF};
use serde_json::{json, Value};
use story::{
    walk, way_to_start, Act, Bounds, Found, NoWay, NodeId, Phase, Sandbox, Stories, StoryId,
    Titles, Walked, World,
};

const TEST: StoryId = StoryId(1);

fn world() -> World {
    World {
        items: [PELT].into(),
        monsters: [WOLF].into(),
    }
}

fn walked(stories: &Stories) -> Walked {
    walk(stories, &world(), TEST, Bounds::default()).unwrap()
}

/// What was found, with the boxes.
fn found(walked: &Walked) -> Vec<(Found, u16)> {
    let findings = walked.findings.iter();
    findings.map(|f| (f.found, f.node.unwrap().0)).collect()
}

/// The baker gives the quest with the stage 3; 9 is its end.
fn story(more: Value) -> Value {
    quest(json!([
        node(
            1,
            "talk",
            json!({ "who": "baker", "during": "before", "next": 2 })
        ),
        node(2, "start", json!({ "next": 3 })),
        node(9, "finish", json!({ "outcome": "done" })),
        more,
    ]))
}

fn collect(item: &str, done: u16) -> Value {
    json!({ "text": "Go.", "done": done, "objectives": [{ "kind": "collect", "target": item }] })
}

/// Plays a way and gives back the character.
fn after(stories: &Stories, walked: &Walked, way: &[story::WayStep]) -> Sandbox {
    let mut who = walked.start.clone();
    for step in way {
        who.step(stories, step);
    }
    who
}

#[test]
fn a_good_story_has_no_findings() {
    // Every answer, by night and rain, with and without gold, and dice.
    let stories = stories(&[story(json!([
        node(3, "stage", collect("pelt", 4)),
        node(
            4,
            "random",
            json!({ "outs": [{ "weight": 1, "to": 5 }, { "weight": 5, "to": 6 }] })
        ),
        node(5, "branch", json!({ "when": 20, "yes": 7, "no": 8 })),
        ask(20, "hour", ">=", 21),
        node(6, "branch", json!({ "when": 21, "yes": 7, "no": 8 })),
        node(21, "is", json!({ "what": "weather", "value": "storm" })),
        node(
            7,
            "exchange",
            json!({ "take_gold": 40, "give_xp": 5, "ok": 9, "failed": 8 })
        ),
        node(8, "notify", json!({ "text": "No.", "next": 10 })),
        node(10, "branch", json!({ "when": 22, "yes": 9, "no": 11 })),
        node(22, "chance", json!({ "percent": 7 })),
        node(11, "branch", json!({ "when": 23, "yes": 9, "no": 12 })),
        compare(23, ("regard", json!({ "who": "guard" })), "<", -20),
        node(12, "finish", json!({ "outcome": "failed" })),
    ]))]);
    let walked = walked(&stories);
    assert_eq!(found(&walked), []);
    assert!(!walked.stopped && walked.states < 50 && walked.tries < 3000);
    let done = after(&stories, &walked, walked.done.as_ref().unwrap());
    assert_eq!(done.quests.get(TEST).unwrap().phase, Phase::Done);
    // The same again.
    let again = walk(&stories, &world(), TEST, Bounds::default()).unwrap();
    assert_eq!(again.done, walked.done);
}

#[test]
fn a_quest_that_cannot_end() {
    // The flour comes once and can be lost.
    let stories = stories(&[story(json!([
        node(
            3,
            "stage",
            json!({ "text": "Ask her.", "done": 4,
            "objectives": [{ "kind": "talk", "target": "guard" }] })
        ),
        node(
            4,
            "exchange",
            json!({ "give": [{ "item": "flour" }], "ok": 5, "failed": 5 })
        ),
        node(
            5,
            "stage",
            json!({ "text": "Bring it.",
            "objectives": [{ "kind": "collect", "target": "flour" }] })
        ),
        node(
            6,
            "talk",
            json!({ "who": "baker", "during": { "stage": 5, "ready": true }, "next": 7 })
        ),
        node(
            7,
            "exchange",
            json!({ "take": [{ "item": "flour" }], "ok": 9 })
        ),
    ]))]);
    let walked = walked(&stories);
    assert_eq!(found(&walked), [(Found::Stuck, 5)]);
    let way = walked.findings[0].way.as_ref().unwrap();
    let who = after(&stories, &walked, way);
    assert_eq!(who.quests.get(TEST).unwrap().stage, Some(NodeId(5)));
    assert_eq!(who.carried(FLOUR), 0);
    // It goes through a full bag, which is said.
    let words: Vec<String> = way
        .iter()
        .map(|s| s.words(&stories, &names(), &Titles::default()))
        .collect();
    assert_eq!(words, ["speak to baker", "with a full bag: speak to guard"]);
}

#[test]
fn boxes_and_rewards_nobody_sees() {
    let stories = stories(&[story(json!([
        node(3, "stage", collect("pelt", 4)),
        node(4, "branch", json!({ "when": 20, "yes": 5, "no": 9 })),
        ask(20, "hour", ">=", 24),
        node(5, "notify", json!({ "text": "Never.", "next": 9 })),
        node(6, "talk", json!({ "who": "guard", "next": 7 })),
        node(
            7,
            "exchange",
            json!({ "take": [{ "item": "flour" }], "give_gold": 9 })
        ),
    ]))]);
    let walked = walked(&stories);
    let expected = [
        (Found::NoSource(FLOUR), 7),
        (Found::NobodyGets, 7),
        (Found::NeverReached, 5),
    ];
    assert_eq!(found(&walked), expected);
    let nobody = &walked.findings[1];
    assert!(matches!(
        nobody.way.as_ref().unwrap()[0].act,
        Act::Talk { .. }
    ));
    let words = walked.findings[0].words(&names(), &Titles::default());
    assert!(words.starts_with("there is no way to get flour"), "{words}");
}

#[test]
fn everything_around_a_character_is_tried() {
    let stories = stories(&[story(json!([
        node(
            3,
            "stage",
            json!({ "text": "Bring her.", "done": 4, "lost": 5,
            "time_limit": 60, "timeout": 6, "busy": "Not now.",
            "objectives": [{ "kind": "escort", "target": "guard", "to": "camp" }] })
        ),
        node(
            4,
            "stage",
            json!({ "text": "Look.", "done": 7, "objectives": [
            { "kind": "reach", "target": "gate" }, { "kind": "use", "target": "trap", "count": 2 }] })
        ),
        node(5, "notify", json!({ "text": "Lost.", "next": 8 })),
        node(6, "notify", json!({ "text": "Late.", "next": 8 })),
        node(8, "finish", json!({ "outcome": "failed" })),
        node(7, "wait", json!({ "seconds": 5, "next": 9 })),
    ]))]);
    let walked = walked(&stories);
    // Whoever leaves while it waits never comes to the end.
    assert_eq!(found(&walked), [(Found::Stuck, 4)]);
    let way = walked.findings[0].way.as_ref().unwrap();
    assert_eq!(way.last().unwrap().act, Act::LogOut);
}

#[test]
fn it_stops_at_its_bounds() {
    let stories = stories(&[story(json!([
        node(
            3,
            "stage",
            json!({ "text": "Go.", "done": 9,
            "objectives": [{ "kind": "kill", "target": "wolf", "count": 1000 }] })
        ),
        node(5, "notify", json!({ "text": "Never." })),
        node(
            6,
            "on_kill",
            json!({ "monster": "wolf", "when": 20, "next": 5 })
        ),
        ask(20, "hour", ">=", 24),
    ]))]);
    for bounds in [
        Bounds {
            states: 100,
            tries: 100_000,
        },
        Bounds {
            states: 100_000,
            tries: 100,
        },
    ] {
        let walked = walk(&stories, &world(), TEST, bounds).unwrap();
        assert!(walked.stopped);
        assert_eq!(found(&walked), []);
        assert_eq!(walked.done, None);
    }
    assert!(!walked(&stories).stopped);
}

#[test]
fn the_way_to_a_later_quest() {
    let first = story(json!([node(3, "stage", collect("pelt", 9))]));
    let mut other = first.clone();
    let mut last = first.clone();
    other["id"] = json!(7);
    other["key"] = json!("other");
    other["quest"] = json!({ "line": "Fur", "order": 1 });
    other["name"] = json!("The other");
    // Only the line says that `other` comes first.
    last["quest"] = json!({ "line": "Fur", "order": 2 });
    // Without topics only the first story can be spoken about.
    let all = stories(&[other.clone(), last.clone()]);
    let hidden = way_to_start(&all, &world(), TEST, Bounds::default());
    assert_eq!(hidden, Err(NoWay::Differs("The other".into())));

    other["nodes"][0]["topic"] = json!("Fur?");
    let all = stories(&[other.clone(), last.clone()]);
    let way = way_to_start(&all, &world(), TEST, Bounds::default()).unwrap();
    let mut who = Sandbox::default();
    for step in &way {
        who.step(&all, step);
    }
    assert_eq!(who.quests.get(StoryId(7)).unwrap().phase, Phase::Done);
    assert!(who.quests.get(TEST).is_none());
    assert_eq!(
        way_to_start(&all, &world(), StoryId(7), Bounds::default()),
        Ok(vec![])
    );

    let none = World::default();
    let error = way_to_start(&all, &none, TEST, Bounds::default());
    assert!(matches!(error, Err(NoWay::NotDone(_))));
    assert_eq!(
        way_to_start(&all, &none, StoryId(99), Bounds::default()),
        Err(NoWay::NoQuest)
    );

    // What is required is done when the walk begins.
    last["quest"] = json!({ "requires": ["other"] });
    let all = stories(&[other, last]);
    let walked = walked(&all);
    assert_eq!(found(&walked), []);
}
