//! The fields of the chosen box, and of the story as a whole.

use engine::egui::{self, Color32, RichText, Sense, Ui};
use story::file::{
    During, Key, Kind, Number, Objective, ObjectiveKind, QuestInfo, Question, Slot as Filled,
    Stack, StoryFile, Var,
};
use story::{NodeId, Outcome, Phase, VarId, MAX_PARTS};

use super::canvas::color;
use super::facts::{Facts, Thing};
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
            let check = Kind::Is {
                question: Question::Quest {
                    story: None,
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
    if node.kind.is_value() {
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
                field(ui, "Spoken to", |ui| {
                    choose(ui, "who", who, &facts.who, &[])
                });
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
                    choose(ui, "monster", monster, &facts.monsters, &[])
                });
            });
            only_if(ui, *when, side, wish);
        }
        Kind::OnPickup { item, when, .. } => {
            card(ui, "Which item", |ui| {
                field(ui, "Received", |ui| {
                    choose(ui, "item", item, &facts.items, &[])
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
                    choose(ui, "speaker", speaker, &facts.who, &more)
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
                    amount(ui, value, i32::MIN.into()..=i32::MAX.into());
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
                field(ui, "Gold", |ui| amount(ui, take_gold, 0..=1_000_000_000));
            });
            card(ui, "Gives to the player", |ui| {
                stacks(ui, "give", give, facts);
                field(ui, "Gold", |ui| amount(ui, give_gold, 0..=1_000_000_000));
                field(ui, "Experience", |ui| {
                    amount(ui, give_xp, 0..=1_000_000_000)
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
        Kind::Shop {} | Kind::Start { .. } => {}
        // The other value boxes: what they give, as a sentence.
        _ => {
            card(ui, "Gives", |ui| {
                ui.label(RichText::new(side.words.condition(Some(id))).color(CHOSEN));
            });
        }
    }
}

/// A slot for a number. What a box gives can only be read here.
fn amount(ui: &mut Ui, slot: &mut Number, range: std::ops::RangeInclusive<i64>) {
    match slot {
        Filled::Written(value) => {
            number(ui, value, range);
        }
        Filled::From(id) => {
            ui.weak(format!("from box {id}"));
        }
    }
}

/// The same for a thing.
fn choose(
    ui: &mut Ui,
    salt: impl std::hash::Hash,
    slot: &mut Key,
    things: &[Thing],
    more: &[(&str, &str)],
) {
    match slot {
        Filled::Written(key) => {
            pick(ui, salt, key, things, more);
        }
        Filled::From(id) => {
            ui.weak(format!("from box {id}"));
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

fn first(things: &[Thing]) -> &str {
    things.first().map_or("", |t| t.key.as_str())
}

fn stacks(ui: &mut Ui, salt: &str, list: &mut Vec<Stack>, facts: &Facts) {
    let (mut wish, len) = (None, list.len());
    for (i, stack) in list.iter_mut().enumerate() {
        inner(ui, |ui| {
            ui.horizontal(|ui| {
                amount(ui, &mut stack.count, 1..=u16::MAX.into());
                ui.label("x");
                tools(ui, i, len, &mut wish);
            });
            choose(ui, (salt, i), &mut stack.item, &facts.items, &[]);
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
                    objective.target = first(things(facts, objective.kind)).into();
                }
                amount(ui, &mut objective.count, 1..=u16::MAX.into());
                ui.label("x");
                tools(ui, i, len, &mut wish);
            });
            let things = things(facts, objective.kind);
            choose(ui, ("goal target", i), &mut objective.target, things, &[]);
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
    use crate::stories::testing::example;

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
        assert_eq!(kind.uses(), [first, second]);
        // One more at the "and" itself.
        let third = grant(&mut story, and, Wish::Check(Slot::Input(2), Join::And)).unwrap();
        let kind = &graph::node(&story, and).unwrap().kind;
        assert_eq!(kind.uses(), [first, second, third]);
        assert_eq!(grant(&mut story, NodeId(1), Wish::Detach(Slot::When)), None);
        assert_eq!(asked(&story), None);
    }
}
