//! The fields of the chosen box, and of the story as a whole.

use engine::egui::{self, Color32, RichText, Sense, Ui};
use story::file::{Kind, Objective, ObjectiveKind, Op, QuestInfo, Stack, StoryFile, Term, Var};
use story::{NodeId, Outcome, Phase, VarId, Weather, MAX_PARTS};

use super::canvas::color;
use super::facts::{Facts, Thing};
use super::graph::{self, offer, Pin};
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
    fields(ui, &mut node.kind, side, focus);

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
    go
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
        let what = graph::node(words.story, to).map_or_else(
            || "a box that is gone".to_owned(),
            |node| {
                let content = words.content(&node.kind);
                let row = content.rows.first().map_or("", |(_, row)| row.as_str());
                let title = format!("{} {to}", content.title);
                if row.is_empty() {
                    title
                } else {
                    format!("{title}: {}", words::short(row, 22))
                }
            },
        );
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

fn fields(ui: &mut Ui, kind: &mut Kind, side: Side, focus: bool) {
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
            only_if(ui, when, side);
        }
        Kind::OnKill { monster, when, .. } => {
            card(ui, "Which monster", |ui| {
                field(ui, "Killed", |ui| {
                    pick(ui, "monster", monster, &facts.monsters, &[])
                });
            });
            only_if(ui, when, side);
        }
        Kind::OnPickup { item, when, .. } => {
            card(ui, "Which item", |ui| {
                field(ui, "Received", |ui| {
                    pick(ui, "item", item, &facts.items, &[])
                });
            });
            only_if(ui, when, side);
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
                let (mut wish, len) = (None, options.len());
                for (i, option) in options.iter_mut().enumerate() {
                    inner(ui, |ui| {
                        ui.horizontal(|ui| {
                            ui.strong(format!("Answer {}", i + 1));
                            tools(ui, i, len, &mut wish);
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
                        let empty = "Always shown.";
                        conditions(ui, ("answer", i), &mut option.when, side, empty);
                    });
                    ui.add_space(4.0);
                }
                more(ui, "Add an answer", options, graph::new_option);
                apply(wish, options);
            });
        }
        Kind::Branch { cases, .. } => {
            card(ui, "Ways", |ui| {
                ui.weak("The first way whose conditions all hold is taken.");
                let (mut wish, len) = (None, cases.len());
                for (i, case) in cases.iter_mut().enumerate() {
                    inner(ui, |ui| {
                        ui.horizontal(|ui| {
                            ui.strong(format!("Way {}", i + 1));
                            tools(ui, i, len, &mut wish);
                        });
                        let empty = "Without a condition it is always taken.";
                        conditions(ui, ("case", i), &mut case.when, side, empty);
                    });
                    ui.add_space(4.0);
                }
                more(ui, "Add a way", cases, graph::new_case);
                apply(wish, cases);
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

fn only_if(ui: &mut Ui, when: &mut Vec<Term>, side: Side) {
    card(ui, "Only if", |ui| {
        conditions(ui, "when", when, side, "No conditions: always.");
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
    Chance,
}

const SORTS: [(Sort, &str); 10] = [
    (Sort::Quest, "The state of a quest"),
    (Sort::Stage, "The stage of a quest"),
    (Sort::StageReady, "The stage is fulfilled"),
    (Sort::Var, "A variable of the story"),
    (Sort::Item, "Carried items"),
    (Sort::Gold, "Gold"),
    (Sort::Level, "Level"),
    (Sort::Hour, "The hour of the day"),
    (Sort::Weather, "The weather"),
    (Sort::Chance, "Chance"),
];

fn sort(term: &Term) -> Sort {
    match term {
        Term::Hour { .. } => Sort::Hour,
        Term::Weather { .. } => Sort::Weather,
        Term::Level { .. } => Sort::Level,
        Term::Gold { .. } => Sort::Gold,
        Term::Item { .. } => Sort::Item,
        Term::Var { .. } => Sort::Var,
        Term::Quest { .. } => Sort::Quest,
        Term::Stage { .. } => Sort::Stage,
        Term::StageReady { .. } => Sort::StageReady,
        Term::Chance { .. } => Sort::Chance,
    }
}

fn new_term(sort: Sort, words: Words) -> Term {
    let op = Op::Equal;
    match sort {
        Sort::Hour => Term::Hour {
            op: Op::AtLeast,
            value: 8,
        },
        Sort::Weather => Term::Weather {
            op,
            value: Weather::Rain,
        },
        Sort::Level => Term::Level {
            op: Op::AtLeast,
            value: 2,
        },
        Sort::Gold => Term::Gold {
            op: Op::AtLeast,
            value: 10,
        },
        Sort::Item => Term::Item {
            item: first(&words.facts.items),
            op: Op::AtLeast,
            value: 1,
        },
        Sort::Var => Term::Var {
            var: words.story.vars.first().map_or(VarId(0), |var| var.id),
            op,
            value: 0,
        },
        Sort::Quest => Term::Quest {
            story: None,
            op,
            value: Phase::Active,
        },
        Sort::Stage => Term::Stage {
            story: None,
            op,
            value: stages(words, None).first().map_or(NodeId(0), |(id, _)| *id),
        },
        Sort::StageReady => Term::StageReady {
            story: None,
            op,
            value: true,
        },
        Sort::Chance => Term::Chance { value: 50 },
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

/// A list of terms that must all hold.
fn conditions(
    ui: &mut Ui,
    salt: impl std::hash::Hash + Copy,
    when: &mut Vec<Term>,
    side: Side,
    empty: &str,
) {
    if when.is_empty() {
        ui.weak(empty);
    }
    let (mut wish, len) = (None, when.len());
    for (i, term) in when.iter_mut().enumerate() {
        egui::Frame::new()
            .stroke(egui::Stroke::new(1.0, Color32::from_gray(58)))
            .corner_radius(4.0)
            .inner_margin(egui::Margin::symmetric(7, 5))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal(|ui| {
                    ui.weak(if i == 0 { "if" } else { "and" });
                    let mut now = sort(term);
                    let sorts = SORTS.map(|(sort, name)| (sort, name.to_owned()));
                    if one_of(ui, (salt, i, "sort"), 175.0, &mut now, &sorts, "?") {
                        *term = new_term(now, side.words);
                    }
                    tools(ui, i, len, &mut wish);
                });
                ui.horizontal_wrapped(|ui| term_fields(ui, (salt, i), term, side));
            });
    }
    let quest = side.words.story.quest.is_some();
    more(ui, "Add a condition", when, || graph::new_term(quest));
    apply(wish, when);
}

fn ops(ui: &mut Ui, salt: impl std::hash::Hash, op: &mut Op, only_equal: bool) {
    let most = if only_equal { 2 } else { words::OPS.len() };
    let all: Vec<(Op, String)> = words::OPS[..most]
        .iter()
        .map(|op| (*op, words::op(*op).to_owned()))
        .collect();
    one_of(ui, (salt, "op"), 88.0, op, &all, words::op(*op));
}

/// Which story a term is about. True if it is another one now.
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
    ui.label("of");
    one_of(ui, (salt, "story"), 140.0, story, &all, &unknown)
}

fn term_fields(ui: &mut Ui, salt: impl std::hash::Hash + Copy, term: &mut Term, side: Side) {
    const MOST: i64 = 1_000_000_000;
    let words = side.words;
    match term {
        Term::Hour { op, value } => {
            ops(ui, salt, op, false);
            number(ui, value, 0..=23);
            ui.weak("o'clock");
        }
        Term::Weather { op, value } => {
            ops(ui, salt, op, true);
            let all = words::WEATHERS.map(|w| (w, words::weather(w).to_owned()));
            one_of(ui, (salt, "weather"), 110.0, value, &all, "?");
        }
        Term::Level { op, value } | Term::Gold { op, value } => {
            ops(ui, salt, op, false);
            number(ui, value, 0..=MOST);
        }
        Term::Item { item, op, value } => {
            pick(ui, (salt, "item"), item, &words.facts.items, &[]);
            ops(ui, salt, op, false);
            number(ui, value, 0..=MOST);
        }
        Term::Var { var, op, value } => {
            variable(ui, salt, 120.0, var, side);
            ops(ui, salt, op, false);
            number(ui, value, -MOST..=MOST);
        }
        Term::Quest { story, op, value } => {
            whose(ui, salt, story, words);
            ops(ui, salt, op, true);
            let all = words::PHASES.map(|p| (p, words::phase(p).to_owned()));
            one_of(ui, (salt, "phase"), 92.0, value, &all, "?");
        }
        Term::Stage { story, op, value } => {
            if whose(ui, salt, story, words) {
                let all = stages(words, story.as_deref());
                *value = all.first().map_or(NodeId(0), |(id, _)| *id);
            }
            ops(ui, salt, op, true);
            let all = stages(words, story.as_deref());
            let unknown = format!("{value} is no stage");
            one_of(ui, (salt, "stage"), 290.0, value, &all, &unknown);
        }
        Term::StageReady { story, op, value } => {
            whose(ui, salt, story, words);
            let mut ready = (*op != Op::NotEqual) == *value;
            let all = [
                (true, "is fulfilled".to_owned()),
                (false, "is not fulfilled".to_owned()),
            ];
            if one_of(ui, (salt, "ready"), 130.0, &mut ready, &all, "?") {
                (*op, *value) = (Op::Equal, ready);
            }
        }
        Term::Chance { value } => {
            number(ui, value, 0..=100);
            ui.weak("times out of 100");
        }
    }
}

/// What the settings of the story ask for.
#[derive(Default)]
pub struct Asked {
    pub change_key: bool,
}

/// The story as a whole.
pub fn settings(ui: &mut Ui, story: &mut StoryFile) -> Asked {
    let mut asked = Asked::default();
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
            asked.change_key = ui.small_button("Change").on_hover_text(hint).clicked();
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
