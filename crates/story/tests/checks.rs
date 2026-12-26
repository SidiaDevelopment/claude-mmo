//! One failing story for every check.

mod common;

use common::{names, quest, read};
use serde_json::{json, Value};
use story::{check, compile, Problem};

fn said(story: &Value) -> Vec<Problem> {
    check(&read(story), &names())
}

/// The story has this problem and no other.
fn only(story: &Value, is_error: bool, expected: &str) {
    let problems = said(story);
    let texts: Vec<String> = problems.iter().map(ToString::to_string).collect();
    assert_eq!(problems.len(), 1, "{expected}: {texts:#?}");
    assert!(texts[0].contains(expected), "{expected}: {texts:#?}");
    assert_eq!(problems[0].is_error(), is_error, "{expected}");
    assert_eq!(compile(&read(story), &names()).is_err(), is_error);
}

fn error(story: &Value, expected: &str) {
    only(story, true, expected);
}

fn warning(story: &Value, expected: &str) {
    only(story, false, expected);
}

/// talk → start → stage → finish, and `more`.
fn with(more: Value) -> Value {
    let mut nodes = vec![
        json!({ "id": 1, "kind": "talk", "at": [0, 0], "who": "baker", "next": 2 }),
        json!({ "id": 2, "kind": "start", "at": [0, 0], "next": 3 }),
        json!({ "id": 3, "kind": "stage", "at": [0, 0], "text": "Do it.",
            "objectives": [ { "kind": "kill", "target": "wolf" } ], "done": 4 }),
        json!({ "id": 4, "kind": "finish", "at": [0, 0], "outcome": "done" }),
    ];
    nodes.extend(more.as_array().unwrap().iter().cloned());
    quest(json!(nodes))
}

fn talk(next: Value) -> Value {
    json!({ "id": 10, "kind": "talk", "at": [0, 0], "who": "merchant", "next": next })
}

/// A talk with this condition.
fn when(term: Value) -> Value {
    with(json!([{ "id": 10, "kind": "talk", "at": [0, 0], "who": "guard", "when": [term] }]))
}

#[test]
fn a_good_story_has_no_problems() {
    assert_eq!(said(&with(json!([]))), []);
}

#[test]
fn the_story_itself() {
    let changed = |field: &str, value: Value| {
        let mut story = with(json!([]));
        story[field] = value;
        story
    };
    error(&changed("id", json!(0)), "0 is not a valid story id");
    error(&changed("id", json!(66)), "that of a deleted story");
    error(&changed("id", json!(7)), "\"other\" has the same id 7");
    error(&changed("name", json!(" ")), "has no name");
    error(
        &changed("last_node", json!(3)),
        "node 4: the id is above `last_node`, which is 3",
    );
    error(
        &changed("vars", json!([{ "id": 0, "name": "x" }])),
        "variable \"x\": 0 is not",
    );
    error(
        &changed("last_var", json!(1)),
        "variable 2: the id is above `last_var`, which is 1",
    );
    error(
        &changed(
            "vars",
            json!([{ "id": 1, "name": "x" }, { "id": 1, "name": "y" }]),
        ),
        "two variables have the id 1",
    );
    error(
        &changed("quest", json!({ "summary": "{name}" })),
        "{name} in a text means nothing",
    );
    let bad_key = changed("key", json!("Test"));
    error(&bad_key, "must be lowercase letters");
}

#[test]
fn ids_of_nodes() {
    error(
        &with(json!([{ "id": 0, "kind": "talk", "at": [0, 0], "who": "guard" }])),
        "node 0: 0 is not a valid node id",
    );
    error(
        &with(json!([{ "id": 1, "kind": "talk", "at": [0, 0], "who": "guard" }])),
        "node 1: another node has the same id",
    );
}

#[test]
fn unknown_keys() {
    let node = |fields: Value| {
        let mut node = json!({ "id": 11, "at": [0, 0] });
        node.as_object_mut()
            .unwrap()
            .extend(fields.as_object().unwrap().clone());
        with(json!([talk(json!(11)), node]))
    };
    let entry = |fields: Value| {
        let mut story = node(fields);
        story["nodes"].as_array_mut().unwrap().remove(4);
        story
    };
    error(
        &entry(json!({ "kind": "talk", "who": "bakre" })),
        "node 11: there is no person or npc \"bakre\"",
    );
    error(
        &entry(json!({ "kind": "talk", "who": "twin" })),
        "\"twin\" is both a person and an npc",
    );
    error(
        &entry(json!({ "kind": "on_kill", "monster": "wofl" })),
        "there is no monster \"wofl\"",
    );
    error(
        &entry(json!({ "kind": "on_pickup", "item": "plet" })),
        "there is no item \"plet\"",
    );
    error(
        &node(json!({ "kind": "say", "speaker": "bakre", "text": "Hm." })),
        "there is no person or npc \"bakre\"",
    );
    error(
        &node(json!({ "kind": "exchange", "take": [ { "item": "plet" } ] })),
        "there is no item \"plet\"",
    );
    error(
        &node(json!({ "kind": "exchange", "give": [ { "item": "plet" } ] })),
        "there is no item \"plet\"",
    );
    for (kind, what) in [
        ("kill", "monster"),
        ("collect", "item"),
        ("talk", "person or npc"),
        ("reach", "spot"),
    ] {
        error(
            &node(json!({ "kind": "stage", "text": "Go.",
                "objectives": [ { "kind": kind, "target": "nothing" } ] })),
            &format!("there is no {what} \"nothing\""),
        );
    }
    error(
        &when(json!({ "what": "item", "item": "plet", "op": "=", "value": 1 })),
        "there is no item \"plet\"",
    );
    error(
        &when(json!({ "what": "quest", "story": "othre", "op": "=", "value": "done" })),
        "there is no story \"othre\"",
    );
    error(
        &node(json!({ "kind": "set", "var": 9, "op": "=", "value": 1 })),
        "the story has no variable 9",
    );
    error(
        &when(json!({ "what": "var", "var": 9, "op": "=", "value": 1 })),
        "the story has no variable 9",
    );
    error(
        &node(json!({ "kind": "notify", "text": "{var:9}" })),
        "the story has no variable 9",
    );
}

#[test]
fn outputs() {
    error(
        &with(json!([talk(json!(99))])),
        "node 10: leads to node 99, which does not exist",
    );
    error(
        &with(json!([talk(json!(1))])),
        "leads to node 1, but a `talk` is where a run begins",
    );
    for (kind, fields) in [
        (
            "choice",
            json!({ "options": [ { "text": "Yes", "to": 99 } ] }),
        ),
        ("branch", json!({ "cases": [ { "to": 99 } ] })),
        (
            "branch",
            json!({ "cases": [ { "to": 4, "when": [ { "what": "chance", "value": 1 } ] } ],
                "otherwise": 99 }),
        ),
        ("random", json!({ "outs": [ { "weight": 1, "to": 99 } ] })),
        ("exchange", json!({ "give_xp": 1, "failed": 99 })),
    ] {
        let mut node = json!({ "id": 11, "kind": kind, "at": [0, 0] });
        node.as_object_mut()
            .unwrap()
            .extend(fields.as_object().unwrap().clone());
        error(
            &with(json!([talk(json!(11)), node])),
            "node 11: leads to node 99",
        );
    }
    warning(
        &with(json!([{ "id": 10, "kind": "notify", "at": [0, 0], "text": "Hm." }])),
        "node 10: no entry leads here",
    );
}

#[test]
fn runs_without_a_conversation_do_not_talk() {
    let say = json!({ "id": 11, "kind": "say", "at": [0, 0], "text": "Hm." });
    let choice =
        json!({ "id": 11, "kind": "choice", "at": [0, 0], "options": [ { "text": "Yes" } ] });
    let shop = json!({ "id": 11, "kind": "shop", "at": [0, 0] });
    let kill = json!({ "id": 10, "kind": "on_kill", "at": [0, 0], "monster": "wolf", "next": 11 });
    let pickup = json!({ "id": 10, "kind": "on_pickup", "at": [0, 0], "item": "pelt", "next": 11 });
    for (entry, node, expected) in [
        (
            &kill,
            &say,
            "node 11: a `say` needs a conversation, but the way from node 10 (`on_kill`)",
        ),
        (&kill, &choice, "a `choice` needs a conversation"),
        (&pickup, &shop, "a `shop` needs a conversation"),
    ] {
        error(&with(json!([entry, node])), expected);
        // The same is fine in a conversation.
        assert_eq!(said(&with(json!([talk(json!(11)), node]))), []);
    }
    let mut story = with(json!([say]));
    story["nodes"][2]["done"] = json!(11);
    let story_problems = said(&story);
    let texts: Vec<_> = story_problems.iter().map(ToString::to_string).collect();
    assert!(
        texts.iter().any(|t| t.contains("from node 3 (`stage`)")),
        "{texts:?}"
    );
}

#[test]
fn quest_nodes_need_a_quest() {
    for node in [
        json!({ "id": 11, "kind": "start", "at": [0, 0] }),
        json!({ "id": 11, "kind": "stage", "at": [0, 0], "text": "Go." }),
        json!({ "id": 11, "kind": "finish", "at": [0, 0], "outcome": "failed" }),
    ] {
        let mut story = quest(json!([talk(json!(11)), node]));
        story.as_object_mut().unwrap().remove("quest");
        error(&story, "needs a quest, and this story has none");
    }
    for entry in [
        json!({ "id": 11, "kind": "on_kill", "at": [0, 0], "monster": "wolf" }),
        json!({ "id": 11, "kind": "on_pickup", "at": [0, 0], "item": "pelt" }),
    ] {
        let mut story = quest(json!([entry]));
        story.as_object_mut().unwrap().remove("quest");
        error(&story, "needs a quest, and this story has none");
    }
}

#[test]
fn conditions() {
    let term = |what: &str, op: &str, value: Value| {
        when(json!({ "what": what, "op": op, "value": value }))
    };
    error(
        &term("stage", "=", json!(4)),
        "node 10: a condition asks for the stage 4, but node 4 is no `stage`",
    );
    error(
        &when(json!({ "what": "stage", "story": "other", "op": "=", "value": 3 })),
        "node 3 of the story \"other\" is no `stage`",
    );
    error(
        &when(json!({ "what": "stage_ready", "story": "chatter", "op": "=", "value": true })),
        "the quest of the story \"chatter\", which has none",
    );
    let mut talk_only = quest(
        json!([{ "id": 1, "kind": "talk", "at": [0, 0], "who": "baker",
        "when": [ { "what": "quest", "op": "=", "value": "none" } ] }]),
    );
    talk_only.as_object_mut().unwrap().remove("quest");
    error(
        &talk_only,
        "the quest of the story \"test\", which has none",
    );
    error(&term("hour", "<", json!(25)), "`hour` must be 0 to 24");
    error(&when(json!({ "what": "chance", "value": 101 })), "0 to 100");
    for (what, value) in [
        ("weather", json!("rain")),
        ("quest", json!("done")),
        ("stage", json!(3)),
        ("stage_ready", json!(true)),
    ] {
        error(
            &term(what, "<", value),
            &format!("`{what}` can only be compared with = and !="),
        );
    }
}

#[test]
fn numbers_and_lists() {
    let node = |node: Value| with(json!([talk(json!(11)), node]));
    let exchange =
        |take: Value| node(json!({ "id": 11, "kind": "exchange", "at": [0, 0], "take": take }));
    error(
        &exchange(json!([{ "item": "pelt", "count": 0 }])),
        "`take`: the count must be at least 1",
    );
    error(
        &exchange(json!([{ "item": "pelt" }, { "item": "pelt" }])),
        "\"pelt\" is listed twice",
    );
    error(
        &node(
            json!({ "id": 11, "kind": "stage", "at": [0, 0], "text": "Go.",
            "objectives": [ { "kind": "kill", "target": "wolf", "count": 0 } ] }),
        ),
        "count of an objective must be at least 1",
    );
    error(
        &node(json!({ "id": 11, "kind": "random", "at": [0, 0], "outs": [ { "weight": 0 } ] })),
        "a weight must be at least 1",
    );
    for (kind, list, one) in [
        ("choice", "options", json!({ "text": "Yes" })),
        ("branch", "cases", json!({})),
        ("random", "outs", json!({ "weight": 1 })),
    ] {
        error(
            &node(json!({ "id": 11, "kind": kind, "at": [0, 0], list: [] })),
            "needs at least one",
        );
        error(
            &node(json!({ "id": 11, "kind": kind, "at": [0, 0], list: vec![one; 33] })),
            "there can be at most 32",
        );
    }
}

#[test]
fn loops_have_to_wait() {
    let set = |id: u16, next: u16| json!({ "id": id, "kind": "set", "at": [0, 0], "var": 1, "op": "+", "value": 1, "next": next });
    error(
        &with(json!([talk(json!(11)), set(11, 12), set(12, 11)])),
        "node 11: a loop leads back here without ever waiting",
    );
    error(&with(json!([talk(json!(11)), set(11, 11)])), "a loop");
    // An exchange waits, but not for the player.
    let exchange = json!({ "id": 12, "kind": "exchange", "at": [0, 0], "give_gold": 1, "ok": 11 });
    error(
        &with(json!([talk(json!(11)), set(11, 12), exchange])),
        "a loop",
    );
    // These wait.
    let say = json!({ "id": 12, "kind": "say", "at": [0, 0], "text": "Hm.", "next": 11 });
    assert_eq!(said(&with(json!([talk(json!(11)), set(11, 12), say]))), []);
    // Two ways to one node are no loop.
    let random = json!({ "id": 12, "kind": "random", "at": [0, 0],
        "outs": [ { "weight": 1, "to": 13 }, { "weight": 1, "to": 13 } ] });
    let end = json!({ "id": 13, "kind": "notify", "at": [0, 0], "text": "Hm." });
    assert_eq!(
        said(&with(json!([talk(json!(11)), set(11, 12), random, end]))),
        []
    );

    // A stage: killing takes time, but what is to be collected may be there.
    let stage = |kind: &str, target: &str| {
        json!({ "id": 12, "kind": "stage", "at": [0, 0], "text": "Go.",
            "objectives": [ { "kind": kind, "target": target } ], "done": 11 })
    };
    let looped = |stage| with(json!([talk(json!(11)), set(11, 12), stage]));
    assert_eq!(said(&looped(stage("kill", "wolf"))), []);
    error(&looped(stage("collect", "pelt")), "a loop");
}

#[test]
fn shops_need_somebody_who_sells() {
    let shop = json!({ "id": 11, "kind": "shop", "at": [0, 0] });
    for who in ["baker", "beggar"] {
        let talk = json!({ "id": 10, "kind": "talk", "at": [0, 0], "who": who, "next": 11 });
        error(
            &with(json!([talk, shop])),
            "node 11: the one spoken to in node 10 leads here, but is no npc that sells",
        );
    }
}

#[test]
fn texts() {
    let notify = |text: &str| {
        with(json!([talk(json!(11)),
            { "id": 11, "kind": "notify", "at": [0, 0], "text": text }]))
    };
    error(&notify("{plyer}"), "{plyer} in a text means nothing");
    error(&notify("{player"), "without its other half");
    warning(&notify(""), "a text is empty");
}

#[test]
fn other_things_that_are_probably_not_meant() {
    warning(
        &with(json!([talk(json!(11)), { "id": 11, "kind": "exchange", "at": [0, 0] }])),
        "takes and gives nothing",
    );
    let mut story = with(json!([]));
    story["nodes"][2]["objectives"] = json!([]);
    warning(&story, "`done` is never used");
    warning(
        &quest(json!([{ "id": 1, "kind": "talk", "at": [0, 0], "who": "baker" }])),
        "no `start` node",
    );
    let mut story = with(json!([]));
    story["nodes"][2]["done"] = json!(null);
    story["nodes"].as_array_mut().unwrap().pop();
    warning(&story, "no `finish` node");
}

#[test]
fn all_problems_are_reported_in_the_order_of_the_nodes() {
    let mut story = with(json!([
        { "id": 12, "kind": "talk", "at": [0, 0], "who": "x", "next": 98 },
        { "id": 11, "kind": "on_kill", "at": [0, 0], "monster": "y", "next": 99 },
    ]));
    story["id"] = json!(0);
    let nodes: Vec<_> = said(&story).iter().map(|p| p.node.map(|n| n.0)).collect();
    assert_eq!(nodes, [None, Some(11), Some(11), Some(12), Some(12)]);
}

/// The names may still hold the story as it was before the last edit.
#[test]
fn a_story_knows_its_own_stages() {
    let story = with(
        json!([{ "id": 10, "kind": "talk", "at": [0, 0], "who": "guard",
        "when": [ { "what": "stage", "story": "test", "op": "=", "value": 3 } ] }]),
    );
    let mut names = names();
    let old = story::KnownStory {
        id: story::StoryId(1),
        quest: false,
        stages: Vec::new(),
    };
    names.stories.insert("test".into(), old);
    assert_eq!(check(&read(&story), &names), []);
}
