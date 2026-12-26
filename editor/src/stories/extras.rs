//! What the side of the window shows for a group and for a note.

use engine::egui::{self, vec2, Color32, Id, RichText, Sense, Stroke, StrokeKind, Ui};
use story::file::StoryFile;
use story::NodeId;

use super::canvas::Extra;
use super::groups::{rgb, COLOURS};
use super::pick::{card, field};
use crate::workspace::CHOSEN;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Asked {
    Fold(u32),
    Choose(u32),
    Ungroup(u32),
    DeleteNote(u32),
}

fn colours(ui: &mut Ui, now: &mut String) {
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 6.0;
        for (colour, name) in COLOURS {
            let (rect, response) = ui.allocate_exact_size(vec2(24.0, 24.0), Sense::click());
            let is_now = *now == colour;
            let edge = if is_now {
                Stroke::new(2.5, CHOSEN)
            } else {
                Stroke::new(1.0, Color32::from_gray(90))
            };
            ui.painter()
                .rect(rect, 5.0, rgb(colour), edge, StrokeKind::Inside);
            if response.on_hover_text(name).clicked() {
                colour.clone_into(now);
            }
        }
    });
}

/// `write`: the words want the keyboard.
pub fn show(ui: &mut Ui, story: &mut StoryFile, on: Extra, write: bool) -> Option<Asked> {
    let mut asked = None;
    ui.add_space(6.0);
    match on {
        Extra::Group(id) => {
            let mut groups = story.canvas.groups.iter_mut();
            let group = groups.find(|group| group.id == id)?;
            ui.label(RichText::new("Group").heading().color(CHOSEN));
            ui.weak("A frame around boxes that belong together. The game knows nothing of it.");
            card(ui, "Look", |ui| {
                field(ui, "Name", |ui| {
                    let edit = egui::TextEdit::singleline(&mut group.name)
                        .id(Id::unique(("group name", id)))
                        .desired_width(f32::INFINITY);
                    let edit = ui.add(edit);
                    if write {
                        edit.request_focus();
                    }
                });
                field(ui, "Colour", |ui| colours(ui, &mut group.colour));
            });
            card(ui, "Boxes", |ui| {
                ui.label(match group.nodes.len() {
                    1 => "1 box".to_owned(),
                    many => format!("{many} boxes"),
                });
                ui.weak("Drag a box into the frame or out of it. Drag the bar to move them all.");
                ui.horizontal(|ui| {
                    let fold = if group.folded { "Unfold" } else { "Fold" };
                    if ui.button(fold).clicked() {
                        asked = Some(Asked::Fold(id));
                    }
                    if ui.button("Choose its boxes").clicked() {
                        asked = Some(Asked::Choose(id));
                    }
                });
                let hint = "Only the frame goes (Del)";
                let button = ui.button("Delete the group, keep its boxes");
                if button.on_hover_text(hint).clicked() {
                    asked = Some(Asked::Ungroup(id));
                }
            });
        }
        Extra::Note(id) => {
            let mut notes = story.canvas.notes.iter_mut();
            let note = notes.find(|note| note.id == id)?;
            ui.label(RichText::new("Note").heading().color(CHOSEN));
            ui.weak("For whoever works on the story. The game knows nothing of it.");
            card(ui, "Text", |ui| {
                let edit = egui::TextEdit::multiline(&mut note.text)
                    .id(Id::unique(("note text", id)))
                    .desired_rows(8)
                    .desired_width(f32::INFINITY);
                let edit = ui.add(edit);
                if write {
                    edit.request_focus();
                }
                ui.add_space(4.0);
                field(ui, "Colour", |ui| colours(ui, &mut note.colour));
                ui.weak("Drag its lower right corner to change its size.");
                if ui.button("Delete the note").clicked() {
                    asked = Some(Asked::DeleteNote(id));
                }
            });
        }
    }
    asked
}

/// The boxes of a group.
pub fn members(story: &StoryFile, id: u32) -> Vec<NodeId> {
    let mut groups = story.canvas.groups.iter();
    let group = groups.find(|group| group.id == id);
    group.map_or_else(Vec::new, |group| group.nodes.clone())
}

pub fn add_note(story: &mut StoryFile, at: [i32; 2]) -> u32 {
    let id = story.canvas.new_note_id();
    story.canvas.notes.push(story::Note {
        id,
        at,
        size: [260, 100],
        text: String::new(),
        colour: COLOURS[2].0.to_owned(),
    });
    id
}
