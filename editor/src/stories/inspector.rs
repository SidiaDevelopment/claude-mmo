//! The fields of the chosen box, and of the story as a whole.

use engine::egui::{self, Color32, RichText, Sense, Ui};
use story::file::{
    Amount, Check, During, Kind, Objective, ObjectiveKind, Op, QuestInfo, Stack, StoryFile, Var,
};
use story::{NodeId, Outcome, Phase, VarId, Weather, MAX_PARTS};

use super::canvas::color;
use super::facts::{goals_of, Facts, Thing};
use super::graph::{self, offer, Join, Pin, Slot, Wire};
use super::pick::{card, field, inner, number, one_of, pick, text, tools, Move};
use super::vars;
use super::words::{self, Words};
use crate::workspace::CHOSEN;

/// What the fields need to know; the story as it was before this frame.
#[derive(Clone, Copy)]
struct Side<'a> {
    words: Words<'a>,
    id: NodeId,
}

impl<'a> Side<'a> {
    fn facts(&self) -> &'a Facts {
        self.words.facts
    }

    fn vars(&self) -> &'a [Var] {
        &self.words.story.vars
    }
}

/// What was clicked that is about more than the box itself.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Wish {
    Go(NodeId),
    /// A new check at a condition pin; how it is joined with what is there.
    Check(Slot, Join),
    Detach(Slot),
}

/// Does what was wished for, and returns the box to go to.
pub fn grant(story: &mut StoryFile, id: NodeId, wish: Wish) -> Option<NodeId> {
    match wish {
        Wish::Go(id) => Some(id),
        Wish::Detach(slot) => {
            graph::disconnect(story, Wire::Logic(id, slot));
            None
        }
        Wish::Check(slot, how) => {
            let node = graph::node(story, id)?;
            // Above the box, and beside what is there already.
            let [x, y] = node.at;
            let beside = match (graph::asked(&node.kind, slot), slot) {
                (Some(_), _) => 200,
                (None, Slot::Input(i)) => i32::try_from(i).unwrap_or(0) * 200,
                (None, Slot::Answer(_)) => -200,
                (None, Slot::When) => 20,
            };
            let at = [x.saturating_add(beside), y.saturating_sub(100)];
            let check = Kind::Check {
                test: Check::Quest {
                    story: None,
                    op: Op::Equal,
                    value: Phase::Active,
                },
            };
            let new = graph::add(story, check, at, None)?;
            let done = if graph::is_taken(story, (id, slot)) {
                graph::join(story, (id, slot), new, how).map(|_| ())
            } else {
                graph::attach(story, (id, slot), new)
            };
            done.ok()?;
            Some(new)
        }
    }
}

/// The fields of a box. Returns the box to go to, if one was clicked.
pub fn node(
    ui: &mut Ui,
    story: &mut StoryFile,
    id: NodeId,
    facts: &Facts,
    focus: bool,
) -> Option<NodeId> {
    let before = story.clone();
    let words = Words {
        story: &before,
        facts,
    };
    let side = Side { words, id };
    let node = graph::node_mut(story, id)?;
    let offer = offer(&node.kind);
    ui.add_space(6.0);
    ui.horizontal(|ui| {
        let (rect, _) = ui.allocate_exact_size(egui::vec2(16.0, 16.0), Sense::hover());
        ui.painter().rect_filled(rect, 3.0, color(offer.group));
        ui.label(RichText::new(offer.label).heading().color(CHOSEN));
        ui.weak(format!("box {id}"));
    });
    ui.weak(offer.about);
    let mut wish = None;
    fields(ui, &mut node.kind, side, focus, &mut wish);

    let mut go = None;
    let content = words.content(&node.kind);
    if !content.pins.is_empty() {
        card(ui, "Goes on with", |ui| {
            for (pin, name) in &content.pins {
                leads(ui, &mut node.kind, *pin, name, words, &mut go);
            }
            ui.weak("Drag from a dot at the right side of the box to draw a line.");
        });
    }
    if node.kind.is_logic() {
        card(ui, "Asked by", |ui| {
            let mut users = graph::users(&before, id);
            users.dedup_by_key(|(id, _)| *id);
            if users.is_empty() {
                ui.weak(
                    "Nothing yet. Drag from the diamond at its lower edge to that of another box.",
                );
            }
            for (user, _) in users {
                if ui.link(called(words, user)).clicked() {
                    go = Some(user);
                }
            }
        });
    }
    match wish {
        Some(wish) => grant(story, id, wish),
        None => go,
    }
}

/// A box in a few words, for a link to it.
fn called(words: Words, id: NodeId) -> String {
    let Some(node) = graph::node(words.story, id) else {
        return "a box that is gone".to_owned();
    };
    let content = words.content(&node.kind);
    let row = content.rows.first().map_or("", |(_, row)| row.as_str());
    let title = format!("{} {id}", content.title);
    if row.is_empty() {
        title
    } else {
        format!("{title}: {}", words::short(row, 30))
    }
}

fn leads(
    ui: &mut Ui,
    kind: &mut Kind,
    pin: Pin,
    name: &str,
    words: Words,
    go: &mut Option<NodeId>,
) {
    let to = graph::target(kind, pin);
    ui.horizontal(|ui| {
        if !name.is_empty() {
            ui.label(RichText::new(words::short(name, 26)).color(Color32::from_gray(190)));
        }
        let Some(to) = to else {
            ui.weak(match pin {
                Pin::Done => "nothing: the quest waits here",
                _ => "nothing: it ends here",
            });
            return;
        };
        let what = called(words, to);
        if ui.link(what).on_hover_text("Shows that box").clicked() {
            *go = Some(to);
        }
        let hint = "Takes the line away";
        if ui.small_button("X").on_hover_text(hint).clicked() {
            if let Some(target) = graph::target_mut(kind, pin) {
                *target = None;
            }
        }
    });
}

fn fields(ui: &mut Ui, kind: &mut Kind, side: Side, focus: bool, wish: &mut Option<Wish>) {
    if let Some(during) = graph::during_mut(kind) {
        part(ui, during, side);
    }
    let facts = side.facts();
    let id = side.id;
    match kind {
        Kind::Talk {
            who, topic, when, ..
        } => {
            card(ui, "Who", |ui| {
                field(ui, "Spoken to", |ui| pick(ui, "who", who, &facts.who, &[]));
                ui.add_space(4.0);
                ui.label("What the player chooses to begin this");
                let hint = "Empty: this is what they say when nothing else fits";
                text(ui, (id, "topic"), topic, side.vars(), focus, hint);
                ui.weak(
                    "If several beginnings fit for the same person, the player first \
                     chooses among these words.",
                );
            });
            only_if(ui, *when, side, wish);
        }
        Kind::OnKill { monster, when, .. } => {
            card(ui, "Which monster", |ui| {
                field(ui, "Killed", |ui| {
                    pick(ui, "monster", monster, &facts.monsters, &[])
                });
            });
            only_if(ui, *when, side, wish);
        }
        Kind::OnPickup { item, when, .. } => {
            card(ui, "Which item", |ui| {
                field(ui, "Received", |ui| {
                    pick(ui, "item", item, &facts.items, &[])
                });
            });
            only_if(ui, *when, side, wish);
        }
        Kind::Say {
            speaker,
            text: line,
            ..
        } => {
            card(ui, "Line", |ui| {
                let more = [
                    ("", "The one spoken to"),
                    ("player", "The player"),
                    ("narrator", "The narrator"),
                ];
                field(ui, "Speaker", |ui| {
                    pick(ui, "speaker", speaker, &facts.who, &more)
                });
                ui.add_space(4.0);
                text(ui, (id, "line"), line, side.vars(), focus, "What they say");
            });
        }
        Kind::Choice { options } => {
            card(ui, "Answers", |ui| {
                let (mut order, len) = (None, options.len());
                for (i, option) in options.iter_mut().enumerate() {
                    inner(ui, |ui| {
                        ui.horizontal(|ui| {
                            ui.strong(format!("Answer {}", i + 1));
                            tools(ui, i, len, &mut order);
                        });
                        let salt = (id, "answer", i);
                        let hint = "What the player says";
                        text(
                            ui,
                            salt,
                            &mut option.text,
                            side.vars(),
                            focus && i == 0,
                            hint,
                        );
                        condition(ui, Slot::Answer(i), option.when, side, wish);
                    });
                    ui.add_space(4.0);
                }
                more(ui, "Add an answer", options, graph::new_option);
                apply(order, options);
            });
        }
        Kind::Branch { when, .. } => only_if(ui, *when, side, wish),
        Kind::Check { test } => {
            card(ui, "Asks for", |ui| {
                let mut now = sort(test);
                let sorts = SORTS.map(|(sort, name)| (sort, name.to_owned()));
                if one_of(ui, (id, "sort"), 175.0, &mut now, &sorts, "?") {
                    *test = new_check(now, side.words);
                }
                ui.add_space(4.0);
                check_fields(ui, id, test, side);
                ui.add_space(4.0);
                ui.label(RichText::new(side.words.condition(Some(id))).color(CHOSEN));
            });
        }
        Kind::Random { outs } => {
            card(ui, "Ways", |ui| {
                ui.weak("A way with a weight of 3 is taken three times as often as one with 1.");
                let sum: u32 = outs.iter().map(|out| u32::from(out.weight)).sum();
                let (mut wish, len) = (None, outs.len());
                for (i, out) in outs.iter_mut().enumerate() {
                    ui.horizontal(|ui| {
                        ui.label(format!("Way {}   weight", i + 1));
                        number(ui, &mut out.weight, 1..=1000);
                        let part = f64::from(out.weight) * 100.0 / f64::from(sum.max(1));
                        ui.weak(format!("{part:.0} %"));
                        tools(ui, i, len, &mut wish);
                    });
                }
                more(ui, "Add a way", outs, graph::new_out);
                apply(wish, outs);
            });
        }
        Kind::Set { var, op, value, .. } => {
            card(ui, "What to remember", |ui| {
                field(ui, "Variable", |ui| variable(ui, "set", 230.0, var, side));
                field(ui, "It", |ui| {
                    let ops = words::SET_OPS.map(|op| (op, words::set_op(op).to_owned()));
                    one_of(ui, "set op", 110.0, op, &ops, "?");
                    number(ui, value, i32::MIN..=i32::MAX);
                });
                if side.vars().is_empty() {
                    ui.weak("The story has no variables yet. Add one under \"Story\".");
                }
            });
        }
        Kind::Exchange {
            take,
            take_gold,
            give,
            give_gold,
            give_xp,
            ..
        } => {
            card(ui, "Takes from the player", |ui| {
                stacks(ui, "take", take, facts);
                field(ui, "Gold", |ui| number(ui, take_gold, 0..=1_000_000_000));
            });
            card(ui, "Gives to the player", |ui| {
                stacks(ui, "give", give, facts);
                field(ui, "Gold", |ui| number(ui, give_gold, 0..=1_000_000_000));
                field(ui, "Experience", |ui| {
                    number(ui, give_xp, 0..=1_000_000_000)
                });
                ui.weak(
                    "It happens as a whole or not at all: it is not possible if something \
                     to take is missing, or if the bag is full.",
                );
            });
        }
        Kind::And { inputs } => {
            joined(ui, "All of these", inputs, side, wish);
        }
        Kind::Or { inputs } => {
            joined(ui, "At least one of these", inputs, side, wish);
        }
        Kind::Not { input } => {
            card(ui, "The opposite of", |ui| {
                condition(ui, Slot::Input(0), *input, side, wish);
            });
        }
        Kind::Shop {} | Kind::Start { .. } => {}
        Kind::Stage {
            text: words,
            objectives,
            ..
        } => {
            card(ui, "In the quest log", |ui| {
                let hint = "What the player has to do";
                text(ui, (id, "stage"), words, side.vars(), focus, hint);
            });
            card(ui, "Objectives", |ui| goals(ui, objectives, facts));
        }
        Kind::Finish { outcome } => {
            card(ui, "How it ends", |ui| {
                ui.radio_value(outcome, Outcome::Done, "The quest is done");
                ui.radio_value(outcome, Outcome::Failed, "The quest has failed");
            });
        }
        Kind::Notify { text: words, .. } => {
            card(ui, "Message", |ui| {
                let hint = "What is shown on the screen";
                text(ui, (id, "message"), words, side.vars(), focus, hint);
            });
        }
    }
}

/// In which part of the quest something begins.
fn part(ui: &mut Ui, during: &mut During, side: Side) {
    let story = side.words.story;
    if story.quest.is_none() && *during == During::Always {
        return;
    }
    let mut all = vec![During::Before, During::Active];
    for node in &story.nodes {
        if let Kind::Stage { objectives, .. } = &node.kind {
            let of = |ready| During::Stage {
                stage: node.id,
                ready,
            };
            all.push(of(false));
            if !objectives.is_empty() {
                all.push(of(true));
            }
        }
    }
    all.extend([During::Done, During::Failed, During::Always]);
    let named = |during: During| match during {
        During::Always => "always, whether there is a quest or not".to_owned(),
        During::Stage { stage, ready } => {
            let stage = side.words.stage(None, stage, 40);
            if ready {
                format!("when all is done in {stage}")
            } else {
                format!("in {stage}")
            }
        }
        during => side.words.during(during),
    };
    let all: Vec<(During, String)> = all.into_iter().map(|part| (part, named(part))).collect();
    card(ui, "In which part of the quest", |ui| {
        let unknown = "a stage that is gone";
        one_of(ui, "during", ui.available_width(), during, &all, unknown);
        ui.weak("The same as the lane it is in: drag it into another lane, or choose here.");
    });
}

fn only_if(ui: &mut Ui, when: Option<NodeId>, side: Side, wish: &mut Option<Wish>) {
    card(ui, "Only if", |ui| {
        condition(ui, Slot::When, when, side, wish);
    });
}

/// What is attached to a condition pin, as a sentence.
fn condition(ui: &mut Ui, slot: Slot, when: Option<NodeId>, side: Side, wish: &mut Option<Wish>) {
    let Some(id) = when else {
        ui.horizontal(|ui| {
            ui.weak(match slot {
                Slot::Input(_) => "Nothing is attached yet.",
                Slot::When | Slot::Answer(_) => "No condition: always.",
            });
            let hint = "Makes a new check and attaches it here";
            if ui.button("+ Condition").on_hover_text(hint).clicked() {
                *wish = Some(Wish::Check(slot, Join::Replace));
            }
        });
        return;
    };
    ui.label(side.words.condition(when));
    ui.horizontal(|ui| {
        if ui.button("Show it").clicked() {
            *wish = Some(Wish::Go(id));
        }
        for (join, name) in [(Join::And, "+ and"), (Join::Or, "+ or")] {
            let hint = "Makes a new check and joins it with this condition";
            if ui.button(name).on_hover_text(hint).clicked() {
                *wish = Some(Wish::Check(slot, join));
            }
        }
        let hint = "Takes the line to the condition away";
        if ui.button("Take away").on_hover_text(hint).clicked() {
            *wish = Some(Wish::Detach(slot));
        }
    });
}

/// What an "and" or an "or" joins.
fn joined(ui: &mut Ui, title: &str, inputs: &mut Vec<NodeId>, side: Side, wish: &mut Option<Wish>) {
    card(ui, title, |ui| {
        if inputs.is_empty() {
            ui.weak(
                "Nothing yet. Drag from the diamond below a check to one at the top of this box.",
            );
        }
        let (mut order, len) = (None, inputs.len());
        for (i, input) in inputs.iter().enumerate() {
            inner(ui, |ui| {
                ui.horizontal(|ui| {
                    if ui.link(format!("box {input}")).clicked() {
                        *wish = Some(Wish::Go(*input));
                    }
                    tools(ui, i, len, &mut order);
                });
                ui.label(side.words.condition(Some(*input)));
            });
            ui.add_space(3.0);
        }
        apply(order, inputs);
        let button = egui::Button::new("+ Add a check");
        if ui.add_enabled(len < MAX_PARTS, button).clicked() {
            *wish = Some(Wish::Check(Slot::Input(len), Join::And));
        }
    });
}

fn more<T>(ui: &mut Ui, label: &str, list: &mut Vec<T>, new: impl Fn() -> T) {
    let button = egui::Button::new(format!("+ {label}"));
    if ui.add_enabled(list.len() < MAX_PARTS, button).clicked() {
        list.push(new());
    }
}

fn apply<T>(wish: Option<Move>, list: &mut Vec<T>) {
    if let Some(wish) = wish {
        wish.apply(list);
    }
}

fn first(things: &[Thing]) -> String {
    things.first().map_or_else(String::new, |t| t.key.clone())
}

fn stacks(ui: &mut Ui, salt: &str, list: &mut Vec<Stack>, facts: &Facts) {
    let (mut wish, len) = (None, list.len());
    for (i, stack) in list.iter_mut().enumerate() {
        inner(ui, |ui| {
            ui.horizontal(|ui| {
                number(ui, &mut stack.count, 1..=u16::MAX);
                ui.label("x");
                tools(ui, i, len, &mut wish);
            });
            pick(ui, (salt, i), &mut stack.item, &facts.items, &[]);
        });
    }
    more(ui, "Add an item", list, || {
        graph::new_stack(first(&facts.items))
    });
    apply(wish, list);
}

fn things(facts: &Facts, kind: ObjectiveKind) -> &[Thing] {
    match kind {
        ObjectiveKind::Kill => &facts.monsters,
        ObjectiveKind::Collect => &facts.items,
        ObjectiveKind::Talk => &facts.who,
        ObjectiveKind::Reach => &facts.spots,
    }
}

fn goals(ui: &mut Ui, list: &mut Vec<Objective>, facts: &Facts) {
    if list.is_empty() {
        ui.weak("None: the quest waits here until another box moves it on.");
    }
    let (mut wish, len) = (None, list.len());
    for (i, objective) in list.iter_mut().enumerate() {
        inner(ui, |ui| {
            ui.horizontal(|ui| {
                let kinds = words::OBJECTIVES;
                let kinds = kinds.map(|kind| (kind, words::objective_kind(kind).to_owned()));
                if one_of(ui, ("goal", i), 90.0, &mut objective.kind, &kinds, "?") {
                    objective.target = first(things(facts, objective.kind));
                }
                number(ui, &mut objective.count, 1..=u16::MAX);
                ui.label("x");
                tools(ui, i, len, &mut wish);
            });
            let things = things(facts, objective.kind);
            pick(ui, ("goal target", i), &mut objective.target, things, &[]);
        });
    }
    more(ui, "Add an objective", list, || {
        graph::new_objective(ObjectiveKind::Kill, first(&facts.monsters))
    });
    apply(wish, list);
}

fn variable(ui: &mut Ui, salt: impl std::hash::Hash, width: f32, var: &mut VarId, side: Side) {
    let all: Vec<(VarId, String)> = side
        .vars()
        .iter()
        .map(|var| (var.id, var.name.clone()))
        .collect();
    one_of(ui, (salt, "var"), width, var, &all, "choose one");
}

/// The sorts of conditions, as they are chosen.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Sort {
    Hour,
    Weather,
    Level,
    Gold,
    Item,
    Var,
    Quest,
    Stage,
    StageReady,
    Objective,
    Chance,
}

const SORTS: [(Sort, &str); 11] = [
    (Sort::Quest, "The state of a quest"),
    (Sort::Stage, "The stage of a quest"),
    (Sort::StageReady, "The stage is fulfilled"),
    (Sort::Objective, "The count of an objective"),
    (Sort::Var, "A variable of the story"),
    (Sort::Item, "Carried items"),
    (Sort::Gold, "Gold"),
    (Sort::Level, "Level"),
    (Sort::Hour, "The hour of the day"),
    (Sort::Weather, "The weather"),
    (Sort::Chance, "Chance"),
];

fn sort(check: &Check) -> Sort {
    match check {
        Check::Hour { .. } => Sort::Hour,
        Check::Weather { .. } => Sort::Weather,
        Check::Level { .. } => Sort::Level,
        Check::Gold { .. } => Sort::Gold,
        Check::Item { .. } => Sort::Item,
        Check::Var { .. } => Sort::Var,
        Check::Quest { .. } => Sort::Quest,
        Check::Stage { .. } => Sort::Stage,
        Check::StageReady { .. } => Sort::StageReady,
        Check::Objective { .. } => Sort::Objective,
        Check::Chance { .. } => Sort::Chance,
    }
}

fn new_check(sort: Sort, words: Words) -> Check {
    let op = Op::Equal;
    match sort {
        Sort::Hour => Check::Hour {
            op: Op::AtLeast,
            value: 8.into(),
        },
        Sort::Weather => Check::Weather {
            op,
            value: Weather::Rain,
        },
        Sort::Level => Check::Level {
            op: Op::AtLeast,
            value: 2.into(),
        },
        Sort::Gold => Check::Gold {
            op: Op::AtLeast,
            value: 10.into(),
        },
        Sort::Item => Check::Item {
            item: first(&words.facts.items),
            op: Op::AtLeast,
            value: 1.into(),
        },
        Sort::Var => Check::Var {
            var: words.story.vars.first().map_or(VarId(0), |var| var.id),
            op,
            value: 0.into(),
        },
        Sort::Quest => Check::Quest {
            story: None,
            op,
            value: Phase::Active,
        },
        Sort::Stage => Check::Stage {
            story: None,
            op,
            value: stages(words, None).first().map_or(NodeId(0), |(id, _)| *id),
        },
        Sort::StageReady => Check::StageReady {
            story: None,
            op,
            value: true,
        },
        Sort::Objective => Check::Objective {
            story: None,
            objective: 1,
            op: Op::AtLeast,
            value: 1.into(),
        },
        Sort::Chance => Check::Chance { value: 50.into() },
    }
}

fn stages(words: Words, story: Option<&str>) -> Vec<(NodeId, String)> {
    let own = || {
        let nodes = words.story.nodes.iter();
        let stages = nodes.filter(|node| matches!(node.kind, Kind::Stage { .. }));
        stages.map(|node| node.id).collect::<Vec<_>>()
    };
    let ids = match story {
        Some(key) if key != words.story.key => {
            let stages = words.facts.story(key).map(|story| &story.stages);
            stages.map_or_else(Vec::new, |all| all.iter().map(|(id, _)| *id).collect())
        }
        _ => own(),
    };
    let named = ids.into_iter().map(|id| (id, words.stage(story, id, 34)));
    named.collect()
}

fn ops(ui: &mut Ui, salt: impl std::hash::Hash, op: &mut Op, only_equal: bool) {
    let most = if only_equal { 2 } else { words::OPS.len() };
    let all: Vec<(Op, String)> = words::OPS[..most]
        .iter()
        .map(|op| (*op, words::op(*op).to_owned()))
        .collect();
    one_of(ui, (salt, "op"), 100.0, op, &all, words::op(*op));
}

/// Which story a check is about. True if it is another one now.
fn whose(
    ui: &mut Ui,
    salt: impl std::hash::Hash,
    story: &mut Option<String>,
    words: Words,
) -> bool {
    let mut all = vec![(None, "this story".to_owned())];
    let others = words.facts.stories.iter();
    let others = others.filter(|other| other.quest && other.key != words.story.key);
    all.extend(others.map(|other| (Some(other.key.clone()), other.name.clone())));
    let unknown = story.clone().unwrap_or_default();
    ui.horizontal(|ui| {
        ui.label("of");
        one_of(ui, (salt, "story"), 270.0, story, &all, &unknown)
    })
    .inner
}

/// What something is compared with: a number, or a variable of the story.
/// `but`: the variable that is itself compared.
fn amount(
    ui: &mut Ui,
    salt: impl std::hash::Hash,
    value: &mut Amount,
    range: std::ops::RangeInclusive<i64>,
    (side, but): (Side, Option<VarId>),
) {
    let mut var = match value {
        Amount::Number(_) => None,
        Amount::Var { var } => Some(*var),
    };
    let mut all = vec![(None, "the number".to_owned())];
    let vars = side.vars().iter().filter(|var| Some(var.id) != but);
    all.extend(vars.map(|var| (Some(var.id), format!("the variable \"{}\"", var.name))));
    let start = *range.start();
    if one_of(
        ui,
        (salt, "amount"),
        170.0,
        &mut var,
        &all,
        "a variable that is gone",
    ) {
        *value = match var {
            Some(var) => Amount::Var { var },
            None => start.max(1).into(),
        };
    }
    if let Amount::Number(value) = value {
        number(ui, value, range);
    }
}

/// The objectives that a stage of this story, or of another one, has: the
/// first ones of all stages, the second ones, and so on.
fn goals_list(words: Words, story: Option<&str>) -> Vec<(u16, String)> {
    let stages = match story {
        Some(key) if key != words.story.key => words
            .facts
            .story(key)
            .map_or_else(Vec::new, |s| s.goals.clone()),
        _ => goals_of(words.story),
    };
    let most = stages.iter().map(Vec::len).max().unwrap_or(0);
    let numbers = (1..).take(most);
    let named = numbers.map(|number: u16| {
        let same = stages
            .iter()
            .filter_map(|goals| goals.get(usize::from(number) - 1));
        let mut names: Vec<String> = same.map(|goal| words.objective(goal)).collect();
        names.dedup();
        (number, format!("{number}: {}", names.join(" / ")))
    });
    named.collect()
}

fn check_fields(ui: &mut Ui, salt: impl std::hash::Hash + Copy, check: &mut Check, side: Side) {
    const MOST: i64 = 1_000_000_000;
    let words = side.words;
    let compared = |ui: &mut Ui, op: &mut Op, value: &mut Amount, most: i64, but: Option<VarId>| {
        ui.horizontal(|ui| {
            ops(ui, salt, op, false);
            let least = if but.is_none() { 0 } else { -MOST };
            amount(ui, salt, value, least..=most, (side, but));
        });
    };
    match check {
        Check::Hour { op, value } => {
            compared(ui, op, value, 23, None);
            ui.weak("The hour in the game, from 0 to 23.");
        }
        Check::Weather { op, value } => {
            ui.horizontal(|ui| {
                ops(ui, salt, op, true);
                let all = words::WEATHERS.map(|w| (w, words::weather(w).to_owned()));
                one_of(ui, (salt, "weather"), 170.0, value, &all, "?");
            });
        }
        Check::Level { op, value } | Check::Gold { op, value } => {
            compared(ui, op, value, MOST, None);
        }
        Check::Item { item, op, value } => {
            pick(ui, (salt, "item"), item, &words.facts.items, &[]);
            compared(ui, op, value, MOST, None);
        }
        Check::Var { var, op, value } => {
            variable(ui, salt, 270.0, var, side);
            compared(ui, op, value, MOST, Some(*var));
            if side.vars().is_empty() {
                ui.weak("The story has no variables yet. Add one under \"Story\".");
            }
        }
        Check::Quest { story, op, value } => {
            whose(ui, salt, story, words);
            ui.horizontal(|ui| {
                ops(ui, salt, op, true);
                let all = words::PHASES.map(|p| (p, words::phase(p).to_owned()));
                one_of(ui, (salt, "phase"), 170.0, value, &all, "?");
            });
        }
        Check::Stage { story, op, value } => {
            if whose(ui, salt, story, words) {
                let all = stages(words, story.as_deref());
                *value = all.first().map_or(NodeId(0), |(id, _)| *id);
            }
            ops(ui, salt, op, true);
            let all = stages(words, story.as_deref());
            let unknown = "choose a stage";
            one_of(ui, (salt, "stage"), 300.0, value, &all, unknown);
        }
        Check::StageReady { story, op, value } => {
            whose(ui, salt, story, words);
            let mut ready = (*op != Op::NotEqual) == *value;
            let all = [
                (true, "is fulfilled".to_owned()),
                (false, "is not fulfilled".to_owned()),
            ];
            if one_of(ui, (salt, "ready"), 170.0, &mut ready, &all, "?") {
                (*op, *value) = (Op::Equal, ready);
            }
        }
        Check::Chance { value } => {
            ui.horizontal(|ui| {
                amount(ui, salt, value, 0..=100, (side, None));
                ui.weak("times out of 100");
            });
        }
        Check::Objective {
            story,
            objective,
            op,
            value,
        } => {
            if whose(ui, salt, story, words) {
                *objective = 1;
            }
            let all = goals_list(words, story.as_deref());
            let unknown = "choose an objective";
            one_of(ui, (salt, "goal"), 300.0, objective, &all, unknown);
            compared(ui, op, value, MOST, None);
            ui.weak("How much of it is done. In a stage without such an objective it is 0.");
        }
    }
}

/// What the settings of the story ask for: things that are about other stories
/// too.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Asked {
    ChangeKey,
    /// Put the quest into this storyline, at this place from 0 on.
    Line(String, usize),
    NewLine,
    Require(String),
    RemoveRequired(String),
}

/// How the quest stands among the others.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Among {
    /// The names of all storylines.
    pub lines: Vec<String>,
    /// Its place in its line from 0 on, and how many there are.
    pub place: (usize, usize),
    /// Key and name of all other quests.
    pub quests: Vec<(String, String)>,
}

fn storyline(ui: &mut Ui, info: &mut QuestInfo, among: &Among, asked: &mut Option<Asked>) {
    field(ui, "Storyline", |ui| {
        let mut all = vec![(String::new(), "none".to_owned())];
        all.extend(among.lines.iter().map(|line| (line.clone(), line.clone())));
        let mut line = info.line.trim().to_owned();
        let unknown = line.clone();
        if one_of(ui, "story line", 200.0, &mut line, &all, &unknown) {
            *asked = Some(Asked::Line(line, usize::MAX));
        }
        if ui.button("New").on_hover_text("A new storyline").clicked() {
            *asked = Some(Asked::NewLine);
        }
    });
    if !info.line.trim().is_empty() {
        field(ui, "Place", |ui| {
            let (place, many) = among.place;
            ui.label(format!("{} of {many}", place + 1));
            for (text, hint, there, to) in [
                ("\u{23f6}", "Earlier", place > 0, place.saturating_sub(1)),
                ("\u{23f7}", "Later", place + 1 < many, place + 1),
            ] {
                let button = ui.add_enabled(there, egui::Button::new(text).small());
                if button.on_hover_text(hint).clicked() {
                    *asked = Some(Asked::Line(info.line.clone(), to));
                }
            }
        });
    }
    field(ui, "Level", |ui| {
        number(ui, &mut info.level, 0..=1000);
        ui.weak(if info.level == 0 {
            "0: none is recommended"
        } else {
            "recommended, not required"
        });
    });
    ui.add_space(4.0);
    ui.label("Only after these quests are done");
    if info.requires.is_empty() {
        ui.weak("None: it can begin at once.");
    }
    for key in &info.requires {
        ui.horizontal(|ui| {
            match among.quests.iter().find(|(other, _)| other == key) {
                Some((_, name)) => ui.label(name),
                None => ui.colored_label(interface::skin::PROBLEM, format!("{key}: unknown")),
            };
            if ui
                .small_button("X")
                .on_hover_text("Not required any more")
                .clicked()
            {
                *asked = Some(Asked::RemoveRequired(key.clone()));
            }
        });
    }
    let free = among
        .quests
        .iter()
        .filter(|(key, _)| !info.requires.contains(key));
    let free: Vec<(String, String)> = free.cloned().collect();
    if !free.is_empty() {
        ui.menu_button("+ Add a quest", |ui| {
            for (key, name) in free {
                if ui.button(name).clicked() {
                    *asked = Some(Asked::Require(key));
                    ui.close();
                }
            }
        });
    }
}

/// The story as a whole.
pub fn settings(ui: &mut Ui, story: &mut StoryFile, among: &Among) -> Option<Asked> {
    let mut asked = None;
    card(ui, "Story", |ui| {
        field(ui, "Name", |ui| {
            let edit = egui::TextEdit::singleline(&mut story.name)
                .id(egui::Id::unique(("story name", story.id.0)))
                .desired_width(f32::INFINITY);
            ui.add(edit);
        });
        field(ui, "Key", |ui| {
            ui.monospace(&story.key);
            let hint = "The name of its file, and what other stories call it";
            if ui.small_button("Change").on_hover_text(hint).clicked() {
                asked = Some(Asked::ChangeKey);
            }
        });
        field(ui, "Number", |ui| {
            let hint = "What the game stores for players. It is never given to another story.";
            ui.monospace(story.id.to_string()).on_hover_text(hint);
        });
    });
    card(ui, "Quest", |ui| {
        let mut quest = story.quest.is_some();
        let hint = "A quest has stages and is in the player's quest log";
        ui.checkbox(&mut quest, "This story is a quest")
            .on_hover_text(hint);
        if quest != story.quest.is_some() {
            story.quest = quest.then(QuestInfo::default);
        }
        if let Some(info) = &mut story.quest {
            ui.add_space(4.0);
            ui.label("What it is about, for the quest log");
            let salt = (story.id.0, "summary");
            text(ui, salt, &mut info.summary, &story.vars, false, "");
            ui.checkbox(&mut info.repeatable, "It can be done again and again");
        }
    });
    if let Some(info) = &mut story.quest {
        card(ui, "Among the other quests", |ui| {
            storyline(ui, info, among, &mut asked);
        });
    }
    card(ui, "Variables", |ui| {
        ui.weak("Numbers that the story remembers for each player. They begin at 0.");
        let mut remove = None;
        for i in 0..story.vars.len() {
            let id = story.vars[i].id;
            let users = vars::users(story, id);
            let can_remove = vars::can_remove(story, id);
            ui.horizontal(|ui| {
                let edit = egui::TextEdit::singleline(&mut story.vars[i].name)
                    .id(egui::Id::unique(("story variable", story.id.0, id.0)))
                    .desired_width(210.0);
                ui.add(edit);
                ui.weak(match users {
                    0 => "not used".to_owned(),
                    1 => "used once".to_owned(),
                    many => format!("used {many} times"),
                });
                let button = egui::Button::new("X").small();
                let button = ui.add_enabled(can_remove, button);
                if button
                    .on_hover_text("Removes it")
                    .on_disabled_hover_text(if users > 0 {
                        "Only one that nothing uses can be removed"
                    } else {
                        "The file cannot remember yet that its number was used"
                    })
                    .clicked()
                {
                    remove = Some(id);
                }
            });
        }
        if let Some(id) = remove {
            vars::remove(story, id);
        }
        if ui.button("+ Add a variable").clicked() {
            let name = format!("variable {}", vars::highest(story).0.saturating_add(1));
            vars::add(story, &name);
        }
    });
    asked
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::stories::testing::{example, facts};

    #[test]
    fn a_new_check_is_attached_or_joined() {
        let mut story = example("wolves_at_the_gate");
        let asked = |story: &StoryFile| {
            let node = graph::node(story, NodeId(1)).unwrap();
            graph::asked(&node.kind, Slot::When)
        };
        assert_eq!(asked(&story), None);
        let first = grant(
            &mut story,
            NodeId(1),
            Wish::Check(Slot::When, Join::Replace),
        )
        .unwrap();
        assert_eq!(asked(&story), Some(first));
        let second = grant(&mut story, NodeId(1), Wish::Check(Slot::When, Join::And)).unwrap();
        let and = asked(&story).unwrap();
        let kind = &graph::node(&story, and).unwrap().kind;
        assert_eq!(kind.asks(), [first, second]);
        // One more at the "and" itself.
        let third = grant(&mut story, and, Wish::Check(Slot::Input(2), Join::And)).unwrap();
        let kind = &graph::node(&story, and).unwrap().kind;
        assert_eq!(kind.asks(), [first, second, third]);
        assert_eq!(grant(&mut story, NodeId(1), Wish::Detach(Slot::When)), None);
        assert_eq!(asked(&story), None);
    }

    #[test]
    fn objectives_are_offered_by_their_words() {
        let (story, facts) = (example("the_men_behind_the_wolves"), facts());
        let words = Words {
            story: &story,
            facts: &facts,
        };
        let other = goals_list(words, Some("wolves_at_the_gate"));
        assert_eq!(other.len(), 1);
        assert_eq!(other[0].0, 1);
        assert!(other[0].1.contains("Kill 8 x Wolf"), "{}", other[0].1);
        assert!(goals_list(words, Some("baker_greetings")).is_empty());
    }
}
