//! The fields of the chosen box, and of the story as a whole.

use engine::egui::{self, Color32, RichText, Sense, Ui, Vec2};
use ids::AssetId;
use story::file::{During, Kind, ObjectiveKind, QuestInfo, Question, StoryFile, Var};
use story::{Held, NodeId, Outcome, Phase, SlotAt, SlotInfo, SlotType, Sought, MAX_PARTS};

use super::canvas::{color, type_color};
use super::facts::{is_piece, Facts, Thing};
use super::fields::{self, Field};
use super::graph::{self, offer, Join, Pin, Wire};
use super::layout;
use super::pick::{card, field, inner, number, one_of, pick, text, tools, Fill, Move};
use super::vars;
use super::words::{self, Words};
use crate::workspace::CHOSEN;

/// What the fields need to know; the story as it was before this frame.
#[derive(Clone, Copy)]
struct Side<'a> {
    words: Words<'a>,
    id: NodeId,
    /// The boxes that give a number, for texts.
    numbers: &'a [(NodeId, String)],
}

impl<'a> Side<'a> {
    fn facts(&self) -> &'a Facts {
        self.words.facts
    }

    fn vars(&self) -> &'a [Var] {
        &self.words.story.vars
    }

    fn fill(&self) -> Fill<'a> {
        Fill {
            vars: self.vars(),
            boxes: self.numbers,
        }
    }
}

/// What was clicked that is about more than the box itself.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Wish {
    Go(NodeId),
    /// A new check at a condition pin; how it is joined with what is there.
    Check(SlotAt, Join),
    Detach(SlotAt),
    /// This box is to feed the slot.
    Plug(SlotAt, NodeId),
    /// What is written in the slot becomes a box, for this slot or for all
    /// that hold the same.
    Turn(SlotAt, bool),
    /// What the box at the other end holds is written into the slot.
    WriteIn(SlotAt),
    /// A list of all places that use this.
    Used(Sought),
    /// Show the boxes of this piece.
    OpenPiece(AssetId),
}

/// What of the game is written in a slot.
pub fn sought_in(story: &StoryFile, slot: &SlotInfo) -> Option<Sought> {
    match &slot.holds {
        Held::Key(key) if key.is_empty() => None,
        Held::Key(key) if slot.at == SlotAt::Speaker && special(key) => None,
        Held::Key(key) => Some(Sought::Thing(slot.takes, key.clone())),
        Held::Var(id) => Some(Sought::Var(story.key.clone(), *id)),
        _ => None,
    }
}

/// What of the game a box holds, or the piece it uses.
pub fn sought_by(kind: &Kind) -> Option<Sought> {
    match kind {
        Kind::Piece { piece, .. } => piece.map(Sought::Piece),
        kind => {
            let key = kind.key().filter(|key| !key.is_empty())?;
            Some(Sought::Thing(kind.gives()?, key.to_owned()))
        }
    }
}

/// What came of a wish.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Granted {
    /// The box to go to.
    pub go: Option<NodeId>,
    /// What there is to say about it.
    pub say: Option<String>,
}

/// Does what was wished for. `size`: how big each box is, so that a new one
/// covers none.
pub fn grant(
    story: &mut StoryFile,
    id: NodeId,
    wish: Wish,
    size: impl Fn(NodeId) -> Vec2,
) -> Granted {
    let done = match wish {
        Wish::Go(id) => Ok(Some(id)),
        Wish::Detach(at) => {
            graph::disconnect(story, Wire::Value(id, at));
            Ok(None)
        }
        Wish::Plug(at, from) => graph::attach(story, (id, at), from).map(|()| None),
        Wish::Turn(at, all) => {
            let kind = graph::boxed(story, id, at);
            let place = kind.and_then(|kind| beside(story, id, at, &kind, size));
            let place = place.unwrap_or_default();
            graph::turn(story, (id, at), all, place).map(|_| None)
        }
        Wish::WriteIn(at) => {
            let from = story.node(id).and_then(|node| graph::fed(&node.kind, at));
            let from = from.ok_or(graph::Refused::Missing);
            from.and_then(|from| graph::write_in(story, from, Some((id, at))).map(|()| None))
        }
        Wish::Check(at, how) => check(story, id, at, how, size).map(Some),
        // Not about this story alone.
        Wish::Used(_) | Wish::OpenPiece(_) => Ok(None),
    };
    match done {
        Ok(go) => Granted { go, say: None },
        Err(refused) => Granted {
            go: None,
            say: Some(refused.words()),
        },
    }
}

/// Where a new value box stands that feeds this slot.
pub fn beside(
    story: &StoryFile,
    id: NodeId,
    at: SlotAt,
    new: &Kind,
    size: impl Fn(NodeId) -> Vec2,
) -> Option<[i32; 2]> {
    let node = story.node(id)?;
    let [x, y] = node.at;
    let new = super::boxes::small_size(new)?;
    let taken = graph::fed(&node.kind, at).is_some();
    #[expect(clippy::cast_possible_truncation, reason = "boxes are small")]
    let [wide, high] = [new.x as i32, new.y as i32];
    let place = match at {
        SlotAt::When | SlotAt::Input(_) | SlotAt::Answer(_) => {
            // Above the box, and beside what is there already.
            let right = match at {
                _ if taken => 260,
                SlotAt::Input(i) => i32::try_from(i).unwrap_or(0) * 260,
                SlotAt::Answer(_) => -80 - wide / 2,
                _ => 0,
            };
            [x.saturating_add(right), y.saturating_sub(high + 40)]
        }
        _ => [x.saturating_sub(wide + 40), y],
    };
    Some(layout::free(story, size, place, new))
}

/// A new question at a condition pin.
fn check(
    story: &mut StoryFile,
    id: NodeId,
    at: SlotAt,
    how: Join,
    size: impl Fn(NodeId) -> Vec2,
) -> Result<NodeId, graph::Refused> {
    let missing = graph::Refused::Missing;
    let check = Kind::Is {
        question: Question::Quest {
            story: None,
            value: Phase::Active,
        },
    };
    let place = beside(story, id, at, &check, size).ok_or(missing)?;
    let new = graph::add(story, check, place, None).ok_or(graph::Refused::Full)?;
    if graph::is_taken(story, (id, at)) {
        graph::join(story, (id, at), new, how)?;
    } else {
        graph::attach(story, (id, at), new)?;
    }
    Ok(new)
}

/// The fields of a box. Returns what was clicked that is about more than it.
pub fn node(
    ui: &mut Ui,
    story: &mut StoryFile,
    id: NodeId,
    facts: &Facts,
    focus: bool,
) -> Option<Wish> {
    let before = story.clone();
    let words = Words {
        story: &before,
        facts,
    };
    let plain = words.plain();
    let numbers = before.nodes.iter();
    let numbers = numbers.filter(|node| node.kind.gives() == Some(SlotType::Number));
    let numbers: Vec<(NodeId, String)> = numbers
        .filter_map(|node| Some((node.id, words::short(&plain.value_box(&node.kind)?, 60))))
        .collect();
    let side = Side {
        words,
        id,
        numbers: &numbers,
    };
    let node = graph::node_mut(story, id)?;
    let offer = offer(&node.kind);
    ui.add_space(6.0);
    ui.horizontal(|ui| {
        let (rect, _) = ui.allocate_exact_size(egui::vec2(16.0, 16.0), Sense::hover());
        let gives = node.kind.gives();
        let of = gives.map_or(color(offer.group), type_color);
        let round = if gives.is_some() { 8.0 } else { 3.0 };
        ui.painter().rect_filled(rect, round, of);
        ui.label(RichText::new(offer.label).heading().color(CHOSEN));
        ui.weak(format!("box {id}"));
    });
    ui.weak(offer.about);
    let mut wish = None;
    fields(ui, &mut node.kind, side, focus, &mut wish);
    if let Some(sought) = sought_by(&node.kind) {
        ui.add_space(6.0);
        if ui.button("Where is this used?").clicked() {
            wish = Some(Wish::Used(sought));
        }
    }

    let content = words.content(&node.kind);
    if !content.pins.is_empty() {
        card(ui, "Goes on with", |ui| {
            for (pin, name) in &content.pins {
                leads(ui, &mut node.kind, *pin, name, words, &mut wish);
            }
            ui.weak("Drag from a dot at the right side of the box to draw a line.");
        });
    }
    if let Some(gives) = node.kind.gives() {
        card(ui, "Gives", |ui| {
            if let Some(says) = plain.value_box(&node.kind) {
                ui.label(RichText::new(says).color(type_color(gives)));
            }
            feeds(ui, words, id, gives, &mut wish);
        });
    }
    wish
}

/// All that needs a value box.
fn feeds(ui: &mut Ui, words: Words, id: NodeId, gives: SlotType, wish: &mut Option<Wish>) {
    let story = words.story;
    let fed = story.fed_from(id);
    let shown = story.nodes.iter();
    let shown: Vec<NodeId> = shown
        .filter(|node| node.kind.shown().contains(&id))
        .map(|node| node.id)
        .collect();
    ui.add_space(4.0);
    if fed.is_empty() && shown.is_empty() {
        ui.weak(format!(
            "Nothing needs it yet. Drag from its own pin to a slot for {gives}."
        ));
        return;
    }
    ui.weak("It feeds");
    for (user, at) in fed {
        ui.horizontal(|ui| {
            if ui.link(called(words, user)).clicked() {
                *wish = Some(Wish::Go(user));
            }
            if let Some(node) = story.node(user) {
                ui.weak(fields::slot_name(&node.kind, at));
            }
        });
    }
    for user in shown {
        ui.horizontal(|ui| {
            if ui.link(called(words, user)).clicked() {
                *wish = Some(Wish::Go(user));
            }
            ui.weak("in the words");
        });
    }
}

/// A box in a few words, for a link to it.
fn called(words: Words, id: NodeId) -> String {
    let Some(node) = graph::node(words.story, id) else {
        return "a box that is gone".to_owned();
    };
    let title = graph::box_name(words.story, id);
    match words.brief(&node.kind) {
        brief if brief.is_empty() => title,
        brief => format!("{title}: {}", words::short(&brief, 30)),
    }
}

fn leads(
    ui: &mut Ui,
    kind: &mut Kind,
    pin: Pin,
    name: &str,
    words: Words,
    wish: &mut Option<Wish>,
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
            *wish = Some(Wish::Go(to));
        }
        let hint = "Takes the line away";
        if ui.small_button("X").on_hover_text(hint).clicked() {
            if let Some(target) = graph::target_mut(kind, pin) {
                *target = None;
            }
        }
    });
}

/// A text of the box that the player reads.
fn words_of(
    ui: &mut Ui,
    side: Side,
    salt: impl std::hash::Hash,
    line: &mut String,
    focus: bool,
    hint: &str,
) {
    text(ui, (side.id, salt), line, side.fill(), focus, hint);
}

fn fields(ui: &mut Ui, kind: &mut Kind, side: Side, focus: bool, wish: &mut Option<Wish>) {
    if let Some(during) = graph::during_mut(kind) {
        part(ui, during, side);
    }
    // What is in lists of its own.
    match kind {
        Kind::Choice { options } => {
            card(ui, "Answers", |ui| {
                let (mut order, len) = (None, options.len());
                for (i, option) in options.iter_mut().enumerate() {
                    inner(ui, |ui| {
                        ui.horizontal(|ui| {
                            ui.strong(format!("Answer {}", i + 1));
                            tools(ui, i, len, &mut order);
                        });
                        let hint = "What the player says";
                        let focus = focus && i == 0;
                        words_of(ui, side, ("answer", i), &mut option.text, focus, hint);
                        ui.checkbox(&mut option.once, "Only once")
                            .on_hover_text("A player who has chosen it is never offered it again");
                        condition(ui, SlotAt::Answer(i), option.when, side, wish);
                    });
                    ui.add_space(4.0);
                }
                more(ui, "Add an answer", options, graph::new_option);
                apply(order, options);
            });
            return;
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
            return;
        }
        Kind::And { inputs } => return joined(ui, "All of these", inputs, side, wish),
        Kind::Or { inputs } => return joined(ui, "At least one of these", inputs, side, wish),
        Kind::Not { input } => {
            card(ui, "The opposite of", |ui| {
                condition(ui, SlotAt::Input(0), *input, side, wish);
            });
            return;
        }
        Kind::Finish { outcome } => {
            card(ui, "How it ends", |ui| {
                ui.radio_value(outcome, Outcome::Done, "The quest is done");
                ui.radio_value(outcome, Outcome::Failed, "The quest has failed");
            });
            return;
        }
        Kind::Exchange { .. } => return exchange(ui, kind, side, wish),
        Kind::Stage { .. } => return stage(ui, kind, side, focus, wish),
        _ => {}
    }
    let title = match kind {
        Kind::Talk { .. } => "Who",
        Kind::OnKill { .. } => "Which monster",
        Kind::OnPickup { .. } => "Which item",
        Kind::OnEnter { .. } => "Which area",
        Kind::OnUse { .. } => "Which object",
        Kind::ChangeRegard { .. } => "Whose regard",
        Kind::Wait { .. } => "How long",
        Kind::Piece { .. } => "The piece",
        Kind::PieceInput { .. } => "Which input",
        Kind::PieceOut { .. } => "This way out",
        Kind::Say { .. } => "Line",
        Kind::Notify { .. } => "Message",
        Kind::Set { .. } => "What to remember",
        Kind::Branch { .. }
        | Kind::Shop {}
        | Kind::PieceIn { .. }
        | Kind::Start { .. }
        | Kind::Gold {}
        | Kind::Level {}
        | Kind::Hour {} => "",
        _ => "What it holds",
    };
    if !title.is_empty() {
        card(ui, title, |ui| plain(ui, kind, side, focus, wish));
    }
    if let Some(when) = kind.slot(SlotAt::When) {
        let when = match when.holds {
            Held::Box(id) => Some(id),
            _ => None,
        };
        only_if(ui, when, side, wish);
    }
}

/// The fields of a box that has no lists.
fn plain(ui: &mut Ui, kind: &mut Kind, side: Side, focus: bool, wish: &mut Option<Wish>) {
    match kind {
        Kind::Item { .. } => choice(ui, "Item", kind, Field::Thing, side),
        Kind::Monster { .. } => choice(ui, "Monster", kind, Field::Thing, side),
        Kind::Person { .. } => choice(ui, "Person", kind, Field::Thing, side),
        Kind::Number { .. } => written(ui, "Number", kind, Field::Number),
        Kind::Objective { .. } => {
            written(ui, "Objective", kind, Field::Nth);
            ui.weak("1 is the first objective of the stage that the player is in.");
        }
        Kind::Is { .. } => choice(ui, "Asks for", kind, Field::What, side),
        Kind::PieceInput { .. } => {
            choice(ui, "Input", kind, Field::Which, side);
            ui.weak("The inputs themselves are changed under \"Story\".");
        }
        Kind::PieceOut { name } => {
            field(ui, "Name", |ui| {
                ui.add(egui::TextEdit::singleline(name).desired_width(f32::INFINITY));
            });
            ui.weak(
                "A story sees a way out with this name. Several with the same name are one \
                 way for it.",
            );
        }
        Kind::Piece { piece, .. } => {
            let id = *piece;
            choice(ui, "Piece", kind, Field::Which, side);
            let now = side.facts().piece(id);
            let now = now.and_then(|piece| super::library::renewed(piece, kind));
            if let Some(now) = now.filter(|now| now != kind) {
                inner(ui, |ui| {
                    ui.colored_label(CHOSEN, "The piece has changed since.");
                    for lost in super::pieces::lost(side.words, kind, &now) {
                        ui.weak(lost);
                    }
                    let hint = "Its inputs and ways out as they are now";
                    let button = ui.button("Take over the changes");
                    if button.on_hover_text(hint).clicked() {
                        *kind = now;
                    }
                });
            }
            let known = side.facts().piece(id).is_some();
            let button = ui.add_enabled(known, egui::Button::new("Open the piece"));
            if let (Some(id), true) = (id, button.clicked()) {
                *wish = Some(Wish::OpenPiece(id));
            }
            ui.add_space(4.0);
        }
        Kind::Var { .. } | Kind::Set { .. } if side.vars().is_empty() => {
            ui.weak("The story has no variables yet. Add one under \"Story\".");
        }
        _ => {}
    }
    if let Kind::Set { .. } = kind {
        choice(ui, "It", kind, Field::Op, side);
    }
    let between = matches!(kind, Kind::Math { .. } | Kind::Compare { .. });
    for info in kind.slots() {
        if info.takes == SlotType::YesNo {
            if let (SlotAt::Piece(i), Kind::Piece { piece, slots, .. }) = (info.at, &*kind) {
                let name = slots
                    .get(i)
                    .map(|slot| side.words.input_name(*piece, slot.input));
                ui.label(name.unwrap_or_default());
                let from = match info.holds {
                    Held::Box(id) => Some(id),
                    _ => None,
                };
                condition(ui, info.at, from, side, wish);
            }
            continue;
        }
        if between && info.at == SlotAt::B {
            let name = if matches!(kind, Kind::Math { .. }) {
                "How"
            } else {
                "Is it so"
            };
            choice(ui, name, kind, Field::Op, side);
        }
        slot(ui, kind, info.at, side, wish);
    }
    match kind {
        Kind::Is { .. } => choice(ui, "Yes if it is", kind, Field::Answer, side),
        Kind::Talk { topic, .. } => {
            ui.add_space(4.0);
            ui.label("What the player chooses to begin this");
            let hint = "Empty: this is what they say when nothing else fits";
            words_of(ui, side, "topic", topic, focus, hint);
            ui.weak(
                "If several beginnings fit for the same person, the player first \
                 chooses among these words.",
            );
        }
        Kind::Say { text, .. } => {
            ui.add_space(4.0);
            words_of(ui, side, "line", text, focus, "What they say");
        }
        Kind::Notify { text, .. } => {
            let hint = "What is shown on the screen";
            words_of(ui, side, "message", text, focus, hint);
        }
        Kind::Roll { .. } => {
            ui.weak("Both ends can come up.");
        }
        Kind::Chance { .. } => {
            ui.weak("Yes so many times out of 100.");
        }
        Kind::ChangeRegard { .. } => {
            ui.weak("Below 0 they think worse of the player. It stays from -100 to 100.");
        }
        Kind::Wait { .. } => {
            ui.weak("Up to 60 seconds. Whoever leaves the game before goes on after it.");
        }
        _ => {}
    }
}

/// One of a list, which is no slot.
fn choice(ui: &mut Ui, name: &str, kind: &mut Kind, what: Field, side: Side) {
    field(ui, name, |ui| {
        let all = fields::choices(side.words, kind, what);
        let mut key = fields::chosen(kind, what).unwrap_or_default();
        let changed = if what == Field::Thing {
            pick(ui, what, &mut key, &all, &[])
        } else {
            let all: Vec<(String, String)> = all
                .into_iter()
                .map(|thing| (thing.key, thing.label))
                .collect();
            one_of(ui, (what, name), 230.0, &mut key, &all, "choose one")
        };
        if changed {
            fields::choose(side.words, kind, what, &key);
        }
    });
}

/// A number, which is no slot.
fn written(ui: &mut Ui, name: &str, kind: &mut Kind, what: Field) {
    field(ui, name, |ui| {
        if let Some(now) = fields::number(kind, what) {
            let mut value = now;
            number(ui, &mut value, fields::range(what));
            if value != now {
                fields::set_number(kind, what, value);
            }
        }
    });
}

/// A slot: what is written there, with a way to take it from a box, or what
/// the box says that feeds it.
fn slot(ui: &mut Ui, kind: &mut Kind, at: SlotAt, side: Side, wish: &mut Option<Wish>) {
    let Some(info) = kind.slot(at) else {
        return;
    };
    let name = match (at, &*kind) {
        (SlotAt::Piece(i), Kind::Piece { piece, slots, .. }) => {
            let input = slots.get(i).map_or(0, |slot| slot.input);
            words::short(&side.words.input_name(*piece, input), 14)
        }
        _ => words::capital(&fields::slot_name(kind, at)),
    };
    if let Held::Box(from) = info.holds {
        field(ui, &name, |ui| {
            let says = side.words.plain().slot(&info);
            let says = RichText::new(says).color(type_color(info.takes));
            ui.add(egui::Label::new(says).wrap());
        });
        field(ui, "", |ui| {
            if ui
                .button("Show it")
                .on_hover_text("The box that feeds it")
                .clicked()
            {
                *wish = Some(Wish::Go(from));
            }
            let from = side.words.story.node(from);
            if from.is_some_and(|from| from.kind.is_constant()) {
                let hint = "What the box holds is written here instead of the line";
                let button = ui.button("Write into the slot").on_hover_text(hint);
                if button.clicked() {
                    *wish = Some(Wish::WriteIn(at));
                }
            }
            if ui
                .button("Take away")
                .on_hover_text("Takes the line away")
                .clicked()
            {
                *wish = Some(Wish::Detach(at));
            }
        });
        return;
    }
    field(ui, &name, |ui| {
        let what = Field::Slot(at);
        let boxes = super::boxes::has_boxes(info.takes) || is_piece(side.words.story);
        let sought = sought_in(side.words.story, &info);
        if let Some(now) = fields::number(kind, what) {
            let mut value = now;
            number(ui, &mut value, fields::range(what));
            if value != now {
                fields::set_number(kind, what, value);
            }
        } else if let Some(mut key) = fields::chosen(kind, what) {
            let all = fields::choices(side.words, kind, what);
            let (more, all): (Vec<Thing>, Vec<Thing>) = all
                .into_iter()
                .partition(|thing| at == SlotAt::Speaker && special(&thing.key));
            let more: Vec<(&str, &str)> = more
                .iter()
                .map(|thing| (thing.key.as_str(), thing.label.as_str()))
                .collect();
            let room = if boxes || sought.is_some() { 62.0 } else { 0.0 };
            let picked = ui.scope(|ui| {
                ui.set_max_width(ui.available_width() - room);
                pick(ui, what, &mut key, &all, &more)
            });
            if picked.inner {
                fields::choose(side.words, kind, what, &key);
            }
        }
        if boxes || sought.is_some() {
            ui.menu_button("More", |ui| {
                if let Some(sought) = &sought {
                    if ui.button("Where is this used?").clicked() {
                        *wish = Some(Wish::Used(sought.clone()));
                        ui.close();
                    }
                }
                if boxes {
                    from_box(ui, at, side, wish);
                }
            })
            .response
            .on_hover_text("Let a box give it, or see where it is used");
        }
    });
}

fn special(key: &str) -> bool {
    fields::SPEAKERS.iter().any(|(special, ..)| *special == key)
}

/// How a slot can get its value from a box.
fn from_box(ui: &mut Ui, at: SlotAt, side: Side, wish: &mut Option<Wish>) {
    ui.set_min_width(300.0);
    let (story, id) = (side.words.story, side.id);
    let Some(info) = story.node(id).and_then(|node| node.kind.slot(at)) else {
        return;
    };
    let same = story.same_written(id, at).len();
    if same > 0 && ui.button("Turn into a box").clicked() {
        *wish = Some(Wish::Turn(at, false));
        ui.close();
    }
    if same > 1 {
        let words = format!("The same for all {same} slots that hold it");
        if ui.button(words).clicked() {
            *wish = Some(Wish::Turn(at, true));
            ui.close();
        }
    }
    let boxes = story.nodes.iter();
    let boxes = boxes.filter(|node| node.kind.gives() == Some(info.takes));
    let mut boxes = boxes.peekable();
    ui.separator();
    if info.constant {
        ui.weak(
            "This has to be known when the story is loaded: only a box in which it is \
             chosen or written fits, not one that works it out.",
        );
    }
    if boxes.peek().is_none() {
        ui.weak(format!("No box gives {} yet.", info.takes));
    }
    let words = side.words.plain();
    for node in boxes {
        let says = words.value_box(&node.kind).unwrap_or_default();
        let says = format!("{}  (box {})", words::short(&says, 50), node.id);
        let can = story.can_plug(id, at, node.id);
        let button = ui.add_enabled(can.is_ok(), egui::Button::new(says).frame(false));
        if button.clicked() {
            *wish = Some(Wish::Plug(at, node.id));
            ui.close();
        }
        if let Err(why) = can {
            button.on_disabled_hover_text(why.to_string());
        }
    }
}

fn exchange(ui: &mut Ui, kind: &mut Kind, side: Side, wish: &mut Option<Wish>) {
    card(ui, "Takes from the player", |ui| {
        stacks(ui, kind, false, side, wish);
        slot(ui, kind, SlotAt::TakeGold, side, wish);
    });
    card(ui, "Gives to the player", |ui| {
        stacks(ui, kind, true, side, wish);
        slot(ui, kind, SlotAt::GiveGold, side, wish);
        slot(ui, kind, SlotAt::GiveXp, side, wish);
        ui.weak(
            "It happens as a whole or not at all: it is not possible if something \
             to take is missing, or if the bag is full.",
        );
    });
}

fn stacks(ui: &mut Ui, kind: &mut Kind, gives: bool, side: Side, wish: &mut Option<Wish>) {
    let len = match kind {
        Kind::Exchange { give, .. } if gives => give.len(),
        Kind::Exchange { take, .. } => take.len(),
        _ => 0,
    };
    let mut order = None;
    for i in 0..len {
        inner(ui, |ui| {
            ui.horizontal(|ui| {
                ui.strong(format!("Item {}", i + 1));
                tools(ui, i, len, &mut order);
            });
            let (item, count) = if gives {
                (SlotAt::GiveItem(i), SlotAt::GiveCount(i))
            } else {
                (SlotAt::TakeItem(i), SlotAt::TakeCount(i))
            };
            slot(ui, kind, item, side, wish);
            slot(ui, kind, count, side, wish);
        });
        ui.add_space(3.0);
    }
    if let Kind::Exchange { give, take, .. } = kind {
        let list = if gives { give } else { take };
        more(ui, "Add an item", list, || {
            graph::new_stack(first(&side.facts().items))
        });
        apply(order, list);
    }
}

fn stage(ui: &mut Ui, kind: &mut Kind, side: Side, focus: bool, wish: &mut Option<Wish>) {
    let mut order = None;
    if let Kind::Stage { text, .. } = kind {
        card(ui, "In the quest log", |ui| {
            words_of(ui, side, "stage", text, focus, "What the player has to do");
        });
    }
    card(ui, "Objectives", |ui| {
        let len = match kind {
            Kind::Stage { objectives, .. } => objectives.len(),
            _ => 0,
        };
        if len == 0 {
            ui.weak("None: the quest waits here until another box moves it on.");
        }
        for i in 0..len {
            inner(ui, |ui| {
                ui.horizontal(|ui| {
                    let kinds = words::OBJECTIVES;
                    let kinds = kinds.map(|kind| (kind, words::objective_kind(kind).to_owned()));
                    if let Kind::Stage { objectives, .. } = kind {
                        let goal = &mut objectives[i];
                        if one_of(ui, ("goal", i), 110.0, &mut goal.kind, &kinds, "?") {
                            goal.target = first(things(side.facts(), goal.kind)).into();
                            let along = goal.kind == ObjectiveKind::Escort;
                            goal.to = if along {
                                goal.count = 1.into();
                                first(&side.facts().places).into()
                            } else {
                                "".into()
                            };
                        }
                    }
                    tools(ui, i, len, &mut order);
                });
                slot(ui, kind, SlotAt::Target(i), side, wish);
                if kind.slot(SlotAt::Goal(i)).is_some() {
                    slot(ui, kind, SlotAt::Goal(i), side, wish);
                    ui.weak(
                        "They walk with the player from here on. If they fall or are left \
                         behind, the way \"lost on the way\" is taken.",
                    );
                } else {
                    slot(ui, kind, SlotAt::Count(i), side, wish);
                }
            });
            ui.add_space(3.0);
        }
        if let Kind::Stage { objectives, .. } = kind {
            more(ui, "Add an objective", objectives, || {
                graph::new_objective(ObjectiveKind::Kill, first(&side.facts().monsters))
            });
            apply(order, objectives);
        }
    });
    card(ui, "Time limit", |ui| {
        let limit = Field::Slot(SlotAt::TimeLimit);
        if let Some(now) = fields::number(kind, limit) {
            let mut limited = now != 0;
            ui.checkbox(&mut limited, "It has to be done in time");
            if limited != (now != 0) {
                fields::set_number(kind, limit, if limited { 60 } else { 0 });
            }
        }
        if fields::number(kind, limit) != Some(0) {
            slot(ui, kind, SlotAt::TimeLimit, side, wish);
            if let Some(now) = fields::number(kind, limit) {
                ui.weak(duration(now));
            }
            ui.weak("When it is over, the way \"time ran out\" is taken.");
        }
    });
    if let Kind::Stage {
        objectives, busy, ..
    } = kind
    {
        let along = objectives
            .iter()
            .any(|goal| goal.kind == ObjectiveKind::Escort);
        if along || !busy.is_empty() {
            card(ui, "While they walk with somebody else", |ui| {
                let hint = "Empty: they say nothing special";
                words_of(ui, side, "busy", busy, false, hint);
                ui.weak("What another player hears who speaks to them then.");
            });
        }
    }
}

/// "90 seconds: 1 min 30 s".
pub fn duration(seconds: i64) -> String {
    let (hours, minutes, rest) = (seconds / 3600, seconds / 60 % 60, seconds % 60);
    let parts = [(hours, "h"), (minutes, "min"), (rest, "s")];
    let parts = parts.iter().filter(|(many, _)| *many > 0);
    let parts: Vec<String> = parts.map(|(many, of)| format!("{many} {of}")).collect();
    if parts.is_empty() {
        "0 s".to_owned()
    } else {
        parts.join(" ")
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
        condition(ui, SlotAt::When, when, side, wish);
    });
}

/// What is attached to a condition pin, as a sentence.
fn condition(ui: &mut Ui, slot: SlotAt, when: Option<NodeId>, side: Side, wish: &mut Option<Wish>) {
    let Some(id) = when else {
        ui.horizontal(|ui| {
            ui.weak(match slot {
                SlotAt::Input(_) => "Nothing is attached yet.",
                _ => "No condition: always.",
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
            *wish = Some(Wish::Check(SlotAt::Input(len), Join::And));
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

fn things(facts: &Facts, kind: ObjectiveKind) -> &[Thing] {
    match kind {
        ObjectiveKind::Kill => &facts.monsters,
        ObjectiveKind::Collect => &facts.items,
        ObjectiveKind::Talk => &facts.who,
        ObjectiveKind::Reach => &facts.places,
        ObjectiveKind::Use => &facts.objects,
        ObjectiveKind::Escort => &facts.persons,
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
    Used(Sought),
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
            let fill = Fill {
                vars: &story.vars,
                boxes: &[],
            };
            text(ui, salt, &mut info.summary, fill, false, "");
            ui.checkbox(&mut info.repeatable, "It can be done again and again");
            ui.checkbox(&mut info.share, "Shared with the party")
                .on_hover_text(
                    "When one of a party begins it, the others are asked whether they want to, \
                     too",
                );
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
                    .desired_width(190.0);
                ui.add(edit);
                let hint = "Where is this used?";
                if ui.small_button("?").on_hover_text(hint).clicked() {
                    asked = Some(Asked::Used(Sought::Var(story.key.clone(), id)));
                }
                ui.weak(match users {
                    0 => "not used".to_owned(),
                    1 => "used once".to_owned(),
                    many => format!("used {many} times"),
                });
                let button = egui::Button::new("X").small();
                let button = ui.add_enabled(can_remove, button);
                if button
                    .on_hover_text("Removes it")
                    .on_disabled_hover_text("Only one that nothing uses can be removed")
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
    use crate::stories::boxes::small_size;
    use crate::stories::testing::example;
    use engine::egui::vec2;

    fn granted(story: &mut StoryFile, id: u16, wish: Wish) -> Granted {
        let before = story.clone();
        let size = |id| {
            let kind = before.node(id).map(|node| &node.kind);
            kind.and_then(small_size).unwrap_or(vec2(200.0, 100.0))
        };
        grant(story, NodeId(id), wish, size)
    }

    #[test]
    fn a_new_check_is_attached_or_joined() {
        let mut story = example("wolves_at_the_gate");
        let when = SlotAt::When;
        let fed = |story: &StoryFile| graph::fed(&story.node(NodeId(1)).unwrap().kind, when);
        assert_eq!(fed(&story), None);
        let first = granted(&mut story, 1, Wish::Check(when, Join::Replace));
        let first = first.go.unwrap();
        assert_eq!(fed(&story), Some(first));
        let second = granted(&mut story, 1, Wish::Check(when, Join::And));
        let second = second.go.unwrap();
        let and = fed(&story).unwrap();
        assert_eq!(story.node(and).unwrap().kind.plugged(), [first, second]);
        // One more at the "and" itself.
        let third = Wish::Check(SlotAt::Input(2), Join::And);
        let third = granted(&mut story, and.0, third).go.unwrap();
        let joined = story.node(and).unwrap().kind.plugged();
        assert_eq!(joined, [first, second, third]);
        granted(&mut story, 1, Wish::Detach(when));
        assert_eq!(fed(&story), None);
    }

    #[test]
    fn a_written_value_becomes_a_box_and_is_written_again() {
        let before = example("wolves_at_the_gate");
        let mut story = before.clone();
        let xp = SlotAt::GiveXp;
        granted(&mut story, 24, Wish::Turn(xp, false));
        let new = graph::fed(&story.node(NodeId(24)).unwrap().kind, xp).unwrap();
        let new = story.node(new).unwrap();
        assert_eq!(new.kind, Kind::Number { value: 200 });
        // To the left of the box, above whatever is there.
        assert!(new.at[0] + 120 < story.node(NodeId(24)).unwrap().at[0]);
        granted(&mut story, 24, Wish::WriteIn(xp));
        assert_eq!(story.nodes, before.nodes);
    }

    #[test]
    fn what_is_worked_out_does_not_fit_where_it_has_to_be_known() {
        let mut story = example("wolves_at_the_gate");
        let before = story.clone();
        // How many wolves, from the variable.
        let wish = Wish::Plug(SlotAt::Count(0), NodeId(56));
        let done = granted(&mut story, 10, wish);
        assert!(done.say.unwrap().contains("when the story is loaded"));
        assert_eq!(story, before);
    }
}
