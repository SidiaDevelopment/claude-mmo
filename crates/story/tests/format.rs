mod common;

use common::{quest, read};
use serde_json::{json, Value};
use story::file::{parse, Check, Kind};

/// One node of every kind, with every term, every field written out.
fn everything() -> Value {
    quest(json!([
        { "id": 1, "kind": "talk", "at": [0, 0], "who": "baker", "topic": "Hello", "during": "before", "when": 15, "next": 4 },
        { "id": 2, "kind": "on_kill", "at": [0, 1], "monster": "wolf", "during": { "stage": 11 }, "when": null, "next": 7 },
        { "id": 3, "kind": "on_pickup", "at": [0, -2], "item": "pelt", "during": { "stage": 11, "ready": true }, "when": null, "next": null },
        { "id": 4, "kind": "say", "at": [1, 0], "speaker": "player", "text": "Größe „{player}“\n\"{var:1}\"", "next": 5 },
        { "id": 5, "kind": "choice", "at": [2, 0], "options": [
            { "text": "Yes", "when": 16, "to": 6 }, { "text": "No", "when": null, "to": null } ] },
        { "id": 6, "kind": "branch", "at": [3, 0], "when": 17, "yes": 8, "no": null },
        { "id": 7, "kind": "set", "at": [1, 1], "var": 2, "op": "+", "value": -5, "next": null },
        { "id": 8, "kind": "random", "at": [4, 0], "outs": [ { "weight": 2, "to": 9 }, { "weight": 1, "to": 13 } ] },
        { "id": 9, "kind": "start", "at": [5, 0], "next": 11 },
        { "id": 10, "kind": "exchange", "at": [7, 0], "take": [ { "item": "pelt", "count": 2 } ], "take_gold": 1,
          "give": [ { "item": "flour", "count": 1 } ], "give_gold": 2, "give_xp": 3, "ok": 12, "failed": 14 },
        { "id": 11, "kind": "stage", "at": [6, 0], "text": "Do it.", "objectives": [
            { "kind": "kill", "target": "wolf", "count": 3 }, { "kind": "collect", "target": "pelt", "count": 2 },
            { "kind": "talk", "target": "guard", "count": 1 }, { "kind": "reach", "target": "gate", "count": 1 } ], "done": 10 },
        { "id": 12, "kind": "finish", "at": [8, 0], "outcome": "done" },
        { "id": 13, "kind": "shop", "at": [5, 1] },
        { "id": 14, "kind": "notify", "at": [8, 1], "text": "No.", "next": null },
        { "id": 15, "kind": "and", "at": [0, 5], "inputs": [18, 19, 20, 21, 22, 23, 24, 25] },
        { "id": 16, "kind": "or", "at": [0, 5], "inputs": [26, 27, 28, 29, 30, 31, 32] },
        { "id": 17, "kind": "not", "at": [0, 5], "input": 18 },
        { "id": 18, "kind": "check", "at": [0, 6], "what": "hour", "op": ">=", "value": 6 },
        { "id": 19, "kind": "check", "at": [0, 6], "what": "weather", "op": "!=", "value": "heavy_rain" },
        { "id": 20, "kind": "check", "at": [0, 6], "what": "level", "op": "<", "value": { "var": 2 } },
        { "id": 21, "kind": "check", "at": [0, 6], "what": "gold", "op": ">", "value": 10 },
        { "id": 22, "kind": "check", "at": [0, 6], "what": "item", "item": "pelt", "op": "<=", "value": 3 },
        { "id": 23, "kind": "check", "at": [0, 6], "what": "var", "var": 1, "op": "=", "value": -2 },
        { "id": 24, "kind": "check", "at": [0, 6], "what": "quest", "op": "=", "value": "none" },
        { "id": 25, "kind": "check", "at": [0, 6], "what": "quest", "story": "other", "op": "!=", "value": "failed" },
        { "id": 26, "kind": "check", "at": [0, 6], "what": "stage", "op": "=", "value": 11 },
        { "id": 27, "kind": "check", "at": [0, 6], "what": "stage", "story": "other", "op": "!=", "value": 4 },
        { "id": 28, "kind": "check", "at": [0, 6], "what": "stage_ready", "op": "=", "value": true },
        { "id": 29, "kind": "check", "at": [0, 6], "what": "stage_ready", "story": "other", "op": "=", "value": false },
        { "id": 30, "kind": "check", "at": [0, 6], "what": "objective", "objective": 4, "op": "<", "value": 3 },
        { "id": 31, "kind": "check", "at": [0, 6], "what": "objective", "story": "other", "objective": 1, "op": "=", "value": 2 },
        { "id": 32, "kind": "check", "at": [0, 6], "what": "chance", "value": 30 }
    ]))
}

#[test]
fn a_story_with_everything_survives() {
    let mut written = everything();
    written["quest"] = json!({ "summary": "A test.", "repeatable": true, "line": "Tests",
        "order": 2, "requires": ["other"], "level": 4 });
    let story = read(&written);
    let kinds: std::collections::HashSet<_> = story.nodes.iter().map(|n| n.kind.name()).collect();
    assert_eq!(kinds.len(), Kind::NAMES.len());
    let checks = story.nodes.iter().filter_map(|n| match &n.kind {
        Kind::Check { test } => Some(test.name()),
        _ => None,
    });
    let checks: std::collections::HashSet<_> = checks.collect();
    assert_eq!(checks.len(), Check::NAMES.len());
    let problems = parse("test", &written.to_string()).check(&common::names());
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
            { "id": 3, "at": [0, 0], "value": { "var": 1 }, "op": "<", "kind": "check", "item": "pelt", "what": "item" },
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
      "kind": "check",
      "at": [
        0,
        0
      ],
      "what": "item",
      "item": "pelt",
      "op": "<",
      "value": {
        "var": 1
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
    nodes[19].as_object_mut().unwrap().remove("what");
    nodes[20]["value"] = json!("ten");
    nodes[21].as_object_mut().unwrap().remove("item");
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
        "node 18: a `check` has no field `item`",
        "node 19: a `check` cannot ask for `wether`; it can for hour, weather",
        "node 20: a `check` has no `what`",
        "node 21: `value` must be a whole number or { \"var\": id }",
        "node 22: missing field `item`",
    ] {
        assert!(
            said.iter().any(|s| s.contains(expected)),
            "{expected}: {said:#?}"
        );
    }
    assert_eq!(said.len(), 17, "{said:#?}");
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
