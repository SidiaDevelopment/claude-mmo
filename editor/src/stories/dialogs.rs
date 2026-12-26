//! Questions that have to be answered before something is done.

use engine::egui::{self, Id, Key, Ui};
use interface::skin;
use story::NodeId;

use super::library::{Entry, Library};
use super::{Stories, Tab};

pub enum Dialog {
    New {
        name: String,
        quest: bool,
    },
    /// The name of a new piece. `cut`: it is made of the chosen boxes.
    NewPiece {
        name: String,
        cut: bool,
    },
    Rename {
        /// The key of the story it is about.
        of: String,
        name: String,
        key: String,
        problem: String,
    },
    Delete {
        of: String,
        name: String,
        /// It has a file: its number is noted as used.
        file: bool,
        quest: bool,
        asked_by: Vec<String>,
    },
    /// The name of a storyline: of a new one, or another one for `of`. `put`:
    /// the quest that goes into the new one.
    Line {
        of: Option<String>,
        name: String,
        put: Option<String>,
    },
    DeleteStages(Vec<NodeId>),
    /// No piece can be made of the chosen boxes, and why.
    Refused(String),
    ChangedOnDisk,
    Reload,
    /// The window is to be closed, but these stories are not saved.
    Close(Vec<String>),
}

impl Dialog {
    pub fn rename(entry: &Entry) -> Self {
        Self::Rename {
            of: entry.key.clone(),
            name: entry.story().map_or("", |s| s.name.as_str()).to_owned(),
            key: entry.bare_key().to_owned(),
            problem: String::new(),
        }
    }

    pub fn delete(library: &Library, index: usize) -> Self {
        let entry = &library.entries[index];
        Self::Delete {
            of: entry.key.clone(),
            name: entry.name().to_owned(),
            file: entry.has_file(),
            quest: entry.story().is_some_and(|story| story.quest.is_some()),
            asked_by: library.asked_by(index),
        }
    }
}

/// What was clicked at the bottom of a dialog.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Answer {
    None,
    Cancel,
    Yes,
    /// The second way to do it.
    Other,
}

fn buttons(ui: &mut Ui, yes: &str, enabled: bool, other: Option<&str>) -> Answer {
    ui.add_space(8.0);
    let mut answer = Answer::None;
    ui.horizontal(|ui| {
        if ui.add_enabled(enabled, egui::Button::new(yes)).clicked() {
            answer = Answer::Yes;
        }
        if let Some(other) = other {
            if ui.button(other).clicked() {
                answer = Answer::Other;
            }
        }
        if ui.button("Cancel").clicked() || ui.input(|i| i.key_pressed(Key::Escape)) {
            answer = Answer::Cancel;
        }
    });
    answer
}

fn name_field(ui: &mut Ui, label: &str, text: &mut String, first: bool) {
    ui.label(label);
    let edit = ui.add(egui::TextEdit::singleline(text).desired_width(360.0));
    if first && ui.memory(|m| m.focused().is_none()) {
        edit.request_focus();
    }
}

impl Stories {
    pub(super) fn dialogs(&mut self, ctx: &egui::Context) {
        let Some(mut dialog) = self.dialog.take() else {
            return;
        };
        let modal = egui::Modal::new(Id::unique("story dialog"));
        let answer = modal.show(ctx, |ui| {
            ui.set_width(420.0);
            self.ask(ui, &mut dialog)
        });
        let enter = ctx.input(|i| i.key_pressed(Key::Enter));
        let typing = match &dialog {
            Dialog::New { name, .. }
            | Dialog::NewPiece { name, .. }
            | Dialog::Rename { name, .. }
            | Dialog::Line { name, .. } => !name.trim().is_empty(),
            _ => false,
        };
        let answer = match answer.inner {
            Answer::None if enter && typing => Answer::Yes,
            answer => answer,
        };
        match answer {
            Answer::None => self.dialog = Some(dialog),
            Answer::Cancel => {}
            answer => self.answer(ctx, dialog, answer),
        }
    }

    fn ask(&self, ui: &mut Ui, dialog: &mut Dialog) -> Answer {
        match dialog {
            Dialog::New { name, quest } => {
                ui.heading("A new story");
                name_field(ui, "Name", name, true);
                ui.checkbox(quest, "It is a quest");
                if let Ok(library) = &self.library {
                    if !name.trim().is_empty() {
                        ui.weak(format!("Its file: {}.json", library.free_key(name)));
                    }
                }
                buttons(ui, "Make it", !name.trim().is_empty(), None)
            }
            Dialog::NewPiece { name, cut } => {
                ui.heading(if *cut {
                    "A piece of the chosen boxes"
                } else {
                    "A new piece"
                });
                ui.weak(if *cut {
                    "The boxes move into the piece, and one box that uses it takes their place. \
                     Lines that lead into them become its inputs, those that lead out its ways \
                     out."
                } else {
                    "Boxes that several stories can use."
                });
                name_field(ui, "Name", name, true);
                buttons(ui, "Make it", !name.trim().is_empty(), None)
            }
            Dialog::Rename {
                name, key, problem, ..
            } => {
                ui.heading("Rename");
                name_field(ui, "Name", name, true);
                name_field(ui, "Key, which is also the name of its file", key, false);
                ui.weak(
                    "The name can be changed at any time. The key is changed in all files at \
                     once, also in stories that ask about this one, and that cannot be undone.",
                );
                if !problem.is_empty() {
                    ui.colored_label(skin::PROBLEM, problem.as_str());
                }
                buttons(ui, "Rename", !name.trim().is_empty(), None)
            }
            Dialog::Delete {
                name,
                file,
                quest,
                asked_by,
                ..
            } => {
                ui.heading("Delete it?");
                ui.label(format!("\"{name}\" is deleted for good."));
                if *file {
                    ui.label(
                        "Its file is removed, and its number is noted in retired.toml, so that \
                         nothing else ever gets it. This cannot be undone here.",
                    );
                }
                if *quest {
                    ui.label("Players who have this quest lose it.");
                }
                if !asked_by.is_empty() {
                    ui.colored_label(
                        skin::PROBLEM,
                        format!(
                            "These use it or ask about it, and will have errors: {}",
                            asked_by.join(", ")
                        ),
                    );
                }
                buttons(ui, "Delete", true, None)
            }
            Dialog::Line { of, name, .. } => {
                let (title, yes) = match of {
                    Some(_) => ("Rename the storyline", "Rename"),
                    None => ("A new storyline", "Make it"),
                };
                ui.heading(title);
                ui.weak("Quests that belong together and follow each other.");
                name_field(ui, "Name", name, true);
                buttons(ui, yes, !name.trim().is_empty(), None)
            }
            Dialog::DeleteStages(stages) => {
                let many = stages.len() > 1;
                ui.heading(if many {
                    "Delete stages of the quest?"
                } else {
                    "Delete a stage of the quest?"
                });
                ui.label(
                    "Players may be in it right now. When they enter the game next, the quest \
                     is as if they had never started it, and they are told so.",
                );
                buttons(ui, "Delete", true, None)
            }
            Dialog::Refused(why) => {
                ui.heading("No piece can be made of these boxes");
                ui.label(why.as_str());
                ui.add_space(8.0);
                if ui.button("All right").clicked() || ui.input(|i| i.key_pressed(Key::Escape)) {
                    return Answer::Cancel;
                }
                Answer::None
            }
            Dialog::ChangedOnDisk => {
                ui.heading("The file has changed");
                ui.label(
                    "Somebody else has changed the file of this story since it was opened here. \
                     Saving replaces their changes with yours.",
                );
                buttons(ui, "Save mine anyway", true, Some("Take theirs"))
            }
            Dialog::Reload => {
                ui.heading("Reload without saving?");
                ui.label("The changes to the open story are lost. Others that are not saved stay.");
                buttons(ui, "Reload", true, None)
            }
            Dialog::Close(unsaved) => {
                ui.heading("Close without saving?");
                ui.label("These stories are not saved:");
                for name in unsaved {
                    ui.strong(name.as_str());
                }
                buttons(ui, "Save all and close", true, Some("Close without saving"))
            }
        }
    }

    fn answer(&mut self, ctx: &egui::Context, dialog: Dialog, answer: Answer) {
        match dialog {
            Dialog::New { name, quest } => self.make(ctx, &name, quest),
            Dialog::NewPiece { name, cut } => self.make_piece(ctx, &name, cut),
            Dialog::Rename { of, name, key, .. } => self.rename(&of, name, key),
            Dialog::Delete { of, .. } => self.delete_story(&of),
            Dialog::Line { of, name, put } => self.name_line(of, name.trim(), put),
            Dialog::DeleteStages(_) => self.delete_chosen(true),
            Dialog::ChangedOnDisk if answer == Answer::Yes => {
                self.save(true);
            }
            Dialog::Refused(_) => {}
            Dialog::ChangedOnDisk | Dialog::Reload => self.reload(true),
            Dialog::Close(_) => self.leave = answer == Answer::Other || self.save_all(),
        }
    }

    fn make(&mut self, ctx: &egui::Context, name: &str, quest: bool) {
        let Ok(library) = &mut self.library else {
            return;
        };
        match library.create(name, quest) {
            Ok(index) => {
                let key = library.entries[index].key.clone();
                self.open(&key);
                self.tab = Tab::Story;
                self.note =
                    "Made a new story. Right click in the middle to add its first box.".to_owned();
                // The field of the dialog is gone.
                ctx.memory_mut(|m| m.stop_text_input());
            }
            Err(problem) => self.note = problem,
        }
    }

    pub(super) fn make_piece(&mut self, ctx: &egui::Context, name: &str, cut: bool) {
        let index = self.index();
        let Ok(library) = &mut self.library else {
            return;
        };
        ctx.memory_mut(|m| m.stop_text_input());
        if !cut {
            match library.create_piece(name) {
                Ok(index) => {
                    let key = library.entries[index].key.clone();
                    self.open(&key);
                    self.tab = Tab::Story;
                    self.note = "Made a new piece. Say at the side what it takes.".to_owned();
                }
                Err(problem) => self.note = problem,
            }
            return;
        }
        let Some(index) = index else {
            return;
        };
        let chosen: Vec<NodeId> = library.entries[index].look.chosen.iter().copied().collect();
        self.note = match library.cut_out(index, &chosen, name) {
            Ok(_) => {
                let entry = &mut library.entries[index];
                // The box that uses it.
                let new = entry.story().and_then(|story| story.nodes.last());
                if let Some(id) = new.map(|node| node.id) {
                    entry.look.choose([id]);
                }
                format!(
                    "Made the piece \"{}\". It is in the list at the left. Double click its box to \
                     open it.",
                    name.trim()
                )
            }
            Err(refused) => {
                self.dialog = Some(Dialog::Refused(refused));
                return;
            }
        };
    }

    fn rename(&mut self, of: &str, name: String, key: String) {
        let Ok(library) = &mut self.library else {
            return;
        };
        let Some(index) = library.position(of) else {
            return;
        };
        match library.change_key(index, key.trim()) {
            Ok(index) => {
                let entry = &mut library.entries[index];
                if self.open == of {
                    self.open.clone_from(&entry.key);
                }
                if let Some(history) = &mut entry.history {
                    history.story.name.clone_from(&name);
                }
                self.note = "Renamed.".to_owned();
            }
            Err(problem) => {
                self.dialog = Some(Dialog::Rename {
                    of: of.to_owned(),
                    name,
                    key,
                    problem,
                });
            }
        }
    }

    fn delete_story(&mut self, key: &str) {
        let Ok(library) = &mut self.library else {
            return;
        };
        let Some(index) = library.position(key) else {
            return;
        };
        self.note = match library.delete(index) {
            Ok(()) => "Deleted.".to_owned(),
            Err(problem) => problem,
        };
        if self.index().is_none() {
            let library = self.library.as_ref().ok();
            let near = library.and_then(|l| l.entries.get(index).or(l.entries.last()));
            self.open = near.map_or_else(String::new, |entry| entry.key.clone());
        }
    }
}
