//! The interface workspace: the screens of the game on the left, the toolbar,
//! and for the screen that is open its elements, the screen itself to work
//! on, and the fields of the chosen element.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use engine::egui::{self, vec2, Align, Color32, ComboBox, Id, Key, Layout, Modifiers, Ui};
use ids::asset::{self, file_in, files, AssetId};
use interface::screen::{clean_name, within, Anchor, Element, Fill, Font, Kind, Screen, Tint};
use interface::style::{self, Sort, Styles, Tints};
use interface::{catalogue, component, file, hud, panels, skin, Catalogue, Component};

use crate::editing::Editing;
use crate::fields;
use crate::icons;
use crate::project::Mark;
use crate::shell::{self, Can, Command, Keys};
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

/// What a screen asks the workspace to do, which holds all of them.
pub enum Want {
    /// Keep the element with this reference as a component of its own.
    MakeComponent(String),
    /// Open this component.
    Open(AssetId),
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
    /// All components as they are now, also those that are not saved yet.
    pub components: HashMap<AssetId, Component>,
    /// Which component is in which file.
    pub component_files: HashMap<PathBuf, AssetId>,
    /// The names of the picture files that images can show.
    pub pictures: Vec<String>,
    pub want: Option<Want>,
}

/// A screen of the game in the list; read when it is first opened.
struct Entry {
    /// Of a screen: that of its file, by which the game opens it. Of a component: what it
    /// is called.
    name: String,
    path: PathBuf,
    about: String,
    editing: Option<Editing>,
    /// A component, as it is in its file; `None`: a screen.
    component: Option<Component>,
}

pub struct Workspace {
    folder: PathBuf,
    entries: Vec<Entry>,
    current: usize,
    pub shared: Shared,
    /// The styles and the screen as they were when the frame began.
    start: Option<(Styles, Screen)>,
    /// The game was told where the pictures of this folder are.
    pictures_set: bool,
    pub styling: Styling,
    /// The styles page is shown instead of a screen.
    pub styles_open: bool,
    /// The name of a panel that is about to be made.
    new_panel: Option<String>,
    /// The files of components that cannot be used, and why.
    refused: Vec<(PathBuf, String)>,
    /// Components whose file has another name or place now: from and to.
    moved: Vec<(PathBuf, PathBuf)>,
}

const COMPONENT: &str = "A component: a piece that screens have instances of";

/// The keys of this workspace, for the list of shortcuts.
pub const KEYS: Keys = &[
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
    (
        "In the list of elements",
        "Drag to reorder, onto a frame or group to put in",
    ),
    (
        "In the Project panel",
        "Drag a component onto the screen for an instance",
    ),
];

/// The screen or component of an entry as it is in its file.
fn saved(entry: &Entry) -> Option<Screen> {
    let text = std::fs::read_to_string(&entry.path).ok()?;
    if entry.component.is_some() {
        Component::parse(&text)
            .ok()
            .map(|component| component.screen())
    } else {
        Screen::parse(&text).ok()
    }
}

/// What can be added to a screen: its label, the name it gets, its size and
/// how it starts.
pub fn templates(catalogue: &Catalogue) -> Vec<(&'static str, &'static str, [f32; 2], Kind)> {
    let mut all = vec![
        (
            "Image",
            "image",
            [320.0, 160.0],
            Kind::Image {
                look: style::PANEL.to_owned(),
                picture: String::new(),
                borders: [0.0; 4],
                color: None,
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
                action: catalogue.actions.first().map_or("", |a| a.0).to_owned(),
                selected: String::new(),
                enabled: String::new(),
                image: String::new(),
                label: String::new(),
                tints: Tints::default(),
            },
        ),
        (
            "Bar",
            "bar",
            [240.0, 20.0],
            Kind::Bar {
                value: String::new(),
                fill: String::new(),
            },
        ),
        ("Group", "group", [320.0, 160.0], Kind::Group),
    ];
    if let Some(part) = catalogue.game_parts.first() {
        let kind = Kind::GamePart {
            part: part.name.to_owned(),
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
                components: HashMap::new(),
                component_files: HashMap::new(),
                pictures: Vec::new(),
                want: None,
            },
            start: None,
            pictures_set: false,
            new_panel: None,
            refused: Vec::new(),
            moved: Vec::new(),
        };
        workspace.list();
        workspace.look_for_components();
        if let Some((_, problem)) = workspace.refused.first() {
            workspace.shared.note.clone_from(problem);
        }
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
            component: None,
        });
        for panel in panels::PANELS {
            self.entries.push(Entry {
                name: panel.name.to_owned(),
                path: panels_folder.join(format!("{}.json", panel.name)),
                about: panel.about.to_owned(),
                editing: None,
                component: None,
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
                component: None,
            });
        }
    }

    /// The components in their folder and the folders in it, after the screens: those that
    /// are not known yet. One that somebody renamed or moved is still the same.
    fn look_for_components(&mut self) {
        let folder = self.folder.join("components");
        self.refused.clear();
        for path in files(&folder, component::EXTENSION).unwrap_or_default() {
            if self.entries.iter().any(|entry| entry.path == path) {
                continue;
            }
            let found = match component::load(&path) {
                Ok(found) => found,
                Err(problem) => {
                    self.refused.push((path, problem));
                    continue;
                }
            };
            let same =
                |entry: &&mut Entry| entry.component.as_ref().is_some_and(|c| c.id == found.id);
            match self.entries.iter_mut().find(same) {
                Some(entry) if entry.path.exists() => {
                    let file = file_in(&folder, &path);
                    let of = file_in(&folder, &entry.path);
                    let problem = asset::same_id(found.id, &of, &file);
                    self.refused.push((path, problem));
                }
                Some(entry) => {
                    let from = std::mem::replace(&mut entry.path, path.clone());
                    self.moved.push((from, path));
                }
                None => self.entries.push(Entry {
                    name: found.name.clone(),
                    path,
                    about: COMPONENT.to_owned(),
                    editing: None,
                    component: Some(found),
                }),
            }
        }
        self.share_components();
    }

    /// The files of components that were renamed or moved outside of the editor since this
    /// was last asked: from and to.
    pub fn take_moved(&mut self) -> Vec<(PathBuf, PathBuf)> {
        std::mem::take(&mut self.moved)
    }

    /// Why the component in this file cannot be used, if so.
    pub fn refusal(&self, path: &Path) -> Option<&str> {
        let mut refused = self.refused.iter();
        let found = refused.find(|(file, _)| file == path);
        found.map(|(_, problem)| problem.as_str())
    }

    /// All components as they are now in the editor, for the open screens.
    fn share_components(&mut self) {
        let now = |entry: &Entry| {
            let edited = entry.editing.as_ref().and_then(Editing::component);
            let component = edited.or_else(|| entry.component.clone())?;
            Some((component.id, component))
        };
        let file = |entry: &Entry| Some((entry.path.clone(), entry.component.as_ref()?.id));
        self.shared.components = self.entries.iter().filter_map(now).collect();
        self.shared.component_files = self.entries.iter().filter_map(file).collect();
    }

    /// Opens the screen with this name. False if there is none.
    pub fn open(&mut self, name: &str) -> bool {
        let index = self.entries.iter().position(|e| e.name == name);
        index.is_some_and(|index| self.open_entry(index))
    }

    fn open_component(&mut self, id: AssetId) -> bool {
        let is_it = |entry: &Entry| entry.component.as_ref().is_some_and(|c| c.id == id);
        let index = self.entries.iter().position(is_it);
        index.is_some_and(|index| self.open_entry(index))
    }

    fn open_entry(&mut self, index: usize) -> bool {
        self.current = index;
        let entry = &mut self.entries[index];
        if let (None, Some(component)) = (&entry.editing, &entry.component) {
            self.shared.note = format!("Opened {}.", entry.path.display());
            entry.editing = Some(Editing::of_component(component));
        }
        if entry.editing.is_none() {
            let (screen, note) = read(&entry.name, &entry.path);
            self.shared.note = note;
            entry.editing = Some(Editing::new(screen));
        }
        true
    }

    pub fn editing(&mut self) -> &mut Editing {
        self.open_entry(self.current);
        let entry = &mut self.entries[self.current];
        entry.editing.as_mut().expect("it was just opened")
    }

    fn changed(&self) -> bool {
        let changed = |e: &Entry| e.editing.as_ref().is_some_and(Editing::changed);
        self.entries.iter().any(changed) || self.styling.changed()
    }

    /// The component in this file, as it is saved.
    pub fn component_at(&self, path: &Path) -> Option<AssetId> {
        self.shared.component_files.get(path).copied()
    }

    /// The screens and components that have instances of this component,
    /// as they are saved.
    pub fn users_of(&self, component: AssetId) -> Vec<String> {
        let uses = |entry: &&Entry| {
            let screen = saved(entry);
            screen.is_some_and(|s| component::uses(&s).iter().any(|u| u.component == component))
        };
        let users = self.entries.iter().filter(uses);
        users.map(|entry| entry.name.clone()).collect()
    }

    /// Reads all files again, after they were renamed, copied or deleted.
    /// What is not saved is lost: ask before. `open`: the file to show, if
    /// not the one that is shown now.
    pub fn reload(&mut self, open: Option<&Path>) {
        let was = self.entries[self.current].path.clone();
        let note = std::mem::take(&mut self.shared.note);
        *self = Self::new(self.folder.clone());
        let open = open.unwrap_or(&was);
        let index = self.entries.iter().position(|entry| entry.path == open);
        if !index.is_some_and(|index| self.open_entry(index)) {
            self.open("hud");
        }
        self.shared.note = note;
    }

    /// Writes every screen that has a file again as the editor saves it:
    /// after a file was written by hand. The names beside the ids of components become
    /// those of today. Returns how many were changed.
    pub fn tidy(&mut self) -> std::io::Result<usize> {
        let mut changed = 0;
        let name = |id| Some(self.shared.components.get(&id)?.name.clone());
        for entry in &self.entries {
            let Ok(before) = std::fs::read_to_string(&entry.path) else {
                continue;
            };
            if entry.component.is_some() {
                let mut component = Component::parse(&before).map_err(std::io::Error::other)?;
                component::refresh_labels(&mut component.elements, &name);
                let after = component.to_text();
                if after != before {
                    std::fs::write(&entry.path, after)?;
                    changed += 1;
                }
                continue;
            }
            let mut screen = Screen::parse(&before).map_err(std::io::Error::other)?;
            component::refresh_labels(&mut screen.elements, &name);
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

    /// Writes the open screen to its file.
    pub fn save(&mut self) {
        if self.styles_open {
            self.shared.note = self.styling.save();
            return;
        }
        self.save_entry(self.current);
    }

    fn save_entry(&mut self, index: usize) {
        let entry = &mut self.entries[index];
        let Some(editing) = &mut entry.editing else {
            return;
        };
        let components = &self.shared.components;
        let shown = component::expand(&editing.doc.screen, &mut |id| components.get(&id).cloned());
        if let Some(problem) = shown.problems().first() {
            self.shared.note = format!("Not saved: {problem}.");
            return;
        }
        if let Some(folder) = entry.path.parent() {
            // Fails again at the write below, with a message.
            let _ = std::fs::create_dir_all(folder);
        }
        // What is written names every component as it is called now.
        let name = |id| Some(components.get(&id)?.name.clone());
        let text = match editing.component() {
            Some(mut component) => {
                component::refresh_labels(&mut component.elements, &name);
                component.to_text()
            }
            None => {
                let mut screen = editing.doc.screen.clone();
                component::refresh_labels(&mut screen.elements, &name);
                screen.to_text()
            }
        };
        self.shared.note = match std::fs::write(&entry.path, text) {
            Ok(()) => {
                editing.mark_saved();
                if entry.component.is_some() {
                    entry.component = editing.component();
                }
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
        let mut frame = Element::image("window", [420.0, 300.0], style::PANEL);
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
            component: None,
        });
        self.current = self.entries.len() - 1;
        self.shared.note = format!(
            "Made the panel \"{name}\". Save it; the game opens it once it is told when (see the README)."
        );
    }

    /// Keeps an element of the open screen as a component of its own and leaves
    /// an instance of it where it was.
    fn make_component(&mut self, reference: &str) {
        let current = self.current;
        self.editing();
        let area = self.entries[current]
            .editing
            .as_ref()
            .expect("it is open")
            .area(&self.shared);
        let doc = &mut self.entries[current]
            .editing
            .as_mut()
            .expect("it is open")
            .doc;
        let Some(element) = doc.screen.find(reference).cloned() else {
            return;
        };
        let taken = |name: &str| self.entries.iter().any(|e| e.name == name);
        let wish = clean_name(&element.name);
        let name = std::iter::once(wish.clone())
            .chain((2..).map(|n| format!("{wish}_{n}")))
            .find(|name| !taken(name))
            .expect("there is always a free number");
        // What hangs on it from outside keeps its place, but lets go: the
        // inside of an instance belongs to the component.
        let doc = &mut self.entries[current]
            .editing
            .as_mut()
            .expect("it is open")
            .doc;
        for other in doc.screen.references() {
            let hangs = doc.screen.find(&other).and_then(|e| e.attach.as_ref());
            let into =
                hangs.is_some_and(|a| within(&a.element, reference) && a.element != reference);
            if into && !within(&other, reference) {
                doc.rehang(&other, area, |element| element.attach = None);
            }
        }
        // In the component it stands in the corner, and points only at its own.
        let (parent, _) = interface::screen::split(reference);
        let mut root = element.clone();
        root.anchor = Anchor::TopLeft;
        root.offset = [0.0, 0.0];
        root.attach = None;
        root.visible = String::new();
        // It is as big as its instance, whatever size that is given.
        root.fill = Fill::Both;
        fn inward(elements: &mut [Element], reference: &str, parent: &str) {
            let from = if parent.is_empty() {
                0
            } else {
                parent.len() + 1
            };
            for element in elements {
                element.attach = element
                    .attach
                    .take()
                    .filter(|a| within(&a.element, reference));
                if let Kind::Button { image, label, .. } = &mut element.kind {
                    for shown in [image, label] {
                        if !within(shown, reference) {
                            shown.clear();
                        }
                    }
                }
                for pointer in element.pointers_mut() {
                    *pointer = pointer[from..].to_owned();
                }
                inward(&mut element.children, reference, parent);
            }
        }
        inward(std::slice::from_mut(&mut root), reference, parent);
        let made = Component::new(&name, element.size, vec![root]);
        let folder = self.folder.join("components");
        let path = component::path(&folder, &name);
        let written =
            std::fs::create_dir_all(&folder).and_then(|()| std::fs::write(&path, made.to_text()));
        if let Err(error) = written {
            self.shared.note = format!("Cannot write {}: {error}", path.display());
            return;
        }
        let doc = &mut self.entries[current]
            .editing
            .as_mut()
            .expect("it is open")
            .doc;
        if let Some(element) = doc.screen.find_mut(reference) {
            element.kind = made.instance(&name).kind;
            element.children.clear();
        }
        self.shared.note = format!(
            "Made the component \"{name}\" ({}). Drag it from the list into any screen.",
            path.display()
        );
        self.entries.push(Entry {
            name,
            path,
            about: COMPONENT.to_owned(),
            editing: None,
            component: Some(made),
        });
        self.share_components();
    }

    /// The start of a frame: what was asked for since the last one, and the
    /// screen as it is before anything of this frame changes it.
    pub fn begin(&mut self, ctx: &egui::Context) {
        let wanted =
            ctx.data_mut(|d| d.remove_temp::<Option<(Sort, String)>>(fields::wanted_style()));
        if let Some((sort, name)) = wanted.flatten() {
            self.styles_open = self.styling.choose(sort, &name);
        }
        self.share_components();
        // Pictures are put into their folder while the editor is open.
        if self.shared.pictures.is_empty() || ctx.cumulative_frame_nr().is_multiple_of(60) {
            let folder = self.folder.join("images");
            if !std::mem::replace(&mut self.pictures_set, true) {
                interface::picture::set_folder(ctx, folder.clone());
            }
            self.shared.pictures = interface::picture::names(&folder);
            self.look_for_components();
        }
        match self.shared.want.take() {
            Some(Want::MakeComponent(reference)) => self.make_component(&reference),
            Some(Want::Open(id)) => self.styles_open &= !self.open_component(id),
            None => {}
        }
        // Everything drawn from here on has the styles as they are edited.
        style::set(ctx, Arc::new(self.styling.styles.clone()));
        let styles = self.styling.styles.clone();
        let screen = self.editing().doc.screen.clone();
        self.start = Some((styles, screen));
        self.keys(ctx);
    }

    /// The tools of a screen, below the menus.
    pub fn toolbar(&mut self, root: &mut Ui) {
        if self.styles_open {
            return;
        }
        egui::Panel::top("tools").show(root, |ui| self.bar(ui));
    }

    /// The left side below the files: the elements of the open screen, or
    /// the list of styles.
    pub fn hierarchy(&mut self, ui: &mut Ui) {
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
    }

    /// The fields at the right.
    pub fn sides(&mut self, root: &mut Ui, inspector: bool) {
        if !inspector {
            return;
        }
        let side = |name: &'static str| {
            egui::Panel::right(name)
                .resizable(true)
                .default_size(400.0)
                .size_range(340.0..=720.0)
        };
        if self.styles_open {
            let Self {
                styling, shared, ..
            } = self;
            side("style fields").show(root, |ui| styling.side(ui, &mut shared.note));
            return;
        }
        let Self {
            entries,
            current,
            shared,
            ..
        } = self;
        if let Some(editing) = &mut entries[*current].editing {
            side("fields").show(root, |ui| editing.side(ui, shared));
        }
    }

    /// The middle: the screen to work on. It ends the frame that
    /// [`Self::begin`] began.
    pub fn center(&mut self, root: &mut Ui) {
        let ctx = root.ctx().clone();
        let busy = ctx.input(|i| i.pointer.any_down()) || ctx.egui_wants_keyboard_input();
        let (styles_before, before) = self.start.take().expect("the frame was begun");
        if self.styles_open {
            let Self {
                styling, shared, ..
            } = self;
            egui::CentralPanel::default()
                .frame(egui::Frame::new().fill(shell::STAGE))
                .show(root, |ui| styling.samples(ui, &shared.game_style));
            styling.settle(styles_before, busy);
        } else {
            let Self {
                entries,
                current,
                shared,
                ..
            } = self;
            if let Some(editing) = &mut entries[*current].editing {
                egui::CentralPanel::default()
                    .frame(egui::Frame::new().fill(shell::STAGE))
                    .show(root, |ui| editing.canvas(ui, shared));
                editing.doc.settle(before, busy);
            }
        }
        self.new_panel_dialog(&ctx);
    }

    /// Everything of the workspace in a window of its own, for the tests.
    #[cfg(test)]
    pub fn show(&mut self, ctx: &egui::Context, commands: &[Command]) {
        let mut root = shell::root(ctx);
        self.begin(ctx);
        for command in commands {
            self.run(command);
        }
        self.toolbar(&mut root);
        egui::Panel::left("left")
            .exact_size(320.0)
            .show(&mut root, |ui| self.hierarchy(ui));
        self.sides(&mut root, true);
        self.center(&mut root);
    }

    /// What the menus can do with the open screen.
    pub fn can(&self) -> Can {
        let any_changed = self.changed();
        if self.styles_open {
            let styling = &self.styling;
            return Can {
                save: styling.changed(),
                save_all: any_changed,
                undo: styling.can_undo(),
                redo: styling.can_redo(),
                file: true,
                new_panel: true,
                ..Can::default()
            };
        }
        let editing = self.entries[self.current].editing.as_ref();
        let doc = editing.map(|e| &e.doc);
        Can {
            save: editing.is_some_and(Editing::changed),
            save_all: any_changed,
            undo: doc.is_some_and(|d| d.can_undo()),
            redo: doc.is_some_and(|d| d.can_redo()),
            element: doc.is_some_and(|d| d.selected.is_some()),
            paste: self.shared.clipboard.is_some(),
            file: true,
            new_panel: true,
        }
    }

    /// One step back, or forward again. The frame then counts as begun with
    /// what that gives: a step is not itself a change to step back from.
    fn step(&mut self, back: bool) {
        if self.styles_open {
            if back {
                self.styling.undo();
            } else {
                self.styling.redo();
            }
        } else {
            let doc = &mut self.editing().doc;
            if back {
                doc.undo();
            } else {
                doc.redo();
            }
        }
        if self.start.is_some() {
            let styles = self.styling.styles.clone();
            let screen = self.editing().doc.screen.clone();
            self.start = Some((styles, screen));
        }
    }

    /// Does what a menu asked for.
    pub fn run(&mut self, command: &Command) {
        match command {
            Command::Save => return self.save(),
            Command::SaveAll => return self.save_all(),
            Command::NewPanel => {
                self.new_panel = Some(String::new());
                return;
            }
            _ => {}
        }
        match command {
            Command::Undo => return self.step(true),
            Command::Redo => return self.step(false),
            _ if self.styles_open => return,
            _ => {}
        }
        let Self {
            entries,
            current,
            shared,
            ..
        } = self;
        let Some(editing) = &mut entries[*current].editing else {
            return;
        };
        match command {
            Command::Copy => editing.copy(shared),
            Command::Cut => {
                editing.copy(shared);
                editing.doc.delete();
            }
            Command::Paste => editing.paste(shared),
            Command::Duplicate => editing.doc.duplicate(),
            Command::Delete => editing.doc.delete(),
            Command::Rename => editing.start_naming(),
            _ => {}
        }
    }

    /// What the workspace adds to the View menu.
    pub fn view_menu(&mut self, ui: &mut Ui) {
        if self.styles_open {
            return;
        }
        ui.separator();
        let snap = egui::Button::new("Snap to neighbours").selected(self.shared.snap);
        if ui.add(snap).clicked() {
            self.shared.snap = !self.shared.snap;
        }
        let outlines = egui::Button::new("Outlines of all elements").selected(self.shared.outlines);
        if ui.add(outlines).clicked() {
            self.shared.outlines = !self.shared.outlines;
        }
        if ui
            .add(egui::Button::new("Fit the screen").shortcut_text("F"))
            .clicked()
        {
            self.editing().view = None;
            ui.close();
        }
        ui.menu_button("Shape of the window", |ui| {
            for shape in Shape::ALL {
                let size = shape.size();
                let label = format!("{}   {} x {}", shape.label(), size.x, size.y);
                ui.selectable_value(&mut self.shared.shape, shape, label);
            }
        });
    }

    /// For the right end of the line at the bottom.
    pub fn status(&self) -> Vec<String> {
        let mut said = Vec::new();
        if self.styles_open {
            return said;
        }
        let size = self.shared.shape.size();
        said.push(format!("{} x {}", size.x, size.y));
        if let Some(editing) = &self.entries[self.current].editing {
            said.push(format!("{:.0} %", editing.zoom_shown * 100.0));
        }
        if let Some(at) = self.shared.pointer {
            said.push(format!("x {:>5.0}  y {:>5.0}", at.x, at.y));
        }
        said
    }

    /// The file that is shown.
    pub fn current_path(&self) -> PathBuf {
        if self.styles_open {
            self.styling.path().clone()
        } else {
            self.entries[self.current].path.clone()
        }
    }

    /// Opens the screen, the component or the styles of this file. False if
    /// it is none of them.
    pub fn open_path(&mut self, path: &Path) -> bool {
        if path == self.styling.path().as_path() {
            self.styles_open = true;
            return true;
        }
        if !self.entries.iter().any(|e| e.path == path) {
            self.adopt(path);
        }
        let Some(index) = self.entries.iter().position(|e| e.path == path) else {
            return false;
        };
        self.styles_open = false;
        self.open_entry(index)
    }

    /// A file that was put into the folders while the editor is open.
    fn adopt(&mut self, path: &Path) {
        let ext = path.extension().unwrap_or_default();
        if path.starts_with(self.folder.join("components")) && ext == component::EXTENSION {
            self.look_for_components();
            return;
        }
        let Some(name) = path.file_stem().map(|n| n.to_string_lossy().into_owned()) else {
            return;
        };
        let is_screen = |e: &Entry| e.component.is_none() && e.name == name;
        if self.entries.iter().any(is_screen) || !path.exists() {
            return;
        }
        if path.parent() == Some(self.folder.join("panels").as_path()) && ext == "json" {
            self.entries.push(Entry {
                name,
                path: path.to_owned(),
                about: "A panel the game does not open yet".to_owned(),
                editing: None,
                component: None,
            });
        }
    }

    /// The files with changes that are not saved.
    pub fn changed_paths(&self) -> Vec<PathBuf> {
        let changed = |e: &&Entry| e.editing.as_ref().is_some_and(Editing::changed);
        let mut paths: Vec<PathBuf> = self
            .entries
            .iter()
            .filter(changed)
            .map(|e| e.path.clone())
            .collect();
        if self.styling.changed() {
            paths.push(self.styling.path().clone());
        }
        paths
    }

    /// Saves this file. True if it has no changes left.
    pub fn save_path(&mut self, path: &Path) -> bool {
        if path == self.styling.path().as_path() {
            self.shared.note = self.styling.save();
            return !self.styling.changed();
        }
        let Some(index) = self.entries.iter().position(|e| e.path == path) else {
            return true;
        };
        self.save_entry(index);
        let entry = &self.entries[index];
        !entry.editing.as_ref().is_some_and(Editing::changed)
    }

    /// Saves everything that has changes.
    pub fn save_all(&mut self) {
        let paths = self.changed_paths();
        let mut failed = Vec::new();
        for path in &paths {
            if !self.save_path(path) {
                failed.push(self.shared.note.clone());
            }
        }
        self.shared.note = match (paths.len(), failed.first()) {
            (0, _) => "Nothing to save.".to_owned(),
            (_, Some(problem)) => problem.clone(),
            (1, None) => return,
            (many, None) => format!("Saved {many} files. A running game shows them at once."),
        };
    }

    /// Lets go of this file and of its changes: it is read again when it is
    /// next opened.
    pub fn close_path(&mut self, path: &Path) {
        if path == self.styling.path().as_path() {
            if self.styling.changed() {
                self.styling = Styling::open(path.to_owned()).0;
            }
            self.styles_open = false;
            return;
        }
        let Some(index) = self.entries.iter().position(|e| e.path == path) else {
            return;
        };
        self.entries[index].editing = None;
        // One that never had a file is gone with its tab.
        let known = index == 0 || panels::find(&self.entries[index].name).is_some();
        if !known && !path.exists() {
            self.entries.remove(index);
            if self.current > index {
                self.current -= 1;
            } else if self.current == index {
                self.current = 0;
            }
        }
    }

    /// What the Project panel shows beside the files of this workspace.
    pub fn marks(&self, marks: &mut HashMap<PathBuf, Mark>) {
        for entry in &self.entries {
            let changed = entry.editing.as_ref().is_some_and(Editing::changed);
            let mark = Mark {
                changed,
                about: entry.about.clone(),
                unsaved_new: changed && entry.component.is_none(),
                ..Mark::default()
            };
            marks.insert(entry.path.clone(), mark);
        }
        for (path, problem) in &self.refused {
            let mark = Mark {
                errors: vec![problem.clone()],
                ..Mark::default()
            };
            marks.insert(path.clone(), mark);
        }
        let styles = Mark {
            changed: self.styling.changed(),
            about: "How frames, buttons, bars and dividers look, in all screens".to_owned(),
            ..Mark::default()
        };
        marks.insert(self.styling.path().clone(), styles);
    }

    /// Asks for the name of a panel that is to be made.
    fn new_panel_dialog(&mut self, ctx: &egui::Context) {
        let Some(name) = &mut self.new_panel else {
            return;
        };
        let mut make = false;
        let mut cancel = false;
        let folder = self.folder.join("panels");
        let modal = egui::Modal::new(Id::unique("new panel")).show(ctx, |ui| {
            ui.set_width(380.0);
            ui.heading("New panel");
            ui.add_space(4.0);
            ui.weak("A window that the game loads when it is needed.");
            ui.add_space(6.0);
            let field = egui::TextEdit::singleline(name)
                .hint_text("Name, for example Inventory")
                .desired_width(f32::INFINITY);
            ui.add(field).request_focus();
            let named = !name.trim().is_empty();
            let file = clean_name(name);
            if named {
                let path = folder.join(format!("{file}.json"));
                ui.weak(path.display().to_string());
            }
            ui.add_space(10.0);
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                cancel = ui.button("Cancel").clicked();
                let enter = ui.input(|i| i.key_pressed(Key::Enter));
                let button = egui::Button::new("Make").fill(ui.visuals().selection.bg_fill);
                let clicked = ui.add_enabled(named, button).clicked();
                make = (clicked || enter) && named;
            });
        });
        if make {
            let name = self.new_panel.take().unwrap_or_default();
            self.make_panel(&name);
            self.styles_open = false;
        } else if cancel || modal.should_close() {
            self.new_panel = None;
        }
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
                self.step(false);
            } else if pressed(Modifiers::COMMAND, Key::Z) {
                self.step(true);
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
        let redo = pressed(Modifiers::COMMAND | Modifiers::SHIFT, Key::Z)
            || pressed(Modifiers::COMMAND, Key::Y);
        let undo = !redo && pressed(Modifiers::COMMAND, Key::Z);
        if redo || undo {
            self.step(undo);
            return;
        }
        let doc = &mut editing.doc;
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

    fn bar(&mut self, ui: &mut Ui) {
        ui.add_space(3.0);
        ui.horizontal(|ui| {
            ui.weak("Add");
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
            ui.weak("Window");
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
        });
        ui.add_space(3.0);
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
        commands: Vec<Command>,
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
                commands: Vec::new(),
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
            let commands = std::mem::take(&mut self.commands);
            let mut output = self
                .ctx
                .run_ui(input, |ui| workspace.show(ui.ctx(), &commands));
            output.textures_delta.clear();
        }

        /// What a menu asks for, in a frame of its own.
        fn command(&mut self, command: Command) {
            self.commands.push(command);
            self.frame(Vec::new());
            self.frame(Vec::new());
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
            self.drag_in_window(from, to);
        }

        /// As [`Self::drag`], between points of the window.
        fn drag_in_window(&mut self, from: Pos2, to: Pos2) {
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
    fn an_element_is_dragged_from_the_list_into_a_slot_of_a_script() {
        let mut run = Run::new();
        // With the components of the game: the buttons are instances of them.
        let folder = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../assets/ui");
        run.workspace = Workspace::new(folder);
        run.workspace.open("leaving");
        let slot_of = |run: &mut Run| {
            let notice = run.workspace.editing().doc.screen.find("notice").unwrap();
            notice.script.as_ref().unwrap().refs.get("cancel").cloned()
        };
        {
            let doc = &mut run.workspace.editing().doc;
            doc.selected = Some("notice".to_owned());
            let notice = doc.screen.find_mut("notice").unwrap();
            notice.script.as_mut().unwrap().refs.remove("cancel");
        }
        for _ in 0..3 {
            run.frame(Vec::new());
        }
        assert_eq!(slot_of(&mut run), None);
        let at = |run: &Run, id: egui::Id| -> Rect {
            run.ctx
                .data(|data| data.get_temp(id))
                .expect("it was drawn")
        };
        let slot = at(&run, egui::Id::unique(("slot", "slot cancel"))).center();
        // A text does not fit where a button is wanted.
        let title = at(&run, egui::Id::unique(("row", "notice/title"))).center();
        run.drag_in_window(title, slot);
        assert_eq!(slot_of(&mut run), None);
        // The instance of a button does, and what was chosen stays chosen.
        let cancel = at(&run, egui::Id::unique(("row", "notice/cancel"))).center();
        run.drag_in_window(cancel, slot);
        assert_eq!(slot_of(&mut run).as_deref(), Some("notice/cancel"));
        assert_eq!(run.chosen().as_deref(), Some("notice"));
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

    #[test]
    fn an_element_becomes_a_component_that_is_cast_and_unpacked() {
        let folder =
            std::env::temp_dir().join(format!("mmo-editor-components-{}", std::process::id()));
        let mut run = Run::new();
        run.workspace.folder.clone_from(&folder);
        let before = run.rect("own/health");
        run.workspace.shared.want = Some(Want::MakeComponent("own".to_owned()));
        run.frame(Vec::new());
        // The element is an instance now, and its component is a file and in the list.
        let own = run
            .workspace
            .editing()
            .doc
            .screen
            .find("own")
            .cloned()
            .unwrap();
        let file = component::path(&folder.join("components"), "own");
        let made = component::load(&file).unwrap();
        assert_eq!(own.kind, made.instance("own").kind);
        assert!(own.children.is_empty());
        assert_eq!(made.size, own.size);
        // It looks as before: the instance shows what the component holds.
        let area = Rect::from_min_size(Pos2::ZERO, run.workspace.shared.shape.size());
        let shared = &run.workspace.shared;
        let shown = run.workspace.entries[0]
            .editing
            .as_ref()
            .unwrap()
            .shown(shared);
        assert_eq!(shown.problems(), Vec::<String>::new());
        assert_eq!(shown.layout(area).rect("own/own/health"), Some(before));

        // Another instance of it in another screen.
        run.workspace.open("death");
        let Workspace {
            entries,
            current,
            shared,
            ..
        } = &mut run.workspace;
        let editing = entries[*current].editing.as_mut().unwrap();
        editing.instance(made.id, Some(Pos2::new(600.0, 400.0)), shared);
        let instance = editing.doc.selected.clone().unwrap();
        assert!(editing
            .shown(shared)
            .find(&format!("{instance}/own/health"))
            .is_some());
        // Unpacked, the elements are its own and no longer the component's.
        editing.apply(crate::editing::Ask::Unpack, shared);
        let group = editing.doc.screen.find(&instance).unwrap();
        assert_eq!(group.kind, Kind::Group);
        assert!(editing
            .doc
            .screen
            .find(&format!("{instance}/own/health"))
            .is_some());
        assert_eq!(editing.doc.screen.problems(), Vec::<String>::new());

        // The component is opened and worked on like a screen of its own size.
        assert!(run.workspace.open("own"));
        run.frame(Vec::new());
        let editing = run.workspace.editing();
        assert_eq!(editing.component_size, Some(made.size));
        editing.component_size = Some([900.0, 300.0]);
        assert!(editing.changed());
        run.workspace.save();
        let saved = component::load(&file).unwrap();
        assert_eq!((saved.size, saved.id), ([900.0, 300.0], made.id));
        std::fs::remove_dir_all(&folder).unwrap();
    }

    #[test]
    fn a_part_that_is_not_used_is_added_with_the_button() {
        let mut run = Run::new();
        run.workspace.editing().doc.selected = Some("own".to_owned());
        for _ in 0..3 {
            run.frame(Vec::new());
        }
        let place = |run: &Run, id: egui::Id| -> Option<Rect> { run.ctx.data(|d| d.get_temp(id)) };
        let opened = |run: &Run, title: &str| -> bool {
            let id = egui::Id::unique(("opened part", title, "own"));
            run.ctx.data(|data| data.get_temp(id)).unwrap_or(false)
        };
        let click = |run: &mut Run, at: Pos2| {
            run.frame(vec![egui::Event::PointerMoved(at)]);
            run.frame(vec![Run::button(at, true)]);
            run.frame(vec![Run::button(at, false)]);
            run.frame(Vec::new());
        };
        let button = place(&run, egui::Id::unique("add behaviour")).expect("something to add");
        click(&mut run, button.center());
        // The screen in the world has a script already: it is not offered.
        assert!(place(&run, egui::Id::unique(("add", "Script"))).is_none());
        let children = place(&run, egui::Id::unique(("add", "Children"))).expect("offered");
        assert!(!opened(&run, "Children"));
        click(&mut run, children.center());
        assert!(opened(&run, "Children") && !opened(&run, "Visibility"));
        // Adding it changed nothing of the screen.
        assert!(!run.workspace.editing().doc.changed());
    }

    #[test]
    fn the_menus_delete_and_every_undo_goes_one_step_back() {
        let mut run = Run::new();
        let has =
            |run: &mut Run, name: &str| run.workspace.editing().doc.screen.find(name).is_some();
        for name in ["banner", "target"] {
            run.workspace.editing().doc.selected = Some(name.to_owned());
            assert!(run.workspace.can().element);
            run.command(Command::Delete);
            assert!(!has(&mut run, name));
        }
        assert!(run.workspace.can().undo && !run.workspace.can().redo);
        run.command(Command::Undo);
        assert!(has(&mut run, "target") && !has(&mut run, "banner"));
        // A second step goes further back, not forward again.
        run.command(Command::Undo);
        assert!(has(&mut run, "target") && has(&mut run, "banner"));
        assert!(!run.workspace.can().undo);
        run.command(Command::Redo);
        run.command(Command::Redo);
        assert!(!has(&mut run, "target") && !has(&mut run, "banner"));
        assert!(run.workspace.changed());
    }

    #[test]
    fn a_file_is_opened_saved_and_closed_by_its_path() {
        let folder = std::env::temp_dir().join(format!("mmo-editor-paths-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&folder);
        let mut workspace = Workspace::new(folder.clone());
        let death = folder.join("panels").join("death.json");
        assert!(workspace.open_path(&death));
        assert_eq!(workspace.current_path(), death);
        assert!(workspace.open_path(&folder.join("styles.json")));
        assert!(workspace.styles_open);
        assert!(!workspace.open_path(&folder.join("models").join("wolf.glb")));

        // A new panel is in no file until it is saved, and gone if it is closed before.
        workspace.make_panel("My Bag");
        let bag = folder.join("panels").join("my_bag.json");
        assert_eq!(workspace.changed_paths(), vec![bag.clone()]);
        let mut marks = HashMap::new();
        workspace.marks(&mut marks);
        assert!(marks[&bag].changed && marks[&bag].unsaved_new && !marks[&death].changed);
        workspace.close_path(&bag);
        assert!(workspace.changed_paths().is_empty());
        assert!(!workspace.open_path(&bag));

        workspace.make_panel("My Bag");
        assert!(workspace.save_path(&bag));
        assert!(bag.exists() && workspace.changed_paths().is_empty());
        workspace.close_path(&bag);
        assert!(workspace.open_path(&bag), "it has a file now");

        // One that is put into the folder later is found when it is asked for.
        let later = folder.join("panels").join("later.json");
        std::fs::copy(&bag, &later).unwrap();
        assert!(workspace.open_path(&later));
        assert_eq!(workspace.current_path(), later);
        std::fs::remove_dir_all(&folder).unwrap();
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
