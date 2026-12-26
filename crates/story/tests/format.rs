#![recursion_limit = "256"]

mod common;

use common::{quest, read};
use serde_json::{json, Value};
use story::file::{parse, Kind, Question};
use story::Held;

/// One node of every kind, with every question, every field written out.
fn everything() -> Value {
    quest(json!([
        { "id": 1, "kind": "talk", "at": [0, 0], "who": "baker", "topic": "Hello", "during": "before", "when": 15, "next": 4 },
        { "id": 2, "kind": "on_kill", "at": [0, 1], "monster": "wolf", "during": { "stage": 11 }, "when": null, "next": 7 },
        { "id": 3, "kind": "on_pickup", "at": [0, -2], "item": "pelt", "during": { "stage": 11, "ready": true }, "when": null, "next": null },
        { "id": 4, "kind": "say", "at": [1, 0], "speaker": "player", "text": "Größe „{player}“\n\"{var:1}\"", "next": 5 },
        { "id": 5, "kind": "choice", "at": [2, 0], "options": [
            { "text": "Yes", "when": 16, "to": 6, "once": true }, { "text": "No", "when": null, "to": null, "once": false } ] },
        { "id": 6, "kind": "branch", "at": [3, 0], "when": 17, "yes": 8, "no": null },
        { "id": 7, "kind": "set", "at": [1, 1], "var": 2, "op": "+", "value": -5, "next": null },
        { "id": 8, "kind": "random", "at": [4, 0], "outs": [ { "weight": 2, "to": 9 }, { "weight": 1, "to": 13 } ] },
        { "id": 9, "kind": "start", "at": [5, 0], "next": 11 },
        { "id": 10, "kind": "exchange", "at": [7, 0], "take": [ { "item": "pelt", "count": 2 } ], "take_gold": 1,
          "give": [ { "item": "flour", "count": 1 } ], "give_gold": 2, "give_xp": 3, "ok": 12, "failed": 14 },
        { "id": 11, "kind": "stage", "at": [6, 0], "text": "Do it.", "objectives": [
            { "kind": "kill", "target": { "from": 42 }, "count": { "from": 44 } }, { "kind": "collect", "target": "pelt", "count": 2 },
            { "kind": "talk", "target": "guard", "count": 1 }, { "kind": "reach", "target": "gate", "count": 1 },
            { "kind": "reach", "target": "camp", "count": 1 }, { "kind": "use", "target": "trap", "count": 2 },
            { "kind": "escort", "target": "guard", "to": "camp", "count": 1 } ], "done": 10,
          "time_limit": { "from": 44 }, "timeout": 7, "lost": 14, "busy": "Not now." },
        { "id": 12, "kind": "finish", "at": [8, 0], "outcome": "done" },
        { "id": 13, "kind": "shop", "at": [5, 1] },
        { "id": 14, "kind": "notify", "at": [8, 1], "text": "No.", "next": null },
        { "id": 15, "kind": "and", "at": [0, 5], "inputs": [18, 19, 20, 21, 22, 23, 24, 25] },
        { "id": 16, "kind": "or", "at": [0, 5], "inputs": [26, 27, 28, 29, 30, 32] },
        { "id": 17, "kind": "not", "at": [0, 5], "input": 18 },
        { "id": 18, "kind": "compare", "at": [0, 6], "a": { "from": 33 }, "op": ">=", "b": 6 },
        { "id": 19, "kind": "is", "at": [0, 6], "what": "weather", "value": "heavy_rain" },
        { "id": 20, "kind": "compare", "at": [0, 6], "a": { "from": 34 }, "op": "<", "b": { "from": 38 } },
        { "id": 21, "kind": "compare", "at": [0, 6], "a": { "from": 35 }, "op": ">", "b": 10 },
        { "id": 22, "kind": "compare", "at": [0, 6], "a": { "from": 36 }, "op": "<=", "b": 3 },
        { "id": 23, "kind": "compare", "at": [0, 6], "a": -2, "op": "!=", "b": { "from": 38 } },
        { "id": 24, "kind": "is", "at": [0, 6], "what": "quest", "value": "none" },
        { "id": 25, "kind": "is", "at": [0, 6], "what": "quest", "story": "other", "value": "failed" },
        { "id": 26, "kind": "is", "at": [0, 6], "what": "stage", "value": 11 },
        { "id": 27, "kind": "is", "at": [0, 6], "what": "stage", "story": "other", "value": 4 },
        { "id": 28, "kind": "is", "at": [0, 6], "what": "stage_ready", "value": true },
        { "id": 29, "kind": "is", "at": [0, 6], "what": "stage_ready", "story": "other", "value": false },
        { "id": 30, "kind": "compare", "at": [0, 6], "a": { "from": 37 }, "op": "=", "b": 3 },
        { "id": 32, "kind": "chance", "at": [0, 6], "percent": { "from": 39 } },
        { "id": 33, "kind": "hour", "at": [0, 7] },
        { "id": 34, "kind": "level", "at": [0, 7] },
        { "id": 35, "kind": "gold", "at": [0, 7] },
        { "id": 36, "kind": "carried", "at": [0, 7], "item": { "from": 41 } },
        { "id": 37, "kind": "objective", "at": [0, 7], "n": 4 },
        { "id": 38, "kind": "var", "at": [0, 7], "var": 2 },
        { "id": 39, "kind": "math", "at": [0, 7], "a": { "from": 40 }, "op": "*", "b": 10 },
        { "id": 40, "kind": "roll", "at": [0, 7], "from": 1, "to": { "from": 44 } },
        { "id": 41, "kind": "item", "at": [0, 7], "item": "pelt" },
        { "id": 42, "kind": "monster", "at": [0, 7], "monster": "wolf" },
        { "id": 43, "kind": "person", "at": [0, 7], "person": "guard" },
        { "id": 44, "kind": "number", "at": [0, 7], "value": 3 },
        { "id": 45, "kind": "talk", "at": [0, 0], "who": { "from": 43 }, "topic": "", "during": "done", "when": null, "next": 46 },
        { "id": 46, "kind": "say", "at": [0, 0], "speaker": { "from": 43 }, "text": "{box:39}", "next": 47 },
        { "id": 47, "kind": "exchange", "at": [0, 0], "take": [ { "item": { "from": 41 }, "count": { "from": 40 } } ],
          "take_gold": { "from": 39 }, "give": [], "give_gold": { "from": 44 }, "give_xp": { "from": 44 }, "ok": 48, "failed": null },
        { "id": 48, "kind": "set", "at": [0, 0], "var": 1, "op": "=", "value": { "from": 40 }, "next": null },
        { "id": 49, "kind": "on_kill", "at": [0, 1], "monster": { "from": 42 }, "during": "always", "when": null, "next": 51 },
        { "id": 50, "kind": "on_enter", "at": [0, 1], "area": "camp", "during": "active", "when": 18, "next": 52 },
        { "id": 51, "kind": "wait", "at": [0, 1], "seconds": { "from": 44 }, "next": null },
        { "id": 52, "kind": "change_regard", "at": [0, 1], "who": { "from": 43 }, "by": -5, "next": 7 },
        { "id": 54, "kind": "on_use", "at": [0, 1], "object": "trap", "during": "active", "when": 55, "next": 7 },
        { "id": 55, "kind": "compare", "at": [0, 1], "a": { "from": 56 }, "op": ">=", "b": 10 },
        { "id": 56, "kind": "regard", "at": [0, 1], "who": { "from": 43 } }
    ]))
}

/// What has to do with pieces: no story can have all of that without a mistake.
fn of_pieces() -> Vec<Value> {
    let boxes = json!([
        { "id": 53, "kind": "piece", "at": [0, 1], "piece": common::piece_id("pay"), "name": "Pay", "slots": [
            { "input": 1, "takes": "item", "value": { "from": 41 } }, { "input": 2, "takes": "number", "value": 40 },
            { "input": 3, "takes": "yes_no", "value": null }, { "input": 4, "takes": "variable", "value": 2 } ],
          "exits": [ { "exit": "paid", "to": 7 }, { "exit": "full", "to": null } ] },
        { "id": 57, "kind": "piece_in", "at": [0, 1], "next": 58 },
        { "id": 58, "kind": "piece_out", "at": [0, 1], "name": "paid" },
        { "id": 59, "kind": "piece_input", "at": [0, 1], "input": 1, "gives": "place" }
    ]);
    boxes.as_array().unwrap().clone()
}

#[test]
fn a_story_with_everything_survives() {
    let with_all_but_pieces = everything();
    let mut written = with_all_but_pieces.clone();
    written["quest"] = json!({ "summary": "A test.", "repeatable": true, "line": "Tests",
        "order": 2, "requires": ["other"], "level": 4, "share": true });
    written["canvas"] = json!({
        "groups": [ { "id": 1, "name": "The offer", "colour": "#d08040", "nodes": [1, 4, 5], "folded": true } ],
        "notes": [ { "id": 1, "at": [0, -200], "size": [200, 80], "text": "Ask twice.", "colour": "" } ] });
    let nodes = written["nodes"].as_array_mut().unwrap();
    nodes.extend(of_pieces());
    let story = read(&written);
    let kinds: std::collections::HashSet<_> = story.nodes.iter().map(|n| n.kind.name()).collect();
    assert_eq!(kinds.len(), Kind::NAMES.len());
    let questions = story.nodes.iter().filter_map(|n| match &n.kind {
        Kind::Is { question } => Some(question.name()),
        _ => None,
    });
    let questions: std::collections::HashSet<_> = questions.collect();
    assert_eq!(questions.len(), Question::NAMES.len());
    let problems = parse("test", &with_all_but_pieces.to_string()).check(&common::names());
    // Only that the baker has no shop.
    assert_eq!(problems.len(), 1, "{problems:?}");

    let text = story.to_json();
    assert_eq!(serde_json::from_str::<Value>(&text).unwrap(), written);
    assert_eq!(parse("test", &text).story.unwrap(), story);
    assert_eq!(parse("test", &text).story.unwrap().to_json(), text);
}

/// Exactly this, so that a new version of a library cannot change every file.
#[test]
fn the_text_is_always_the_same() {
    let story = json!({
        "nodes": [
            { "next": 2, "who": "baker", "at": [0, -5], "kind": "talk", "id": 1 },
            { "text": "Hé.", "kind": "say", "at": [240, 0], "id": 2 },
            { "id": 3, "at": [0, 0], "b": { "from": 1 }, "op": "<", "kind": "compare", "a": 7 },
        ],
        "last_node": 3, "last_var": 0, "name": "Test", "key": "test", "id": 3,
    });
    let expected = r#"{
  "id": 3,
  "key": "test",
  "name": "Test",
  "vars": [],
  "last_var": 0,
  "last_node": 3,
  "nodes": [
    {
      "id": 1,
      "kind": "talk",
      "at": [
        0,
        -5
      ],
      "who": "baker",
      "topic": "",
      "during": "always",
      "when": null,
      "next": 2
    },
    {
      "id": 2,
      "kind": "say",
      "at": [
        240,
        0
      ],
      "speaker": "",
      "text": "Hé.",
      "next": null
    },
    {
      "id": 3,
      "kind": "compare",
      "at": [
        0,
        0
      ],
      "a": 7,
      "op": "<",
      "b": {
        "from": 1
      }
    }
  ]
}
"#;
    assert_eq!(read(&story).to_json(), expected);
}

#[test]
fn everything_unreadable_is_reported_at_once() {
    let mut story = everything();
    story["nmae"] = json!("Test");
    story["last_node"] = json!(70000);
    let nodes = &mut story["nodes"];
    nodes[0]["who_"] = json!("baker");
    nodes[0]["foo"] = json!(1);
    nodes[1]["kind"] = json!("on_death");
    nodes[2]["at"] = json!([1]);
    nodes[3]["text"] = json!(5);
    nodes[4]["options"][0]["go"] = json!(5);
    nodes[5]["id"] = json!("six");
    nodes[6]["op"] = json!("*");
    nodes[8].as_object_mut().unwrap().remove("kind");
    nodes[0]["during"] = json!("sometimes");
    nodes[17]["item"] = json!("pelt");
    nodes[18]["what"] = json!("wether");
    nodes[23].as_object_mut().unwrap().remove("what");
    nodes[20]["b"] = json!("ten");
    nodes[21]["a"] = json!({ "var": 1 });
    nodes[34]["item"] = json!(5);
    nodes[37].as_object_mut().unwrap().remove("a");
    let parsed = parse("test", &story.to_string());
    assert!(parsed.story.is_none());
    let said: Vec<String> = parsed.problems.iter().map(ToString::to_string).collect();
    for expected in [
        "test: unknown field `nmae`",
        "test: `last_node`: ",
        "node 1: a `talk` has no field `who_`",
        "node 1: a `talk` has no field `foo`",
        "node 2: unknown kind `on_death`",
        "node 3: `at`: ",
        "node 4: invalid type",
        "node 5: unknown field `go`",
        "test: the 6. entry of `nodes`: `id`: ",
        "node 7: unknown variant `*`",
        "node 9: has no `kind`",
        "node 1: `during` must be \"always\", \"before\"",
        "node 18: a `compare` has no field `item`",
        "node 19: an `is` cannot ask for `wether`; it can for quest",
        "node 24: an `is` has no `what`",
        "node 21: \"ten\" must be a whole number or { \"from\": id }",
        "node 22: ",
        "node 36: 5 must be a text or { \"from\": id }",
        "node 39: missing field `a`",
    ] {
        assert!(
            said.iter().any(|s| s.contains(expected)),
            "{expected}: {said:#?}"
        );
    }
    assert_eq!(said.len(), 19, "{said:#?}");
}

/// A node that cannot be read is no reason to complain about those that lead
/// to it, but the others are still checked.
#[test]
fn an_unreadable_node_does_not_hide_other_problems() {
    let mut story = everything();
    story["nodes"][10]["foo"] = json!(1);
    story["nodes"][1]["monster"] = json!("wofl");
    let parsed = parse("test", &story.to_string());
    let said: Vec<String> = parsed
        .check(&common::names())
        .iter()
        .map(ToString::to_string)
        .collect();
    assert_eq!(
        said[..2],
        [
            "test: node 2: there is no monster \"wofl\"",
            "test: node 11: a `stage` has no field `foo`",
        ],
        "{said:#?}"
    );
    // The baker has no shop; nothing else is wrong.
    assert_eq!(said.len(), 3, "{said:#?}");
}

#[test]
fn what_is_no_story_is_refused() {
    for text in ["", "[]", "{", "{}", "null", "{\"nodes\": [1]}"] {
        let parsed = parse("test", text);
        assert!(
            parsed.story.is_none() && !parsed.problems.is_empty(),
            "{text}"
        );
    }
}

/// What an editor relies on: a slot takes back what it holds, and the lists
/// of kinds are right.
#[test]
fn every_slot_can_be_read_and_written() {
    let mut story = everything();
    let nodes = story["nodes"].as_array_mut().unwrap();
    nodes.extend(of_pieces());
    let story = read(&story);
    let mut plugged = 0;
    for node in &story.nodes {
        let slots = node.kind.slots();
        for slot in &slots {
            let mut kind = node.kind.clone();
            assert!(kind.put(slot.at, slot.holds.clone()), "{node:?} {slot:?}");
            assert_eq!(kind, node.kind);
            assert_eq!(node.kind.slot(slot.at).as_ref(), Some(slot));
            if let Held::Box(id) = slot.holds {
                plugged += 1;
                assert!(node.kind.plugged().contains(&id), "{node:?}");
                assert_eq!(story.can_plug(node.id, slot.at, id), Ok(()), "{node:?}");
            }
        }
        let name = node.kind.name();
        if name == "piece_input" {
            // What it gives depends on the input.
            assert!(node.kind.is_constant() && node.kind.is_value());
            continue;
        }
        let listed = Kind::VALUES.iter().find(|(kind, _)| *kind == name);
        assert_eq!(listed.map(|(_, gives)| *gives), node.kind.gives(), "{name}");
        assert_eq!(
            Kind::CONSTANTS.contains(&name),
            node.kind.is_constant(),
            "{name}"
        );
    }
    assert_eq!(plugged, 48);
}
