//! Slots and boxes as an editor changes them.

mod common;

use common::*;
use serde_json::json;
use story::file::{Kind, StoryFile};
use story::{Held, NodeId, Ready, SlotAt, SlotType, StoryEdit, Titles, Unfit, VarId, Words};

fn story() -> StoryFile {
    read(&quest(json!([
        node(1, "talk", json!({ "who": "baker", "next": 2, "when": 21 })),
        node(
            2,
            "exchange",
            json!({ "take": [ { "item": "pelt", "count": 2 } ], "give_gold": from(10), "ok": 3 })
        ),
        node(
            3,
            "stage",
            json!({ "text": "Bring {box:13}.", "objectives": [
                { "kind": "collect", "target": "pelt", "count": 2 },
                { "kind": "kill", "target": from(12), "count": from(13) } ] })
        ),
        node(10, "math", json!({ "a": from(11), "op": "+", "b": 2 })),
        node(11, "var", json!({ "var": 1 })),
        node(12, "monster", json!({ "monster": "wolf" })),
        node(13, "number", json!({ "value": 4 })),
        gate(20, "and", &[21]),
        node(21, "compare", json!({ "a": from(10), "op": ">", "b": 2 })),
    ])))
}

const fn id(node: u16) -> NodeId {
    NodeId(node)
}

fn holds(story: &StoryFile, node: u16, at: SlotAt) -> Held {
    story.node(id(node)).unwrap().kind.slot(at).unwrap().holds
}

fn apply(story: &StoryFile, edit: StoryEdit) -> StoryFile {
    let mut story = story.clone();
    edit.apply(&mut story);
    story
}

#[test]
fn which_lines_are_possible() {
    let story = story();
    let can = |to, at, from| story.can_plug(id(to), at, id(from));
    assert_eq!(can(2, SlotAt::GiveGold, 11), Ok(()));
    let type_of = |takes, gives| Err(Unfit::Type { takes, gives });
    assert_eq!(
        can(2, SlotAt::GiveGold, 12),
        type_of(SlotType::Number, SlotType::Monster)
    );
    assert_eq!(
        can(1, SlotAt::When, 10),
        type_of(SlotType::YesNo, SlotType::Number)
    );
    assert_eq!(can(2, SlotAt::GiveGold, 3), Err(Unfit::GivesNothing));
    assert_eq!(can(2, SlotAt::GiveGold, 99), Err(Unfit::Missing));
    assert_eq!(can(2, SlotAt::Percent, 11), Err(Unfit::Missing));
    assert_eq!(can(3, SlotAt::Count(0), 13), Ok(()));
    assert_eq!(can(3, SlotAt::Count(0), 11), Err(Unfit::NotConstant));
    assert_eq!(can(10, SlotAt::B, 10), Err(Unfit::Circle));
    // The new one at the end of the list.
    assert_eq!(can(20, SlotAt::Input(1), 21), Ok(()));
    let said = can(2, SlotAt::GiveGold, 12).unwrap_err().to_string();
    assert_eq!(
        said,
        "This slot takes a number, and that box gives a monster."
    );

    assert_eq!(story.boxes_for(id(3), SlotAt::Target(1)), [id(12)]);
    assert_eq!(story.boxes_for(id(10), SlotAt::B), [id(11), id(13)]);
    assert_eq!(story.boxes_for(id(3), SlotAt::Count(0)), [id(13)]);
    let slots = story.slots_for(id(11));
    assert!(slots.contains(&(id(2), SlotAt::TakeCount(0))));
    assert!(slots.contains(&(id(21), SlotAt::B)));
    assert!(!slots.iter().any(|(_, at)| matches!(at, SlotAt::Count(_))));
    assert_eq!(
        story.fed_from(id(10)),
        [(id(2), SlotAt::GiveGold), (id(21), SlotAt::A)]
    );
}

#[test]
fn no_row_becomes_too_long() {
    let last = story::MAX_DEPTH as u16;
    let sum = |id: u16, a| node(id, "math", json!({ "a": a, "op": "+", "b": 1 }));
    let mut nodes: Vec<_> = (1..last).map(|id| sum(id, from(id + 1))).collect();
    nodes.push(sum(last, json!(1)));
    nodes.push(sum(100, json!(1)));
    nodes.push(sum(101, from(100)));
    let story = read(&quest(json!(nodes)));
    let deep = Err(Unfit::TooDeep);
    assert_eq!(story.can_plug(id(last), SlotAt::A, id(100)), deep);
    assert_eq!(story.can_plug(id(last - 1), SlotAt::B, id(100)), Ok(()));
    assert_eq!(story.can_plug(id(last - 1), SlotAt::B, id(101)), deep);
}

#[test]
fn a_written_value_becomes_a_box() {
    let story = story();
    let first = (id(2), SlotAt::TakeItem(0));
    let same = story.same_written(first.0, first.1);
    assert_eq!(same, [first, (id(3), SlotAt::Target(0))]);
    // Written once: it finds itself. A box is nothing written.
    let twos = story.same_written(id(10), SlotAt::B);
    assert_eq!(twos.len(), 4, "{twos:?}");
    assert_eq!(story.same_written(id(10), SlotAt::A), []);

    let edit = story.turn_into_box(&same, [5, 6]).unwrap();
    assert_eq!(edit.result(), Some(id(1001)));
    let after = apply(&story, edit);
    assert_eq!(after.last_node, id(1001));
    let made = after.node(id(1001)).unwrap();
    assert_eq!(made.at, [5, 6]);
    assert!(matches!(&made.kind, Kind::Item { item } if item == "pelt"));
    for (node, at) in &same {
        assert_eq!(holds(&after, node.0, *at), Held::Box(id(1001)));
    }

    // And back again.
    let back = apply(&after, after.write_into_slots(id(1001), None).unwrap());
    assert_eq!(back.nodes, story.nodes);
    // The number is not given to another box.
    assert_eq!(back.last_node, id(1001));

    let turn = |slots: &[(NodeId, SlotAt)]| story.turn_into_box(slots, [0, 0]).unwrap_err();
    assert_eq!(turn(&[]), Unfit::NothingWritten);
    assert_eq!(turn(&[(id(10), SlotAt::A)]), Unfit::NothingWritten);
    assert_eq!(turn(&[(id(1), SlotAt::When)]), Unfit::NothingWritten);
    assert_eq!(turn(&[first, (id(10), SlotAt::B)]), Unfit::Different);
}

#[test]
fn a_box_is_written_into_its_slots() {
    let story = story();
    let after = apply(&story, story.write_into_slots(id(13), None).unwrap());
    assert!(after.node(id(13)).is_none());
    assert_eq!(holds(&after, 3, SlotAt::Count(1)), Held::Number(4));
    let Kind::Stage { text, .. } = &after.node(id(3)).unwrap().kind else {
        panic!();
    };
    assert_eq!(text, "Bring 4.");

    // Into this slot only: the text still shows the box.
    let only = Some((id(3), SlotAt::Count(1)));
    let after = apply(&story, story.write_into_slots(id(13), only).unwrap());
    assert!(after.node(id(13)).is_some());
    assert_eq!(holds(&after, 3, SlotAt::Count(1)), Held::Number(4));
    // Nothing else used this one.
    let only = Some((id(3), SlotAt::Target(1)));
    let after = apply(&story, story.write_into_slots(id(12), only).unwrap());
    assert!(after.node(id(12)).is_none());

    let write = |node, only| story.write_into_slots(id(node), only).unwrap_err();
    assert_eq!(write(12, Some((id(2), SlotAt::GiveGold))), Unfit::NotFed);
    assert_eq!(write(11, None), Unfit::WorkedOut);
    assert_eq!(write(3, None), Unfit::GivesNothing);
    assert_eq!(write(99, None), Unfit::Missing);
}

/// The summary of the quest can show a box, too.
#[test]
fn a_box_in_the_summary() {
    let mut story = story();
    story.quest.as_mut().unwrap().summary = "Bring {box:13} of them.".into();
    let after = apply(&story, story.write_into_slots(id(13), None).unwrap());
    assert_eq!(after.quest.unwrap().summary, "Bring 4 of them.");
    let only = Some((id(3), SlotAt::Count(1)));
    for node in &mut story.nodes {
        if let Kind::Stage { text, .. } = &mut node.kind {
            *text = "Go.".into();
        }
    }
    let after = apply(&story, story.write_into_slots(id(13), only).unwrap());
    assert!(after.node(id(13)).is_some());
}

#[test]
fn boxes_that_are_often_needed() {
    let hours = |from, to| Ready::BetweenHours { from, to };
    for (ready, says, boxes) in [
        (
            Ready::CarriesAtLeast {
                item: "pelt".into(),
                count: 2,
            },
            "carries at least 2 pelt",
            2,
        ),
        (
            Ready::VarAtLeast {
                var: VarId(1),
                least: 3,
            },
            "\"one\" is at least 3",
            2,
        ),
        (Ready::LevelAtLeast(5), "the level is at least 5", 2),
        (
            hours(9, 17),
            "it is 9:00 or later and it is before 17:00",
            4,
        ),
        (hours(21, 5), "it is 21:00 or later or it is before 5:00", 4),
    ] {
        let story = story();
        let edit = story.add_ready(&ready, [100, 200]).unwrap();
        let result = edit.result().unwrap();
        let after = apply(&story, edit);
        assert_eq!(after.nodes.len(), story.nodes.len() + boxes);
        assert_eq!(after.node(result).unwrap().at, [100, 200]);
        assert_eq!(after.can_plug(id(1), SlotAt::When, result), Ok(()));
        let titles = Titles::default();
        assert_eq!(Words::new(&after, &titles).value(result), says);
    }
}
