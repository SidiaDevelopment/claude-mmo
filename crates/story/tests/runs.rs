//! The interpreter, the choice of entries and the quests, on small stories.

mod common;

use common::*;
use serde_json::{json, Value};
use story::{
    advance, Change, Effect, Entry, Event, Exchange, Fault, Happened, NodeId, Outcome, Phase,
    Quest, QuestBook, QuestStep, Reason, Run, Sandbox, ShownOption, Speaker, Stories, StoryId,
    Talk, Turn, Unexpected, VarId, Waits, Weather, MAX_STEPS,
};

const TEST: StoryId = StoryId(1);

fn entry(node: u16) -> Entry {
    Entry {
        story: TEST,
        node: NodeId(node),
    }
}

fn turn(stories: &Stories, who: &Sandbox, run: &Run, happened: Happened) -> Turn {
    advance(stories, run, happened, &who.view(stories), &mut |_| 0).unwrap()
}

fn begin(stories: &Stories, who: &Sandbox, node: u16) -> Turn {
    turn(
        stories,
        who,
        &Run::talk(entry(node), BAKER),
        Happened::Begun,
    )
}

fn talk(next: u16) -> Value {
    json!({ "id": 1, "kind": "talk", "at": [0, 0], "who": "baker", "next": next })
}

fn finish(id: u16) -> Value {
    json!({ "id": id, "kind": "finish", "at": [0, 0], "outcome": "done" })
}

fn fault(node: u16, reason: Reason) -> Effect {
    Effect::Ended(Some(Fault {
        story: TEST,
        node: NodeId(node),
        reason,
    }))
}

fn active(stories: &Stories, stage: Option<u16>) -> Sandbox {
    let mut who = Sandbox::default();
    let steps = [
        Some(QuestStep::Start),
        stage.map(|s| QuestStep::Stage(NodeId(s))),
    ];
    for step in steps.into_iter().flatten() {
        who.quests.change(stories, TEST, step, |_| 0).unwrap();
    }
    who
}

#[test]
fn a_conversation() {
    let stories = stories(&[quest(json!([
        talk(2),
        { "id": 2, "kind": "say", "at": [0, 0], "text": "Hello, {player}.", "next": 3 },
        { "id": 3, "kind": "choice", "at": [0, 0], "options": [
            { "text": "Secret", "when": 20, "to": 2 },
            { "text": "Go on", "to": 4 },
            { "text": "Bye" } ] },
        { "id": 4, "kind": "say", "at": [0, 0], "speaker": "guard", "text": "Halt!" },
        ask(20, json!({ "what": "level", "op": ">", "value": 5 })),
    ]))]);
    let who = Sandbox {
        player: "Ann".into(),
        ..Sandbox::default()
    };
    let hello = begin(&stories, &who, 1);
    assert_eq!(
        hello.effects,
        [Effect::Line {
            speaker: Speaker::Who(BAKER),
            text: "Hello, Ann.".into()
        }]
    );
    assert_eq!(hello.visited, [NodeId(1), NodeId(2)]);
    let run = hello.run.unwrap();
    assert_eq!(run.waits, Waits::Continue);
    // It can be stored in between.
    let stored = serde_json::to_string(&run).unwrap();
    assert_eq!(serde_json::from_str::<Run>(&stored).unwrap(), run);

    let options = turn(&stories, &who, &run, Happened::Continued);
    let option = |index, text: &str| ShownOption {
        index,
        text: text.into(),
    };
    assert_eq!(
        options.effects,
        [Effect::Options(vec![option(1, "Go on"), option(2, "Bye")])]
    );
    let run = options.run.unwrap();
    // Anything can come from a client.
    for wrong in [
        Happened::Begun,
        Happened::Continued,
        Happened::Chosen(0),
        Happened::Chosen(3),
        Happened::Chosen(255),
        Happened::ExchangeOk,
        Happened::ExchangeFailed,
    ] {
        let result = advance(&stories, &run, wrong, &who.view(&stories), &mut |_| 0);
        assert_eq!(result, Err(Unexpected(wrong)));
    }
    let bye = turn(&stories, &who, &run, Happened::Chosen(2));
    assert_eq!((bye.run, bye.effects), (None, vec![Effect::Ended(None)]));
    let halt = turn(&stories, &who, &run, Happened::Chosen(1)).run.unwrap();
    // The last line is there until the player has read it.
    let end = turn(&stories, &who, &halt, Happened::Continued);
    assert_eq!((end.run, end.effects), (None, vec![Effect::Ended(None)]));
}

#[test]
fn without_any_option_it_ends() {
    let stories = stories(&[quest(json!([
        talk(2),
        { "id": 2, "kind": "choice", "at": [0, 0], "options": [
            { "text": "Secret", "when": 20 } ] },
        ask(20, json!({ "what": "level", "op": ">", "value": 5 })),
    ]))]);
    let end = begin(&stories, &Sandbox::default(), 1);
    assert_eq!((end.run, end.effects), (None, vec![Effect::Ended(None)]));
}

#[test]
fn a_run_sees_what_it_has_changed_itself() {
    let stories = stories(&[quest(json!([
        talk(2),
        { "id": 2, "kind": "set", "at": [0, 0], "var": 1, "op": "+", "value": 5, "next": 3 },
        { "id": 3, "kind": "set", "at": [0, 0], "var": 1, "op": "-", "value": 2, "next": 4 },
        { "id": 4, "kind": "start", "at": [0, 0], "next": 5 },
        { "id": 5, "kind": "branch", "at": [0, 0], "when": 20, "yes": 6 },
        gate(20, "and", &[21, 22]),
        ask(21, json!({ "what": "var", "var": 1, "op": "=", "value": 13 })),
        ask(22, json!({ "what": "quest", "op": "=", "value": "active" })),
        { "id": 6, "kind": "notify", "at": [0, 0], "text": "{var:1}", "next": 7 },
        finish(7),
    ]))]);
    let mut who = Sandbox::default();
    who.vars.insert((TEST, VarId(1)), 10);
    let set = |value| Effect::SetVar {
        story: TEST,
        var: VarId(1),
        value,
    };
    let quest = |step| Effect::Quest { story: TEST, step };
    assert_eq!(
        begin(&stories, &who, 1).effects,
        [
            set(15),
            set(13),
            quest(QuestStep::Start),
            Effect::Notify("13".into()),
            quest(QuestStep::Finish(Outcome::Done)),
            Effect::Ended(None)
        ]
    );
    who.vars.insert((TEST, VarId(1)), i32::MAX);
    assert_eq!(begin(&stories, &who, 1).effects[0], set(i32::MAX));
}

#[test]
fn it_gives_up_after_256_nodes() {
    let chain = |length: u16| {
        let mut nodes = vec![talk(2)];
        nodes.extend((2..2 + length).map(|id| {
            let next = (id < 1 + length).then_some(id + 1);
            json!({ "id": id, "kind": "set", "at": [0, 0], "var": 1, "op": "+", "value": 1, "next": next })
        }));
        stories(&[quest(json!(nodes))])
    };
    let who = Sandbox::default();
    let fits = begin(&chain(256), &who, 1);
    assert_eq!(fits.effects.last(), Some(&Effect::Ended(None)));
    let long = begin(&chain(257), &who, 1);
    assert_eq!(long.run, None);
    assert_eq!(long.effects.last(), Some(&fault(258, Reason::TooLong)));
    assert_eq!(long.visited.len(), 1 + MAX_STEPS);
}

#[test]
fn random_goes_by_weight() {
    let stories = stories(&[quest(json!([
        talk(2),
        { "id": 2, "kind": "random", "at": [0, 0], "outs": [
            { "weight": 3, "to": 3 }, { "weight": 1, "to": 4 } ] },
        { "id": 3, "kind": "notify", "at": [0, 0], "text": "a" },
        { "id": 4, "kind": "notify", "at": [0, 0], "text": "b" },
    ]))]);
    let who = Sandbox::default();
    let run = Run::talk(entry(1), BAKER);
    let notified = |roll| {
        let mut dice = |below| {
            assert_eq!(below, 4);
            roll
        };
        let view = who.view(&stories);
        let turn = advance(&stories, &run, Happened::Begun, &view, &mut dice).unwrap();
        turn.effects[0].clone()
    };
    for (roll, text) in [(0, "a"), (2, "a"), (3, "b")] {
        assert_eq!(notified(roll), Effect::Notify(text.into()));
    }
}

/// Every kind of term, true and false.
#[test]
fn conditions() {
    let who = |change: fn(&mut Sandbox)| {
        let mut who = Sandbox::default();
        change(&mut who);
        who
    };
    let at_noon = || who(|_| {});
    let wealthy = || {
        who(|w| {
            w.gold = u64::MAX;
            w.level = 7;
            w.weather = Weather::Storm;
            w.items.insert(PELT, 3);
            w.vars.insert((TEST, VarId(2)), -4);
        })
    };
    for (term, holds, fails) in [
        (
            json!({ "what": "hour", "op": "=", "value": 12 }),
            at_noon(),
            who(|w| w.hour = 13),
        ),
        (
            json!({ "what": "hour", "op": "<", "value": 6 }),
            who(|w| w.hour = 0),
            at_noon(),
        ),
        (
            json!({ "what": "weather", "op": "=", "value": "storm" }),
            wealthy(),
            at_noon(),
        ),
        (
            json!({ "what": "weather", "op": "!=", "value": "storm" }),
            at_noon(),
            wealthy(),
        ),
        (
            json!({ "what": "level", "op": ">=", "value": 7 }),
            wealthy(),
            at_noon(),
        ),
        (
            json!({ "what": "gold", "op": ">", "value": 0 }),
            wealthy(),
            at_noon(),
        ),
        (
            json!({ "what": "item", "item": "pelt", "op": "<=", "value": 2 }),
            at_noon(),
            wealthy(),
        ),
        (
            json!({ "what": "var", "var": 2, "op": "!=", "value": 0 }),
            wealthy(),
            at_noon(),
        ),
        (
            json!({ "what": "item", "item": "pelt", "op": ">", "value": { "var": 2 } }),
            who(|w| {
                w.vars.insert((TEST, VarId(2)), -1);
            }),
            at_noon(),
        ),
    ] {
        let stories = stories(&[quest(json!([
            { "id": 1, "kind": "talk", "at": [0, 0], "who": "baker", "when": 2 },
            ask(2, term.clone()),
        ]))]);
        let talk = |who: &Sandbox| stories.talk(BAKER, &who.view(&stories), &mut |_| 0);
        assert_eq!(talk(&holds), Talk::Begin(entry(1)), "{term}");
        assert_eq!(talk(&fails), Talk::Nothing, "{term}");
    }
    let stories = stories(&[quest(json!([
        { "id": 1, "kind": "talk", "at": [0, 0], "who": "baker", "when": 2 },
        ask(2, json!({ "what": "chance", "value": 30 })),
    ]))]);
    let who = Sandbox::default();
    let begins =
        |roll: u32| stories.talk(BAKER, &who.view(&stories), &mut |_| roll) != Talk::Nothing;
    assert_eq!((0..100).filter(|roll| begins(*roll)).count(), 30);
}

#[test]
fn which_talk_begins() {
    let talk = |id: u16, topic: &str, level: u32| {
        json!({ "id": id, "kind": "talk", "at": [0, 0], "who": "baker", "topic": topic,
            "when": 10 + level })
    };
    let nodes = |mut nodes: Vec<Value>| {
        let level = |level: u32| json!({ "what": "level", "op": ">=", "value": level });
        nodes.extend((0..4).map(|n| ask(10 + n, level(n.into()))));
        quest(json!(nodes))
    };
    let mut second = nodes(vec![talk(1, "", 0), talk(2, "Second, {player} {var:1}", 3)]);
    second["id"] = json!(2);
    second["key"] = json!("second");
    let first = nodes(vec![talk(1, "", 1), talk(2, "", 0), talk(3, "First", 2)]);
    // In whichever order they are loaded.
    let stories = stories(&[second, first]);
    let mut who = Sandbox {
        player: "Ann".into(),
        level: 0,
        ..Sandbox::default()
    };
    who.vars.insert((StoryId(2), VarId(1)), 9);
    let mut talk = |level| {
        who.level = level;
        stories.talk(BAKER, &who.view(&stories), &mut |_| 0)
    };
    // Among entries without a topic the first one that holds.
    assert_eq!(talk(0), Talk::Begin(entry(2)));
    assert_eq!(talk(1), Talk::Begin(entry(1)));
    // Next to one with a topic it can be chosen too, always as the last.
    let mut topics = |level| match talk(level) {
        Talk::Choose(topics) => topics
            .into_iter()
            .map(|t| (t.entry.story.0, t.entry.node.0, t.text))
            .collect::<Vec<_>>(),
        other => panic!("{other:?}"),
    };
    let topic = |story, node, text: &str| (story, node, text.to_owned());
    let (first, other) = (topic(1, 3, "First"), topic(1, 1, "Something else."));
    assert_eq!(topics(2), [first.clone(), other.clone()]);
    assert_eq!(topics(3), [first, topic(2, 2, "Second, Ann 9"), other]);

    assert!(stories.can_talk(BAKER) && !stories.can_talk(GUARD));
    let nobody = stories.talk(GUARD, &Sandbox::default().view(&stories), &mut |_| 0);
    assert_eq!(nobody, Talk::Nothing);
}

#[test]
fn kills_and_pickups_need_the_active_quest() {
    let stories = stories(&[quest(json!([
        talk(2),
        { "id": 2, "kind": "start", "at": [0, 0], "next": 3 },
        finish(3),
        { "id": 4, "kind": "on_kill", "at": [0, 0], "monster": "wolf",
          "when": 7 },
        ask(7, json!({ "what": "hour", "op": "<", "value": 5 })),
        { "id": 5, "kind": "on_kill", "at": [0, 0], "monster": "wolf" },
        { "id": 6, "kind": "on_pickup", "at": [0, 0], "item": "pelt" },
    ]))]);
    let begin = |who: &Sandbox| {
        let view = who.view(&stories);
        (
            stories.on_kill(WOLF, &view, &mut |_| 0),
            stories.on_pickup(PELT, &view, &mut |_| 0),
        )
    };
    let mut who = Sandbox::default();
    assert_eq!(begin(&who), (vec![], vec![]));
    who = active(&stories, None);
    assert_eq!(begin(&who), (vec![entry(5)], vec![entry(6)]));
    who.hour = 3;
    assert_eq!(begin(&who).0, [entry(4), entry(5)]);
    let step = QuestStep::Finish(Outcome::Done);
    who.quests.change(&stories, TEST, step, |_| 0).unwrap();
    assert_eq!(begin(&who), (vec![], vec![]));
    let view = who.view(&stories);
    assert!(stories.on_pickup(FLOUR, &view, &mut |_| 0).is_empty());
}

/// A quest whose reward is an exchange that leads directly to the finish.
fn reward() -> Stories {
    stories(&[quest(json!([
        talk(2),
        { "id": 2, "kind": "exchange", "at": [0, 0], "take": [ { "item": "pelt", "count": 2 } ],
          "give_gold": 10, "ok": 3, "failed": 4 },
        finish(3),
        { "id": 4, "kind": "say", "at": [0, 0], "text": "Two pelts." },
        { "id": 5, "kind": "talk", "at": [0, 0], "who": "guard", "next": 6 },
        { "id": 6, "kind": "start", "at": [0, 0], "next": 2 },
    ]))])
}

#[test]
fn an_exchange_and_the_finish_after_it_are_one_effect() {
    let stories = reward();
    let mut who = active(&stories, None);
    let asked = begin(&stories, &who, 1);
    assert_eq!(
        asked.effects,
        [Effect::Exchange {
            story: TEST,
            exchange: Exchange {
                take: vec![(PELT, 2)],
                give_gold: 10,
                ..Exchange::default()
            },
            with: vec![Change::Quest(QuestStep::Finish(Outcome::Done))],
        }]
    );
    let run = asked.run.unwrap();
    assert_eq!(run.waits, Waits::Exchange);
    // Nothing that would finish it a second time.
    let ok = turn(&stories, &who, &run, Happened::ExchangeOk);
    assert_eq!((ok.run, ok.effects), (None, vec![Effect::Ended(None)]));
    let failed = turn(&stories, &who, &run, Happened::ExchangeFailed);
    assert!(matches!(failed.effects[..], [Effect::Line { .. }]));

    who.items.insert(PELT, 5);
    who.talk(&stories, BAKER);
    assert_eq!((who.gold, who.carried(PELT)), (10, 3));
    assert_eq!(who.quests.status(&stories, TEST).phase, Phase::Done);
    // The reward is given once, whatever leads to it.
    let again = who.talk(&stories, BAKER);
    let again: Vec<_> = again.effects().cloned().collect();
    assert_eq!(again, [fault(2, Reason::NotActive)]);
    let start = who.talk(&stories, GUARD);
    let start: Vec<_> = start.effects().cloned().collect();
    assert_eq!(start, [fault(6, Reason::AlreadyDone)]);
    assert_eq!((who.gold, who.carried(PELT)), (10, 3));
}

/// Something between the two: they are two effects.
#[test]
fn an_exchange_with_something_before_the_finish() {
    let stories = stories(&[quest(json!([
        talk(2),
        { "id": 2, "kind": "exchange", "at": [0, 0], "give_xp": 5, "ok": 3 },
        { "id": 3, "kind": "notify", "at": [0, 0], "text": "Thanks.", "next": 4 },
        finish(4),
    ]))]);
    let who = active(&stories, None);
    let asked = begin(&stories, &who, 1);
    assert!(matches!(&asked.effects[..], [Effect::Exchange { with, .. }] if with.is_empty()));
    let ok = turn(&stories, &who, &asked.run.unwrap(), Happened::ExchangeOk);
    assert!(matches!(
        ok.effects[..],
        [Effect::Notify(_), Effect::Quest { .. }, Effect::Ended(None)]
    ));
}

/// Everything directly after an exchange that changes what is stored.
#[test]
fn what_belongs_to_an_exchange() {
    let stage = |id: u16| {
        json!({ "id": id, "kind": "stage", "at": [0, 0], "text": "Go.",
            "objectives": [ { "kind": "collect", "target": "pelt", "count": 2 } ] })
    };
    let stories = stories(&[quest(json!([
        talk(2),
        { "id": 2, "kind": "set", "at": [0, 0], "var": 1, "op": "+", "value": 1, "next": 3 },
        { "id": 3, "kind": "exchange", "at": [0, 0],
          "give": [ { "item": "pelt", "count": 2 } ], "ok": 4, "failed": 8 },
        { "id": 4, "kind": "set", "at": [0, 0], "var": 1, "op": "+", "value": 5, "next": 5 },
        { "id": 5, "kind": "start", "at": [0, 0], "next": 6 },
        { "id": 6, "kind": "set", "at": [0, 0], "var": 2, "op": "=", "value": 3, "next": 7 },
        stage(7),
        { "id": 8, "kind": "set", "at": [0, 0], "var": 2, "op": "=", "value": 9 },
        { "id": 9, "kind": "talk", "at": [0, 0], "who": "guard", "next": 10 },
        { "id": 10, "kind": "exchange", "at": [0, 0], "give_xp": 1, "ok": 11 },
        { "id": 11, "kind": "set", "at": [0, 0], "var": 1, "op": "=", "value": 0, "next": 12 },
        { "id": 12, "kind": "say", "at": [0, 0], "text": "{var:1}" },
    ]))]);
    let mut who = Sandbox::default();
    who.vars.insert((TEST, VarId(1)), 10);
    let asked = begin(&stories, &who, 1);
    let var = |var, value| Change::SetVar {
        var: VarId(var),
        value,
    };
    let Some(Effect::Exchange { with, .. }) = asked.effects.last() else {
        panic!("{:?}", asked.effects);
    };
    let expected = [
        var(1, 16),
        Change::Quest(QuestStep::Start),
        var(2, 3),
        Change::Quest(QuestStep::Stage(NodeId(7))),
    ];
    assert_eq!(with[..], expected);
    let ok = turn(
        &stories,
        &who,
        &asked.run.clone().unwrap(),
        Happened::ExchangeOk,
    );
    assert_eq!((ok.run, ok.effects), (None, vec![Effect::Ended(None)]));
    assert_eq!(ok.visited, [4, 5, 6, 7].map(NodeId));
    let failed = turn(
        &stories,
        &who,
        &asked.run.unwrap(),
        Happened::ExchangeFailed,
    );
    assert_eq!(failed.visited, [NodeId(8)]);

    // The stage that is entered counts what the exchange gave.
    who.talk(&stories, BAKER);
    assert_eq!(who.quests.get(TEST).unwrap().counts, [2]);

    // It goes on with the first node of another kind.
    let talked = who.talk(&stories, GUARD);
    let line = |e: &Effect| matches!(e, Effect::Line { text, .. } if text == "0");
    assert!(talked.effects().any(line));

    // What is not possible afterwards is not begun: nothing is exchanged.
    let step = QuestStep::Finish(Outcome::Done);
    who.quests.change(&stories, TEST, step, |_| 0).unwrap();
    let refused = begin(&stories, &who, 1);
    assert_eq!(refused.effects.last(), Some(&fault(3, Reason::AlreadyDone)));
}

#[test]
fn quest_nodes_that_do_not_fit_the_state_end_the_run() {
    let stories = stories(&[quest(json!([
        talk(2),
        { "id": 2, "kind": "start", "at": [0, 0], "next": 3 },
        { "id": 3, "kind": "stage", "at": [0, 0], "text": "Go." },
        { "id": 4, "kind": "talk", "at": [0, 0], "who": "baker", "next": 3 },
        { "id": 5, "kind": "talk", "at": [0, 0], "who": "baker", "next": 6 },
        finish(6),
    ]))]);
    let new = Sandbox::default();
    for (from, node) in [(4, 3), (5, 6)] {
        let turn = begin(&stories, &new, from);
        assert_eq!(turn.effects, [fault(node, Reason::NotActive)]);
    }
    // A start of an active quest is passed over.
    let who = active(&stories, None);
    let step = QuestStep::Stage(NodeId(3));
    let stage = Effect::Quest { story: TEST, step };
    let turn = begin(&stories, &who, 1);
    assert_eq!(turn.effects, [stage, Effect::Ended(None)]);
}

/// What was stored may not fit the stories that are loaded later.
#[test]
fn a_run_of_a_story_that_is_gone_ends() {
    let stories = reward();
    let who = Sandbox::default();
    for (story, node, waits) in [
        (9, 1, Waits::Continue),
        (1, 99, Waits::Continue),
        (1, 2, Waits::Continue),
    ] {
        let run = Run {
            story: StoryId(story),
            node: NodeId(node),
            who: Some(BAKER),
            waits,
        };
        let turn = turn(&stories, &who, &run, Happened::Continued);
        assert_eq!(turn.run, None);
        assert!(
            matches!(turn.effects[..], [Effect::Ended(Some(fault))] if fault.reason == Reason::Missing)
        );
    }
}

// --------------------------------------------------------------- quests ---

fn hunt(repeatable: bool) -> Stories {
    let mut story = quest(json!([
        talk(2),
        { "id": 2, "kind": "start", "at": [0, 0], "next": 3 },
        { "id": 3, "kind": "stage", "at": [0, 0], "text": "Go.", "objectives": [
            { "kind": "kill", "target": "wolf", "count": 2 },
            { "kind": "collect", "target": "pelt", "count": 3 },
            { "kind": "talk", "target": "guard" },
            { "kind": "reach", "target": "gate" } ], "done": 4 },
        { "id": 4, "kind": "stage", "at": [0, 0], "text": "Bring them.", "objectives": [
            { "kind": "collect", "target": "pelt", "count": 3 } ], "done": 5 },
        { "id": 5, "kind": "notify", "at": [0, 0], "text": "All there." },
        { "id": 6, "kind": "talk", "at": [0, 0], "who": "baker", "topic": "Done", "next": 7,
          "during": { "stage": 4, "ready": true } },
        finish(7),
    ]));
    story["quest"]["repeatable"] = json!(repeatable);
    stories(&[story])
}

#[test]
fn objectives_are_counted() {
    let stories = hunt(false);
    let mut book = active(&stories, Some(3)).quests;
    let counts = |book: &QuestBook| book.get(TEST).unwrap().counts.clone();
    assert_eq!(counts(&book), [0, 0, 0, 0]);

    let one = book.happened(&stories, Event::Killed(WOLF));
    let progress = one.progress[0];
    assert_eq!((one.progress.len(), one.ready.len()), (1, 0));
    assert_eq!((progress.story, progress.stage), (TEST, NodeId(3)));
    assert_eq!(
        (progress.objective, progress.count, progress.needed),
        (0, 1, 2)
    );
    book.happened(&stories, Event::Killed(WOLF));
    // Not more than needed, and nothing to tell about it.
    assert_eq!(
        book.happened(&stories, Event::Killed(WOLF)),
        Default::default()
    );

    // What is collected can be lost again.
    let carries = |now| Event::Carries { item: PELT, now };
    book.happened(&stories, carries(5));
    assert_eq!(counts(&book), [2, 3, 0, 0]);
    book.happened(&stories, carries(1));
    assert_eq!(counts(&book), [2, 1, 0, 0]);

    book.happened(&stories, Event::Talked(BAKER));
    book.happened(&stories, Event::Talked(GUARD));
    book.happened(&stories, Event::Reached(GATE));
    assert_eq!(counts(&book), [2, 1, 1, 1]);
    assert!(!book.status(&stories, TEST).ready);
    // The last one completes the stage, once.
    assert_eq!(book.happened(&stories, carries(3)).ready, [entry(3)]);
    assert!(book.status(&stories, TEST).ready);
    assert_eq!(book.happened(&stories, carries(4)).ready, []);

    let stored = serde_json::to_string(&book).unwrap();
    assert_eq!(serde_json::from_str::<QuestBook>(&stored).unwrap(), book);
}

#[test]
fn a_stage_can_be_ready_from_the_beginning() {
    let stories = hunt(false);
    let mut book = active(&stories, Some(3)).quests;
    let step = QuestStep::Stage(NodeId(4));
    let enter = |book: &mut QuestBook, has: u32| book.change(&stories, TEST, step, |_| has);
    assert_eq!(enter(&mut book, 2), Ok(None));
    assert_eq!(book.get(TEST).unwrap().counts, [2]);
    assert_eq!(enter(&mut book, 70000), Ok(Some(entry(4))));
    assert_eq!(book.get(TEST).unwrap().counts, [3]);
}

#[test]
fn start_stage_and_finish() {
    use QuestStep::{Finish, Stage, Start};
    for repeatable in [false, true] {
        let stories = hunt(repeatable);
        let mut book = QuestBook::default();
        let mut change = |step| {
            let result = book.change(&stories, TEST, step, |_| 0);
            (result, book.get(TEST).cloned().unwrap_or_default())
        };
        let quest = |phase| Quest {
            phase,
            ..Quest::default()
        };
        let stage = Stage(NodeId(3));
        let refused = Err(Reason::NotActive);
        assert_eq!(change(stage), (refused, quest(Phase::None)));
        assert_eq!(change(Finish(Outcome::Done)), (refused, quest(Phase::None)));
        assert_eq!(change(Start), (Ok(None), quest(Phase::Active)));
        let missing = Err(Reason::Missing);
        assert_eq!(change(Stage(NodeId(5))), (missing, quest(Phase::Active)));
        let in_stage = Quest {
            phase: Phase::Active,
            stage: Some(NodeId(3)),
            counts: vec![0; 4],
        };
        assert_eq!(change(stage), (Ok(None), in_stage.clone()));
        // Ignored: it does not go back to the beginning.
        assert_eq!(change(Start), (Ok(None), in_stage));
        // A failed quest can always be tried again.
        assert_eq!(change(Finish(Outcome::Failed)).1, quest(Phase::Failed));
        assert_eq!(change(Start), (Ok(None), quest(Phase::Active)));
        assert_eq!(change(Finish(Outcome::Done)).1, quest(Phase::Done));
        assert_eq!(change(Finish(Outcome::Done)).0, refused);
        let again = change(Start);
        if repeatable {
            assert_eq!(again, (Ok(None), quest(Phase::Active)));
        } else {
            assert_eq!(again, (Err(Reason::AlreadyDone), quest(Phase::Done)));
        }
    }
}

/// The story was changed after the character entered the stage.
#[test]
fn stored_quests_that_do_not_fit_do_no_harm() {
    let stories = hunt(false);
    let quest = |stage, counts: &[u16]| Quest {
        phase: Phase::Active,
        stage: Some(NodeId(stage)),
        counts: counts.to_vec(),
    };
    for (id, quest) in [
        (1, quest(3, &[1])),
        (1, quest(3, &[9; 9])),
        (1, quest(5, &[1])),
        (1, quest(99, &[1])),
        (9, quest(3, &[1])),
    ] {
        let mut book = QuestBook::from_iter([(StoryId(id), quest)]);
        for event in [Event::Killed(WOLF), Event::Talked(GUARD)] {
            book.happened(&stories, event);
        }
        book.status(&stories, StoryId(id));
        assert_eq!(book.iter().count(), 1);
    }
}

// ---------------------------------------------------------- revision 2 ---

/// `and`, `or` and `not`, over every combination of three checks.
#[test]
fn logic_trees() {
    let has = |id, var: u16| {
        ask(
            id,
            json!({ "what": "var", "var": var, "op": "!=", "value": 0 }),
        )
    };
    // (1 and 2) or not (gold and 2); 2 is attached to both.
    let stories = stories(&[quest(json!([
        { "id": 1, "kind": "talk", "at": [0, 0], "who": "baker", "when": 10 },
        gate(10, "or", &[11, 12]),
        gate(11, "and", &[20, 21]),
        gate(12, "not", &[13]),
        gate(13, "and", &[22, 21]),
        has(20, 1),
        has(21, 2),
        ask(22, json!({ "what": "gold", "op": ">", "value": 0 })),
    ]))]);
    for bits in 0..8 {
        let bit = |n: u8| i32::from(bits >> n & 1 == 1);
        let mut who = Sandbox {
            gold: bit(2) as u64,
            ..Sandbox::default()
        };
        who.vars.insert((TEST, VarId(1)), bit(0));
        who.vars.insert((TEST, VarId(2)), bit(1));
        let (one, two, gold) = (bit(0) == 1, bit(1) == 1, bit(2) == 1);
        let expected = (one && two) || !(gold && two);
        let talk = stories.talk(BAKER, &who.view(&stories), &mut |_| 0);
        assert_eq!(talk == Talk::Begin(entry(1)), expected, "{bits:b}");

        let story = stories.get(TEST).unwrap();
        let answers = story.answers(&who.view(&stories), &mut |_| 0);
        let answers: Vec<_> = answers.into_iter().map(|(id, yes)| (id.0, yes)).collect();
        let and = (gold && two, one && two);
        assert_eq!(
            answers,
            [
                (10, expected),
                (11, and.1),
                (12, !and.0),
                (13, and.0),
                (20, one),
                (21, two),
                (22, gold)
            ]
        );
    }
}

/// Without that, twenty of these would be a million rolls, and `a or not a`
/// could be false.
#[test]
fn a_box_is_asked_once_for_each_condition() {
    let mut nodes =
        vec![json!({ "id": 1, "kind": "talk", "at": [0, 0], "who": "baker", "when": 10 })];
    nodes.extend((10..30).map(|id| gate(id, "and", &[id + 1, id + 1])));
    nodes.push(ask(30, json!({ "what": "chance", "value": 50 })));
    let stories = stories(&[quest(json!(nodes))]);
    let who = Sandbox::default();
    let mut rolls = 0;
    let mut dice = |_| {
        rolls += 1;
        0
    };
    assert_ne!(
        stories.talk(BAKER, &who.view(&stories), &mut dice),
        Talk::Nothing
    );
    assert_eq!(rolls, 1);
}

#[test]
fn entries_belong_to_a_part_of_the_quest() {
    let talk = |id: u16, topic: &str, during: Value| json!({ "id": id, "kind": "talk", "at": [0, 0], "who": "baker", "topic": topic, "during": during });
    let kill = |id: u16, during: Value| json!({ "id": id, "kind": "on_kill", "at": [0, 0], "monster": "wolf", "during": during });
    let mut story = quest(json!([
        talk(1, "always", json!("always")),
        talk(2, "before", json!("before")),
        talk(3, "active", json!("active")),
        talk(4, "in", json!({ "stage": 10 })),
        talk(5, "ready", json!({ "stage": 10, "ready": true })),
        talk(6, "done", json!("done")),
        talk(7, "failed", json!("failed")),
        kill(8, json!("done")),
        kill(9, json!({ "stage": 10, "ready": true })),
        { "id": 10, "kind": "stage", "at": [0, 0], "text": "Go.",
          "objectives": [ { "kind": "kill", "target": "wolf" } ] },
        { "id": 11, "kind": "stage", "at": [0, 0], "text": "Go." },
        { "id": 12, "kind": "talk", "at": [0, 0], "who": "guard", "next": 13 },
        { "id": 13, "kind": "start", "at": [0, 0], "next": 10 },
        { "id": 14, "kind": "talk", "at": [0, 0], "who": "guard", "next": 11 },
    ]));
    story["quest"]["requires"] = json!(["other"]);
    let mut other = quest(json!([
        { "id": 1, "kind": "talk", "at": [0, 0], "who": "merchant", "next": 2 },
        { "id": 2, "kind": "start", "at": [0, 0], "next": 3 },
        finish(3),
    ]));
    other["id"] = json!(7);
    other["key"] = json!("other");
    let stories = stories(&[story, other]);
    let offered = |who: &Sandbox| {
        let view = who.view(&stories);
        let topics = match stories.talk(BAKER, &view, &mut |_| 0) {
            Talk::Choose(topics) => topics.into_iter().map(|t| t.entry.node.0).collect(),
            Talk::Begin(entry) => vec![entry.node.0],
            Talk::Nothing => vec![],
        };
        let kills = stories.on_kill(WOLF, &view, &mut |_| 0);
        (topics, kills.iter().map(|e| e.node.0).collect::<Vec<_>>())
    };
    let mut who = Sandbox::default();
    assert_eq!(offered(&who), (vec![1], vec![]));
    let refused = who.quests.change(&stories, TEST, QuestStep::Start, |_| 0);
    assert_eq!(refused, Err(Reason::Requires));
    assert_eq!(
        begin(&stories, &who, 12).effects,
        [fault(13, Reason::Requires)]
    );

    // A quest that is active is not done.
    let mut other = |step| {
        who.quests
            .change(&stories, StoryId(7), step, |_| 0)
            .unwrap()
    };
    other(QuestStep::Start);
    assert_eq!(offered(&who), (vec![1], vec![]));
    let mut other = |step| {
        who.quests
            .change(&stories, StoryId(7), step, |_| 0)
            .unwrap()
    };
    other(QuestStep::Finish(Outcome::Done));
    assert_eq!(offered(&who), (vec![1, 2], vec![]));

    let change = |who: &mut Sandbox, step| {
        who.quests.change(&stories, TEST, step, |_| 0).unwrap();
        offered(who)
    };
    assert_eq!(change(&mut who, QuestStep::Start), (vec![1, 3], vec![]));
    let stage = QuestStep::Stage(NodeId(10));
    assert_eq!(change(&mut who, stage), (vec![1, 3, 4], vec![]));
    who.quests.happened(&stories, Event::Killed(WOLF));
    assert_eq!(offered(&who), (vec![1, 3, 4, 5], vec![9]));
    let due = |who: &Sandbox, node| stories.is_due(entry(node), &who.view(&stories));
    assert!(due(&who, 9) && due(&who, 10) && !due(&who, 8) && !due(&who, 4));
    let stage = QuestStep::Stage(NodeId(11));
    assert_eq!(change(&mut who, stage), (vec![1, 3], vec![]));
    assert!(!due(&who, 9) && !due(&who, 10));
    let failed = QuestStep::Finish(Outcome::Failed);
    assert_eq!(change(&mut who, failed), (vec![1, 2, 7], vec![]));
    change(&mut who, QuestStep::Start);
    let done = QuestStep::Finish(Outcome::Done);
    // It is not offered again.
    assert_eq!(change(&mut who, done), (vec![1, 6], vec![8]));
}

#[test]
fn why_an_entry_is_not_offered() {
    let talk = |id: u16, during: Value| json!({ "id": id, "kind": "talk", "at": [0, 0], "who": "baker", "during": during });
    let mut story = quest(json!([
        talk(1, json!("before")),
        talk(2, json!({ "stage": 10, "ready": true })),
        talk(3, json!("done")),
        { "id": 4, "kind": "talk", "at": [0, 0], "who": "baker", "when": 5 },
        ask(5, json!({ "what": "gold", "op": ">", "value": 0 })),
        { "id": 6, "kind": "talk", "at": [0, 0], "who": "guard", "next": 7 },
        { "id": 7, "kind": "start", "at": [0, 0], "next": 10 },
        { "id": 10, "kind": "stage", "at": [0, 0], "text": "Go.",
          "objectives": [ { "kind": "kill", "target": "wolf" } ] },
    ]));
    story["quest"]["requires"] = json!(["other"]);
    let mut other = quest(json!([finish(1)]));
    other["id"] = json!(7);
    other["key"] = json!("other");
    let stories = stories(&[story, other]);
    let why = |who: &Sandbox| {
        let story = stories.get(TEST).unwrap();
        let view = who.view(&stories);
        [1, 2, 3, 4, 5].map(|id| story.why_not(NodeId(id), &view, &mut |_| 0))
    };
    use story::WhyNot::*;
    let mut who = Sandbox::default();
    let required = Some(Requires(StoryId(7)));
    assert_eq!(
        why(&who),
        [
            required,
            Some(NotActive),
            Some(NotDone),
            Some(Condition),
            None
        ]
    );
    who.gold = 1;
    let mut step = |story, step| {
        who.quests.change(&stories, story, step, |_| 0).unwrap();
        why(&who)
    };
    step(StoryId(7), QuestStep::Start);
    step(StoryId(7), QuestStep::Finish(Outcome::Done));
    let active = step(TEST, QuestStep::Start);
    assert_eq!(
        active,
        [Some(Active), Some(OtherStage), Some(NotDone), None, None]
    );
    assert_eq!(step(TEST, QuestStep::Stage(NodeId(10)))[1], Some(NotReady));
    let done = step(TEST, QuestStep::Finish(Outcome::Done));
    assert_eq!(done, [Some(Over), Some(NotActive), None, None, None]);
}

#[test]
fn a_repeatable_quest_is_offered_again() {
    let mut story = quest(json!([
        { "id": 1, "kind": "talk", "at": [0, 0], "who": "baker", "during": "before", "next": 2 },
        { "id": 2, "kind": "start", "at": [0, 0], "next": 3 },
        finish(3),
    ]));
    for repeatable in [false, true] {
        story["quest"]["repeatable"] = json!(repeatable);
        let stories = stories(std::slice::from_ref(&story));
        let mut who = Sandbox::default();
        who.talk(&stories, BAKER);
        assert_eq!(who.quests.get(TEST).unwrap().phase, Phase::Done);
        let offered = stories.talk(BAKER, &who.view(&stories), &mut |_| 0);
        assert_eq!(offered != Talk::Nothing, repeatable);
    }
}

#[test]
fn counts_of_objectives() {
    let stories = stories(&[quest(json!([
        { "id": 1, "kind": "talk", "at": [0, 0], "who": "baker", "when": 2 },
        ask(2, json!({ "what": "objective", "objective": 2, "op": ">=", "value": 2 })),
        { "id": 3, "kind": "stage", "at": [0, 0], "text": "Go.", "objectives": [
            { "kind": "reach", "target": "gate" }, { "kind": "kill", "target": "wolf", "count": 3 } ] },
        { "id": 4, "kind": "stage", "at": [0, 0], "text": "Go." },
        { "id": 5, "kind": "talk", "at": [0, 0], "who": "guard", "next": 6 },
        { "id": 6, "kind": "start", "at": [0, 0], "next": 3 },
        { "id": 7, "kind": "talk", "at": [0, 0], "who": "guard", "next": 4 },
    ]))]);
    let holds =
        |who: &Sandbox| stories.talk(BAKER, &who.view(&stories), &mut |_| 0) != Talk::Nothing;
    assert!(!holds(&Sandbox::default()));
    let mut who = active(&stories, Some(3));
    who.kill(&stories, WOLF);
    assert!(!holds(&who));
    who.kill(&stories, WOLF);
    assert!(holds(&who));
    who.quests
        .change(&stories, TEST, QuestStep::Stage(NodeId(4)), |_| 0)
        .unwrap();
    assert!(!holds(&who));
}
