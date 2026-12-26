//! Groups and notes: they are kept, checked, and mean nothing to a run.

mod common;

use common::{names, node, quest, read};
use serde_json::{json, Value};
use story::file::parse;
use story::{check, compile, Canvas, NodeId, StoryEdit};

fn with(canvas: Value) -> Value {
    let mut story = quest(json!([
        node(1, "talk", json!({ "who": "baker", "next": 2 })),
        node(2, "start", json!({ "next": 3 })),
        node(3, "finish", json!({ "outcome": "done" })),
    ]));
    story["canvas"] = canvas;
    story
}

fn group(id: u16, nodes: &[u16]) -> Value {
    json!({ "id": id, "name": "A group", "nodes": nodes })
}

fn note(id: u16) -> Value {
    json!({ "id": id, "at": [1, 2], "size": [200, 100], "text": "Look." })
}

#[test]
fn a_canvas_is_kept_and_does_nothing() {
    let written =
        with(json!({ "groups": [group(2, &[2, 3]), group(5, &[1])], "notes": [note(1)] }));
    let story = read(&written);
    assert_eq!(check(&story, &names()), []);
    let text = story.to_json();
    let again = parse("test", &text);
    assert_eq!(again.story.as_ref(), Some(&story));
    assert_eq!(again.story.unwrap().to_json(), text);
    // Without one, the file does not speak of it.
    let mut plain = story.clone();
    plain.canvas = Canvas::default();
    assert!(!plain.to_json().contains("canvas"));
    let runs = [&story, &plain].map(|file| format!("{:?}", compile(file, &names()).unwrap().0));
    assert_eq!(runs[0], runs[1]);
}

#[test]
fn a_deleted_box_leaves_its_group() {
    let mut story = read(&with(json!({ "groups": [group(1, &[2, 3])] })));
    let edit = StoryEdit {
        removed: vec![NodeId(3)],
        ..StoryEdit::default()
    };
    edit.apply(&mut story);
    assert_eq!(story.canvas.groups[0].nodes, [NodeId(2)]);
}

/// They cannot hurt anybody who plays, so the story still loads.
#[test]
fn mistakes_are_warnings() {
    for (canvas, expected) in [
        (
            json!({ "groups": [group(1, &[2]), group(2, &[2])] }),
            "is in the groups 1 and 2",
        ),
        (
            json!({ "groups": [group(1, &[9])] }),
            "has the box 9, which does not exist",
        ),
        (
            json!({ "groups": [group(1, &[2]), group(1, &[3])] }),
            "two groups have the id 1",
        ),
        (
            json!({ "notes": [note(1), note(1)] }),
            "two notes have the id 1",
        ),
    ] {
        let story = read(&with(canvas));
        let said = check(&story, &names());
        assert_eq!(said.len(), 1, "{said:?}");
        assert!(
            said[0].to_string().contains(expected),
            "{expected}: {said:?}"
        );
        assert!(!said[0].is_error() && compile(&story, &names()).is_ok());
    }
}
