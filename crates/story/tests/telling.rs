//! Stories in words, their outline, and the storylines.

mod common;

use std::path::Path;

use common::{ask, gate, quest, read};
use gamedata::{GameData, StoryFiles};
use serde_json::{json, Value};
use story::file::{During, Kind, StoryFile};
use story::{
    outline, overview, put_in_line, remove_requirement, rename_line, require, Does, Edit, NodeId,
    Outcome, Refused, Titles, Words,
};

fn files() -> StoryFiles {
    let folder = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../data");
    GameData::load_with_story_files(folder).unwrap().1
}

fn all(files: &StoryFiles) -> Vec<&StoryFile> {
    let stories = files.files.iter().filter_map(|file| file.story.as_ref());
    stories.collect()
}

fn one<'a>(files: &'a StoryFiles, key: &str) -> &'a StoryFile {
    all(files).into_iter().find(|s| s.key == key).unwrap()
}

/// A story of these logic boxes only, and what node 1 says.
fn said(boxes: Vec<Value>) -> String {
    let story = read(&quest(json!(boxes)));
    let titles = files().titles;
    Words::new(&story, &titles).condition(Some(NodeId(1)))
}

#[test]
fn every_check_in_words() {
    for (what, expected) in [
        (json!({ "what": "hour", "op": "<=", "value": 8 }), "it is before 9:00"),
        (json!({ "what": "hour", "op": "<", "value": 8 }), "it is before 8:00"),
        (json!({ "what": "hour", "op": ">=", "value": 21 }), "it is 21:00 or later"),
        (json!({ "what": "hour", "op": ">", "value": 21 }), "it is 22:00 or later"),
        (json!({ "what": "hour", "op": "=", "value": 5 }), "it is between 5:00 and 5:59"),
        (json!({ "what": "hour", "op": "<", "value": { "var": 1 } }), "the hour is less than \"one\""),
        (json!({ "what": "weather", "op": "!=", "value": "storm" }), "the weather is not a storm"),
        (json!({ "what": "level", "op": ">", "value": 5 }), "the level is more than 5"),
        (json!({ "what": "gold", "op": "<", "value": 12 }), "has less than 12 gold"),
        (json!({ "what": "item", "item": "flour_sack", "op": ">=", "value": 2 }), "carries at least 2 Sack of Flour"),
        (json!({ "what": "item", "item": "wolf_pelt", "op": "=", "value": 0 }), "carries no Wolf Pelt"),
        (json!({ "what": "item", "item": "wofl", "op": "!=", "value": 1 }), "does not carry exactly 1 wofl"),
        (json!({ "what": "item", "item": "wolf_pelt", "op": ">=", "value": { "var": 2 } }), "carries at least \"two\" Wolf Pelt"),
        (json!({ "what": "var", "var": 1, "op": ">=", "value": 3 }), "\"one\" is at least 3"),
        (json!({ "what": "var", "var": 9, "op": "=", "value": 3 }), "\"variable 9\" is 3"),
        (json!({ "what": "quest", "op": "!=", "value": "done" }), "this quest is not done"),
        (json!({ "what": "quest", "story": "wolves_at_the_gate", "op": "=", "value": "active" }), "\"Wolves at the gate\" is active"),
        (json!({ "what": "stage", "story": "flour_for_the_baker", "op": "=", "value": 8 }),
            "\"Flour for the baker\" is in the stage \"Bring the two sacks of flour to Osric Cr...\""),
        (json!({ "what": "stage", "op": "!=", "value": 7 }), "this quest is not in the stage number 7"),
        (json!({ "what": "stage_ready", "op": "=", "value": false }), "the stage of this quest is not complete"),
        (json!({ "what": "stage_ready", "op": "!=", "value": false }), "the stage of this quest is complete"),
        (json!({ "what": "objective", "objective": 1, "op": ">=", "value": 3 }), "the count of objective 1 of this quest is at least 3"),
        (json!({ "what": "chance", "value": 30 }), "a chance of 30 out of 100"),
    ] {
        assert_eq!(said(vec![ask(1, what)]), expected);
    }
}

#[test]
fn trees_in_words() {
    let gold = |id, value: i32| ask(id, json!({ "what": "gold", "op": ">", "value": value }));
    let a = "has more than 1 gold";
    let b = "has more than 2 gold";
    let checks = [gold(8, 1), gold(9, 2)];
    let tree = |boxes: &[Value]| said(boxes.iter().chain(&checks).cloned().collect());
    assert_eq!(tree(&[gate(1, "and", &[8, 9])]), format!("{a} and {b}"));
    let mixed = [gate(1, "or", &[2, 9]), gate(2, "and", &[8, 9])];
    assert_eq!(tree(&mixed), format!("({a} and {b}) or {b}"));
    let not = [gate(1, "not", &[2]), gate(2, "or", &[8, 9])];
    assert_eq!(tree(&not), format!("not ({a} or {b})"));
    // One input adds nothing to the sentence.
    assert_eq!(tree(&[gate(1, "and", &[8])]), a);
    assert_eq!(tree(&[gate(1, "and", &[])]), "always");
    assert_eq!(tree(&[gate(1, "or", &[])]), "never");
    assert_eq!(
        tree(&[gate(1, "or", &[8, 99])]),
        format!("{a} or (number 99 is no condition)")
    );

    // Files that no check has let through end too, and soon.
    assert!(tree(&[gate(1, "not", &[1])]).contains("..."));
    let wide: Vec<_> = (1..7).map(|id| gate(id, "and", &[id + 1; 32])).collect();
    assert!(tree(&wide).len() < 10_000);

    let files = files();
    let wolves = Words::new(one(&files, "wolves_at_the_gate"), &files.titles);
    assert_eq!(
        wolves.condition(Some(NodeId(41))),
        "\"killed by night\" is at least 3 and carries at least 1 Wolf Pelt"
    );
    assert_eq!(wolves.condition(None), "always");
    let alone = |id| wolves.logic_box(&wolves.node(NodeId(id)).unwrap().kind);
    assert_eq!(alone(41).unwrap(), "both are so");
    assert_eq!(alone(42).unwrap(), "\"killed by night\" is at least 3");
    assert_eq!(alone(1), None);
    let ready = During::Stage {
        stage: NodeId(12),
        ready: true,
    };
    assert_eq!(
        wolves.during(ready),
        "in the stage \"Go to Berta Pike's post at the gate and...\", when all is done there"
    );
    assert_eq!(wolves.during(During::Before), "before it begins");
    let mut again = wolves.story.clone();
    again.quest.as_mut().unwrap().repeatable = true;
    assert_eq!(
        Words::new(&again, &files.titles).during(During::Before),
        "before it begins, also to do it again"
    );
}

#[test]
fn a_story_told_in_order() {
    let files = files();
    let told = outline(one(&files, "wolves_at_the_gate"), &files.titles);
    let ids = |parts: &[story::Part]| parts.iter().map(|p| p.node.0).collect::<Vec<_>>();
    assert_eq!(ids(&told.before), [1]);
    assert_eq!(
        told.before[0].text,
        "Speak to Berta Pike about \"Is there any work for me?\""
    );
    assert_eq!(told.before[0].when, None);
    let when = told.stages[1].parts[1].when.as_ref().unwrap();
    assert_eq!(
        (when.node, &*when.text),
        (NodeId(37), "it is 21:00 or later or it is before 5:00")
    );
    let does: Vec<_> = told.before[0].deeds.iter().map(|d| d.does).collect();
    assert_eq!(does, [Does::Start, Does::Set, Does::Stage(NodeId(8))]);
    assert_eq!(ids(&told.any_time), [19, 29, 49]);
    assert_eq!(told.offers().map(|p| p.node.0).collect::<Vec<_>>(), [1]);

    let stages: Vec<_> = told
        .stages
        .iter()
        .map(|s| (s.node.0, s.reached, ids(&s.parts)))
        .collect();
    assert_eq!(
        stages,
        [
            (8, true, vec![]),
            (10, true, vec![14, 16]),
            (12, true, vec![21, 32])
        ]
    );
    assert_eq!(told.stages[1].objectives, ["Kill 8 Wolf"]);
    assert_eq!(told.stages[1].next, [NodeId(12)]);
    let texts: Vec<_> = told.stages[2].parts[0]
        .deeds
        .iter()
        .map(|d| &*d.text)
        .collect();
    assert!(
        texts.contains(&"Gives 1 Iron Helm, 120 gold, 200 experience"),
        "{texts:?}"
    );
    let ends: Vec<_> = told
        .endings
        .iter()
        .map(|e| (e.node.0, e.outcome, e.from.clone()))
        .collect();
    assert_eq!(
        ends,
        [
            (25, Outcome::Done, vec![NodeId(21)]),
            (31, Outcome::Failed, vec![NodeId(29)])
        ]
    );

    for story in all(&files) {
        let told = outline(story, &files.titles);
        let lines = told.lines();
        assert!(!lines.iter().any(|line| line.problem), "{lines:#?}");
        // Every entry is told, and what is told can be found.
        let entries = story.nodes.iter().filter(|n| n.kind.is_entry());
        for node in entries {
            assert!(
                lines.iter().any(|line| line.node == Some(node.id)),
                "{}",
                node.id
            );
        }
        assert!(lines
            .iter()
            .filter_map(|l| l.node)
            .all(|id| story.node(id).is_some()));
    }
}

/// While somebody edits, a story is seldom complete.
#[test]
fn what_is_missing_is_said() {
    let story = read(&quest(json!([
        { "id": 1, "kind": "stage", "at": [0, 0], "text": "Go." },
        { "id": 2, "kind": "finish", "at": [0, 0], "outcome": "done" },
        { "id": 3, "kind": "talk", "at": [0, 0], "who": "nobody", "during": { "stage": 9 }, "when": 9, "next": 99 },
    ])));
    let told = outline(&story, &Titles::default());
    assert_eq!(told.any_time[0].text, "Speak to nobody");
    let problems: Vec<_> = told
        .lines()
        .into_iter()
        .filter(|l| l.problem)
        .map(|l| l.text)
        .collect();
    assert_eq!(
        problems,
        [
            "Nobody offers this quest: it can never begin",
            "Nothing leads to this stage",
            "Nothing leads on from this stage",
            "Nothing leads to this ending",
        ]
    );
}

#[test]
fn the_storylines() {
    let files = files();
    let seen = overview(all(&files), &files.titles);
    assert_eq!(seen.lines.len(), 1);
    assert_eq!(seen.lines[0].name, "Trouble at the gate");
    let cards: Vec<_> = seen.lines[0]
        .quests
        .iter()
        .map(|q| (&*q.key, q.order, &*q.givers[0].1))
        .collect();
    assert_eq!(
        cards,
        [
            ("flour_for_the_baker", 1, "Osric Crumb"),
            ("wolves_at_the_gate", 2, "Berta Pike"),
            ("the_scarred_pelt", 3, "Berta Pike"),
            ("the_men_behind_the_wolves", 4, "Captain Aldous"),
        ]
    );
    let wolves = &seen.lines[0].quests[1];
    assert_eq!(wolves.stages[1].text, "Kill 8 Wolf");
    let rewards: Vec<_> = wolves.rewards.iter().map(|r| &*r.text).collect();
    assert_eq!(
        rewards,
        [
            "1 Iron Helm, 120 gold, 200 experience",
            "60 gold, 150 experience"
        ]
    );
    // What the clerk gives on the way is not the reward.
    assert_eq!(seen.lines[0].quests[3].rewards.len(), 2);
    let arrows: Vec<_> = seen.arrows.iter().map(|a| (&*a.from, &*a.to)).collect();
    assert_eq!(
        arrows,
        [
            ("flour_for_the_baker", "wolves_at_the_gate"),
            ("the_scarred_pelt", "the_men_behind_the_wolves"),
            ("wolves_at_the_gate", "the_scarred_pelt"),
        ]
    );
    assert!(seen.single.is_empty());
    let talk: Vec<_> = seen
        .talk
        .iter()
        .map(|t| (&*t.key, t.stories.len()))
        .collect();
    assert_eq!(talk, [("merchant", 1), ("baker", 1)]);
}

/// Four quests: a, b, c in the line "x", d in none; b requires a, c requires b.
fn four() -> Vec<StoryFile> {
    let quests = [
        ("a", "x", 1, None),
        ("b", "x", 2, Some("a")),
        ("c", "x", 2, Some("b")),
        ("d", "", 0, None),
    ];
    let stories = quests
        .iter()
        .zip(1..)
        .map(|((key, line, order, requires), id)| {
            let mut story = quest(json!([]));
            story["id"] = json!(id);
            story["key"] = json!(key);
            story["quest"]["line"] = json!(line);
            story["quest"]["order"] = json!(order);
            story["quest"]["requires"] = json!(requires.iter().collect::<Vec<_>>());
            read(&story)
        });
    stories.collect()
}

fn apply(stories: &mut [StoryFile], edits: Vec<Edit>) -> usize {
    let count = edits.len();
    for edit in edits {
        let story = stories.iter_mut().find(|s| s.key == edit.key).unwrap();
        assert_ne!(story.quest.as_ref(), Some(&edit.quest));
        story.quest = Some(edit.quest);
    }
    count
}

fn order(stories: &[StoryFile], line: &str) -> Vec<(String, u32)> {
    let seen = overview(stories, &Titles::default());
    let line = seen.lines.into_iter().find(|l| l.name == line);
    let quests = line.into_iter().flat_map(|l| l.quests);
    quests.map(|q| (q.key, q.order)).collect()
}

fn numbered(keys: &[&str]) -> Vec<(String, u32)> {
    keys.iter().map(|k| (*k).to_owned()).zip(1..).collect()
}

#[test]
fn quests_are_moved_in_their_lines() {
    let mut stories = four();
    let edits = put_in_line(&stories, "d", "x", 1).unwrap();
    // `a` stays the first.
    assert_eq!(apply(&mut stories, edits), 3);
    assert_eq!(order(&stories, "x"), numbered(&["a", "d", "b", "c"]));
    assert_eq!(put_in_line(&stories, "d", "x", 1), Ok(vec![]));
    let edits = put_in_line(&stories, "a", " x ", 99).unwrap();
    apply(&mut stories, edits);
    assert_eq!(order(&stories, "x"), numbered(&["d", "b", "c", "a"]));
    let edits = put_in_line(&stories, "b", "y", 0).unwrap();
    assert_eq!(apply(&mut stories, edits), 1);
    assert_eq!(order(&stories, "y"), numbered(&["b"]));
    let edits = put_in_line(&stories, "b", "", 0).unwrap();
    apply(&mut stories, edits);
    assert_eq!(order(&stories, "y"), []);
    // What it requires is another matter.
    assert_eq!(stories[1].quest.as_ref().unwrap().requires, ["a"]);
    let nobody = Err(Refused::NoQuest("z".into()));
    assert_eq!(put_in_line(&stories, "z", "x", 0), nobody);

    let edits = rename_line(&stories, "x", "The x").unwrap();
    assert_eq!(apply(&mut stories, edits), 3);
    assert_eq!(
        rename_line(&stories, "x", "y"),
        Err(Refused::NoLine("x".into()))
    );
    assert_eq!(rename_line(&stories, "The x", " "), Err(Refused::NoName));
    let edits = put_in_line(&stories, "b", "y", 0).unwrap();
    apply(&mut stories, edits);
    let refused = rename_line(&stories, "y", "The x");
    assert_eq!(refused, Err(Refused::LineExists("The x".into())));
}

#[test]
fn requirements_without_circles() {
    let mut stories = four();
    let refused = require(&stories, "a", "c").unwrap_err();
    assert_eq!(
        refused,
        Refused::Circle(["a", "c", "b", "a"].map(String::from).into())
    );
    assert!(refused
        .to_string()
        .contains("a requires c requires b requires a"));
    assert_eq!(require(&stories, "a", "a"), Err(Refused::Itself));
    assert_eq!(
        require(&stories, "a", "z"),
        Err(Refused::NoQuest("z".into()))
    );
    assert_eq!(require(&stories, "b", "a"), Ok(vec![]));
    let edits = require(&stories, "d", "c").unwrap();
    assert_eq!(apply(&mut stories, edits), 1);
    assert_eq!(stories[3].quest.as_ref().unwrap().requires, ["c"]);
    let edits = remove_requirement(&stories, "b", "a").unwrap();
    assert_eq!(apply(&mut stories, edits), 1);
    assert_eq!(remove_requirement(&stories, "b", "a"), Ok(vec![]));
    let edits = require(&stories, "a", "c").unwrap();
    assert_eq!(apply(&mut stories, edits), 1);
}

#[test]
fn what_refers_to_what() {
    let files = files();
    let mut wolves = one(&files, "wolves_at_the_gate").clone();
    assert_eq!(
        wolves.other_stories().into_iter().collect::<Vec<_>>(),
        ["flour_for_the_baker"]
    );
    wolves.rename_story("flour_for_the_baker", "bread");
    assert_eq!(
        wolves.other_stories().into_iter().collect::<Vec<_>>(),
        ["bread"]
    );
    assert_eq!(wolves.quest.as_ref().unwrap().requires, ["bread"]);

    // A box is deleted, and what it was attached to.
    for node in &mut wolves.nodes {
        node.kind
            .change_asked(|id| (id != NodeId(42)).then_some(id));
    }
    let asks = |id| wolves.node(NodeId(id)).unwrap().kind.asks();
    assert_eq!(asks(41), [NodeId(43)]);
    assert_eq!(asks(44), []);
    let branch = &wolves.node(NodeId(22)).unwrap().kind;
    assert!(matches!(branch, Kind::Branch { .. }));
    assert_eq!(branch.leads_to(), [NodeId(23), NodeId(44)]);
}
