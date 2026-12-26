//! What happens around a character: areas, objects, escorts, time, regard, the
//! party, and the marks above people.

mod common;

use common::{
    compare, from, names, node, quest, read, stories, BAKER, CAMP, FLOUR, GATE, GUARD, TRAP, WOLF,
};
use ids::{AreaId, PersonId};
use serde_json::{json, Value};
use story::{
    check, By, Effect, Entry, Escort, Happened, Mark, NodeId, Phase, Place, QuestStep, Sandbox,
    Stories, StoryId, Talked, VarId, MAX_REGARD,
};

const TEST: StoryId = StoryId(1);
const GUARD_ID: PersonId = PersonId(2);

/// The kinds of all errors and warnings of a story.
fn said(story: &Value) -> Vec<String> {
    let problems = check(&read(story), &names());
    problems.iter().map(ToString::to_string).collect()
}

#[track_caller]
fn one(story: &Value, expected: &str) {
    let said = said(story);
    assert!(said.len() == 1 && said[0].contains(expected), "{said:#?}");
}

/// The quest begins at the baker's and is at once in the stage 3, whose
/// `done` tells 4.
fn staged(stage: Value, more: Value) -> Value {
    let mut fields = json!({ "text": "Do it.", "done": 4 });
    let own = stage.as_object().unwrap().clone();
    fields.as_object_mut().unwrap().extend(own);
    quest(json!([
        node(
            1,
            "talk",
            json!({ "who": "baker", "during": "before", "next": 2 })
        ),
        node(2, "start", json!({ "next": 3 })),
        node(3, "stage", fields),
        node(4, "finish", json!({ "outcome": "done" })),
        more,
    ]))
}

fn told(talked: &Talked) -> Vec<String> {
    let texts = talked.effects().filter_map(|effect| match effect {
        Effect::Notify(text) => Some(text.clone()),
        Effect::Line { text, .. } => Some(text.clone()),
        Effect::Ended(Some(fault)) | Effect::Report(fault) => panic!("{fault}"),
        _ => None,
    });
    texts.collect()
}

fn state(who: &Sandbox) -> (Phase, Option<u16>) {
    let quest = who.quests.get(TEST).cloned().unwrap_or_default();
    (quest.phase, quest.stage.map(|stage| stage.0))
}

fn begun(stories: &Stories) -> Sandbox {
    let mut who = Sandbox::default();
    who.talk(stories, BAKER);
    assert_eq!(state(&who), (Phase::Active, Some(3)));
    who
}

#[test]
fn areas_and_objects_begin_runs() {
    let notify = |id, text| node(id, "notify", json!({ "text": text }));
    let stories = stories(&[staged(
        json!({ "objectives": [{ "kind": "kill", "target": "wolf" }] }),
        json!([
            node(10, "on_enter", json!({ "area": "camp", "next": 11 })),
            notify(11, "You smell smoke."),
            node(
                12,
                "on_use",
                json!({ "object": "trap", "during": "always", "next": 13 })
            ),
            notify(13, "Click."),
        ]),
    )]);
    let mut who = Sandbox::default();
    assert_eq!(told(&who.enter(&stories, CAMP)), [""; 0]);
    assert_eq!(told(&who.use_object(&stories, TRAP)), ["Click."]);
    let mut who = begun(&stories);
    assert_eq!(told(&who.enter(&stories, CAMP)), ["You smell smoke."]);
    assert_eq!(told(&who.enter(&stories, AreaId(2))), [""; 0]);
}

#[test]
fn reaching_and_using_are_objectives() {
    let objectives = json!([
        { "kind": "reach", "target": "gate" },
        { "kind": "reach", "target": "camp" },
        { "kind": "use", "target": "trap", "count": 2 },
    ]);
    let stories = stories(&[staged(json!({ "objectives": objectives }), json!([]))]);
    let useful = |who: &Sandbox| stories.is_useful(TRAP, &who.view(&stories), &mut |_| 0);
    assert!(!useful(&Sandbox::default()));
    let mut who = begun(&stories);
    who.reach(&stories, GATE);
    who.enter(&stories, CAMP);
    assert!(useful(&who));
    who.use_object(&stories, TRAP);
    assert_eq!(who.quests.get(TEST).unwrap().counts, [1, 1, 1]);
    who.use_object(&stories, TRAP);
    assert_eq!(state(&who).0, Phase::Done);
    assert!(!useful(&who));

    let both = json!({ "objectives": [{ "kind": "reach", "target": "both" }] });
    one(
        &staged(both, json!([])),
        "\"both\" is both a spot and an area",
    );
}

#[test]
fn a_stage_can_run_out_of_time() {
    let limited = |objective: Value| {
        staged(
            json!({ "objectives": [objective], "time_limit": 60, "timeout": 10 }),
            json!([
                node(10, "notify", json!({ "text": "Too late.", "next": 11 })),
                node(11, "finish", json!({ "outcome": "failed" })),
            ]),
        )
    };
    let stories = stories(&[limited(
        json!({ "kind": "kill", "target": "wolf", "count": 2 }),
    )]);
    let mut who = begun(&stories);
    assert_eq!(who.quests.next_deadline(), Some(60));
    assert!(who.quests.status(&stories, TEST).timed);
    assert_eq!(told(&who.pass_time(&stories, 59)), [""; 0]);
    assert_eq!(state(&who).0, Phase::Active);
    assert_eq!(told(&who.pass_time(&stories, 1)), ["Too late."]);
    assert_eq!(state(&who).0, Phase::Failed);
    assert_eq!(who.quests.next_deadline(), None);

    // Entered again it has its whole time, and what is done in time is done.
    who.talk(&stories, BAKER);
    assert_eq!(who.quests.next_deadline(), Some(120));
    who.kill(&stories, WOLF);
    who.kill(&stories, WOLF);
    assert_eq!(state(&who).0, Phase::Done);
    assert_eq!(told(&who.pass_time(&stories, 1000)), [""; 0]);

    // A run that was to begin for a time that is over, but the stage has been
    // left or entered again since.
    let mut who = begun(&stories);
    let over = who.quests.time_over(60);
    assert_eq!(over, [Entry::new(TEST, NodeId(3)).by(By::Timeout)]);
    assert!(who.quests.time_over(61).is_empty());
    assert!(stories.is_due(over[0], &who.view(&stories)));
    let step = QuestStep::Stage(NodeId(3));
    who.quests.change(&stories, TEST, step, 70, |_| 0).unwrap();
    assert!(!stories.is_due(over[0], &who.view(&stories)));

    let kill = json!([{ "kind": "kill", "target": "wolf" }]);
    let only = |fields: Value| staged(fields, json!([]));
    let nowhere = json!({ "objectives": kill, "time_limit": 60 });
    one(&only(nowhere), "`timeout` leads nowhere");
    let never = json!({ "objectives": kill, "timeout": 4 });
    one(&only(never), "the stage has no `time_limit`");
    let long = json!({ "objectives": kill, "timeout": 4, "time_limit": 100_000 });
    one(&only(long), "`time_limit`");
}

fn escort() -> Value {
    staged(
        json!({
            "objectives": [{ "kind": "escort", "target": "guard", "to": "camp" }],
            "lost": 10, "busy": "Berta is out with {player}'s friend.",
        }),
        json!([node(
            10,
            "notify",
            json!({ "text": "You lost her.", "next": 3 })
        ),]),
    )
}

#[test]
fn somebody_is_brought_somewhere() {
    let stories = stories(&[escort()]);
    assert!(stories.can_talk(GUARD));
    let mut who = begun(&stories);
    let wanted = Escort {
        story: TEST,
        stage: NodeId(3),
        who: GUARD_ID,
        to: Place::Area(CAMP),
    };
    assert_eq!(who.escorts, [wanted]);
    // Alone it does not count.
    who.enter(&stories, CAMP);
    assert_eq!(state(&who).0, Phase::Active);
    // Lost, and the stage is entered again: she follows again.
    assert_eq!(told(&who.lose(&stories, GUARD_ID)), ["You lost her."]);
    assert_eq!(who.escorts, [wanted]);
    who.arrive(&stories, GUARD_ID);
    assert_eq!(state(&who).0, Phase::Done);
    assert!(who.escorts.is_empty());
    assert!(who.quests.escorts(&stories).is_empty());
    assert_eq!(who.quests.lost(&stories, wanted), None);
}

#[test]
fn somebody_who_is_busy_can_be_asked_again() {
    let stories = stories(&[escort()]);
    let mut who = Sandbox {
        busy: true,
        player: "Ann".into(),
        ..Sandbox::default()
    };
    let busy = ["Berta is out with Ann's friend."];
    assert_eq!(who.talk(&stories, BAKER).busy, busy);
    assert!(who.escorts.is_empty());
    assert_eq!(who.talk(&stories, GUARD).busy, busy);
    who.busy = false;
    assert_eq!(who.talk(&stories, GUARD).busy, [""; 0]);
    assert_eq!(who.escorts.len(), 1);
    // Leaving the game loses her.
    assert_eq!(told(&who.log_out(&stories)), ["You lost her."]);
}

#[test]
fn escorts_that_cannot_be() {
    let with = |fields: Value| {
        let mut story = escort();
        let stage = story["nodes"][2].as_object_mut().unwrap();
        stage.extend(fields.as_object().unwrap().clone());
        story
    };
    let objective = |target: &str, to: &str, count: u16| json!({ "kind": "escort", "target": target, "to": to, "count": count });
    let two =
        json!({ "objectives": [objective("guard", "camp", 1), objective("baker", "gate", 1)] });
    one(&with(two), "a stage can have one escort, not 2");
    let npc = json!({ "objectives": [objective("merchant", "camp", 1)] });
    one(&with(npc), "an npc never leaves its place");
    let twice = json!({ "objectives": [objective("guard", "camp", 2)] });
    one(&with(twice), "an escort is done once");
    let nowhere = json!({ "objectives": [objective("guard", "", 1)] });
    one(&with(nowhere), "`to` of objective 1");
    one(&with(json!({ "busy": "" })), "`busy` is empty");
    let nobody = json!({ "objectives": [{ "kind": "kill", "target": "wolf" }], "busy": "" });
    one(&with(nobody), "`lost` is never used");
    let kill = json!({ "objectives": [
        { "kind": "kill", "target": "wolf", "to": "camp" }, objective("guard", "camp", 1)] });
    one(&with(kill), "only an escort has a `to`");
}

#[test]
fn runs_can_wait() {
    let waits = |seconds: Value, more: Value| {
        quest(json!([
            node(
                1,
                "on_enter",
                json!({ "area": "camp", "during": "always", "next": 2 })
            ),
            node(2, "wait", json!({ "seconds": seconds, "next": 3 })),
            node(3, "notify", json!({ "text": "Howling." })),
            node(
                4,
                "talk",
                json!({ "who": "baker", "during": "before", "next": 5 })
            ),
            node(5, "start", json!({ "next": 6 })),
            node(6, "finish", json!({ "outcome": "done" })),
            more,
        ]))
    };
    let some = stories(&[waits(json!(10), json!([]))]);
    let mut who = Sandbox::default();
    assert_eq!(told(&who.enter(&some, CAMP)), [""; 0]);
    who.pass_time(&some, 4);
    // Any number of them side by side, and other things go on.
    who.enter(&some, CAMP);
    who.talk(&some, BAKER);
    assert_eq!(state(&who).0, Phase::Done);
    assert_eq!(told(&who.pass_time(&some, 6)), ["Howling."]);
    assert_eq!(told(&who.pass_time(&some, 6)), ["Howling."]);
    who.enter(&some, CAMP);
    who.log_out(&some);
    assert_eq!(told(&who.pass_time(&some, 60)), [""; 0]);

    // Worked out, 0 is no wait.
    let var = json!([node(20, "var", json!({ "var": 1 }))]);
    let none = stories(&[waits(from(20), var)]);
    assert_eq!(told(&Sandbox::default().enter(&none, CAMP)), ["Howling."]);

    one(&waits(json!(61), json!([])), "`seconds`");
    let talks = json!([node(20, "talk", json!({ "who": "guard", "next": 2 }))]);
    one(
        &waits(json!(1), talks),
        "only for runs without a conversation",
    );
}

#[test]
fn an_answer_can_be_gone() {
    let story = |both: bool| {
        quest(json!([
            node(1, "talk", json!({ "who": "baker", "next": 2 })),
            node(
                2,
                "choice",
                json!({ "options": [
                { "text": "A gift?", "to": 3, "once": true },
                { "text": "Bye.", "once": both },
            ] })
            ),
            node(3, "start", json!({ "next": 4 })),
            node(4, "finish", json!({ "outcome": "failed" })),
        ]))
    };
    let file = story(false);
    let all = stories(&[file]);
    let mut who = Sandbox::default();
    let shown = |talked: &Talked| -> Vec<u8> {
        let options = talked.effects().filter_map(|effect| match effect {
            Effect::Options(options) => Some(options.iter().map(|o| o.index)),
            _ => None,
        });
        options.flatten().collect()
    };
    assert_eq!(shown(&who.talk(&all, BAKER)), [0, 1]);
    let talked = who.answer(&all, Happened::Chosen(0)).unwrap();
    // It is stored before anything that the answer does.
    let var = VarId(0x8002);
    let stored = Effect::SetVar {
        story: TEST,
        var,
        value: 1,
    };
    assert_eq!(talked.effects().next(), Some(&stored));
    assert_eq!(shown(&who.talk(&all, BAKER)), [1]);
    assert!(who.answer(&all, Happened::Chosen(0)).is_err());
    one(&story(true), "every answer can be chosen only once");

    let mut file = story(false);
    file["vars"] = json!([{ "id": 0x8000, "name": "mine" }]);
    file["last_var"] = json!(0x8000);
    one(&file, "answers that can be chosen only once");
}

#[test]
fn what_people_think() {
    let regard = |id, who| compare(id, ("regard", json!({ "who": who })), ">=", 10);
    let all = stories(&[quest(json!([
        node(1, "talk", json!({ "who": "baker", "next": 2 })),
        node(
            2,
            "change_regard",
            json!({ "who": "guard", "by": 60, "next": 3 })
        ),
        node(3, "branch", json!({ "when": 20, "yes": 4 })),
        regard(20, "guard"),
        node(4, "notify", json!({ "text": "{box:520}" })),
        node(5, "talk", json!({ "who": "guard", "next": 6 })),
        node(6, "exchange", json!({ "give_gold": 1, "ok": 7 })),
        node(
            7,
            "change_regard",
            json!({ "who": "guard", "by": -250, "next": 8 })
        ),
        node(8, "start", json!({ "next": 9 })),
        node(9, "finish", json!({ "outcome": "done" })),
    ]))]);
    let mut who = Sandbox::default();
    // The run sees its own change.
    assert_eq!(told(&who.talk(&all, BAKER)), ["60"]);
    assert_eq!(told(&who.talk(&all, BAKER)), ["100"]);
    assert_eq!(who.regards[&GUARD], MAX_REGARD);
    who.talk(&all, GUARD);
    assert_eq!(who.regards[&GUARD], -MAX_REGARD);
    assert_eq!(state(&who).0, Phase::Done);
}

#[test]
fn a_shared_quest_asks_the_party() {
    let mut file = staged(
        json!({ "objectives": [{ "kind": "kill", "target": "wolf" }] }),
        json!([]),
    );
    file["quest"]["share"] = json!(true);
    let all = stories(&[file.clone()]);
    let who = begun(&all);
    let offer = Entry::new(TEST, NodeId(2)).by(By::Joined);
    assert_eq!(who.shared, [offer]);
    let mut friend = Sandbox::default();
    assert!(friend.join(&all, offer).is_some());
    assert_eq!(state(&friend), (Phase::Active, Some(3)));
    // Nobody asks again for those who joined, and nobody joins twice.
    assert!(friend.shared.is_empty());
    assert!(friend.join(&all, offer).is_none());
    // No other box can be joined.
    let wrong = Entry::new(TEST, NodeId(3)).by(By::Joined);
    assert!(Sandbox::default().join(&all, wrong).is_none());

    file["quest"]["share"] = json!(false);
    let alone = stories(&[file.clone()]);
    assert!(begun(&alone).shared.is_empty());
    assert!(Sandbox::default().join(&alone, offer).is_none());

    // Whoever joins speaks to nobody.
    file["quest"]["share"] = json!(true);
    file["nodes"][1]["next"] = json!(10);
    let say = node(10, "say", json!({ "text": "Good.", "next": 3 }));
    file["nodes"].as_array_mut().unwrap().push(say);
    one(&file, "for those of the party who join");
}

#[test]
fn marks_above_people() {
    let all = stories(&[quest(json!([
        node(
            1,
            "talk",
            json!({ "who": "baker", "during": "before", "topic": "Work?", "next": 2 })
        ),
        node(2, "start", json!({ "next": 3 })),
        node(
            3,
            "stage",
            json!({ "text": "Ask her.", "done": 4,
            "objectives": [{ "kind": "talk", "target": "guard" }] })
        ),
        node(
            4,
            "stage",
            json!({ "text": "Flour.",
            "objectives": [{ "kind": "collect", "target": "flour" }] })
        ),
        node(
            5,
            "talk",
            json!({ "who": "baker", "during": { "stage": 4, "ready": true }, "next": 6 })
        ),
        node(
            6,
            "exchange",
            json!({ "take": [{ "item": "flour" }], "ok": 7, "failed": 8 })
        ),
        node(7, "finish", json!({ "outcome": "done" })),
        node(8, "say", json!({ "text": "Later." })),
        node(9, "talk", json!({ "who": "merchant", "next": 8 })),
    ]))]);
    let marks = |who: &Sandbox| {
        let people = [BAKER, GUARD, common::MERCHANT];
        people.map(|person| all.mark(person, &who.view(&all)))
    };
    use Mark::{HandIn, New, Nothing, Step, Talk};
    let mut who = Sandbox::default();
    assert_eq!(marks(&who), [New, Nothing, Talk]);
    who.talk(&all, BAKER);
    assert_eq!(marks(&who), [Nothing, Step, Talk]);
    who.talk(&all, GUARD);
    assert_eq!(marks(&who), [Nothing, Nothing, Talk]);
    who.pick_up(&all, FLOUR, 1);
    assert_eq!(marks(&who), [HandIn, Nothing, Talk]);
    who.talk(&all, BAKER);
    assert_eq!(marks(&who), [Nothing, Nothing, Talk]);

    let all = stories(&[escort()]);
    let mark = |who: &Sandbox| all.mark(GUARD, &who.view(&all));
    assert_eq!(mark(&Sandbox::default()), Nothing);
    assert_eq!(mark(&begun(&all)), Step);
}

#[test]
fn numbers_in_the_quest_log() {
    let all = stories(&[staged(
        json!({ "objectives": [{ "kind": "kill", "target": "wolf", "count": 9 }],
            "text": "{player}: {var:1} by night, {box:20} left, {box:21}." }),
        json!([
            node(20, "math", json!({ "a": 9, "op": "-", "b": from(22) })),
            node(21, "number", json!({ "value": 7 })),
            node(22, "objective", json!({ "n": 1 })),
        ]),
    )]);
    let mut who = begun(&all);
    who.kill(&all, WOLF);
    who.vars.insert((TEST, VarId(1)), 4);
    let story = all.get(TEST).unwrap();
    let values = |stage| story.stage_values(NodeId(stage), &who.view(&all), &mut |_| 0);
    // A constant is in the text already.
    assert_eq!(values(3), Some(vec![4, 8]));
    assert_eq!(values(4), None);
    let text = &story.stage(NodeId(3)).unwrap().text;
    assert_eq!(text.fill_in("Ann", &[4, 8]), "Ann: 4 by night, 8 left, 7.");
    assert_eq!(text.fill_in("Ann", &[4]), "Ann: 4 by night, ? left, 7.");
}
