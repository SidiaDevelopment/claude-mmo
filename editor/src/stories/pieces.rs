//! Pieces beside the stories: their list, what they take and where they end,
//! and what happens to the boxes that use them.

use std::collections::BTreeSet;

use engine::egui::{self, RichText, Ui};
use story::file::Kind;
use story::{Held, NodeId, PieceFile, PieceInput, SlotType, Usage, MAX_PARTS};

use super::fields::type_name;
use super::graph;
use super::history::History;
use super::library::{renewed, Library};
use super::pick::{card, field, inner, number, one_of, pick, tools_for};
use super::words::Words;
use crate::workspace::CHOSEN;

const TYPES: [SlotType; 10] = [
    SlotType::Number,
    SlotType::Item,
    SlotType::Monster,
    SlotType::Person,
    SlotType::Place,
    SlotType::Area,
    SlotType::Object,
    SlotType::Variable,
    SlotType::Story,
    SlotType::YesNo,
];

/// What was clicked that is about more than the piece itself.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Asked {
    ChangeKey,
    /// Show this box of the piece.
    Go(NodeId),
    /// Show a place where the piece is used.
    Show(Usage),
    /// Bring the boxes that use it up to date.
    Renew,
}

/// Where a piece is used, as the settings show it.
pub struct Users {
    pub places: Vec<(Usage, String)>,
    /// How many of the boxes do not fit the piece as it is now.
    pub old: usize,
    /// What they lose when they are brought up to date.
    pub lost: Vec<String>,
}

/// What a box that uses a piece loses when it becomes `now`.
pub fn lost(words: Words, kind: &Kind, now: &Kind) -> Vec<String> {
    let (
        Kind::Piece {
            piece,
            slots,
            exits,
            ..
        },
        Kind::Piece {
            slots: new_slots,
            exits: new_exits,
            ..
        },
    ) = (kind, now)
    else {
        return Vec::new();
    };
    let mut lost = Vec::new();
    for slot in slots {
        let kept = new_slots
            .iter()
            .any(|new| new.input == slot.input && new.value == slot.value);
        if !kept && slot.value != Held::nothing(slot.takes) {
            let there = new_slots.iter().any(|new| new.input == slot.input);
            let what = match &slot.value {
                Held::Box(id) => format!("The line from box {id}"),
                Held::Number(number) => format!("The number {number}"),
                _ => "What is written".to_owned(),
            };
            lost.push(if there {
                let name = words.input_name(*piece, slot.input);
                format!("{what} in \"{name}\" is lost: it takes something else now.")
            } else {
                format!("{what} in an input that is gone is lost.")
            });
        }
    }
    let kept: BTreeSet<_> = new_exits.iter().filter_map(|exit| exit.to).collect();
    for exit in exits {
        if exit.to.is_some_and(|to| !kept.contains(&to)) {
            lost.push(format!("The line from \"{}\" is lost.", exit.exit));
        }
    }
    lost
}

pub fn users(library: &Library, piece: &PieceFile) -> Users {
    let sought = story::Sought::Piece(piece.id);
    let used = library.where_used(&sought);
    let places = used.into_iter().map(|usage| {
        let label = super::find::usage_label(library, &usage);
        (usage, label)
    });
    let mut users = Users {
        places: places.collect(),
        old: 0,
        lost: Vec::new(),
    };
    for entry in &library.entries {
        let Some(story) = entry.story() else {
            continue;
        };
        let words = Words {
            story,
            facts: &library.facts,
        };
        for node in &story.nodes {
            let now = renewed(piece, &node.kind).filter(|now| *now != node.kind);
            if let Some(now) = now {
                users.old += 1;
                let lost = lost(words, &node.kind, &now).into_iter();
                let place = format!("{}, box {}", entry.name(), node.id);
                users
                    .lost
                    .extend(lost.map(|what| format!("{place}: {what}")));
            }
        }
    }
    users
}

/// How often the boxes of the piece use an input.
fn uses(nodes: &[story::file::Node], id: u16) -> usize {
    let is_it = |kind: &Kind| matches!(kind, Kind::PieceInput { input, .. } if *input == id);
    nodes.iter().filter(|node| is_it(&node.kind)).count()
}

/// Another type for an input: its default is empty then, and its boxes give
/// the new type. Lines that do not fit any more are taken away.
pub fn retype(history: &mut History, id: u16, takes: SlotType) {
    let input = history
        .own
        .iter_mut()
        .flat_map(|own| &mut own.inputs)
        .find(|input| input.id == id);
    let Some(input) = input else {
        return;
    };
    input.takes = takes;
    input.default = Held::nothing(takes);
    let mut boxes = Vec::new();
    for node in &mut history.story.nodes {
        if let Kind::PieceInput { input, gives } = &mut node.kind {
            if *input == id && *gives != takes {
                *gives = takes;
                boxes.push(node.id);
            }
        }
    }
    for from in boxes {
        for (user, at) in history.story.fed_from(from) {
            graph::disconnect(&mut history.story, graph::Wire::Value(user, at));
        }
    }
}

pub fn add_input(own: &mut PieceFile) {
    let Some(id) = own.last_input.checked_add(1) else {
        return;
    };
    own.last_input = id;
    own.inputs.push(PieceInput {
        id,
        name: format!("input {id}"),
        takes: SlotType::Number,
        default: Held::Number(1),
    });
}

/// The piece as a whole: the side of the window while one is open.
pub fn settings(ui: &mut Ui, history: &mut History, words: Words, users: &Users) -> Option<Asked> {
    let mut asked = None;
    let key = history.story.key.clone();
    card(ui, "Piece", |ui| {
        ui.weak("Boxes that several stories can use. A story puts something into its inputs.");
        field(ui, "Name", |ui| {
            let edit = egui::TextEdit::singleline(&mut history.story.name)
                .id(egui::Id::unique(("piece name", &key)))
                .desired_width(f32::INFINITY);
            ui.add(edit);
        });
        field(ui, "Key", |ui| {
            ui.monospace(&key);
            let hint = "The name of its file. Stories go by its id, whatever it is called";
            if ui.small_button("Change").on_hover_text(hint).clicked() {
                asked = Some(Asked::ChangeKey);
            }
        });
        if let Some(own) = &history.own {
            field(ui, "Id", |ui| {
                let id = own.id.to_string();
                ui.monospace(super::words::short(&id, 14))
                    .on_hover_text(format!(
                        "{id}\nWhat stories find it by. It never changes, and no other has it."
                    ));
            });
        }
    });
    inputs(ui, history, words);
    card(ui, "Ways out", |ui| {
        ui.weak("A story goes on from each of them. Those with the same name are one.");
        for node in &history.story.nodes {
            if let Kind::PieceOut { name } = &node.kind {
                let name = if name.trim().is_empty() {
                    "no name yet"
                } else {
                    name
                };
                if ui.link(name).on_hover_text("Shows that box").clicked() {
                    asked = Some(Asked::Go(node.id));
                }
            }
        }
        ui.weak("Add the box \"The piece ends\" for one more.");
    });
    card(ui, "Where it is used", |ui| {
        if users.places.is_empty() {
            ui.weak("Nowhere yet. Drag it from the list into a story.");
        }
        for (usage, label) in &users.places {
            if ui.link(label).clicked() {
                asked = Some(Asked::Show(usage.clone()));
            }
        }
        if users.old > 0 {
            ui.add_space(4.0);
            let many = match users.old {
                1 => "One box still has the inputs and ways out from before.".to_owned(),
                many => format!("{many} boxes still have the inputs and ways out from before."),
            };
            ui.colored_label(CHOSEN, many);
            for lost in &users.lost {
                ui.colored_label(interface::skin::PROBLEM, lost);
            }
            let hint = "Changes the stories, as one step. They still have to be saved.";
            let button = ui.button("Bring them up to date").on_hover_text(hint);
            if button.clicked() {
                asked = Some(Asked::Renew);
            }
        }
    });
    asked
}

fn inputs(ui: &mut Ui, history: &mut History, words: Words) {
    let mut other: Option<(u16, SlotType)> = None;
    let nodes = &history.story.nodes;
    let Some(own) = &mut history.own else {
        return;
    };
    card(ui, "Inputs", |ui| {
        if own.inputs.is_empty() {
            ui.weak("None: it does the same in every story.");
        }
        let (mut order, len) = (None, own.inputs.len());
        for (i, input) in own.inputs.iter_mut().enumerate() {
            let used = uses(nodes, input.id);
            inner(ui, |ui| {
                ui.horizontal(|ui| {
                    let edit = egui::TextEdit::singleline(&mut input.name)
                        .id(egui::Id::unique(("piece input", input.id)))
                        .desired_width(200.0);
                    ui.add(edit);
                    let mut wish = None;
                    tools_for(ui, i, len, used == 0, &mut wish);
                    order = order.take().or(wish);
                });
                field(ui, "Takes", |ui| {
                    let types = TYPES.map(|type_| (type_, type_name(type_).to_owned()));
                    let mut takes = input.takes;
                    if one_of(ui, ("takes", input.id), 170.0, &mut takes, &types, "?") {
                        other = Some((input.id, takes));
                    }
                });
                default(ui, input, words);
                ui.weak(match used {
                    0 => "No box of the piece uses it yet.".to_owned(),
                    1 => "One box uses it, so it cannot be removed.".to_owned(),
                    many => format!("{many} boxes use it, so it cannot be removed."),
                });
            });
            ui.add_space(3.0);
        }
        if let Some(order) = order {
            order.apply(&mut own.inputs);
        }
        let button = egui::Button::new("+ Add an input");
        if ui.add_enabled(len < MAX_PARTS, button).clicked() {
            add_input(own);
        }
    });
    if let Some((id, takes)) = other {
        retype(history, id, takes);
    }
}

/// What a new box that uses the piece begins with.
fn default(ui: &mut Ui, input: &mut PieceInput, words: Words) {
    let facts = words.facts;
    let things = match input.takes {
        SlotType::Item => facts.items.clone(),
        SlotType::Monster => facts.monsters.clone(),
        SlotType::Person => facts.who.clone(),
        SlotType::Place => facts.places.clone(),
        SlotType::Area => facts.areas.clone(),
        SlotType::Object => facts.objects.clone(),
        SlotType::Number => {
            field(ui, "At first", |ui| {
                let mut now = match input.default {
                    Held::Number(number) => number,
                    _ => 0,
                };
                number(ui, &mut now, super::fields::ANY);
                if input.default != Held::Number(now) {
                    input.default = Held::Number(now);
                }
            });
            return;
        }
        SlotType::Variable | SlotType::Story | SlotType::YesNo => return,
    };
    field(ui, "At first", |ui| {
        let mut key = match &input.default {
            Held::Key(key) => key.clone(),
            _ => String::new(),
        };
        if pick(ui, ("default", input.id), &mut key, &things, &[]) {
            input.default = Held::Key(key);
        }
    });
}

/// For the list: what is behind a name.
pub fn about(piece: &PieceFile) -> RichText {
    let inputs = piece.inputs.len();
    let outs = piece.exits().len();
    let words = |many: usize, one: &str, more: &str| match many {
        1 => format!("1 {one}"),
        many => format!("{many} {more}"),
    };
    let inputs = words(inputs, "input", "inputs");
    let outs = words(outs, "way out", "ways out");
    RichText::new(format!("{inputs}, {outs}")).small()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::stories::testing::Folder;

    #[test]
    fn boxes_that_use_a_piece_lose_nothing_unasked() {
        let folder = Folder::new("piece-changes");
        let mut library = folder.library();
        let index = library.position("pieces/pay_for_it").unwrap();
        let flour = library.position("flour_for_the_baker").unwrap();
        let before = library.entries[flour].story().unwrap().clone();
        let history = library.entries[index].history.as_mut().unwrap();
        // Another name for its way out, one input more, and one that is gone.
        for node in &mut history.story.nodes {
            if let Kind::PieceOut { name } = &mut node.kind {
                "all is paid".clone_into(name);
            }
        }
        let own = history.own.as_mut().unwrap();
        add_input(own);
        own.inputs.remove(3);
        history.settle(false);
        library.check();
        let entry = &library.entries[flour];
        assert_eq!(
            entry.story(),
            Some(&before),
            "it stays until it is asked for"
        );
        assert!(entry.errors() > 0, "and it is said");
        let piece = library
            .facts
            .piece(crate::stories::testing::piece().id)
            .unwrap()
            .clone();
        let users = users(&library, &piece);
        assert_eq!((users.places.len(), users.old), (2, 2));
        assert_eq!(users.lost.len(), 2, "{:?}", users.lost);
        assert!(
            users.lost[0].contains("input that is gone"),
            "{:?}",
            users.lost
        );
        assert_eq!(library.renew_boxes(&piece), 2);
        library.check();
        // Another input is missing in the piece itself now, nothing else.
        let story = library.entries[flour].story().unwrap();
        let kind = &graph::node(story, NodeId(31)).unwrap().kind;
        let Kind::Piece { slots, exits, .. } = kind else {
            panic!("a piece");
        };
        assert_eq!(slots.len(), 6);
        assert_eq!(
            (exits[0].exit.as_str(), exits[0].to),
            ("all is paid", Some(NodeId(20))),
            "the line follows the new name"
        );
        // One step back for both stories.
        library.step(Some(flour), false).unwrap();
        assert_eq!(library.entries[flour].story(), Some(&before));
    }

    #[test]
    fn another_type_for_an_input_takes_its_lines_away() {
        let folder = Folder::new("piece-types");
        let mut library = folder.library();
        let index = library.position("pieces/pay_for_it").unwrap();
        let history = library.entries[index].history.as_mut().unwrap();
        let boxes = |history: &History| {
            let nodes = history.story.nodes.iter();
            let own = nodes.filter(|node| matches!(node.kind, Kind::PieceInput { input: 5, .. }));
            own.map(|node| (node.kind.gives(), history.story.fed_from(node.id).len()))
                .collect::<Vec<_>>()
        };
        assert!(boxes(history).iter().any(|(_, fed)| *fed > 0));
        retype(history, 5, SlotType::Item);
        assert!(boxes(history)
            .iter()
            .all(|now| *now == (Some(SlotType::Item), 0)));
        history.settle(false);
        history.undo();
        assert!(!history.changed());
    }
}
