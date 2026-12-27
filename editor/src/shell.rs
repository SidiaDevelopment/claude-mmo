//! What every workspace of the editor has around it: the menus at the top,
//! the Project panel, the tabs of the open files, the line at the bottom and
//! the questions about changes that are not saved.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use engine::egui::{
    self, pos2, vec2, Align, Align2, Color32, FontId, Id, Key, LayerId, Layout, Modifiers, Rect,
    RichText, Sense, Stroke, Ui, UiBuilder,
};

use crate::icons;
use crate::project::{Mark, Project};

pub const BAD: Color32 = Color32::from_rgb(240, 110, 100);
pub const DOUBT: Color32 = Color32::from_rgb(232, 190, 90);
/// Changes that are not saved.
pub const CHANGED: Color32 = Color32::from_rgb(255, 196, 64);
/// Behind what is worked on: darker than the panels.
pub const STAGE: Color32 = Color32::from_rgb(20, 20, 23);
const PANEL: Color32 = Color32::from_rgb(32, 33, 37);
const STRIP: Color32 = Color32::from_rgb(26, 27, 30);

/// The whole window, to take the panels from.
pub fn root(ctx: &egui::Context) -> Ui {
    let builder = UiBuilder::new()
        .layer_id(LayerId::background())
        .max_rect(ctx.content_rect());
    let mut root = Ui::new(ctx.clone(), Id::unique("editor"), builder);
    root.spacing_mut().item_spacing = vec2(8.0, 6.0);
    root
}

/// How the editor itself looks. Called once.
pub fn style(ctx: &egui::Context) {
    ctx.all_styles_mut(|style| {
        let v = &mut style.visuals;
        v.panel_fill = PANEL;
        v.window_fill = Color32::from_rgb(38, 39, 44);
        v.extreme_bg_color = Color32::from_rgb(16, 16, 18);
        v.faint_bg_color = Color32::from_rgb(38, 39, 44);
        v.widgets.noninteractive.bg_stroke = Stroke::new(1.0, Color32::from_rgb(52, 54, 60));
        v.selection.bg_fill = Color32::from_rgb(34, 96, 150);
        v.selection.stroke = Stroke::new(1.0, Color32::from_rgb(190, 220, 250));
        v.window_stroke = Stroke::new(1.0, Color32::from_rgb(62, 64, 72));
        style.spacing.menu_margin = egui::Margin::symmetric(6, 6);
        style.interaction.tooltip_delay = 0.4;
    });
}

/// The title of a panel, with room for buttons at its right end.
pub fn header(ui: &mut Ui, title: &str, right: impl FnOnce(&mut Ui)) {
    let width = ui.available_width();
    let (rect, _) = ui.allocate_exact_size(vec2(width, 26.0), Sense::hover());
    // Over the margins of the panel, from edge to edge.
    let strip = rect.expand2(vec2(ui.spacing().window_margin.leftf() + 2.0, 0.0));
    let strip = strip.intersect(ui.clip_rect());
    ui.painter().rect_filled(strip, 0.0, STRIP);
    let font = FontId::proportional(12.0);
    let color = ui.visuals().weak_text_color();
    let at = pos2(rect.left() + 2.0, rect.center().y);
    ui.painter()
        .text(at, Align2::LEFT_CENTER, title.to_uppercase(), font, color);
    let builder = UiBuilder::new()
        .max_rect(rect)
        .layout(Layout::right_to_left(Align::Center));
    let mut buttons = ui.new_child(builder);
    right(&mut buttons);
}

/// What the menus can do now.
#[derive(Default, Clone, Copy)]
pub struct Can {
    pub save: bool,
    pub save_all: bool,
    pub undo: bool,
    pub redo: bool,
    /// An element is chosen: it can be copied, deleted, renamed.
    pub element: bool,
    pub paste: bool,
    /// A file is open.
    pub file: bool,
    /// Panels can be made: the interface is there.
    pub new_panel: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Command {
    NewPanel,
    Save,
    SaveAll,
    /// Close the tab of this file; `None`: the one in front.
    Close(Option<PathBuf>),
    CloseOthers(PathBuf),
    Activate(PathBuf),
    Reveal(Option<PathBuf>),
    Quit,
    Undo,
    Redo,
    Cut,
    Copy,
    Paste,
    Duplicate,
    Delete,
    Rename,
    /// Start the game on this map, or where it begins.
    Play(Option<String>),
    StopPlaying,
}

/// A question about changes that are not saved.
#[derive(Clone, Debug, PartialEq)]
pub enum Ask {
    Close(PathBuf),
    Quit,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Answer {
    Save,
    Discard,
    Cancel,
}

/// The keys of a workspace, for the list of shortcuts.
pub type Keys = &'static [(&'static str, &'static str)];

const KEYS: Keys = &[
    ("Ctrl+S", "Save"),
    ("Ctrl+Shift+S", "Save all"),
    ("Ctrl+W", "Close the tab"),
    ("Ctrl+Z, Ctrl+Y", "Undo, redo"),
    ("Ctrl+B", "Show or hide the Project panel"),
    ("F5, Shift+F5", "Play, stop"),
];

pub struct Shell {
    pub project: Project,
    /// The files that are open, in the order of their tabs.
    pub tabs: Vec<PathBuf>,
    pub show_project: bool,
    pub show_inspector: bool,
    shortcuts_open: bool,
    pub ask: Option<Ask>,
    /// A question about a file of the Project panel.
    pub files: Option<crate::files::Dialog>,
    /// How much of the left side the Project panel has, above the elements.
    pub split: f32,
    /// The maps Play can begin on.
    pub maps: Vec<String>,
    /// The game that Play started runs.
    pub playing: bool,
    /// Why Play did not start the game.
    pub play_failed: Option<String>,
}

impl Shell {
    pub fn new(project: Project) -> Self {
        Self {
            project,
            tabs: Vec::new(),
            show_project: true,
            show_inspector: true,
            shortcuts_open: false,
            ask: None,
            files: None,
            split: 0.42,
            maps: Vec::new(),
            playing: false,
            play_failed: None,
        }
    }

    pub fn open_shortcuts(&mut self) {
        self.shortcuts_open = true;
    }

    /// Divides the left side into the room of the Project panel and the room
    /// below it, with a line between them that can be dragged.
    pub fn split(&mut self, ui: &mut Ui) -> (Rect, Rect) {
        let whole = ui.available_rect_before_wrap();
        let at = whole.top() + whole.height() * self.split;
        let grip = Rect::from_min_max(pos2(whole.left(), at - 4.0), pos2(whole.right(), at + 4.0));
        let response = ui.interact(grip, ui.scope_id().with("split"), Sense::drag());
        if response.hovered() || response.dragged() {
            ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeVertical);
        }
        if let Some(pointer) = response
            .interact_pointer_pos()
            .filter(|_| response.dragged())
        {
            let wanted = (pointer.y - whole.top()) / whole.height().max(1.0);
            self.split = wanted.clamp(0.15, 0.85);
        }
        let stroke = if response.hovered() || response.dragged() {
            ui.visuals().widgets.hovered.fg_stroke
        } else {
            ui.visuals().widgets.noninteractive.bg_stroke
        };
        let line = whole.expand2(vec2(8.0, 0.0)).x_range();
        ui.painter().hline(line, at, stroke);
        let top = Rect::from_min_max(whole.min, pos2(whole.right(), at - 5.0));
        let bottom = Rect::from_min_max(pos2(whole.left(), at + 5.0), whole.max);
        ui.advance_cursor_after_rect(whole);
        (top, bottom)
    }

    /// The menus, and the keys that do the same. `view` adds what the
    /// workspace has to show or hide.
    pub fn menu(&mut self, root: &mut Ui, can: Can, view: impl FnOnce(&mut Ui)) -> Vec<Command> {
        let mut asked = Vec::new();
        let ctx = root.ctx().clone();
        let pressed = |modifiers, key| ctx.input_mut(|input| input.consume_key(modifiers, key));
        if pressed(Modifiers::COMMAND | Modifiers::SHIFT, Key::S) {
            asked.push(Command::SaveAll);
        }
        if pressed(Modifiers::COMMAND, Key::W) {
            asked.push(Command::Close(None));
        }
        if pressed(Modifiers::COMMAND, Key::B) {
            self.show_project = !self.show_project;
        }
        if pressed(Modifiers::SHIFT, Key::F5) {
            asked.push(Command::StopPlaying);
        }
        if pressed(Modifiers::NONE, Key::F5) {
            asked.push(Command::Play(None));
        }
        let frame = egui::Frame::new()
            .fill(STRIP)
            .inner_margin(egui::Margin::symmetric(6, 3));
        egui::Panel::top("menu").frame(frame).show(root, |ui| {
            egui::MenuBar::new().ui(ui, |ui| {
                let mut item =
                    |ui: &mut Ui, enabled: bool, text: &str, keys: &str, what: Command| {
                        let button = egui::Button::new(text).shortcut_text(keys);
                        if ui.add_enabled(enabled, button).clicked() {
                            asked.push(what);
                            ui.close();
                        }
                    };
                ui.menu_button("File", |ui| {
                    ui.set_min_width(230.0);
                    item(ui, can.new_panel, "New panel…", "", Command::NewPanel);
                    ui.separator();
                    item(ui, can.save, "Save", "Ctrl+S", Command::Save);
                    item(
                        ui,
                        can.save_all,
                        "Save all",
                        "Ctrl+Shift+S",
                        Command::SaveAll,
                    );
                    ui.separator();
                    item(ui, can.file, "Close tab", "Ctrl+W", Command::Close(None));
                    item(ui, can.file, "Show in Explorer", "", Command::Reveal(None));
                    ui.separator();
                    item(ui, true, "Exit", "Alt+F4", Command::Quit);
                });
                ui.menu_button("Edit", |ui| {
                    ui.set_min_width(210.0);
                    item(ui, can.undo, "Undo", "Ctrl+Z", Command::Undo);
                    item(ui, can.redo, "Redo", "Ctrl+Y", Command::Redo);
                    ui.separator();
                    item(ui, can.element, "Cut", "Ctrl+X", Command::Cut);
                    item(ui, can.element, "Copy", "Ctrl+C", Command::Copy);
                    item(ui, can.paste, "Paste", "Ctrl+V", Command::Paste);
                    item(ui, can.element, "Duplicate", "Ctrl+D", Command::Duplicate);
                    ui.separator();
                    item(ui, can.element, "Rename", "F2", Command::Rename);
                    item(ui, can.element, "Delete", "Del", Command::Delete);
                });
                ui.menu_button("View", |ui| {
                    ui.set_min_width(230.0);
                    let project = egui::Button::new("Project panel")
                        .shortcut_text("Ctrl+B")
                        .selected(self.show_project);
                    if ui.add(project).clicked() {
                        self.show_project = !self.show_project;
                    }
                    let inspector = egui::Button::new("Inspector").selected(self.show_inspector);
                    if ui.add(inspector).clicked() {
                        self.show_inspector = !self.show_inspector;
                    }
                    view(ui);
                });
                ui.menu_button("Play", |ui| {
                    ui.set_min_width(230.0);
                    item(ui, true, "Play", "F5", Command::Play(None));
                    item(ui, self.playing, "Stop", "Shift+F5", Command::StopPlaying);
                    ui.separator();
                    for map in &self.maps {
                        let text = format!("Play on {map}");
                        item(ui, true, &text, "", Command::Play(Some(map.clone())));
                    }
                });
                ui.menu_button("Help", |ui| {
                    if ui.button("Keyboard shortcuts").clicked() {
                        self.shortcuts_open = true;
                        ui.close();
                    }
                });
            });
        });
        asked
    }

    /// The tabs of the open files, above what is worked on.
    pub fn tab_strip(
        &mut self,
        root: &mut Ui,
        active: Option<&Path>,
        marks: &HashMap<PathBuf, Mark>,
    ) -> Vec<Command> {
        let mut asked = Vec::new();
        if self.tabs.is_empty() {
            return asked;
        }
        let frame = egui::Frame::new().fill(STRIP);
        egui::Panel::top("tabs")
            .frame(frame)
            .exact_size(30.0)
            .show(root, |ui| {
                ui.spacing_mut().item_spacing = vec2(1.0, 0.0);
                egui::ScrollArea::horizontal()
                    .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysHidden)
                    .show(ui, |ui| {
                        ui.horizontal(|ui| {
                            for path in &self.tabs {
                                let is_active = active == Some(path.as_path());
                                let mark = marks.get(path);
                                let sort = self.project.places.sort(path);
                                let short = self.project.short(path);
                                tab(ui, path, sort, &short, is_active, mark, &mut asked);
                            }
                        });
                    });
            });
        asked
    }

    /// The line at the bottom: what last happened, and what the workspace
    /// has to say at the right.
    pub fn status(root: &mut Ui, note: &str, right: &[String]) {
        let frame = egui::Frame::new()
            .fill(STRIP)
            .inner_margin(egui::Margin::symmetric(10, 3));
        egui::Panel::bottom("status").frame(frame).show(root, |ui| {
            ui.horizontal(|ui| {
                let color = ui.visuals().text_color().gamma_multiply(0.85);
                ui.add(egui::Label::new(RichText::new(note).size(12.5).color(color)).truncate());
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    for (index, text) in right.iter().enumerate() {
                        if index > 0 {
                            ui.separator();
                        }
                        ui.label(RichText::new(text).monospace().size(12.0).weak());
                    }
                });
            });
        });
    }

    /// The middle for a moment, while what belongs there is read.
    pub fn stage(root: &mut Ui) {
        let frame = egui::Frame::new().fill(STAGE);
        egui::CentralPanel::default()
            .frame(frame)
            .show(root, |_| {});
    }

    /// The middle while no file is open.
    pub fn empty(root: &mut Ui) {
        egui::CentralPanel::default()
            .frame(egui::Frame::new().fill(STAGE))
            .show(root, |ui| {
                let rect = ui.available_rect_before_wrap();
                let weak = ui.visuals().weak_text_color();
                ui.painter().text(
                    rect.center() - vec2(0.0, 12.0),
                    Align2::CENTER_CENTER,
                    "No file is open",
                    FontId::proportional(18.0),
                    weak,
                );
                ui.painter().text(
                    rect.center() + vec2(0.0, 14.0),
                    Align2::CENTER_CENTER,
                    "Choose a screen, a component or an effect in the Project panel.",
                    FontId::proportional(13.0),
                    weak.gamma_multiply(0.8),
                );
            });
    }

    /// The question that is open, and the answer once it is given. `names`
    /// are the files with changes that it is about.
    /// Says why the game did not start, until that is closed.
    pub fn play_failure(&mut self, ctx: &egui::Context) {
        let Some(why) = &self.play_failed else {
            return;
        };
        let modal = egui::Modal::new(Id::unique("play failed")).show(ctx, |ui| {
            ui.set_width(420.0);
            ui.heading("Play");
            ui.label(why);
            ui.add_space(8.0);
            ui.button("Close").clicked()
        });
        if modal.inner || modal.should_close() {
            self.play_failed = None;
        }
    }

    pub fn question(&mut self, ctx: &egui::Context, names: &[String]) -> Option<(Ask, Answer)> {
        let ask = self.ask.clone()?;
        let mut answer = None;
        let modal = egui::Modal::new(Id::unique("unsaved")).show(ctx, |ui| {
            ui.set_width(420.0);
            ui.heading(match ask {
                Ask::Close(_) => "Save the changes?",
                Ask::Quit => "Save the changes before closing?",
            });
            ui.add_space(6.0);
            for name in names {
                ui.horizontal(|ui| {
                    let (dot, _) = ui.allocate_exact_size(vec2(10.0, 16.0), Sense::hover());
                    ui.painter().circle_filled(dot.center(), 3.5, CHANGED);
                    ui.label(name);
                });
            }
            ui.add_space(2.0);
            ui.weak("What is not saved is lost.");
            ui.add_space(10.0);
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if ui.button("Cancel").clicked() {
                    answer = Some(Answer::Cancel);
                }
                if ui.button("Don't save").clicked() {
                    answer = Some(Answer::Discard);
                }
                let save = egui::Button::new(if names.len() > 1 { "Save all" } else { "Save" });
                let save = ui.add(save.fill(ui.visuals().selection.bg_fill));
                if save.clicked() || ui.input(|i| i.key_pressed(Key::Enter)) {
                    answer = Some(Answer::Save);
                }
            });
        });
        if modal.should_close() && answer.is_none() {
            answer = Some(Answer::Cancel);
        }
        let answer = answer?;
        self.ask = None;
        Some((ask, answer))
    }

    /// The window with the keys: those of every workspace, and those of the
    /// one that is shown.
    pub fn shortcuts(&mut self, ctx: &egui::Context, workspace: &str, keys: Keys) {
        if !self.shortcuts_open {
            return;
        }
        // Over everything, also over the screen that is worked on.
        let modal = egui::Modal::new(Id::unique("shortcuts")).show(ctx, |ui| {
            ui.set_width(560.0);
            ui.horizontal(|ui| {
                ui.heading("Keyboard shortcuts");
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if ui.button("Close").clicked() {
                        self.shortcuts_open = false;
                    }
                });
            });
            egui::ScrollArea::vertical()
                .max_height(620.0)
                .show(ui, |ui| {
                    for (title, rows) in [("Everywhere", KEYS), (workspace, keys)] {
                        if rows.is_empty() {
                            continue;
                        }
                        ui.add_space(8.0);
                        ui.label(RichText::new(title.to_uppercase()).size(12.0).weak());
                        egui::Grid::new(("shortcuts", title))
                            .num_columns(2)
                            .striped(true)
                            .min_col_width(220.0)
                            .show(ui, |ui| {
                                for (keys, what) in rows {
                                    ui.strong(*keys);
                                    ui.label(*what);
                                    ui.end_row();
                                }
                            });
                    }
                });
        });
        if modal.should_close() {
            self.shortcuts_open = false;
        }
    }
}

/// One tab: the picture of the file, its name, and a cross to close it that
/// is a dot while the file has changes.
fn tab(
    ui: &mut Ui,
    path: &Path,
    sort: icons::File,
    short: &str,
    is_active: bool,
    mark: Option<&Mark>,
    asked: &mut Vec<Command>,
) {
    let name = path.file_stem().unwrap_or_default().to_string_lossy();
    let font = FontId::proportional(13.5);
    let color = if is_active {
        Color32::WHITE
    } else {
        ui.visuals().text_color().gamma_multiply(0.8)
    };
    let words = ui.painter().layout_no_wrap(name.into_owned(), font, color);
    let size = vec2(words.size().x + 62.0, 30.0);
    let (rect, response) = ui.allocate_exact_size(size, Sense::click());
    let painter = ui.painter().clone();
    if is_active {
        painter.rect_filled(rect, 0.0, STAGE);
        let line = Rect::from_min_size(rect.min, vec2(rect.width(), 2.0));
        painter.rect_filled(
            line,
            0.0,
            ui.visuals().selection.bg_fill.gamma_multiply(1.6),
        );
    } else if response.hovered() {
        painter.rect_filled(rect, 0.0, PANEL);
    }
    let picture = Rect::from_min_size(rect.min + vec2(9.0, 6.0), vec2(18.0, 18.0));
    let tint = if is_active {
        color
    } else {
        color.gamma_multiply(0.9)
    };
    // Not white: the tab keeps the colour of its sort.
    let tint = if tint == Color32::WHITE {
        Color32::from_gray(254)
    } else {
        tint
    };
    icons::file(&painter, picture, sort, tint);
    let at = pos2(rect.left() + 33.0, rect.center().y - words.size().y * 0.5);
    painter.galley(at, words, color);
    let cross =
        Rect::from_center_size(pos2(rect.right() - 15.0, rect.center().y), vec2(18.0, 18.0));
    #[cfg(test)]
    ui.ctx().data_mut(|data| {
        let name = path.file_name().unwrap_or_default().to_string_lossy();
        data.insert_temp(Id::unique(("tab", name.as_ref())), rect);
        data.insert_temp(Id::unique(("tab cross", name.as_ref())), cross);
    });
    let pointer = ui.input(|i| i.pointer.hover_pos());
    let on_cross = response.hovered() && pointer.is_some_and(|at| cross.contains(at));
    let changed = mark.is_some_and(|m| m.changed);
    if changed && !on_cross {
        painter.circle_filled(cross.center(), 3.5, CHANGED);
    } else if is_active || response.hovered() {
        if on_cross {
            painter.rect_filled(cross, 3.0, ui.visuals().widgets.hovered.weak_bg_fill);
        }
        let line = Stroke::new(1.3, color);
        let c = cross.center();
        painter.line_segment([c + vec2(-3.5, -3.5), c + vec2(3.5, 3.5)], line);
        painter.line_segment([c + vec2(-3.5, 3.5), c + vec2(3.5, -3.5)], line);
    }
    if response.clicked() {
        if on_cross {
            asked.push(Command::Close(Some(path.to_owned())));
        } else {
            asked.push(Command::Activate(path.to_owned()));
        }
    }
    if response.middle_clicked() {
        asked.push(Command::Close(Some(path.to_owned())));
    }
    response.context_menu(|ui| {
        if ui.button("Close").clicked() {
            asked.push(Command::Close(Some(path.to_owned())));
        }
        if ui.button("Close the others").clicked() {
            asked.push(Command::CloseOthers(path.to_owned()));
        }
        ui.separator();
        if ui.button("Show in Explorer").clicked() {
            asked.push(Command::Reveal(Some(path.to_owned())));
        }
    });
    let mut said = short.to_owned();
    if changed {
        said += "\nHas changes that are not saved.";
    }
    response.on_hover_text(said);
}

/// Shows a file in the file manager of the system.
pub fn reveal(path: &Path) -> String {
    let shown = if path.exists() {
        path.to_owned()
    } else {
        path.parent().unwrap_or(path).to_owned()
    };
    let started = if cfg!(windows) {
        let mut select = std::ffi::OsString::from("/select,");
        select.push(shown.as_os_str());
        std::process::Command::new("explorer").arg(select).spawn()
    } else if cfg!(target_os = "macos") {
        std::process::Command::new("open")
            .arg("-R")
            .arg(&shown)
            .spawn()
    } else {
        let folder = shown.parent().unwrap_or(&shown);
        std::process::Command::new("xdg-open").arg(folder).spawn()
    };
    match started {
        Ok(_) => format!("Showed {} in the file manager.", shown.display()),
        Err(error) => format!("Cannot show {}: {error}", shown.display()),
    }
}
