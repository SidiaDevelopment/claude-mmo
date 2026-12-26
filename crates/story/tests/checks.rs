//! One failing story for every check.

mod common;

use common::{ask, compare, from, gate, names, node, quest, read};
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

/// A talk that asks this.
fn is(question: Value) -> Value {
    asked_by_a_talk(&[node(20, "is", question)])
}

/// A talk that asks node 20.
fn asked_by_a_talk(boxes: &[Value]) -> Value {
    let mut nodes =
        vec![json!({ "id": 10, "kind": "talk", "at": [0, 0], "who": "guard", "when": 20 })];
    nodes.extend(boxes.iter().cloned());
    with(json!(nodes))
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
    let step = |fields: Value| {
        let mut node = json!({ "id": 11, "at": [0, 0] });
        node.as_object_mut()
            .unwrap()
            .extend(fields.as_object().unwrap().clone());
        with(json!([talk(json!(11)), node]))
    };
    let entry = |fields: Value| {
        let mut story = step(fields);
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
        &step(json!({ "kind": "say", "speaker": "bakre", "text": "Hm." })),
        "there is no person or npc \"bakre\"",
    );
    error(
        &step(json!({ "kind": "exchange", "take": [ { "item": "plet" } ] })),
        "there is no item \"plet\"",
    );
    error(
        &step(json!({ "kind": "exchange", "give": [ { "item": "plet" } ] })),
        "there is no item \"plet\"",
    );
    for (kind, what) in [
        ("kill", "monster"),
        ("collect", "item"),
        ("talk", "person or npc"),
        ("reach", "spot or area"),
        ("use", "object"),
    ] {
        error(
            &step(json!({ "kind": "stage", "text": "Go.",
                "objectives": [ { "kind": kind, "target": "nothing" } ] })),
            &format!("there is no {what} \"nothing\""),
        );
    }
    error(
        &asked_by_a_talk(&[compare(20, ("carried", json!({ "item": "plet" })), "=", 1)]),
        "there is no item \"plet\"",
    );
    error(
        &is(json!({ "what": "quest", "story": "othre", "value": "done" })),
        "there is no story \"othre\"",
    );
    error(
        &step(json!({ "kind": "set", "var": 9, "op": "=", "value": 1 })),
        "the story has no variable 9",
    );
    error(
        &asked_by_a_talk(&[compare(20, ("var", json!({ "var": 9 })), "=", 1)]),
        "the story has no variable 9",
    );
    error(
        &step(json!({ "kind": "notify", "text": "{var:9}" })),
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
        ("branch", json!({ "yes": 99, "no": 4 })),
        ("branch", json!({ "yes": 4, "no": 99 })),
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
    error(
        &is(json!({ "what": "stage", "value": 4 })),
        "node 20: asks for the stage 4, but node 4 is no `stage`",
    );
    error(
        &is(json!({ "what": "stage", "story": "other", "value": 3 })),
        "node 3 of the story \"other\" is no `stage`",
    );
    error(
        &is(json!({ "what": "stage_ready", "story": "chatter", "value": true })),
        "the quest of the story \"chatter\", which has none",
    );
    let mut talk_only = quest(json!([
        { "id": 1, "kind": "talk", "at": [0, 0], "who": "baker", "when": 2 },
        node(2, "is", json!({ "what": "quest", "value": "none" })),
    ]));
    talk_only.as_object_mut().unwrap().remove("quest");
    error(
        &talk_only,
        "the quest of the story \"test\", which has none",
    );
    error(
        &asked_by_a_talk(&[ask(20, "hour", "<", 25)]),
        "node 20: `b` must be 0 to 24, not 25",
    );
    error(
        &asked_by_a_talk(&[node(20, "chance", json!({ "percent": 101 }))]),
        "`percent` must be 0 to 100, not 101",
    );
}

#[test]
fn numbers_and_lists() {
    let node = |node: Value| with(json!([talk(json!(11)), node]));
    let exchange =
        |take: Value| node(json!({ "id": 11, "kind": "exchange", "at": [0, 0], "take": take }));
    error(
        &exchange(json!([{ "item": "pelt", "count": 0 }])),
        "the count of `take` 1 must be 1 to 65535, not 0",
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
        "the count of objective 1 must be 1 to 65535, not 0",
    );
    error(
        &node(json!({ "id": 11, "kind": "random", "at": [0, 0], "outs": [ { "weight": 0 } ] })),
        "a weight must be at least 1",
    );
    for (kind, list, one) in [
        ("choice", "options", json!({ "text": "Yes" })),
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
    let story = is(json!({ "what": "stage", "story": "test", "value": 3 }));
    let mut names = names();
    let old = story::KnownStory {
        id: story::StoryId(1),
        quest: false,
        stages: Vec::new(),
        requires: Vec::new(),
    };
    names.stories.insert("test".into(), old);
    assert_eq!(check(&read(&story), &names), []);
}

#[test]
fn objectives() {
    let objective =
        |n: u16| asked_by_a_talk(&[compare(20, ("objective", json!({ "n": n })), ">=", 1)]);
    assert_eq!(said(&objective(1)), []);
    error(&objective(0), "node 520: the first objective is 1");
    error(
        &objective(2),
        "asks for objective 2, but no `stage` has so many",
    );
    let mut story = quest(json!([
        node(1, "talk", json!({ "who": "baker", "next": 2 })),
        node(2, "say", json!({ "text": "{box:3}" })),
        node(3, "objective", json!({ "n": 1 })),
    ]));
    story.as_object_mut().unwrap().remove("quest");
    error(&story, "a `objective` needs a quest");
}

/// What feeds a slot has to give what it takes.
#[test]
fn types_of_lines() {
    let boxes = |more: Value| {
        with(json!([
            talk(json!(11)),
            node(30, "item", json!({ "item": "pelt" })),
            node(31, "monster", json!({ "monster": "wolf" })),
            node(32, "person", json!({ "person": "guard" })),
            node(33, "number", json!({ "value": 2 })),
            node(34, "gold", json!({})),
            node(35, "chance", json!({ "percent": from(34) })),
            node(
                36,
                "say",
                json!({ "speaker": from(32), "text": "{box:33}", "next": 37 })
            ),
            node(
                37,
                "exchange",
                json!({ "take": [ { "item": from(30), "count": from(33) } ],
                    "give_gold": from(34), "ok": 38 })
            ),
            node(38, "branch", json!({ "when": 35 })),
            node(12, "talk", json!({ "who": from(32), "next": 36 })),
            node(13, "on_kill", json!({ "monster": from(31) })),
            node(14, "on_pickup", json!({ "item": from(30) })),
            more,
        ]))
    };
    let step = |kind: &str, fields: Value| boxes(node(11, kind, fields));
    let good = step(
        "stage",
        json!({ "text": "Go.", "objectives": [
            { "kind": "kill", "target": from(31), "count": from(33) },
            { "kind": "collect", "target": from(30) },
            { "kind": "talk", "target": from(32) } ] }),
    );
    assert_eq!(said(&good), []);

    let objective = |kind: &str, target: Value, count: Value| {
        step(
            "stage",
            json!({ "text": "Go.", "objectives": [
                { "kind": "talk", "target": "guard" },
                { "kind": kind, "target": target, "count": count } ] }),
        )
    };
    let give = |item: Value, count: Value| {
        step(
            "exchange",
            json!({ "give": [ { "item": item, "count": count } ] }),
        )
    };
    for (story, expected) in [
        (
            step("set", json!({ "var": 1, "op": "=", "value": from(30) })),
            "node 11: `value` takes a number, but node 30 (`item`) gives an item",
        ),
        (
            step("exchange", json!({ "give_xp": from(35) })),
            "`give_xp` takes a number, but node 35 (`chance`) gives yes or no",
        ),
        (
            step("exchange", json!({ "give_xp": from(3) })),
            "`give_xp` takes a number, but node 3 (`stage`) gives nothing",
        ),
        (
            step("exchange", json!({ "give_xp": from(99) })),
            "`give_xp` is fed by node 99, which does not exist",
        ),
        (
            give(from(31), json!(1)),
            "the item of `give` 1 takes an item, but node 31 (`monster`) gives a monster",
        ),
        (
            give(json!("pelt"), from(32)),
            "the count of `give` 1 takes a number, but node 32 (`person`) gives a person",
        ),
        (
            step("say", json!({ "text": "Hm.", "speaker": from(30) })),
            "`speaker` takes a person, but",
        ),
        (
            step("notify", json!({ "text": "{box:30}" })),
            "a text takes a number, but node 30 (`item`) gives an item",
        ),
        (
            step("notify", json!({ "text": "{box:99}" })),
            "a text is fed by node 99, which does not exist",
        ),
        (
            objective("kill", from(30), json!(1)),
            "the target of objective 2 takes a monster, but node 30",
        ),
        // Nothing gives a spot.
        (
            objective("reach", from(32), json!(1)),
            "the target of objective 2 takes a spot or an area, but node 32",
        ),
        (
            step("branch", json!({ "when": 33 })),
            "the condition takes yes or no, but node 33 (`number`) gives a number",
        ),
        (
            step(
                "choice",
                json!({ "options": [ { "text": "A" }, { "text": "B", "when": 30 } ] }),
            ),
            "the condition of answer 2 takes yes or no, but node 30",
        ),
    ] {
        error(&story, expected);
    }

    // A box is used by all, but what is wrong in it is said once.
    let mut story = good;
    let nodes = story["nodes"].as_array_mut().unwrap();
    let item = nodes.iter_mut().find(|node| node["id"] == 30).unwrap();
    item["item"] = json!("plet");
    error(&story, "node 30: there is no item \"plet\"");
    item_of(&mut story, 30)["item"] = json!("");
    error(&story, "node 30: `item`: nothing is chosen");
}

fn item_of(story: &mut Value, id: u16) -> &mut Value {
    let nodes = story["nodes"].as_array_mut().unwrap();
    nodes.iter_mut().find(|node| node["id"] == id).unwrap()
}

/// The server counts up to it, so it cannot change.
#[test]
fn what_has_to_be_known_when_loading() {
    let counted = |kind: &str, fields: Value| {
        with(json!([
            talk(json!(11)),
            node(
                11,
                "stage",
                json!({ "text": "Go.", "objectives": [
                    { "kind": "kill", "target": "wolf", "count": from(20) } ] })
            ),
            node(20, kind, fields),
        ]))
    };
    assert_eq!(said(&counted("number", json!({ "value": 3 }))), []);
    error(
        &counted("number", json!({ "value": 0 })),
        "node 11: the count of objective 1 must be 1 to 65535, not 0",
    );
    for (kind, fields) in [
        ("var", json!({ "var": 1 })),
        ("roll", json!({ "from": 1, "to": 6 })),
        // Also if it could be worked out.
        ("math", json!({ "a": 1, "op": "+", "b": 2 })),
    ] {
        error(
            &counted(kind, fields),
            &format!(
                "node 11: the count of objective 1 has to be known when the story is loaded, \
                 because the server counts up to it: it can be written, or come from a \
                 `number` box, but node 20 (`{kind}`) is worked out while the story runs"
            ),
        );
    }
}

#[test]
fn numbers_in_their_range() {
    let exchange = |fields: Value| {
        with(json!([
            talk(json!(11)),
            node(11, "exchange", fields),
            node(12, "talk", json!({ "who": "guard", "next": 13 })),
            node(13, "notify", json!({ "text": "{box:20}{box:21}" })),
            node(20, "number", json!({ "value": -1 })),
            node(21, "roll", json!({ "from": -5, "to": 5 })),
        ]))
    };
    for (fields, expected) in [
        (
            json!({ "give_gold": -1 }),
            "`give_gold` must be 0 to 4294967295, not -1",
        ),
        (
            json!({ "take_gold": 4_294_967_296_i64 }),
            "`take_gold` must be 0 to",
        ),
        (
            json!({ "give_xp": from(20) }),
            "`give_xp` must be 0 to 4294967295, not -1",
        ),
    ] {
        error(&exchange(fields), expected);
    }
    // What is worked out later is only known then.
    assert_eq!(said(&exchange(json!({ "give_gold": from(21) }))), []);
    let shown = |roll: Value| {
        with(json!([
            talk(json!(11)),
            node(11, "notify", json!({ "text": "{box:20}" })),
            node(20, "roll", roll),
        ]))
    };
    assert_eq!(said(&shown(json!({ "from": 6, "to": 6 }))), []);
    error(
        &shown(json!({ "from": 6, "to": 1 })),
        "`from` must not be above `to`: 6 to 1",
    );
}

#[test]
fn numbers_in_texts() {
    // The client reads the quest log from its own files.
    let mut story = with(json!([node(20, "level", json!({}))]));
    story["quest"]["summary"] = json!("{box:20}");
    warning(&story, "test: the summary shows a \"?\"");
    // The server sends the numbers of a stage.
    story["quest"]["summary"] = json!("");
    story["nodes"][2]["text"] = json!("Go, {player}. {box:20}");
    assert_eq!(said(&story), []);
    let mut story = with(json!([node(20, "roll", json!({ "from": 1, "to": 6 }))]));
    story["nodes"][2]["text"] = json!("{box:20}");
    warning(&story, "node 3: the quest log shows a `roll`");
    let mut story = with(json!([node(20, "number", json!({ "value": 3 }))]));
    story["nodes"][2]["text"] = json!("Kill {box:20}.");
    assert_eq!(said(&story), []);

    let topic = |more: Value| {
        with(json!([
            node(10, "talk", json!({ "who": "guard", "topic": "{box:20}" })),
            node(21, "roll", json!({ "from": 1, "to": 6 })),
            node(11, "talk", json!({ "who": "guard", "next": 12 })),
            node(12, "notify", json!({ "text": "{box:21}" })),
            more,
        ]))
    };
    let math = |a: Value| node(20, "math", json!({ "a": a, "op": "*", "b": 10 }));
    assert_eq!(said(&topic(math(json!(1)))), []);
    warning(&topic(math(from(21))), "node 10: the topic shows a `roll`");
}

#[test]
fn boxes_that_feed_boxes() {
    let yes = |id| node(id, "is", json!({ "what": "weather", "value": "rain" }));
    let good = asked_by_a_talk(&[
        gate(20, "and", &[21, 22]),
        gate(21, "or", &[23, 24]),
        gate(22, "not", &[23]),
        yes(23),
        yes(24),
    ]);
    assert_eq!(said(&good), []);

    let mut story = with(json!([]));
    story["nodes"][0]["when"] = json!(99);
    error(
        &story,
        "node 1: the condition is fed by node 99, which does not exist",
    );
    story["nodes"][0]["when"] = json!(2);
    error(
        &story,
        "the condition takes yes or no, but node 2 (`start`) gives nothing",
    );
    error(
        &with(json!([
            { "id": 10, "kind": "talk", "at": [0, 0], "who": "guard", "when": 20, "next": 20 },
            yes(20),
        ])),
        "leads to node 20, but a `is` is no step: it only gives yes or no",
    );
    error(
        &asked_by_a_talk(&[gate(20, "and", &[21]), gate(21, "not", &[20])]),
        "node 20: boxes feed each other in a circle",
    );
    error(
        &asked_by_a_talk(&[gate(20, "or", &[20])]),
        "node 20: boxes feed each other in a circle",
    );
    error(
        &asked_by_a_talk(&[gate(20, "not", &[])]),
        "node 20: a `not` needs something",
    );
    warning(
        &asked_by_a_talk(&[gate(20, "and", &[])]),
        "nothing is attached: it always says yes",
    );
    warning(
        &asked_by_a_talk(&[gate(20, "or", &[])]),
        "nothing is attached: it always says no",
    );
    warning(&with(json!([yes(20)])), "node 20: this box feeds nothing");
    error(
        &asked_by_a_talk(&[gate(20, "or", &[21; 33]), yes(21)]),
        "there can be at most 32",
    );

    // Numbers can feed each other in a circle, too.
    let math = |id, a| node(id, "math", json!({ "a": from(a), "op": "+", "b": 1 }));
    let less = |a| node(20, "compare", json!({ "a": from(a), "op": "<", "b": 5 }));
    error(
        &asked_by_a_talk(&[less(21), math(21, 22), math(22, 21)]),
        "node 21: boxes feed each other in a circle",
    );

    // So many in a row, the last one included.
    let row = |count: u16| {
        let mut boxes: Vec<_> = (20..20 + count - 1)
            .map(|id| gate(id, "not", &[id + 1]))
            .collect();
        boxes.push(yes(20 + count - 1));
        asked_by_a_talk(&boxes)
    };
    let most = story::MAX_DEPTH as u16;
    assert_eq!(said(&row(most)), []);
    error(&row(most + 1), "node 20: more than 32 boxes");
    error(&row(most + 200), "more than 32 boxes");
}

#[test]
fn when_an_entry_is_offered() {
    let during = |during: Value| {
        let entry =
            json!({ "id": 10, "kind": "talk", "at": [0, 0], "who": "guard", "during": during });
        with(json!([entry]))
    };
    for good in [
        json!("always"),
        json!("before"),
        json!("active"),
        json!("done"),
        json!("failed"),
        json!({ "stage": 3 }),
        json!({ "stage": 3, "ready": true }),
    ] {
        assert_eq!(said(&during(good)), []);
    }
    error(
        &during(json!({ "stage": 2 })),
        "node 10: belongs to the stage 2, but node 2 is no `stage`",
    );
    error(&during(json!({ "stage": 99 })), "node 99 is no `stage`");
    let mut story = during(json!({ "stage": 3, "ready": true }));
    story["nodes"][2]["objectives"] = json!([]);
    story["nodes"][2]["done"] = json!(null);
    story["nodes"][4]["next"] = json!(4);
    warning(&story, "has no objectives and is never ready");

    let mut story = quest(json!([
        { "id": 1, "kind": "talk", "at": [0, 0], "who": "baker", "during": "before" }
    ]));
    story.as_object_mut().unwrap().remove("quest");
    error(&story, "node 1: `during` can only be `always`");
}

#[test]
fn what_a_quest_requires() {
    let requires = |keys: Value| {
        let mut story = with(json!([]));
        story["quest"]["requires"] = keys;
        story
    };
    assert_eq!(said(&requires(json!(["other"]))), []);
    error(
        &requires(json!(["othre"])),
        "requires the quest \"othre\", but there is no such story",
    );
    error(
        &requires(json!(["chatter"])),
        "requires \"chatter\", but that story has no quest",
    );
    error(&requires(json!(["test"])), "the quest requires itself");
    error(
        &requires(json!(["other", "other"])),
        "requires the quest \"other\" twice",
    );

    // test requires other requires third requires test.
    let mut names = names();
    let mut third = names.stories["other"].clone();
    third.id = story::StoryId(9);
    third.requires = vec!["test".into()];
    names.stories.insert("third".into(), third);
    names.stories.get_mut("other").unwrap().requires = vec!["third".into()];
    let problems = check(&read(&requires(json!(["other"]))), &names);
    assert_eq!(problems.len(), 1, "{problems:?}");
    let expected =
        "in the end it requires itself: test requires other requires third requires test";
    assert!(problems[0].reason.contains(expected), "{problems:?}");
    // A circle of others is not the mistake of this one, and does no harm.
    names.stories.get_mut("third").unwrap().requires = vec!["other".into()];
    assert_eq!(check(&read(&requires(json!(["other"]))), &names), []);
}
