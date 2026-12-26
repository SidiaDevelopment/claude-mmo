//! What value boxes give while a story runs.

mod common;

use common::*;
use serde_json::{json, Value};
use story::{
    advance, Change, Effect, Entry, Exchange, Fault, Happened, NodeId, Reason, Run, Sandbox,
    Stories, StoryId, Talk, Turn, Value as Gives, VarId, Waits, MAX_DEPTH,
};

const TEST: StoryId = StoryId(1);

/// A conversation with the baker that begins with these nodes, at node 2.
fn told(nodes: Value) -> Stories {
    let talk = node(1, "talk", json!({ "who": "baker", "next": 2 }));
    stories(&[quest(json!([talk, nodes]))])
}

fn run() -> Run {
    let entry = Entry {
        story: TEST,
        node: NodeId(1),
    };
    Run::talk(entry, BAKER)
}

/// One turn with dice that roll these numbers, and then no more.
fn turn(stories: &Stories, who: &Sandbox, run: &Run, happened: Happened, rolls: &[u32]) -> Turn {
    let mut rolls = rolls.iter();
    let mut dice = |sides: u32| {
        let rolled = *rolls.next().expect("one roll too many");
        assert!(rolled < sides, "{rolled} of {sides}");
        rolled
    };
    let turn = advance(stories, run, happened, &who.view(stories), &mut dice).unwrap();
    assert_eq!(rolls.len(), 0, "a roll too few");
    turn
}

fn begin(stories: &Stories, who: &Sandbox, rolls: &[u32]) -> Turn {
    turn(stories, who, &run(), Happened::Begun, rolls)
}

fn with_var(value: i32) -> Sandbox {
    let mut who = Sandbox::default();
    who.vars.insert((TEST, VarId(1)), value);
    who
}

fn texts(turn: &Turn) -> Vec<&str> {
    let texts = turn.effects.iter().filter_map(|effect| match effect {
        Effect::Line { text, .. } | Effect::Notify(text) => Some(text.as_str()),
        _ => None,
    });
    texts.collect()
}

/// What the exchange of a turn takes and gives.
fn exchange(turn: &Turn) -> &Exchange {
    let Some(Effect::Exchange { exchange, .. }) = turn.effects.last() else {
        panic!("{:?}", turn.effects);
    };
    exchange
}

fn var_1() -> Value {
    node(90, "var", json!({ "var": 1 }))
}

fn math(id: u16, a: impl Into<Value>, op: &str, b: impl Into<Value>) -> Value {
    let (a, b) = (a.into(), b.into());
    node(id, "math", json!({ "a": a, "op": op, "b": b }))
}

#[test]
fn arithmetic() {
    let stories = told(json!([
        node(
            2,
            "notify",
            json!({ "text": "{box:3} {box:4} {box:5} {box:6} {box:7}" })
        ),
        math(3, from(90), "+", 2),
        math(4, from(90), "-", 2),
        math(5, from(90), "*", from(90)),
        math(6, from(90), "min", 2),
        math(7, from(90), "max", 2),
        var_1(),
    ]));
    for (var, expected) in [(5, "7 3 25 2 5"), (-3, "-1 -5 9 -3 2")] {
        let turn = begin(&stories, &with_var(var), &[]);
        assert_eq!(texts(&turn), [expected]);
    }
}

/// Numbers stop at the ends of what fits, whatever is multiplied.
#[test]
fn nothing_overflows() {
    let mut nodes = vec![
        var_1(),
        node(3, "set", json!({ "var": 2, "op": "=", "value": from(20) })),
        node(2, "notify", json!({ "text": "{box:20}", "next": 3 })),
        math(10, from(90), "*", from(90)),
    ];
    nodes.extend((11..20).map(|id| math(id, from(id - 1), "*", from(id - 1))));
    nodes.push(math(20, from(19), "*", from(90)));
    let stories = told(json!(nodes));
    for (var, long, short) in [
        (i32::MAX, i64::MAX, i32::MAX),
        (i32::MIN, i64::MIN, i32::MIN),
    ] {
        let turn = begin(&stories, &with_var(var), &[]);
        assert_eq!(texts(&turn), [long.to_string()]);
        let set = Effect::SetVar {
            story: TEST,
            var: VarId(2),
            value: short,
        };
        assert!(turn.effects.contains(&set), "{:?}", turn.effects);
    }
}

#[test]
fn a_computed_reward() {
    let stories = told(json!([
        node(
            2,
            "exchange",
            json!({
            "take": [ { "item": from(80), "count": from(90) } ],
            "give": [ { "item": "flour", "count": from(3) } ],
            "give_gold": from(5), "give_xp": 7 })
        ),
        node(80, "item", json!({ "item": "pelt" })),
        math(3, from(90), "-", 1),
        math(4, from(90), "*", 10),
        math(5, 40, "+", from(6)),
        math(6, from(4), "min", 50),
        var_1(),
    ]));
    let given = |var| exchange(&begin(&stories, &with_var(var), &[])).clone();
    let expected = |var: u16, gold| Exchange {
        take: vec![(PELT, var)],
        give: vec![(FLOUR, var - 1)],
        give_gold: gold,
        give_xp: 7,
        ..Exchange::default()
    };
    assert_eq!(given(3), expected(3, 70));
    assert_eq!(given(9), expected(9, 90));
    // None of an item is no part of the exchange.
    assert_eq!(given(1).give, []);
}

/// What is out of range is used as the nearest possible, and reported.
#[test]
fn impossible_amounts() {
    let stories = told(json!([
        node(
            2,
            "exchange",
            json!({
            "give": [ { "item": "flour", "count": from(3) } ], "give_gold": from(3), "give_xp": 1 })
        ),
        math(3, from(90), "*", 10_000),
        var_1(),
    ]));
    let report = |was, used| {
        Effect::Report(Fault {
            story: TEST,
            node: NodeId(2),
            reason: Reason::Amount { was, used },
        })
    };
    let low = begin(&stories, &with_var(-1), &[]);
    assert_eq!(
        low.effects[..2],
        [report(-10_000, 0), report(-10_000, 0)],
        "{low:?}"
    );
    let given = exchange(&low);
    assert_eq!(
        (given.give.len(), given.give_gold, given.give_xp),
        (0, 0, 1)
    );

    let some = begin(&stories, &with_var(7), &[]);
    let given = exchange(&some);
    assert_eq!(some.effects[0], report(70_000, 65_535));
    assert_eq!(some.effects.len(), 2);
    assert_eq!(
        (&*given.give, given.give_gold),
        (&[(FLOUR, 65_535)][..], 70_000)
    );

    let much = begin(&stories, &with_var(1_000_000), &[]);
    assert_eq!(much.effects[1], report(10_000_000_000, 4_294_967_295));
    // It is no end: the run waits for the exchange.
    assert_eq!(much.run.unwrap().waits, Waits::Exchange);
}

/// One roll for the whole run, for all that ask, also after a wait.
#[test]
fn a_roll_stays_the_same() {
    let stories = told(json!([
        node(2, "say", json!({ "text": "{box:3} or {box:3}", "next": 4 })),
        node(3, "roll", json!({ "from": 1, "to": from(5) })),
        node(5, "number", json!({ "value": 6 })),
        node(
            4,
            "exchange",
            json!({ "give_gold": from(3), "give_xp": from(3), "ok": 6 })
        ),
        node(6, "say", json!({ "text": "{box:3}, {box:7}", "next": 8 })),
        node(7, "roll", json!({ "from": 1, "to": 6 })),
        node(8, "branch", json!({ "when": 20, "yes": 9 })),
        compare(
            20,
            ("math", json!({ "a": from(3), "op": "+", "b": 0 })),
            "=",
            4
        ),
        node(9, "notify", json!({ "text": "{box:7}" })),
    ]));
    let who = Sandbox::default();
    let first = begin(&stories, &who, &[3]);
    assert_eq!(texts(&first), ["4 or 4"]);
    // Stored in between, as the server does it.
    let run = first.run.unwrap();
    let stored = serde_json::to_string(&run).unwrap();
    let run: Run = serde_json::from_str(&stored).unwrap();
    let asked = turn(&stories, &who, &run, Happened::Continued, &[]);
    assert_eq!(
        (exchange(&asked).give_gold, exchange(&asked).give_xp),
        (4, 4)
    );
    let run = asked.run.unwrap();
    let after = turn(&stories, &who, &run, Happened::ExchangeOk, &[1]);
    assert_eq!(texts(&after), ["4, 2"]);
    let last = turn(
        &stories,
        &who,
        &after.run.unwrap(),
        Happened::Continued,
        &[],
    );
    assert_eq!(texts(&last), ["2"]);
    // The next conversation rolls again.
    assert_eq!(texts(&begin(&stories, &who, &[5])), ["6 or 6"]);
}

/// Numbers that come from elsewhere can be in any order.
#[test]
fn a_roll_between_any_numbers() {
    let stories = told(json!([
        node(2, "notify", json!({ "text": "{box:3}" })),
        node(3, "roll", json!({ "from": from(90), "to": 3 })),
        var_1(),
    ]));
    for (var, rolled, expected) in [(1, 2, "3"), (5, 0, "3"), (5, 2, "5"), (3, 0, "3")] {
        let turn = begin(&stories, &with_var(var), &[rolled]);
        assert_eq!(texts(&turn), [expected]);
    }
}

/// A `chance` is asked once for a pin, and anew for the next.
#[test]
fn a_chance_for_each_pin() {
    let stories = told(json!([
        node(2, "branch", json!({ "when": 20, "yes": 3 })),
        node(3, "branch", json!({ "when": 24, "yes": null, "no": 4 })),
        node(4, "notify", json!({ "text": "Yes, then no." })),
        // Asked by both, but one roll.
        gate(20, "and", &[21, 22]),
        gate(21, "or", &[24]),
        gate(22, "not", &[23]),
        gate(23, "not", &[24]),
        node(24, "chance", json!({ "percent": from(25) })),
        math(25, from(90), "*", 10),
        var_1(),
    ]));
    let turn = begin(&stories, &with_var(3), &[29, 30]);
    assert_eq!(texts(&turn), ["Yes, then no."]);
    // Never and always.
    begin(&stories, &with_var(-5), &[0]);
    assert_eq!(texts(&begin(&stories, &with_var(20), &[99, 99])), [""; 0]);
}

/// What follows an exchange is decided with it, and so sees what it leaves.
#[test]
fn a_set_together_with_an_exchange() {
    let set = |id, var, value, next: Option<u16>| {
        node(
            id,
            "set",
            json!({ "var": var, "op": "=", "value": from(value), "next": next }),
        )
    };
    let stories = told(json!([
        node(
            2,
            "exchange",
            json!({ "take": [ { "item": "pelt", "count": 2 } ],
            "take_gold": 5, "give_gold": from(10), "ok": 3 })
        ),
        set(3, 1, 11, Some(4)),
        set(4, 2, 12, None),
        node(10, "roll", json!({ "from": 1, "to": 6 })),
        math(11, from(13), "+", from(10)),
        node(12, "carried", json!({ "item": "pelt" })),
        node(13, "gold", json!({})),
    ]));
    let mut who = Sandbox {
        gold: 20,
        ..Sandbox::default()
    };
    who.items.insert(PELT, 3);
    let turn = begin(&stories, &who, &[2]);
    let Some(Effect::Exchange { exchange, with, .. }) = turn.effects.last() else {
        panic!("{turn:?}");
    };
    assert_eq!((exchange.take_gold, exchange.give_gold), (5, 3));
    let set = |var, value| Change::SetVar {
        var: VarId(var),
        value,
    };
    // 20 - 5 + 3, and 3 for the roll.
    assert_eq!(*with, [set(1, 21), set(2, 1)]);
}

/// For the editor: all boxes at once, with what the run has rolled.
#[test]
fn the_values_of_all_boxes() {
    let stories = told(json!([
        node(2, "say", json!({ "text": "{box:3}", "speaker": from(8) })),
        node(3, "roll", json!({ "from": 1, "to": 6 })),
        node(4, "roll", json!({ "from": 1, "to": 6 })),
        math(5, from(4), "+", from(3)),
        node(7, "item", json!({ "item": "pelt" })),
        node(8, "person", json!({ "person": "guard" })),
        node(9, "monster", json!({ "monster": "wolf" })),
        node(6, "is", json!({ "what": "weather", "value": "rain" })),
        node(10, "on_kill", json!({ "monster": from(9), "when": 6 })),
        node(11, "on_pickup", json!({ "item": from(7), "next": 12 })),
        node(12, "notify", json!({ "text": "{box:5}" })),
    ]));
    let who = Sandbox::default();
    let run = begin(&stories, &who, &[1]).run.unwrap();
    let story = stories.by_key("test").unwrap();
    let values = |run| {
        let values = story.values(&who.view(&stories), run, &mut |_| 4);
        values.into_iter().map(|(id, value)| (id.0, value))
    };
    let expected = |third, fifth| {
        [
            (3, Gives::Number(third)),
            (4, Gives::Number(5)),
            (5, Gives::Number(fifth)),
            (6, Gives::Yes(false)),
            (7, Gives::Item(PELT)),
            (8, Gives::Person(GUARD)),
            (9, Gives::Monster(WOLF)),
        ]
    };
    assert_eq!(values(None).collect::<Vec<_>>(), expected(5, 10));
    assert_eq!(values(Some(&run)).collect::<Vec<_>>(), expected(2, 7));
}

/// A box that many use is worked out once: or this would take forever.
#[test]
fn shared_boxes_are_cheap() {
    let last = MAX_DEPTH as u16 + 9;
    let mut nodes = vec![
        node(2, "notify", json!({ "text": "{box:10}" })),
        node(last, "number", json!({ "value": 1 })),
    ];
    nodes.extend((10..last).map(|id| math(id, from(id + 1), "+", from(id + 1))));
    let stories = told(json!(nodes));
    let turn = begin(&stories, &Sandbox::default(), &[]);
    assert_eq!(texts(&turn), [(1_u64 << (MAX_DEPTH - 1)).to_string()]);
}

/// Topics can show numbers, and the condition of an entry can compare them.
#[test]
fn before_a_run_begins() {
    let talk = |id: u16, when: Option<u16>| {
        let topic = format!("{id}: {{box:20}}");
        node(
            id,
            "talk",
            json!({ "who": from(30), "topic": topic, "when": when }),
        )
    };
    let stories = stories(&[quest(json!([
        talk(1, None),
        talk(2, None),
        talk(3, Some(21)),
        node(30, "person", json!({ "person": "baker" })),
        math(20, from(90), "*", 2),
        node(21, "compare", json!({ "a": from(20), "op": ">", "b": 8 })),
        var_1(),
    ]))]);
    let topics = |var| {
        let who = with_var(var);
        let talk = stories.talk(BAKER, &who.view(&stories), &mut |_| 0);
        let Talk::Choose(topics) = talk else {
            panic!("{talk:?}");
        };
        topics
            .into_iter()
            .map(|topic| topic.text)
            .collect::<Vec<_>>()
    };
    assert_eq!(topics(4), ["1: 8", "2: 8"]);
    assert_eq!(topics(5), ["1: 10", "2: 10", "3: 10"]);
}
