//! The interface workspace: the screens of the game on the left, the toolbar,
//! and for the screen that is open its elements, the screen itself to work
//! on, and the fields of the chosen element.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use engine::egui::{
    self, vec2, Align, Color32, ComboBox, Id, Key, LayerId, Layout, Modifiers, RichText, Ui,
    UiBuilder,
};
use interface::screen::{clean_name, Anchor, Element, Font, Icon, Kind, Screen, Tint};
use interface::style::{self, Sort, Styles};
use interface::{catalogue, file, hud, panels, skin, Catalogue};

use crate::editing::Editing;
use crate::fields;
use crate::icons;
use crate::styling::Styling;

pub const CHOSEN: Color32 = Color32::from_rgb(255, 196, 64);
/// The height every screen is laid out for.
const HEIGHT: f32 = 1440.0;

/// The shapes of window a screen can be looked at in.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Shape {
    Wide,
    UltraWide,
    Classic,
}

impl Shape {
    const ALL: [Self; 3] = [Self::Wide, Self::UltraWide, Self::Classic];

    pub fn size(self) -> egui::Vec2 {
        match self {
            Self::Wide => vec2(2560.0, HEIGHT),
            Self::UltraWide => vec2(3440.0, HEIGHT),
            Self::Classic => vec2(1920.0, HEIGHT),
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::Wide => "16:9",
            Self::UltraWide => "21:9",
            Self::Classic => "4:3",
        }
    }
}

/// What all open screens share.
pub struct Shared {
    pub shape: Shape,
    /// Edges and middles pull at what is dragged.
    pub snap: bool,
    /// All elements are outlined, also those with nothing to see.
    pub outlines: bool,
    /// The element that was last copied.
    pub clipboard: Option<Element>,
    /// What last happened, for the line at the bottom.
    pub note: String,
    /// Where the mouse is on the screen, for the line at the bottom.
    pub pointer: Option<egui::Pos2>,
    pub game_style: Arc<egui::Style>,
}

/// A screen of the game in the list; read when it is first opened.
struct Entry {
    name: String,
    path: PathBuf,
    about: String,
    editing: Option<Editing>,
}

pub struct Workspace {
    folder: PathBuf,
    entries: Vec<Entry>,
    current: usize,
    pub shared: Shared,
    shortcuts_open: bool,
    pub styling: Styling,
    /// The styles page is shown instead of a screen.
    pub styles_open: bool,
    /// The name of a panel that is about to be made.
    new_panel: Option<String>,
}

/// What can be added to a screen: its label, the name it gets, its size and
/// how it starts.
pub fn templates(catalogue: &Catalogue) -> Vec<(&'static str, &'static str, [f32; 2], Kind)> {
    let mut all = vec![
        (
            "Frame",
            "frame",
            [320.0, 160.0],
            Kind::Frame {
                style: style::PANEL.to_owned(),
            },
        ),
        (
            "Text",
            "text",
            [220.0, 24.0],
            Kind::Text {
                text: "Text".to_owned(),
                text_size: 18.0,
                color: Tint::Text,
                font: Font::Body,
                align: Anchor::TopLeft,
                shadow: false,
                wrap: false,
            },
        ),
        (
            "Button",
            "button",
            [140.0, 36.0],
            Kind::Button {
                text: "Button".to_owned(),
                action: catalogue.actions.first().map_or("", |a| a.0).to_owned(),
                selected: String::new(),
                style: style::PLAIN.to_owned(),
                enabled: String::new(),
            },
        ),
        (
            "Bar",
            "bar",
            [240.0, 20.0],
            Kind::Bar {
                value: String::new(),
                text: String::new(),
                color: Tint::Health,
                style: style::DEFAULT.to_owned(),
            },
        ),
        (
            "Badge",
            "badge",
            [72.0, 72.0],
            Kind::Badge {
                text: "1".to_owned(),
                caption: String::new(),
            },
        ),
        (
            "Icon",
            "icon",
            [24.0, 24.0],
            Kind::Icon { icon: Icon::Coin },
        ),
        (
            "Divider",
            "line",
            [280.0, 10.0],
            Kind::Divider {
                style: style::DEFAULT.to_owned(),
            },
        ),
        ("Group", "group", [320.0, 160.0], Kind::Group),
    ];
    if let Some(part) = catalogue.components.first() {
        let kind = Kind::Component {
            component: part.name.to_owned(),
        };
        all.push(("Game part", part.name, part.size, kind));
    }
    all
}

impl Workspace {
    /// `folder` is `assets/ui` of the game.
    pub fn new(folder: PathBuf) -> Self {
        let mut style = egui::Style {
            visuals: egui::Visuals::dark(),
            ..Default::default()
        };
        skin::style(&mut style);
        let (styling, problem) = Styling::open(folder.join("styles.json"));
        let mut workspace = Self {
            styling,
            styles_open: false,
            folder,
            entries: Vec::new(),
            current: 0,
            shared: Shared {
                shape: Shape::Wide,
                snap: true,
                outlines: false,
                clipboard: None,
                note: String::new(),
                pointer: None,
                game_style: Arc::new(style),
            },
            shortcuts_open: false,
            new_panel: None,
        };
        workspace.list();
        if let Some(problem) = problem {
            workspace.shared.note = problem;
        }
        workspace
    }

    /// Fills the list: the screen in the world, the panels the game knows,
    /// and every other file in the folder of the panels.
    fn list(&mut self) {
        let panels_folder = self.folder.join("panels");
        self.entries.push(Entry {
            name: "hud".to_owned(),
            path: self.folder.join("hud.json"),
            about: "Always on the screen in the world".to_owned(),
            editing: None,
        });
        for panel in panels::PANELS {
            self.entries.push(Entry {
                name: panel.name.to_owned(),
                path: panels_folder.join(format!("{}.json", panel.name)),
                about: panel.about.to_owned(),
                editing: None,
            });
        }
        let mut others: Vec<PathBuf> = std::fs::read_dir(&panels_folder)
            .into_iter()
            .flatten()
            .flatten()
            .map(|entry| entry.path())
            .filter(|path| path.extension().is_some_and(|e| e == "json"))
            .collect();
        others.sort();
        for path in others {
            let name = path.file_stem().map(|n| n.to_string_lossy().into_owned());
            let Some(name) = name.filter(|n| panels::find(n).is_none()) else {
                continue;
            };
            self.entries.push(Entry {
                name,
                path,
                about: "A panel the game does not open yet".to_owned(),
                editing: None,
            });
        }
    }

    /// Opens the screen with this name. False if there is none.
    pub fn open(&mut self, name: &str) -> bool {
        let Some(index) = self.entries.iter().position(|e| e.name == name) else {
            return false;
        };
        self.current = index;
        let entry = &mut self.entries[index];
        if entry.editing.is_none() {
            let (screen, note) = read(&entry.name, &entry.path);
            self.shared.note = note;
            entry.editing = Some(Editing::new(screen));
        }
        true
    }

    pub fn editing(&mut self) -> &mut Editing {
        let name = self.entries[self.current].name.clone();
        self.open(&name);
        let entry = &mut self.entries[self.current];
        entry.editing.as_mut().expect("it was just opened")
    }

    fn changed(&self) -> bool {
        let changed = |e: &Entry| e.editing.as_ref().is_some_and(|e| e.doc.changed());
        self.entries.iter().any(changed) || self.styling.changed()
    }

    /// Writes every screen that has a file again as the editor saves it:
    /// after a file was written by hand. Returns how many were changed.
    pub fn tidy(&mut self) -> std::io::Result<usize> {
        let mut changed = 0;
        for entry in &self.entries {
            let Ok(before) = std::fs::read_to_string(&entry.path) else {
                continue;
            };
            let screen = Screen::parse(&before).map_err(std::io::Error::other)?;
            let after = screen.to_text();
            if after != before {
                std::fs::write(&entry.path, after)?;
                changed += 1;
            }
        }
        // The styles get their file if they have none yet.
        let before = std::fs::read_to_string(self.styling.path()).unwrap_or_default();
        let styles = if before.is_empty() {
            Styles::built_in()
        } else {
            Styles::parse(&before).map_err(std::io::Error::other)?
        };
        if styles.to_text() != before {
            std::fs::write(self.styling.path(), styles.to_text())?;
            changed += 1;
        }
        Ok(changed)
    }

    pub fn title(&self) -> String {
        let mark = if self.changed() { " *" } else { "" };
        let path = if self.styles_open {
            self.styling.path()
        } else {
            &self.entries[self.current].path
        };
        format!("MMO editor - {}{mark}", path.display())
    }

    /// Writes the open screen to its file.
    pub fn save(&mut self) {
        if self.styles_open {
            self.shared.note = self.styling.save();
            return;
        }
        let entry = &mut self.entries[self.current];
        let Some(editing) = &mut entry.editing else {
            return;
        };
        if let Some(problem) = editing.doc.screen.problems().first() {
            self.shared.note = format!("Not saved: {problem}.");
            return;
        }
        if let Some(folder) = entry.path.parent() {
            // Fails again at the write below, with a message.
            let _ = std::fs::create_dir_all(folder);
        }
        self.shared.note = match std::fs::write(&entry.path, editing.doc.screen.to_text()) {
            Ok(()) => {
                editing.doc.mark_saved();
                format!(
                    "Saved {}. A running game shows it at once.",
                    entry.path.display()
                )
            }
            Err(error) => format!("Cannot write {}: {error}", entry.path.display()),
        };
    }

    /// Makes a panel with a frame and a title to start from.
    fn make_panel(&mut self, wish: &str) {
        let name = clean_name(wish);
        if self.entries.iter().any(|e| e.name == name) {
            self.shared.note = format!("There is a screen \"{name}\" already.");
            return;
        }
        let mut frame = Element::new(
            "window",
            [420.0, 300.0],
            Kind::Frame {
                style: style::PANEL.to_owned(),
            },
        );
        frame.anchor = Anchor::Center;
        let mut title = Element::new(
            "title",
            [380.0, 34.0],
            Kind::Text {
                text: wish.trim().to_owned(),
                text_size: 25.0,
                color: Tint::Title,
                font: Font::Display,
                align: Anchor::Center,
                shadow: false,
                wrap: false,
            },
        );
        title.anchor = Anchor::Top;
        title.offset = [0.0, 14.0];
        frame.children.push(title);
        let screen = Screen {
            name: name.clone(),
            elements: vec![frame],
        };
        let mut editing = Editing::new(Screen {
            name: name.clone(),
            elements: Vec::new(),
        });
        // Different from what is "saved": it is not on the disk yet.
        editing.doc.screen = screen;
        self.entries.push(Entry {
            path: self.folder.join("panels").join(format!("{name}.json")),
            about: "A panel the game does not open yet".to_owned(),
            editing: Some(editing),
            name: name.clone(),
        });
        self.current = self.entries.len() - 1;
        self.shared.note = format!(
            "Made the panel \"{name}\". Save it; the game opens it once it is told when (see the README)."
        );
    }

    /// One frame of the editor in the whole window.
    pub fn show(&mut self, ctx: &egui::Context) {
        let wanted =
            ctx.data_mut(|d| d.remove_temp::<Option<(Sort, String)>>(fields::wanted_style()));
        if let Some((sort, name)) = wanted.flatten() {
            self.styles_open = self.styling.choose(sort, &name);
        }
        // Everything drawn from here on has the styles as they are edited.
        style::set(ctx, Arc::new(self.styling.styles.clone()));
        let styles_before = self.styling.styles.clone();
        let before = self.editing().doc.screen.clone();
        let builder = UiBuilder::new()
            .layer_id(LayerId::background())
            .max_rect(ctx.content_rect());
        let mut root = Ui::new(ctx.clone(), Id::unique("editor"), builder);
        root.spacing_mut().item_spacing = vec2(8.0, 6.0);
        self.keys(ctx);
        egui::Panel::top("bar").show(&mut root, |ui| self.bar(ui));
        egui::Panel::bottom("note").show(&mut root, |ui| self.status(ui));
        egui::Panel::left("tree")
            .exact_size(320.0)
            .show(&mut root, |ui| {
                self.screens(ui);
                ui.separator();
                if self.styles_open {
                    self.styling.list(ui, &mut self.shared.note);
                    return;
                }
                let Self {
                    entries,
                    current,
                    shared,
                    ..
                } = self;
                if let Some(editing) = &mut entries[*current].editing {
                    editing.tree(ui, shared);
                }
            });
        let busy = ctx.input(|i| i.pointer.any_down()) || ctx.egui_wants_keyboard_input();
        if self.styles_open {
            let Self {
                styling, shared, ..
            } = self;
            egui::Panel::right("style fields")
                .exact_size(400.0)
                .show(&mut root, |ui| styling.side(ui, &mut shared.note));
            egui::CentralPanel::default()
                .frame(egui::Frame::new())
                .show(&mut root, |ui| styling.samples(ui, &shared.game_style));
            styling.settle(styles_before, busy);
            self.shortcuts(ctx);
            return;
        }
        let Self {
            entries,
            current,
            shared,
            ..
        } = self;
        if let Some(editing) = &mut entries[*current].editing {
            egui::Panel::right("fields")
                .exact_size(400.0)
                .show(&mut root, |ui| editing.side(ui, shared));
            egui::CentralPanel::default()
                .frame(egui::Frame::new().fill(Color32::from_rgb(24, 24, 27)))
                .show(&mut root, |ui| editing.canvas(ui, shared));
            editing.doc.settle(before, busy);
        }
        self.shortcuts(ctx);
    }

    fn keys(&mut self, ctx: &egui::Context) {
        let pressed = |modifiers, key| ctx.input_mut(|input| input.consume_key(modifiers, key));
        if pressed(Modifiers::COMMAND, Key::S) {
            self.save();
        }
        if ctx.egui_wants_keyboard_input() {
            return;
        }
        if self.styles_open {
            if pressed(Modifiers::COMMAND | Modifiers::SHIFT, Key::Z)
                || pressed(Modifiers::COMMAND, Key::Y)
            {
                self.styling.redo();
            } else if pressed(Modifiers::COMMAND, Key::Z) {
                self.styling.undo();
            }
            return;
        }
        let (copy, cut, paste) = ctx.input(|input| {
            let has = |wanted: fn(&egui::Event) -> bool| input.events.iter().any(wanted);
            (
                has(|e| matches!(e, egui::Event::Copy)),
                has(|e| matches!(e, egui::Event::Cut)),
                has(|e| matches!(e, egui::Event::Paste(_))),
            )
        });
        let Self {
            entries,
            current,
            shared,
            ..
        } = self;
        let Some(editing) = &mut entries[*current].editing else {
            return;
        };
        if copy || cut {
            editing.copy(shared);
        }
        if cut {
            editing.doc.delete();
        }
        if paste {
            editing.paste(shared);
        }
        let doc = &mut editing.doc;
        if pressed(Modifiers::COMMAND | Modifiers::SHIFT, Key::Z)
            || pressed(Modifiers::COMMAND, Key::Y)
        {
            doc.redo();
        } else if pressed(Modifiers::COMMAND, Key::Z) {
            doc.undo();
        }
        if pressed(Modifiers::COMMAND, Key::D) {
            doc.duplicate();
        }
        if pressed(Modifiers::NONE, Key::Delete) || pressed(Modifiers::NONE, Key::Backspace) {
            doc.delete();
        }
        if pressed(Modifiers::NONE, Key::Escape) {
            doc.selected = None;
        }
        if pressed(Modifiers::NONE, Key::F) || pressed(Modifiers::COMMAND, Key::Num0) {
            editing.view = None;
        }
        if pressed(Modifiers::NONE, Key::F2) {
            editing.start_naming();
        }
        if pressed(Modifiers::COMMAND, Key::CloseBracket) {
            editing.doc.send_to_edge(true);
        }
        if pressed(Modifiers::COMMAND, Key::OpenBracket) {
            editing.doc.send_to_edge(false);
        }
        let Some(chosen) = editing.doc.selected.clone() else {
            return;
        };
        for (key, x, y) in [
            (Key::ArrowLeft, -1.0, 0.0),
            (Key::ArrowRight, 1.0, 0.0),
            (Key::ArrowUp, 0.0, -1.0),
            (Key::ArrowDown, 0.0, 1.0),
        ] {
            let step = if pressed(Modifiers::SHIFT, key) {
                10.0
            } else if pressed(Modifiers::NONE, key) {
                1.0
            } else {
                continue;
            };
            if let Some(element) = editing.doc.screen.find_mut(&chosen) {
                element.offset[0] += x * step;
                element.offset[1] += y * step;
            }
        }
    }

    /// The list of screens: the one in the world and the panels.
    fn screens(&mut self, ui: &mut Ui) {
        ui.add_space(4.0);
        ui.horizontal(|ui| {
            ui.strong("Screens");
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let hint = "A new window that the game loads when it is needed";
                if ui.small_button("New panel").on_hover_text(hint).clicked() {
                    self.new_panel = Some(String::new());
                }
            });
        });
        if let Some(name) = &mut self.new_panel {
            let mut make = false;
            let mut cancel = false;
            ui.horizontal(|ui| {
                let field = egui::TextEdit::singleline(name)
                    .hint_text("Name, for example Inventory")
                    .desired_width(180.0);
                let field = ui.add(field);
                field.request_focus();
                let enter = ui.input(|i| i.key_pressed(Key::Enter));
                make = (ui.button("Make").clicked() || enter) && !name.trim().is_empty();
                cancel = ui.button("Cancel").clicked() || ui.input(|i| i.key_pressed(Key::Escape));
            });
            if make {
                let name = self.new_panel.take().unwrap_or_default();
                self.make_panel(&name);
            } else if cancel {
                self.new_panel = None;
            }
        }
        let mut open = None;
        // The elements below keep most of the room.
        egui::ScrollArea::vertical()
            .id_salt("screens")
            .max_height(212.0)
            .show(ui, |ui| {
                for (index, entry) in self.entries.iter().enumerate() {
                    let changed = entry.editing.as_ref().is_some_and(|e| e.doc.changed());
                    let kind = if index == 0 { "always shown" } else { "panel" };
                    ui.horizontal(|ui| {
                        let chosen = index == self.current && !self.styles_open;
                        let label = ui.selectable_label(chosen, &entry.name);
                        if label.on_hover_text(&entry.about).clicked() {
                            open = Some(entry.name.clone());
                        }
                        ui.weak(kind);
                        if changed {
                            ui.label(RichText::new("not saved").color(CHOSEN).small());
                        }
                    });
                }
            });
        if let Some(name) = open {
            self.open(&name);
            self.styles_open = false;
        }
        ui.horizontal(|ui| {
            let hint = "How frames, buttons, bars and dividers look, in all screens";
            let label = ui.selectable_label(self.styles_open, "Styles");
            if label.on_hover_text(hint).clicked() {
                self.styles_open = true;
            }
            ui.weak("looks of all screens");
            if self.styling.changed() {
                ui.label(RichText::new("not saved").color(CHOSEN).small());
            }
        });
    }

    fn bar(&mut self, ui: &mut Ui) {
        ui.add_space(3.0);
        ui.horizontal_wrapped(|ui| {
            let styles = self.styles_open;
            let editing = self.entries[self.current].editing.as_ref();
            let (changed, can_undo, can_redo) = if styles {
                let styling = &self.styling;
                (styling.changed(), styling.can_undo(), styling.can_redo())
            } else {
                let doc = editing.map(|e| &e.doc);
                (
                    doc.is_some_and(|d| d.changed()),
                    doc.is_some_and(|d| d.can_undo()),
                    doc.is_some_and(|d| d.can_redo()),
                )
            };
            let save = egui::Button::new(if changed { "Save *" } else { "Save" });
            let hint = if styles {
                "Writes the styles to their file (Ctrl+S)"
            } else {
                "Writes the screen to its file (Ctrl+S)"
            };
            if ui.add_enabled(changed, save).on_hover_text(hint).clicked() {
                self.save();
            }
            let undo = ui.add_enabled(can_undo, egui::Button::new("Undo"));
            if undo.on_hover_text("Ctrl+Z").clicked() {
                if styles {
                    self.styling.undo();
                } else {
                    self.editing().doc.undo();
                }
            }
            let redo = ui.add_enabled(can_redo, egui::Button::new("Redo"));
            if redo.on_hover_text("Ctrl+Y").clicked() {
                if styles {
                    self.styling.redo();
                } else {
                    self.editing().doc.redo();
                }
            }
            if styles {
                ui.separator();
                ui.label("Styles are the looks that the elements of all screens name.");
                return;
            }
            ui.separator();
            ui.label("Add");
            let name = self.entries[self.current].name.clone();
            for (label, name, size, kind) in templates(catalogue::of(&name)) {
                let hint = format!("Adds a {} to the chosen element", label.to_lowercase());
                if icons::button(ui, &kind, label).on_hover_text(hint).clicked() {
                    let Self {
                        entries,
                        current,
                        shared,
                        ..
                    } = self;
                    if let Some(editing) = &mut entries[*current].editing {
                        editing.add(name, size, kind, None, shared);
                    }
                }
            }
            ui.separator();
            ui.toggle_value(&mut self.shared.snap, "Snap")
                .on_hover_text("Edges and middles pull at what is dragged. Hold Alt to drag freely.");
            ui.toggle_value(&mut self.shared.outlines, "Outlines")
                .on_hover_text("Shows the outline and name of every element");
            ui.separator();
            ui.label("Window");
            ComboBox::from_id_salt("shape")
                .selected_text(self.shared.shape.label())
                .width(60.0)
                .show_ui(ui, |ui| {
                    for shape in Shape::ALL {
                        let size = shape.size();
                        let label = format!("{}   {} x {}", shape.label(), size.x, size.y);
                        ui.selectable_value(&mut self.shared.shape, shape, label);
                    }
                })
                .response
                .on_hover_text("The shape of window the screen is shown for, to see how anchors hold");
            let editing = self.editing();
            let zoom = editing.zoom_shown;
            let fit = ui.button(format!("{:.0} %", zoom * 100.0));
            if fit
                .on_hover_text("Scroll to zoom, drag with the middle button or with Space to move.\nClick to fit the screen into the window (F).")
                .clicked()
            {
                editing.view = None;
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if ui.button("Shortcuts").clicked() {
                    self.shortcuts_open = !self.shortcuts_open;
                }
            });
        });
        ui.add_space(3.0);
    }

    fn status(&mut self, ui: &mut Ui) {
        ui.horizontal(|ui| {
            ui.label(&self.shared.note);
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if let Some(at) = self.shared.pointer {
                    ui.monospace(format!("x {:>5.0}  y {:>5.0}", at.x, at.y));
                }
            });
        });
    }

    fn shortcuts(&mut self, ctx: &egui::Context) {
        let rows = [
            ("Click", "Choose; again on the same spot: what is below"),
            ("Double click", "Write the text of a text or button"),
            ("Drag", "Move; corners and sides resize"),
            ("Shift + drag", "Steps of 10"),
            ("Alt + drag", "Without snapping"),
            ("Arrows", "Move by 1, with Shift by 10"),
            ("Right click", "Menu: add here, order, copy, delete"),
            ("Scroll", "Zoom"),
            ("Middle drag, Space + drag", "Move the view"),
            ("F", "Fit the screen into the window"),
            ("F2", "Rename"),
            ("Ctrl+C, X, V, D", "Copy, cut, paste, duplicate"),
            ("Ctrl+] and Ctrl+[", "To the front, to the back"),
            ("Del", "Delete"),
            ("Esc", "Choose nothing"),
            ("Ctrl+Z, Ctrl+Y", "Undo, redo"),
            ("Ctrl+S", "Save"),
        ];
        egui::Window::new("Shortcuts")
            .open(&mut self.shortcuts_open)
            .collapsible(false)
            .resizable(false)
            .show(ctx, |ui| {
                egui::Grid::new("shortcuts")
                    .num_columns(2)
                    .striped(true)
                    .show(ui, |ui| {
                        for (keys, what) in rows {
                            ui.strong(keys);
                            ui.label(what);
                            ui.end_row();
                        }
                    });
            });
    }
}

/// Reads a screen from its file; without a file, the one that comes with the
/// program.
fn read(name: &str, path: &Path) -> (Screen, String) {
    let built_in = || match panels::find(name) {
        Some(panel) => panel.built_in(),
        None if name == "hud" => hud::built_in(),
        None => Screen {
            name: name.to_owned(),
            elements: Vec::new(),
        },
    };
    if !path.exists() {
        let note = format!("{} does not exist yet; saving makes it.", path.display());
        return (built_in(), note);
    }
    match file::load(path) {
        Ok(screen) => (screen, format!("Opened {}.", path.display())),
        Err(problem) => (
            built_in(),
            format!("{problem}. Showing the built-in screen."),
        ),
    }
}

#[cfg(test)]
mod tests {
    use engine::egui::{Pos2, Rect};

    use super::*;
    use crate::canvas::layer;

    const WINDOW: egui::Vec2 = vec2(1920.0, 1080.0);

    struct Run {
        ctx: egui::Context,
        workspace: Workspace,
        time: f64,
    }

    impl Run {
        fn new() -> Self {
            // No such folder: the screens are those that come with the program.
            let mut workspace = Workspace::new(PathBuf::from("no such folder"));
            workspace.open("hud");
            workspace.shared.snap = false;
            let mut run = Self {
                ctx: egui::Context::default(),
                workspace,
                time: 0.0,
            };
            for _ in 0..4 {
                run.frame(Vec::new());
            }
            run
        }

        fn frame(&mut self, events: Vec<egui::Event>) {
            self.time += 0.016;
            let input = egui::RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, WINDOW)),
                time: Some(self.time),
                events,
                ..Default::default()
            };
            let workspace = &mut self.workspace;
            let mut output = self.ctx.run_ui(input, |ui| workspace.show(ui.ctx()));
            output.textures_delta.clear();
        }

        /// Where a point of the screen is in the window.
        fn on_monitor(&self, at: Pos2) -> Pos2 {
            let to_monitor = self.ctx.layer_transform_to_global(layer());
            to_monitor.expect("the screen was drawn") * at
        }

        fn button(at: Pos2, pressed: bool) -> egui::Event {
            egui::Event::PointerButton {
                pos: at,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: Modifiers::NONE,
            }
        }

        fn click(&mut self, at: Pos2) {
            let at = self.on_monitor(at);
            self.frame(vec![egui::Event::PointerMoved(at)]);
            self.frame(vec![Self::button(at, true)]);
            self.frame(vec![Self::button(at, false)]);
            // Long enough ago that the next click is not a double click.
            self.time += 1.0;
        }

        fn drag(&mut self, from: Pos2, to: Pos2) {
            let (from, to) = (self.on_monitor(from), self.on_monitor(to));
            self.frame(vec![egui::Event::PointerMoved(from)]);
            self.frame(vec![Self::button(from, true)]);
            for part in [0.3, 0.7, 1.0] {
                self.frame(vec![egui::Event::PointerMoved(from + (to - from) * part)]);
            }
            self.frame(vec![Self::button(to, false)]);
            self.frame(Vec::new());
            self.time += 1.0;
        }

        fn rect(&mut self, reference: &str) -> Rect {
            let area = Rect::from_min_size(Pos2::ZERO, self.workspace.shared.shape.size());
            let places = self.workspace.editing().doc.screen.layout(area);
            places.rect(reference).unwrap()
        }

        fn chosen(&mut self) -> Option<String> {
            self.workspace.editing().doc.selected.clone()
        }
    }

    #[test]
    fn dragging_moves_and_a_corner_resizes() {
        let mut run = Run::new();
        let before = run.rect("action_bar");
        run.drag(before.center(), before.center() + vec2(-200.0, -100.0));
        assert_eq!(run.chosen().as_deref(), Some("action_bar"));
        let moved = run.rect("action_bar");
        let by = moved.min - before.min;
        assert!((by - vec2(-200.0, -100.0)).length() < 3.0, "{by:?}");
        assert_eq!(moved.size(), before.size());

        run.drag(
            moved.right_bottom(),
            moved.right_bottom() + vec2(60.0, 30.0),
        );
        let sized = run.rect("action_bar");
        assert!((sized.size() - moved.size() - vec2(60.0, 30.0)).length() < 3.0);
        assert!(
            (sized.min - moved.min).length() < 0.01,
            "the other corner stays"
        );

        // One step back for each drag.
        run.workspace.editing().doc.undo();
        assert_eq!(run.rect("action_bar"), moved);
        run.workspace.editing().doc.undo();
        assert_eq!(run.rect("action_bar"), before);
    }

    #[test]
    fn clicks_choose_what_is_on_top_and_then_what_is_below() {
        let mut run = Run::new();
        let at = run.rect("own/health").center();
        run.click(at);
        assert_eq!(run.chosen().as_deref(), Some("own/health"));
        run.click(at);
        assert_eq!(run.chosen().as_deref(), Some("own"));
        run.click(at);
        assert_eq!(run.chosen().as_deref(), Some("own/health"));
        assert!(!run.workspace.editing().doc.changed());
    }

    #[test]
    fn snapping_pulls_a_dragged_element_to_its_neighbour() {
        let mut run = Run::new();
        run.workspace.shared.snap = true;
        let target = run.rect("target");
        let banner = run.rect("banner");
        // Almost left edge on left edge.
        let to = pos2_of(
            target.left() + 5.0 + banner.width() * 0.5,
            banner.center().y,
        );
        run.drag(banner.center(), to);
        assert_eq!(run.rect("banner").left(), target.left());
    }

    fn pos2_of(x: f32, y: f32) -> Pos2 {
        Pos2::new(x, y)
    }

    #[test]
    fn every_screen_opens_and_a_new_panel_can_be_made() {
        let mut run = Run::new();
        assert!(run.workspace.open("death"));
        run.frame(Vec::new());
        assert_eq!(run.workspace.editing().doc.screen.name, "death");
        run.workspace.make_panel("My Bag");
        run.frame(Vec::new());
        let editing = run.workspace.editing();
        assert_eq!(editing.doc.screen.name, "my_bag");
        assert!(editing.doc.changed(), "it is not on the disk yet");
        assert!(editing.doc.screen.problems().is_empty());
        assert!(!run.workspace.open("no such screen"));
    }
}
