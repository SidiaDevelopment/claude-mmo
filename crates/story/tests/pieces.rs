//! Pieces: their format and checks, and how they are built into stories.

mod common;

use std::sync::Arc;

use common::{from, names, node, piece_id, quest, read, BAKER, FLOUR, PELT};
use serde_json::{json, Value};
use story::file::Kind;
use story::{
    check, check_piece, compile, parse_piece, Effect, Happened, Names, NodeId, PieceFile,
    PieceTitle, Sandbox, SlotAt, SlotType, Stories, StoryId, Talked, Titles, Uncut, VarId, Words,
};

const TEST: StoryId = StoryId(1);

fn piece(key: &str, inputs: Value, nodes: Value) -> Value {
    json!({ "id": piece_id(key), "key": key, "name": "A piece", "inputs": inputs, "last_input": 9,
        "last_node": 100, "nodes": nodes })
}

/// Takes one of an item, pays, and counts. Exits "paid" and "missing".
fn pay() -> Value {
    piece(
        "pay",
        json!([
            { "id": 1, "name": "thing", "type": "item", "default": "pelt" },
            { "id": 2, "name": "gold", "type": "number", "default": 5 },
            { "id": 3, "name": "counter", "type": "variable" },
            { "id": 4, "name": "if", "type": "yes_no" },
        ]),
        json!([
            node(1, "piece_in", json!({ "next": 2 })),
            node(2, "branch", json!({ "when": 14, "yes": 3, "no": 5 })),
            node(
                3,
                "exchange",
                json!({ "take": [{ "item": from(11) }], "give_gold": from(12),
                "ok": 4, "failed": 5 })
            ),
            node(
                4,
                "set",
                json!({ "var": from(13), "op": "+", "value": 1, "next": 6 })
            ),
            node(5, "piece_out", json!({ "name": "missing" })),
            node(
                6,
                "say",
                json!({ "text": "Here are {box:12} gold.", "next": 7 })
            ),
            node(7, "piece_out", json!({ "name": "paid" })),
            node(11, "piece_input", json!({ "input": 1, "gives": "item" })),
            node(12, "piece_input", json!({ "input": 2, "gives": "number" })),
            node(
                13,
                "piece_input",
                json!({ "input": 3, "gives": "variable" })
            ),
            node(14, "piece_input", json!({ "input": 4, "gives": "yes_no" })),
        ]),
    )
}

fn read_piece(piece: &Value) -> PieceFile {
    let parsed = parse_piece(piece["key"].as_str().unwrap(), &piece.to_string());
    assert_eq!(parsed.problems, []);
    parsed.piece.unwrap()
}

fn with(pieces: &[Value]) -> Names {
    let mut names = names();
    for piece in pieces {
        let piece = read_piece(piece);
        names.pieces.insert(piece.id, Arc::new(piece));
    }
    names
}

fn wrong(piece: &Value, names: &Names) -> Vec<String> {
    let problems = check_piece(&read_piece(piece), names);
    problems.iter().map(ToString::to_string).collect()
}

fn use_pay(id: u16, slots: Value, paid: u16, missing: u16) -> Value {
    node(
        id,
        "piece",
        json!({ "piece": piece_id("pay"), "name": "Pay", "slots": slots,
            "exits": [{ "exit": "paid", "to": paid }, { "exit": "missing", "to": missing }] }),
    )
}

fn slots(item: Value, gold: Value, when: Value) -> Value {
    json!([
        { "input": 1, "takes": "item", "value": item },
        { "input": 2, "takes": "number", "value": gold },
        { "input": 3, "takes": "variable", "value": 2 },
        { "input": 4, "takes": "yes_no", "value": when },
    ])
}

/// Uses the piece twice.
fn trade() -> Value {
    quest(json!([
        node(1, "talk", json!({ "who": "baker", "next": 2 })),
        use_pay(2, slots(json!("flour"), from(20), Value::Null), 3, 5),
        use_pay(
            3,
            slots(json!("pelt"), json!(7), json!({ "from": 21 })),
            4,
            5
        ),
        node(4, "notify", json!({ "text": "Both." })),
        node(5, "notify", json!({ "text": "Not all." })),
        node(20, "math", json!({ "a": 2, "op": "*", "b": 10 })),
        node(21, "is", json!({ "what": "weather", "value": "rain" })),
        node(
            30,
            "talk",
            json!({ "who": "guard", "during": "before", "next": 31 })
        ),
        node(31, "start", json!({ "next": 32 })),
        node(32, "finish", json!({ "outcome": "done" })),
    ]))
}

fn play(story: &Value, names: &Names) -> Stories {
    let (story, warnings) = compile(&read(story), names).unwrap();
    assert_eq!(warnings, []);
    [story].into_iter().collect()
}

fn told(talked: &Talked) -> Vec<String> {
    let texts = talked.effects().filter_map(|effect| match effect {
        Effect::Notify(text) | Effect::Line { text, .. } => Some(text.clone()),
        Effect::Ended(Some(fault)) | Effect::Report(fault) => panic!("{fault}"),
        _ => None,
    });
    texts.collect()
}

#[test]
fn a_piece_survives_and_has_no_problems() {
    let piece = read_piece(&pay());
    let text = piece.to_json();
    let again = parse_piece("pay", &text);
    assert_eq!(again.problems, []);
    assert_eq!(again.piece.unwrap().to_json(), text);
    assert_eq!(check_piece(&piece, &names()), []);
    assert_eq!(piece.exits(), ["missing", "paid"]);
    // It is its own story for the tools of the editor.
    let mut same = piece.clone();
    same.take_back(piece.as_story());
    assert_eq!(same, piece);
}

#[test]
fn a_story_runs_through_its_pieces() {
    let stories = play(&trade(), &with(&[pay()]));
    let mut who = Sandbox::default();
    assert_eq!(told(&who.talk(&stories, BAKER)), ["Not all."]);
    who.items = [(FLOUR, 1), (PELT, 1)].into();
    // The second asks for rain.
    assert_eq!(told(&who.talk(&stories, BAKER)), ["Here are 20 gold."]);
    let after = who.answer(&stories, Happened::Continued).unwrap();
    assert_eq!(told(&after), ["Not all."]);
    who.items.insert(FLOUR, 1);
    who.weather = story::Weather::Rain;
    who.talk(&stories, BAKER);
    let second = who.answer(&stories, Happened::Continued).unwrap();
    assert_eq!(told(&second), ["Here are 7 gold."]);
    let last = who.answer(&stories, Happened::Continued).unwrap();
    assert_eq!(told(&last), ["Both."]);
    assert_eq!(who.gold, 47);
    assert_eq!(who.vars[&(TEST, VarId(2))], 3);

    // Where a run is within a piece can be said, and is in no file.
    let story = stories.get(TEST).unwrap();
    let inside = last.turns.last().unwrap().visited.iter();
    let inside: Vec<String> = inside
        .map(|id| {
            story
                .inside(*id)
                .map_or(id.to_string(), ToString::to_string)
        })
        .collect();
    assert_eq!(inside, ["3/7", "4"]);
}

#[test]
fn pieces_in_pieces() {
    let outer = |inner: &str, key: &str| {
        piece(
            key,
            json!([{ "id": 1, "name": "how much", "type": "number", "default": 1 }]),
            json!([
                node(1, "piece_in", json!({ "next": 2 })),
                node(
                    2,
                    "piece",
                    json!({ "piece": piece_id(inner), "slots": [
                    { "input": 1, "takes": "number", "value": from(9) }],
                    "exits": [{ "exit": "out", "to": 3 }] })
                ),
                node(3, "piece_out", json!({ "name": "out" })),
                node(9, "piece_input", json!({ "input": 1, "gives": "number" })),
            ]),
        )
    };
    let core = piece(
        "core",
        json!([{ "id": 1, "name": "n", "type": "number" }]),
        json!([
            node(1, "piece_in", json!({ "next": 2 })),
            node(2, "notify", json!({ "text": "{box:9}!", "next": 3 })),
            node(3, "piece_out", json!({ "name": "out" })),
            node(9, "piece_input", json!({ "input": 1, "gives": "number" })),
        ]),
    );
    let all = [
        core,
        outer("core", "b"),
        outer("b", "c"),
        outer("c", "d"),
        outer("d", "e"),
        outer("g", "f"),
        outer("f", "g"),
    ];
    let names = with(&all);
    let user = |key: &str| {
        quest(json!([
            node(
                1,
                "on_enter",
                json!({ "area": "camp", "during": "always", "next": 2 })
            ),
            node(
                2,
                "piece",
                json!({ "piece": piece_id(key), "slots": [
                { "input": 1, "takes": "number", "value": 42 }],
                "exits": [{ "exit": "out", "to": 3 }] })
            ),
            node(3, "start", json!({ "next": 4 })),
            node(4, "finish", json!({ "outcome": "done" })),
        ]))
    };
    let stories = play(&user("d"), &names);
    let talked = Sandbox::default().enter(&stories, common::CAMP);
    assert_eq!(told(&talked), ["42!"]);

    let deep = wrong(&all[4], &names);
    assert!(
        deep.len() == 1 && deep[0].contains("4 deep, and here they are 5 deep"),
        "{deep:?}"
    );
    let circle = wrong(&all[5], &names);
    assert!(
        circle.len() == 1 && circle[0].contains("f uses g uses f"),
        "{circle:?}"
    );
    // The story only says that the piece is wrong.
    let said = check(&read(&user("e")), &names);
    assert_eq!(said.len(), 1, "{said:?}");
    assert!(said[0].reason.contains("has mistakes of its own"));
    assert_eq!(said[0].node, Some(NodeId(2)));
}

#[test]
fn what_cannot_be_in_a_piece() {
    let names = names();
    let with = |more: Value| {
        let mut piece = pay();
        piece["nodes"].as_array_mut().unwrap().push(more);
        wrong(&piece, &names)
    };
    for (more, expected) in [
        (
            node(50, "talk", json!({ "who": "baker" })),
            "`talk` cannot be in a piece",
        ),
        (node(50, "start", json!({})), "`start` cannot be in a piece"),
        (
            node(50, "finish", json!({ "outcome": "done" })),
            "`finish` cannot be in a piece",
        ),
        (
            node(50, "stage", json!({ "text": "x" })),
            "`stage` cannot be in a piece",
        ),
        (
            node(50, "piece_in", json!({})),
            "exactly one `piece_in`, and this one has 2",
        ),
        (
            node(50, "piece_input", json!({ "input": 8, "gives": "item" })),
            "has no input 8",
        ),
        (
            node(50, "piece_input", json!({ "input": 1, "gives": "number" })),
            "takes an item now",
        ),
        (
            node(50, "is", json!({ "what": "stage", "value": 3 })),
            "cannot ask for a stage",
        ),
        (
            node(50, "var", json!({ "var": 1 })),
            "a piece has no variables",
        ),
        (
            node(50, "notify", json!({ "text": "{var:1}" })),
            "a piece has no variables",
        ),
        (
            node(
                50,
                "choice",
                json!({ "options": [{ "text": "a", "once": true }, { "text": "b" }] }),
            ),
            "cannot be gone once",
        ),
    ] {
        let said = with(more);
        assert!(
            said.iter().any(|text| text.contains(expected)),
            "{expected}: {said:#?}"
        );
    }
    let mut piece = pay();
    piece["inputs"][0]["default"] = json!("plet");
    piece["inputs"][1]["type"] = json!("story");
    piece["inputs"][1]["default"] = json!("");
    let said = wrong(&piece, &names).join("\n");
    for expected in ["no item \"plet\"", "a piece cannot get a story"] {
        assert!(said.contains(expected), "{expected}: {said}");
    }
    // Its boxes mean nothing in a story.
    let mut story = trade();
    story["nodes"][3] = node(4, "piece_out", json!({ "name": "x" }));
    let said = check(&read(&story), &with_pay());
    assert!(
        said.iter()
            .any(|p| p.reason.contains("can only be in a piece")),
        "{said:?}"
    );
}

fn with_pay() -> Names {
    with(&[pay()])
}

/// How a story uses a piece, and the piece that has changed since.
#[test]
fn a_box_that_does_not_fit_its_piece() {
    let names = with_pay();
    let said = |story: &Value| -> Vec<String> {
        let problems = check(&read(story), &names);
        problems.iter().map(ToString::to_string).collect()
    };
    let one = |story: &Value, expected: &str| {
        let said = said(story);
        assert!(
            said.len() == 1 && said[0].contains(expected),
            "{expected}: {said:#?}"
        );
    };
    let changed = |change: &dyn Fn(&mut Value)| {
        let mut story = trade();
        change(&mut story["nodes"][1]);
        story
    };
    one(
        &changed(&|b| b["piece"] = json!(piece_id("pya"))),
        &format!("the piece \"Pay\" ({}) is missing", piece_id("pya")),
    );
    one(
        &changed(&|b| b["piece"] = Value::Null),
        "no piece is chosen",
    );
    one(
        &changed(&|b| b["slots"][0]["value"] = json!("plet")),
        "no item \"plet\"",
    );
    one(
        &changed(&|b| b["slots"][0]["value"] = from(20)),
        "takes an item, but node 20",
    );
    one(
        &changed(&|b| b["slots"][2]["value"] = json!(9)),
        "no variable 9",
    );
    let gone = said(&changed(&|b| b["exits"][0]["exit"] = json!("payed")));
    assert!(gone[0].contains("no way out \"payed\""), "{gone:?}");
    // Only as it is used here: the piece itself cannot know.
    one(
        &changed(&|b| b["slots"][0]["value"] = json!("")),
        "node 2: as it is used here, the piece \"pay\", node 3",
    );
    let negative = said(&changed(&|b| b["slots"][1]["value"] = json!(-1)));
    assert!(negative[0].contains("as it is used here"), "{negative:?}");

    // A new input is only a warning, and the box can be renewed.
    let story = changed(&|b| {
        b["slots"].as_array_mut().unwrap().remove(1);
        b["exits"].as_array_mut().unwrap().remove(1);
    });
    let problems = check(&read(&story), &names);
    assert_eq!(problems.len(), 3, "{problems:?}");
    assert!(problems.iter().all(|p| !p.is_error()));
    let mut file = read(&story);
    let old = file.nodes[1].kind.clone();
    let new = names.pieces[&piece_id("pay")].renew(&old).unwrap();
    assert_eq!(
        new.slot(SlotAt::Piece(1)).unwrap().holds,
        story::Held::Number(5)
    );
    assert_eq!(new.outputs()[1], ("paid".to_owned(), Some(NodeId(3))));
    file.nodes[1].kind = new;
    // The piece is called so now. Nothing goes by that, and it is put right on request.
    file.nodes[2].kind = match file.nodes[2].kind.clone() {
        Kind::Piece {
            piece,
            slots,
            exits,
            ..
        } => Kind::Piece {
            piece,
            name: "Old name".into(),
            slots,
            exits,
        },
        other => panic!("{other:?}"),
    };
    assert_eq!(check(&file, &names).len(), 1);
    assert!(file.refresh_labels(&names));
    assert!(!file.refresh_labels(&names));
    assert!(file.to_json().contains("\"name\": \"A piece\""));
    // Only the box that was behind the old line.
    let left = check(&file, &names);
    assert!(
        left.len() == 1 && left[0].reason == "this box feeds nothing",
        "{left:?}"
    );
}

#[test]
fn a_piece_in_words() {
    let names = with_pay();
    let mut titles = Titles::default();
    titles.items.insert("flour".into(), "Flour Sack".into());
    let title = PieceTitle::of(&names.pieces[&piece_id("pay")]);
    titles.pieces.insert(piece_id("pay"), title);
    let story = read(&trade());
    let words = Words::new(&story, &titles);
    assert_eq!(
        words.piece_box(&story.nodes[1].kind).unwrap(),
        "A piece (thing: Flour Sack, gold: 2 x 10, counter: \"two\", if: always)"
    );
    let inside = names.pieces[&piece_id("pay")].as_story();
    let words = Words::new(&inside, &titles);
    let slot = inside.node(NodeId(3)).unwrap().kind.slot(SlotAt::GiveGold);
    assert_eq!(words.slot(&slot.unwrap()), "[gold]");
}

/// `story` once with a piece cut out does the same as before.
#[test]
fn a_piece_from_boxes() {
    let story = json!([
        node(1, "talk", json!({ "who": "baker", "next": 2 })),
        node(
            2,
            "exchange",
            json!({ "take": [{ "item": from(10), "count": from(11) }],
            "ok": 3, "failed": 4 })
        ),
        node(
            3,
            "set",
            json!({ "var": 1, "op": "+", "value": from(12), "next": 5 })
        ),
        node(
            4,
            "say",
            json!({ "text": "Bring {box:11}. That was {var:2}.", "next": 6 })
        ),
        node(5, "notify", json!({ "text": "{var:1} so far.", "next": 6 })),
        node(6, "notify", json!({ "text": "{box:11}" })),
        node(10, "item", json!({ "item": "flour" })),
        node(11, "number", json!({ "value": 2 })),
        node(12, "roll", json!({ "from": 3, "to": 3 })),
        node(
            20,
            "talk",
            json!({ "who": "guard", "during": "before", "next": 21 })
        ),
        node(21, "start", json!({ "next": 22 })),
        node(22, "finish", json!({ "outcome": "done" })),
    ]);
    let mut file = read(&quest(story));
    file.canvas.groups.push(story::Group {
        id: 1,
        nodes: vec![NodeId(3), NodeId(5), NodeId(6)],
        ..Default::default()
    });
    let ids = |nodes: &[u16]| nodes.iter().map(|id| NodeId(*id)).collect::<Vec<_>>();
    let chosen = ids(&[2, 3, 4, 5, 10, 11, 12]);
    let cut = file
        .cut_out(&chosen, piece_id("cut"), "cut", "Cut")
        .unwrap();
    let inputs = cut.piece.inputs.iter().map(|i| (i.name.as_str(), i.takes));
    // The number is shown by box 6 as well.
    let expected = [
        ("number", SlotType::Number),
        ("one", SlotType::Variable),
        ("two", SlotType::Variable),
    ];
    assert_eq!(inputs.collect::<Vec<_>>(), expected);
    assert_eq!(cut.piece.exits(), ["next"]);
    let mut names = names();
    assert_eq!(check_piece(&cut.piece, &names), []);
    assert_eq!(cut.piece.canvas.groups.len(), 1);
    names.pieces.insert(piece_id("cut"), Arc::new(cut.piece));

    let before = file.clone();
    cut.edit.apply(&mut file);
    assert_eq!(file.nodes.len(), before.nodes.len() - 6 + 1);
    assert_eq!(file.canvas.groups[0].nodes, [NodeId(6)]);
    assert_eq!(check(&file, &names), []);
    for flour in [1, 2] {
        let played = [&before, &file].map(|file| {
            let stories: Stories = [compile(file, &names).unwrap().0].into_iter().collect();
            let mut who = Sandbox::default();
            who.items.insert(FLOUR, flour);
            let mut heard = told(&who.talk(&stories, BAKER));
            if who.talk.is_some() {
                heard.extend(told(&who.answer(&stories, Happened::Continued).unwrap()));
            }
            (heard, who.vars, who.items)
        });
        assert_eq!(played[0], played[1]);
        assert_eq!(played[0].0.len(), 2);
    }

    let refused = |nodes: &[u16]| {
        before
            .cut_out(&ids(nodes), piece_id("x"), "x", "X")
            .unwrap_err()
    };
    assert_eq!(refused(&[10, 11]), Uncut::NoSteps);
    assert_eq!(refused(&[99]), Uncut::Missing(NodeId(99)));
    assert_eq!(refused(&[3, 4]), Uncut::Entrances(ids(&[3, 4])));
    assert!(matches!(refused(&[1, 2]), Uncut::Kind { kind: "talk", .. }));
    assert!(refused(&[1, 2]).to_string().contains("entries, stages"));
}
