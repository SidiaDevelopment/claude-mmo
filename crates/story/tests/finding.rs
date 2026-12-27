//! Searching, where things are used, and the table of rewards.

mod common;

use std::sync::Arc;

use common::{from, names, node, piece_id, quest, read};
use serde_json::{json, Value};
use story::file::StoryFile;
use story::{
    line_sums, parse_piece, rewards_from_csv, rewards_table, rewards_to_csv, search, set_reward,
    where_used, HitAt, In, Names, NodeId, PieceFile, SlotAt, SlotType, Sought, Titles, VarId,
};

fn titles() -> Titles {
    let mut titles = Titles::default();
    titles.items.insert("pelt".into(), "Wolf Pelt".into());
    titles.who.insert("baker".into(), "Osric Crumb".into());
    titles
}

/// Gives gold that the story says, and 1 flour that it says itself.
fn piece() -> PieceFile {
    let text = json!({ "id": piece_id("pay"), "key": "pay", "name": "Pay", "last_input": 1, "last_node": 9,
        "inputs": [{ "id": 1, "name": "gold", "type": "number", "default": 1 }],
        "nodes": [
            node(1, "piece_in", json!({ "next": 5 })),
            node(5, "exchange", json!({ "give": [{ "item": "flour" }], "give_gold": from(9), "ok": 6 })),
            node(6, "piece_out", json!({ "name": "ok" })),
            node(9, "piece_input", json!({ "input": 1, "gives": "number" })),
        ] });
    parse_piece("pay", &text.to_string()).piece.unwrap()
}

fn known() -> Names {
    let mut names = names();
    names.pieces.insert(piece_id("pay"), Arc::new(piece()));
    names
}

/// The first is paid by an exchange, more if something was done; the second
/// by the piece.
fn files() -> Vec<StoryFile> {
    let story = |id: u16, key: &str, line: &str, reward: Value| {
        let mut story = quest(json!([
            node(
                1,
                "talk",
                json!({ "who": "baker", "during": "before", "topic": "Any work?", "next": 2 })
            ),
            node(2, "start", json!({ "next": 3 })),
            node(
                3,
                "stage",
                json!({ "text": "Bring a pelt.", "done": 5,
                "objectives": [{ "kind": "collect", "target": "pelt" }] })
            ),
            reward,
            node(8, "finish", json!({ "outcome": "done" })),
        ]));
        story["id"] = json!(id);
        story["key"] = json!(key);
        story["name"] = json!(format!("The {key}, really"));
        story["quest"] =
            json!({ "summary": "Fur for the baker.", "line": line, "order": id, "level": 2 });
        read(&story)
    };
    let first = json!([
        node(5, "branch", json!({ "when": 20, "yes": 6, "no": 7 })),
        node(
            6,
            "exchange",
            json!({ "give": [{ "item": "pelt", "count": 2 }], "give_gold": 40, "give_xp": 9, "ok": 8 })
        ),
        node(7, "exchange", json!({ "give_gold": from(21), "ok": 8 })),
        node(20, "chance", json!({ "percent": 50 })),
        node(21, "math", json!({ "a": from(22), "op": "+", "b": 1 })),
        node(22, "var", json!({ "var": 1 })),
    ]);
    let second = json!([node(
        5,
        "piece",
        json!({ "piece": piece_id("pay"), "name": "Pay", "slots": [{ "input": 1, "takes": "number", "value": 25 }],
            "exits": [{ "exit": "ok", "to": 8 }] })
    )]);
    vec![
        story(2, "second", "Fur", second),
        story(1, "first", "Fur", first),
        story(
            3,
            "third",
            "",
            json!([node(5, "notify", json!({ "text": "Thanks", "next": 8 }))]),
        ),
    ]
}

#[test]
fn words_are_found_everywhere() {
    let (files, piece, titles) = (files(), piece(), titles());
    let found = |words: &str| {
        let hits = search(&files, [&piece], &titles, words);
        let at = hits.into_iter().map(|hit| {
            let key = match hit.file {
                In::Story(key) => key,
                In::Piece(id) => {
                    assert_eq!(id, piece_id("pay"));
                    "pieces/pay".to_owned()
                }
            };
            (key, hit.at)
        });
        at.collect::<Vec<_>>()
    };
    let node = |key: &str, id| (key.to_owned(), HitAt::Node(NodeId(id)));
    assert_eq!(found("  "), []);
    // By name, in any case, although the file only has the key.
    assert_eq!(
        found("wolf pel"),
        [
            node("second", 3),
            node("first", 3),
            node("first", 6),
            node("third", 3)
        ]
    );
    assert_eq!(found("OSRIC").len(), 3);
    assert_eq!(found("thanks"), [node("third", 5)]);
    // The names of kinds as well.
    assert_eq!(
        found("piece in"),
        [node("pieces/pay", 1), node("pieces/pay", 9)]
    );
    assert_eq!(found("gold")[0], ("pieces/pay".into(), HitAt::Input(1)));
    let summary = ("second".to_owned(), HitAt::Summary);
    assert_eq!(found("fur for")[0], summary);
    // One story only.
    assert_eq!(search(&files[..1], [], &titles, "work").len(), 1);
}

#[test]
fn where_things_are_used() {
    let (files, piece) = (files(), piece());
    let used = |sought: Sought| {
        let used = where_used(&files, [&piece], &sought).into_iter();
        let used = used.map(|usage| (usage.file, usage.node.map(|n| n.0), usage.at));
        used.collect::<Vec<_>>()
    };
    let story = |key: &str| In::Story(key.into());
    let pelt = used(Sought::Thing(SlotType::Item, "pelt".into()));
    assert_eq!(pelt.len(), 4);
    assert_eq!(
        pelt[2],
        (story("first"), Some(6), Some(SlotAt::GiveItem(0)))
    );
    let flour = used(Sought::Thing(SlotType::Item, "flour".into()));
    assert_eq!(
        flour,
        [(
            In::Piece(piece_id("pay")),
            Some(5),
            Some(SlotAt::GiveItem(0))
        )]
    );
    let var = used(Sought::Var("first".into(), VarId(1)));
    assert_eq!(var, [(story("first"), Some(22), Some(SlotAt::Variable))]);
    assert_eq!(
        used(Sought::Piece(piece_id("pay"))),
        [(story("second"), Some(5), None)]
    );
    assert_eq!(
        used(Sought::Thing(SlotType::Person, "baker".into())).len(),
        3
    );
}

#[test]
fn the_table_of_rewards() {
    let (mut files, names, titles) = (files(), known(), titles());
    let rows = rewards_table(&files, &names, &titles);
    let at = |row: &story::RewardRow| row.at.as_ref().map(|at| at.name.clone());
    let short: Vec<_> = rows
        .iter()
        .map(|row| (row.story.as_str(), at(row), row.gold.text.as_str()))
        .collect();
    let expected = [
        ("first", Some("6".to_owned()), "40"),
        ("first", Some("7".to_owned()), "\"one\" + 1"),
        ("second", Some("5/5".to_owned()), "25"),
        ("third", None, "0"),
    ];
    assert_eq!(short, expected);
    assert_eq!(rows[0].items[0].name, "Wolf Pelt");
    assert_eq!(
        rows[0].items[0].count.edit,
        Some((NodeId(6), SlotAt::GiveCount(0)))
    );
    assert!(rows[1].gold.is_computed() && rows[1].gold.edit.is_none());
    // Written in the box that uses the piece; the flour in the piece itself.
    assert_eq!(rows[2].gold.edit, Some((NodeId(5), SlotAt::Piece(0))));
    assert_eq!(rows[2].items[0].count.edit, None);

    let sums = line_sums(&rows);
    assert_eq!(sums.len(), 2);
    assert_eq!(
        (sums[0].quests, sums[0].gold, sums[0].is_open),
        (2, [25, 65], true)
    );
    assert_eq!(sums[0].experience, [0, 9]);
    assert_eq!(sums[0].items["flour"], 1);

    let cell = rows[2].gold.edit.unwrap();
    let second = files.iter_mut().find(|f| f.key == "second").unwrap();
    set_reward(second, cell, 30).unwrap().apply(second);
    assert!(set_reward(second, cell, -1).is_err());
    assert!(set_reward(second, (NodeId(1), SlotAt::GiveGold), 1).is_err());
    assert_eq!(
        rewards_table(&files, &names, &titles)[2].gold.number,
        Some(30)
    );
}

#[test]
fn rewards_go_to_a_spreadsheet_and_back() {
    let (mut files, names, titles) = (files(), known(), titles());
    let csv = |files: &[StoryFile]| rewards_to_csv(&rewards_table(files, &names, &titles));
    let text = csv(&files);
    assert_eq!(
        text,
        "story,name,storyline,order,level,reward,gold,experience,items\n\
         first,\"The first, really\",Fur,1,2,6,40,9,pelt*2\n\
         first,\"The first, really\",Fur,1,2,7,\"\"\"one\"\" + 1\",0,\n\
         second,\"The second, really\",Fur,2,2,5/5,25,0,flour*1\n\
         third,\"The third, really\",,3,2,,0,0,\n"
    );
    let back = |text: &str| rewards_from_csv(text, &files, &names, &titles);
    assert!(back(&text).unwrap().is_empty());

    // As some spreadsheets write it, and with a row missing.
    let changed = text.replace("Fur,1,2,6,40,9,pelt*2", "Fur,1,5,6,50,9,pelt*3");
    let changed = changed
        .replace("Fur,1,2,7", "Fur,1,5,7")
        .replace(",25,", ",26,");
    let lines: Vec<&str> = changed.lines().take(4).collect();
    let changed = lines
        .join("\r\n")
        .replace("The first, really", "The first; really");
    let changed = changed
        .replace(',', ";")
        .replace("The first; really", "The first, really");
    let changed = changed.replace("The second; really", "The second, really");
    let edits = back(&format!("\u{feff}{changed}")).unwrap();
    assert_eq!(edits.len(), 2);
    for (key, edit) in edits {
        edit.apply(files.iter_mut().find(|f| f.key == key).unwrap());
    }
    let now = rewards_table(&files, &names, &titles);
    assert_eq!((now[0].level, now[0].gold.number), (5, Some(50)));
    assert_eq!(now[0].items[0].count.number, Some(3));
    assert_eq!(now[2].gold.number, Some(26));
}

#[test]
fn a_spreadsheet_with_mistakes_changes_nothing() {
    let (files, names, titles) = (files(), known(), titles());
    let text = rewards_to_csv(&rewards_table(&files, &names, &titles));
    let said = |old: &str, new: &str| {
        assert!(text.contains(old), "{old}");
        let text = text.replacen(old, new, 1);
        rewards_from_csv(&text, &files, &names, &titles).unwrap_err()
    };
    for (old, new, expected) in [
        ("story,name", "name,story", "line 1: the columns must be"),
        (
            "first,",
            "frist,",
            "line 2: there is no reward \"6\" of a quest \"frist\"",
        ),
        ("The first", "The last", "the name cannot be changed here"),
        (",6,40,", ",6,-4,", "gold: -4 is not between 0 and"),
        (",6,40,", ",6,much,", "\"much\" is not a whole number"),
        (
            ",7,\"\"\"one\"\" + 1\"",
            ",7,12",
            "line 3: gold cannot be changed here",
        ),
        ("Fur,1,2,6", "Fur,1,4,6", ""),
        ("pelt*2", "pelt*2 | flour*1", "only the counts of items"),
        ("pelt*2", "pelt*0", "0 is not between 1"),
        ("flour*1", "flour*2", "cannot be changed here"),
        (",9,pelt*2", "", "there are 7 fields and not 9"),
        ("pelt*2", "\"pelt*2", "has no other half"),
    ] {
        if expected.is_empty() {
            // One row is enough for a new level.
            let text = text.replacen(old, new, 1);
            assert!(rewards_from_csv(&text, &files, &names, &titles).is_ok());
            continue;
        }
        let said = said(old, new);
        assert!(
            said.iter().any(|s| s.contains(expected)),
            "{expected}: {said:?}"
        );
    }
    let twice = format!("{text}{}", text.lines().nth(1).unwrap());
    let said = rewards_from_csv(&twice, &files, &names, &titles).unwrap_err();
    assert_eq!(said, ["line 6: this reward is there twice"]);
}
