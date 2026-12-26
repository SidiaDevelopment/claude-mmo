//! The workspace for stories: what persons say, and quests, drawn as boxes
//! with lines between them. The format, the checks and the rules by which a
//! story runs are those of the crate `story`; see docs/story-graphs.md.

mod boxes;
mod canvas;
mod dialogs;
mod extras;
pub(crate) mod facts;
mod fields;
mod find;
mod graph;
mod groups;
mod history;
mod inspector;
mod layout;
mod library;
mod menu;
mod paint;
pub(crate) mod pick;
mod pieces;
mod plan;
mod playing;
mod rewards;
mod route;
mod storylines;
mod tryit;
mod vars;
mod walking;
mod ways;
mod words;

use std::collections::HashMap;
use std::path::{Path, PathBuf};

#[cfg(test)]
use engine::egui::UiBuilder;
use engine::egui::{self, vec2, Align, Color32, Id, Key, LayerId, Layout, Modifiers, RichText, Ui};
use ids::AssetId;
use interface::skin;
use story::{outline, NodeId, SlotAt, SlotType, Sought};

use canvas::{Around, Canvas, Extra, Frame};
use dialogs::Dialog;
use fields::Field;
use find::{Finder, To};
use graph::{Clip, End, Wire};
use inspector::{Among, Asked, Wish};
use library::{Library, NotSaved};
use menu::{Ask, Menu, What};
use storylines::Storylines;
use tryit::{Labels, Try};
use words::Words;

use crate::project::{FileAsk, Mark};
use crate::shell::{self, Can, Command};
use crate::workspace::CHOSEN;

/// What the command line can say about stories.
#[derive(clap::Args)]
pub struct StoryOptions {
    /// Start in the stories workspace with this story, by its key
    #[arg(long, value_name = "KEY")]
    story: Option<String>,
    /// The folder of the game data with the stories [default: data, found
    /// like the assets]
    #[arg(long, value_name = "FOLDER")]
    data: Option<PathBuf>,
    /// Stories: choose the box with this number at the start
    #[arg(long = "box", value_name = "NUMBER", requires = "story")]
    chosen: Option<u16>,
    /// Stories: open the menu for new boxes, with this in its search field
    #[arg(long, value_name = "SEARCH", requires = "story")]
    add_menu: Option<String>,
    /// Stories: try the story out with these steps: talk:guard,next,1,
    /// kill:wolf,item:flour_sack,go:gate_post
    #[arg(long, value_name = "STEPS", requires = "story")]
    play: Option<String>,
    /// Stories: show the storylines, not the boxes of one story
    #[arg(long, requires = "story")]
    storylines: bool,
    /// Stories: show the rewards of all quests as a table
    #[arg(long, requires = "story")]
    rewards: bool,
    /// Stories: search for this in all stories and pieces
    #[arg(long, value_name = "WORDS", requires = "story")]
    find: Option<String>,
    /// Stories: list where the item with this key is used
    #[arg(long, value_name = "ITEM", requires = "story")]
    used: Option<String>,
    /// Stories: fold all groups. Nothing is saved.
    #[arg(long, requires = "story")]
    fold: bool,
    /// Stories: walk through the story
    #[arg(long, requires = "story")]
    walk: bool,
    /// Stories: walk through the story, and then the way to the finding with
    /// this number, so many steps of it: 1,3
    #[arg(long, value_name = "FINDING,STEPS", requires = "story", value_parser = two_boxes)]
    follow: Option<(u16, u16)>,
    /// Stories: how far down "Try it" is scrolled.
    #[arg(long, value_name = "PIXELS", requires = "story")]
    scrolled: Option<f32>,
    /// Stories: put all boxes in order first. Nothing is saved.
    #[arg(long, requires = "story")]
    tidy_up: bool,
    /// Stories: without the panels at the sides
    #[arg(long, requires = "story")]
    wide: bool,
    /// Stories: show only this part of the canvas: x,y,width,height
    #[arg(long, value_name = "PART", requires = "story", allow_hyphen_values = true, value_parser = part_of_canvas)]
    part: Option<egui::Rect>,
    /// Stories: ask how the condition with the second number is to be joined
    /// with the one that the box with the first number has already: 22,48
    #[arg(long, value_name = "BOX,CONDITION", requires = "story", value_parser = two_boxes)]
    join: Option<(u16, u16)>,
    /// Stories: open the list of a slot of a box, or ask for how many slots
    /// its value is meant: 24,item given 1 or 24,item given 1,all
    #[arg(long, value_name = "BOX,SLOT", requires = "story")]
    slot: Option<String>,
}

fn part_of_canvas(text: &str) -> Result<egui::Rect, String> {
    let numbers: Result<Vec<f32>, _> = text.split(',').map(|n| n.trim().parse()).collect();
    match numbers.as_deref() {
        Ok([x, y, w, h]) if *w > 0.0 && *h > 0.0 => {
            Ok(egui::Rect::from_min_size(egui::pos2(*x, *y), vec2(*w, *h)))
        }
        _ => Err("four numbers are needed: x,y,width,height".to_owned()),
    }
}

fn two_boxes(text: &str) -> Result<(u16, u16), String> {
    let numbers = text.split_once(',');
    let numbers = numbers.and_then(|(a, b)| Some((a.trim().parse().ok()?, b.trim().parse().ok()?)));
    numbers.ok_or_else(|| "two numbers of boxes are needed".to_owned())
}

/// "24,item given 1", and ",all" behind it for the question.
fn named_slot(story: &story::file::StoryFile, text: &str) -> Option<(NodeId, SlotAt, bool)> {
    let mut parts = text.split(',').map(str::trim);
    let id = NodeId(parts.next()?.parse().ok()?);
    let name = parts.next()?;
    let kind = &graph::node(story, id)?.kind;
    let mut slots = kind.slots().into_iter();
    let slot = slots.find(|slot| fields::slot_name(kind, slot.at) == name)?;
    Some((id, slot.at, parts.next() == Some("all")))
}

impl StoryOptions {
    /// The workspace is what the editor starts with.
    pub fn wanted(&self) -> bool {
        self.story.is_some()
    }

    /// The folder of the game data.
    pub fn folder(&self) -> PathBuf {
        data_folder(self.data.clone())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Tab {
    Box,
    Story,
    Find,
    Try,
}

/// What is in the middle of the window.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Shown {
    /// The boxes of the open story or piece.
    Boxes,
    Storylines,
    /// What all quests give.
    Rewards,
}

pub struct Stories {
    folder: PathBuf,
    /// Err: the game data cannot be read.
    library: Result<Library, String>,
    /// The key of the open story.
    open: String,
    canvas: Canvas,
    lines: Storylines,
    /// What is in the middle.
    shown: Shown,
    find: Finder,
    rewards: rewards::Table,
    walks: walking::Walks,
    /// A piece that is dragged from the list.
    dragged: Option<AssetId>,
    clip: Clip,
    tab: Tab,
    play: Try,
    dialog: Option<Dialog>,
    note: String,
    /// The text of the chosen box wants the keyboard.
    focus: bool,
    /// The panels at the sides are hidden.
    wide: bool,
    /// Put the boxes in order as soon as it is known how big they are.
    tidy_first: Option<Frame>,
    /// A slot whose list opens as soon as it is known where it is; true: the
    /// question for how many slots its value is meant.
    open_slot: Option<(NodeId, SlotAt, bool)>,
    /// The view when it was to be opened last, and for how many frames.
    resting: Option<(canvas::View, u8)>,
}

/// The file of a piece that is dragged from the Project panel.
pub struct PieceDrag(pub PathBuf);

/// The keys of this workspace, for the list of shortcuts.
pub const KEYS: shell::Keys = &[
    ("Click", "Choose a box or a line"),
    ("Shift or Ctrl + click", "Choose one more, or one less"),
    (
        "Shift + drag beside the boxes",
        "Choose all boxes in a frame",
    ),
    (
        "Ctrl + drag beside the boxes",
        "The same, and keep what is chosen",
    ),
    ("Drag a box", "Move the chosen boxes"),
    ("Alt + drag", "Move without the grid"),
    (
        "Drag the beginning of something into another lane",
        "It belongs to that part of the quest",
    ),
    ("Drag from a dot to a box", "Draw a line: what comes next"),
    ("Drag from a dot to nowhere", "Add the box that comes next"),
    ("Click a field on a box", "Choose or write what is in it"),
    (
        "Drag from a square to a box of its colour, or back",
        "That box gives what is needed there",
    ),
    (
        "Drag from a diamond to a condition, or back",
        "Attach the condition. If there is one: and, or, replace",
    ),
    (
        "Drag from a square or diamond to nowhere",
        "Add a box that fits there",
    ),
    (
        "Drag a value off its field",
        "Make a box of it, which can feed other slots too",
    ),
    ("Alt + click a dot, square or diamond", "Take its line away"),
    (
        "Right click",
        "Menu: add a box, or what can be done with one",
    ),
    ("N", "Add a box where the mouse is"),
    ("Ctrl+G", "Make a group of the chosen boxes"),
    (
        "Drag the bar of a group",
        "Move all of it, with the notes in it",
    ),
    (
        "Drag a box into a group or out of it",
        "It belongs to it, or not any more",
    ),
    (
        "Click the triangle of a group",
        "Fold it into one block, or unfold it",
    ),
    (
        "Double click a piece, or its box",
        "Open it, to see what is in it",
    ),
    (
        "Drag a piece from the Project panel",
        "Put it into the story",
    ),
    ("Ctrl+F, Ctrl+Shift+F", "Search here, in all stories"),
    ("M", "Show or hide the small map"),
    ("Scroll", "Zoom"),
    ("Drag beside the boxes, middle drag", "Move the view"),
    ("F, Shift+F", "Show the whole story, the chosen boxes"),
    ("W", "Hide or show the panels at the sides"),
    ("Arrows", "Move the chosen boxes by one step of the grid"),
    ("Ctrl+C, X, V, D", "Copy, cut, paste, duplicate"),
    ("Ctrl+A, Esc", "Choose all, nothing"),
    ("Del", "Delete the chosen boxes or line"),
];

impl Default for Stories {
    /// The first story of the usual folder.
    fn default() -> Self {
        Self::at(data_folder(None))
    }
}

fn data_folder(given: Option<PathBuf>) -> PathBuf {
    let folder = given.or_else(|| interface::file::locate("data"));
    folder.unwrap_or_else(|| PathBuf::from("data"))
}

impl Stories {
    /// Opens the folder of the game data. What the command line asks for and
    /// is not there is an error; a folder that cannot be read is shown.
    pub fn new(options: &StoryOptions) -> Result<Self, String> {
        let mut stories = Self::at(data_folder(options.data.clone()));
        let Some(key) = &options.story else {
            return Ok(stories);
        };
        if let Err(problem) = &stories.library {
            return Err(problem.clone());
        }
        if !stories.open(key) {
            return Err(format!("there is no story \"{key}\""));
        }
        stories.start(options)?;
        Ok(stories)
    }

    pub fn at(folder: PathBuf) -> Self {
        let library = Library::load(&folder);
        let first = library.as_ref().ok().and_then(|l| l.entries.first());
        Self {
            open: first.map_or_else(String::new, |entry| entry.key.clone()),
            folder,
            library,
            canvas: Canvas::default(),
            lines: Storylines::default(),
            shown: Shown::Boxes,
            find: Finder::default(),
            rewards: rewards::Table::default(),
            walks: walking::Walks::default(),
            dragged: None,
            clip: Clip::default(),
            tab: Tab::Story,
            play: Try::default(),
            dialog: None,
            note: String::new(),
            focus: false,
            wide: false,
            tidy_first: None,
            open_slot: None,
            resting: None,
        }
    }

    /// The things of the command line that a picture shows.
    fn start(&mut self, options: &StoryOptions) -> Result<(), String> {
        let Some(index) = self.index() else {
            return Ok(());
        };
        let Ok(library) = &mut self.library else {
            return Ok(());
        };
        if options.storylines {
            self.shown = Shown::Storylines;
        }
        self.wide = options.wide;
        self.play.scrolled = options.scrolled;
        library.entries[index].look.frame = options.part.map(Frame::Part);
        if let Some(id) = options.chosen.map(NodeId) {
            let story = library.entries[index].story();
            if story.is_none_or(|story| graph::node(story, id).is_none()) {
                return Err(format!("the story has no box {id}"));
            }
            library.entries[index].look.choose([id]);
            if options.part.is_none() {
                library.entries[index].look.frame = Some(Frame::Reveal);
            }
            self.tab = Tab::Box;
        }
        if let Some((id, logic)) = options.join {
            let pin = (NodeId(id), SlotAt::When);
            let logic = NodeId(logic);
            // The middle of the canvas, in a window for a picture.
            let at = egui::pos2(1240.0, 560.0);
            let menu = Menu::new(What::Join { pin, logic }, at, egui::Pos2::ZERO);
            self.canvas.menu = Some(menu);
        }
        if let Some(asked) = &options.slot {
            let story = library.entries[index].story();
            self.open_slot = Some(
                story
                    .and_then(|story| named_slot(story, asked))
                    .ok_or_else(|| {
                        format!("there is no slot \"{asked}\": a box and the name of its slot")
                    })?,
            );
        }
        if let Some(steps) = &options.play {
            self.tab = Tab::Try;
            self.play.prepare(library, index);
            self.play.play(steps, &Labels::of(library))?;
        }
        if options.fold {
            if let Some(history) = &mut library.entries[index].history {
                groups::fold_all(&mut history.story);
            }
        }
        if options.rewards {
            self.shown = Shown::Rewards;
        }
        if let Some(words) = &options.find {
            self.find.text.clone_from(words);
            self.find.all = true;
            self.tab = Tab::Find;
        }
        if let Some(item) = &options.used {
            self.find.used = Some(Sought::Thing(SlotType::Item, item.clone()));
            self.tab = Tab::Find;
        }
        if options.walk || options.follow.is_some() {
            self.walks.ask([options.story.clone().unwrap_or_default()]);
            while self.walks.go_on(library, true) {}
        }
        if let Some((finding, steps)) = options.follow {
            let key = self.open.clone();
            self.follow(&key, usize::from(finding).saturating_sub(1));
            if let Ok(library) = &self.library {
                self.play
                    .follow_to(usize::from(steps), &Labels::of(library));
            }
            return Ok(());
        }
        if let Some(search) = &options.add_menu {
            let at = egui::pos2(700.0, 130.0);
            let mut menu = Menu::new(What::Add { from: None }, at, egui::Pos2::ZERO);
            menu.search.clone_from(search);
            self.canvas.menu = Some(menu);
        }
        if options.tidy_up {
            let frame = library.entries[index].look.frame;
            self.tidy_first = Some(frame.unwrap_or(Frame::All));
        }
        Ok(())
    }

    /// An overview is shown, not the boxes of the open story.
    fn in_lines(&self) -> bool {
        self.shown != Shown::Boxes
    }

    fn index(&self) -> Option<usize> {
        self.library.as_ref().ok()?.position(&self.open)
    }

    /// False if there is no such story.
    pub fn open(&mut self, key: &str) -> bool {
        let there = self
            .library
            .as_ref()
            .is_ok_and(|l| l.position(key).is_some());
        if there && self.open != key {
            let unsaved = self.index().zip(self.library.as_ref().ok());
            let before = unsaved.map(|(index, library)| &library.entries[index]);
            if let Some(entry) = before.filter(|entry| entry.changed()) {
                self.note = format!(
                    "\"{}\" is not saved yet. Its changes are kept while the editor is open.",
                    entry.name()
                );
            }
            key.clone_into(&mut self.open);
            self.canvas.menu = None;
            if self.tab == Tab::Box {
                self.tab = Tab::Story;
            }
        }
        if !there {
            self.note = format!("There is no \"{key}\".");
        }
        there
    }

    fn unsaved(&self) -> Vec<String> {
        self.library
            .as_ref()
            .map_or_else(|_| Vec::new(), Library::unsaved)
    }

    /// The keys, and a piece that is dragged from the Project panel.
    pub fn begin(&mut self, ctx: &egui::Context) {
        if self.dialog.is_none() {
            self.keys(ctx);
        }
        if self.dragged.is_none() {
            let carried = egui::DragAndDrop::payload::<PieceDrag>(ctx);
            self.dragged = carried.and_then(|piece| self.piece_at(&piece.0));
        }
    }

    /// The tools, below the menus.
    pub fn toolbar(&mut self, root: &mut Ui) {
        egui::Panel::top("story bar").show(root, |ui| self.bar(ui));
    }

    /// The left side below the files: the pieces and the outline.
    pub fn lower(&mut self, ui: &mut Ui) {
        self.list(ui, false);
    }

    /// The panels at the sides are hidden.
    pub fn wide(&self) -> bool {
        self.wide
    }

    /// What is beside the boxes: the side at the right, the problems below.
    pub fn sides(&mut self, root: &mut Ui, inspector: bool) {
        if self.library.is_err() {
            return;
        }
        if inspector && !self.wide {
            egui::Panel::right("story side")
                .resizable(true)
                .default_size(440.0)
                .size_range(380.0..=720.0)
                .show(root, |ui| self.side(ui));
        }
        egui::Panel::bottom("story problems").show(root, |ui| self.problems(ui));
    }

    /// The middle of the window, and what is over it.
    pub fn center(&mut self, root: &mut Ui) {
        let ctx = root.ctx().clone();
        if let Err(problem) = &self.library {
            let problem = problem.clone();
            egui::CentralPanel::default().show(root, |ui| self.broken_data(ui, &problem));
            return;
        }
        egui::CentralPanel::default()
            .frame(egui::Frame::new().fill(Color32::from_rgb(24, 24, 27)))
            .show(root, |ui| self.middle(ui));
        if let Some(frame) = self.tidy_first.take() {
            self.arrange();
            self.frame(frame);
        }
        if let Some((id, at, all)) = self.open_slot.filter(|_| self.tidy_first.is_none()) {
            self.show_slot(id, at, all);
        }
        self.drop_piece(&ctx);
        self.menus(&ctx);
        self.dialogs(&ctx);
        let busy = ctx.input(|i| i.pointer.any_down()) || ctx.egui_wants_keyboard_input();
        if let Ok(library) = &mut self.library {
            for entry in &mut library.entries {
                if let Some(history) = &mut entry.history {
                    history.settle(busy);
                }
            }
            library.check();
        }
    }

    /// One frame of the workspace in a whole window, with its list of
    /// stories: as the tests look at it.
    #[cfg(test)]
    pub fn show(&mut self, ctx: &egui::Context) {
        let builder = UiBuilder::new()
            .layer_id(LayerId::background())
            .max_rect(ctx.content_rect());
        let mut root = Ui::new(ctx.clone(), Id::unique("stories"), builder);
        root.spacing_mut().item_spacing = vec2(8.0, 6.0);
        self.begin(ctx);
        self.toolbar(&mut root);
        egui::Panel::bottom("story note").show(&mut root, |ui| {
            ui.label(&self.note);
        });
        if self.library.is_ok() && !self.wide {
            egui::Panel::left("story list")
                .exact_size(380.0)
                .show(&mut root, |ui| self.list(ui, true));
        }
        self.sides(&mut root, true);
        self.center(&mut root);
    }

    /// What last happened, for the line at the bottom.
    pub fn note(&self) -> &str {
        &self.note
    }

    /// What the line at the bottom says at its right end.
    pub fn status(&self) -> Vec<String> {
        let at = self.canvas.pointer;
        at.map(|at| format!("x {:>5.0}  y {:>5.0}", at.x, at.y))
            .into_iter()
            .collect()
    }

    /// What the menus can do now.
    pub fn can(&self) -> Can {
        let entry = self.library.as_ref().ok().zip(self.index());
        let entry = entry.map(|(library, index)| &library.entries[index]);
        let history = entry.and_then(|entry| entry.history.as_ref());
        let (mut undo, mut redo) = history.map_or((false, false), |h| (h.can_undo(), h.can_redo()));
        if let (true, Ok(library)) = (self.in_lines(), &self.library) {
            (undo, redo) = (library.can_step(false), library.can_step(true));
        }
        let boxes = !self.in_lines();
        Can {
            save: entry.is_some_and(library::Entry::changed),
            save_all: !self.unsaved().is_empty(),
            undo,
            redo,
            element: boxes && entry.is_some_and(|entry| !entry.look.chosen.is_empty()),
            paste: boxes && !self.clip.is_empty(),
            file: entry.is_some(),
            new_panel: true,
        }
    }

    /// What a menu asks for.
    pub fn run(&mut self, command: &Command) {
        match command {
            Command::Save => {
                self.save(false);
            }
            Command::SaveAll => {
                self.save_all();
            }
            Command::Undo => self.step(false),
            Command::Redo => self.step(true),
            Command::Cut => self.apply(Ask::Cut, None, None),
            Command::Copy => self.apply(Ask::Copy, None, None),
            Command::Paste => self.apply(Ask::Paste, self.canvas.pointer, None),
            Command::Duplicate => self.apply(Ask::Duplicate, None, None),
            Command::Delete => self.apply(Ask::Delete, None, None),
            // The words of the chosen box.
            Command::Rename => {
                self.tab = Tab::Box;
                self.focus = true;
            }
            _ => {}
        }
    }

    /// What the View menu has for stories.
    pub fn view_menu(&mut self, ui: &mut Ui) {
        ui.separator();
        let snap = egui::Button::new("Snap to the grid").selected(self.canvas.snap);
        if ui.add(snap).clicked() {
            self.canvas.snap = !self.canvas.snap;
        }
        let map = egui::Button::new("Small map")
            .shortcut_text("M")
            .selected(self.canvas.map);
        if ui.add(map).clicked() {
            self.canvas.map = !self.canvas.map;
        }
        let wide = egui::Button::new("Hide the panels at the sides")
            .shortcut_text("W")
            .selected(self.wide);
        if ui.add(wide).clicked() {
            self.wide = !self.wide;
        }
        if ui
            .add(egui::Button::new("Show all of it").shortcut_text("F"))
            .clicked()
        {
            self.frame(Frame::All);
            ui.close();
        }
    }

    /// The key of the story or piece in this file.
    fn key_at(&self, path: &Path) -> Option<String> {
        let inside = path.strip_prefix(self.folder.join("stories")).ok()?;
        let is_json = inside.extension().is_some_and(|e| e == "json");
        let key = inside
            .with_extension("")
            .to_string_lossy()
            .replace('\\', "/");
        is_json.then_some(key)
    }

    /// The piece in this file.
    fn piece_at(&self, path: &Path) -> Option<AssetId> {
        let library = self.library.as_ref().ok()?;
        let index = library.position(&self.key_at(path)?)?;
        library.entries[index].piece_id()
    }

    fn open_piece(&mut self, id: AssetId) {
        let library = self.library.as_ref().ok();
        let key = library.and_then(|library| {
            let index = library.position_of_piece(id)?;
            Some(library.entries[index].key.clone())
        });
        if let Some(key) = key {
            self.open(&key);
        }
    }

    /// The file of the open story or piece.
    pub fn current_path(&self) -> Option<PathBuf> {
        let library = self.library.as_ref().ok()?;
        self.index()?;
        Some(library.path(&self.open))
    }

    /// The maps were saved: their spots, areas, objects and people may have other names.
    pub fn maps_changed(&mut self) {
        self.read_again(None);
    }

    /// Shows the story or piece of this file. False if there is none.
    pub fn open_path(&mut self, path: &Path) -> bool {
        let Some(key) = self.key_at(path) else {
            return false;
        };
        let mut opened = self.open(&key);
        if !opened && path.is_file() {
            // It was put there, renamed or moved since the files were read.
            self.read_again(None);
            opened = self.open(&key);
        }
        if opened {
            self.shown = Shown::Boxes;
        }
        opened
    }

    /// There is a story or piece for this file, saved or not.
    pub fn knows(&self, path: &Path) -> bool {
        let library = self.library.as_ref().ok();
        let key = self.key_at(path);
        library
            .zip(key)
            .is_some_and(|(library, key)| library.position(&key).is_some())
    }

    /// The files with changes that are not saved.
    pub fn changed_paths(&self) -> Vec<PathBuf> {
        let Ok(library) = &self.library else {
            return Vec::new();
        };
        let changed = library.entries.iter().filter(|entry| entry.changed());
        changed.map(|entry| library.path(&entry.key)).collect()
    }

    /// False if it was not saved.
    pub fn save_path(&mut self, path: &Path) -> bool {
        let Some(key) = self.key_at(path) else {
            return false;
        };
        let was = std::mem::replace(&mut self.open, key);
        let saved = self.index().is_some() && self.save(false);
        self.open = was;
        saved
    }

    /// Forgets the changes to the story of this file: it is as on the disk
    /// again, and one that was never saved is gone.
    pub fn discard(&mut self, path: &Path) {
        let key = self.key_at(path);
        let Ok(library) = &mut self.library else {
            return;
        };
        let Some(index) = key.and_then(|key| library.position(&key)) else {
            return;
        };
        if !library.entries[index].changed() {
            return;
        }
        self.read_again(Some(index));
    }

    /// What the Project panel shows beside the files of the stories.
    pub fn marks(&self, marks: &mut HashMap<PathBuf, Mark>) {
        let Ok(library) = &self.library else {
            return;
        };
        for entry in &library.entries {
            let sort = if entry.is_piece() { "Piece" } else { "Story" };
            let mut mark = Mark {
                changed: entry.changed(),
                about: format!("{sort}: {}", entry.name()),
                unsaved_new: !entry.has_file(),
                ..Mark::default()
            };
            for problem in entry.problems.iter().take(8) {
                if problem.severity == story::Severity::Error {
                    mark.errors.push(problem.reason.clone());
                } else {
                    mark.warnings.push(problem.reason.clone());
                }
            }
            marks.insert(library.path(&entry.key), mark);
        }
    }

    /// What the Project panel asks about the file of a story. False if it is
    /// none.
    pub fn ask_file(&mut self, path: &Path, what: FileAsk) -> bool {
        let key = self.key_at(path);
        let Ok(library) = &self.library else {
            return false;
        };
        let Some(index) = key.and_then(|key| library.position(&key)) else {
            return false;
        };
        match what {
            FileAsk::Rename => self.dialog = Some(Dialog::rename(&library.entries[index])),
            FileAsk::Duplicate => self.duplicate_story(index),
            FileAsk::Delete => self.dialog = Some(Dialog::delete(library, index)),
        }
        true
    }

    /// Asks for the name of a new story, or of a new piece.
    pub fn ask_new(&mut self, piece: bool) {
        self.dialog = Some(if piece {
            Dialog::NewPiece {
                name: String::new(),
                cut: false,
            }
        } else {
            Dialog::New {
                name: String::new(),
                quest: false,
            }
        });
    }

    /// Opens the menu of a slot that the command line named, once the view has
    /// come to rest.
    fn show_slot(&mut self, id: NodeId, at: SlotAt, all: bool) {
        let index = self.index();
        let Some((library, index)) = self.library.as_ref().ok().zip(index) else {
            return;
        };
        let entry = &library.entries[index];
        let (Some(view), Some(story), None) = (entry.look.view, entry.story(), entry.look.frame)
        else {
            return;
        };
        if self.canvas.boxes.get(id).is_none() {
            return;
        }
        let frames = match self.resting {
            Some((before, frames)) if before == view => frames + 1,
            _ => 0,
        };
        self.resting = Some((view, frames));
        if frames < 3 {
            return;
        }
        if all {
            let kind = graph::boxed(story, id, at);
            let size = |id| self.canvas.boxes.size(id);
            let place = kind.and_then(|kind| inspector::beside(story, id, at, &kind, size));
            let place = place.unwrap_or_default();
            let what = What::Same { id, at, place };
            let on = boxes::corner(place);
            self.canvas.menu = Some(Menu::new(what, view.to_window(on), on));
        } else {
            self.canvas.open_field(story, view, id, Field::Slot(at));
        }
        self.open_slot = None;
    }

    fn broken_data(&mut self, ui: &mut Ui, problem: &str) {
        ui.add_space(40.0);
        ui.heading("The game data cannot be read");
        ui.label(format!("Folder: {}", self.folder.display()));
        ui.colored_label(skin::PROBLEM, problem);
        ui.label("Stories can only be opened when the rest of the game data is in order.");
        if ui.button("Try again").clicked() {
            *self = Self::at(self.folder.clone());
        }
    }

    // --------------------------------------------------------- the frame ---

    fn bar(&mut self, ui: &mut Ui) {
        ui.add_space(3.0);
        ui.horizontal(|ui| {
            let index = self.index();
            let entry = self.library.as_ref().ok().zip(index);
            let entry = entry.map(|(library, index)| &library.entries[index]);
            let history = entry.and_then(|entry| entry.history.as_ref());
            let there = history.is_some() && !self.in_lines();
            let grouped = there && history.is_some_and(|h| !h.story.canvas.groups.is_empty());
            let hint = "Reads all stories and the game data again from the disk";
            if ui.button("Reload").on_hover_text(hint).clicked() {
                self.reload(false);
            }
            ui.separator();
            let add = ui.add_enabled(there, egui::Button::new("+ Add a box"));
            if add
                .on_hover_text("Also with a right click where it is to be, or N")
                .clicked()
            {
                self.add_menu(ui.cursor().left_bottom());
            }
            let hint =
                "Puts all boxes in order: the stages in one row, and below each what belongs to it";
            if ui
                .add_enabled(there, egui::Button::new("Tidy up"))
                .on_hover_text(hint)
                .clicked()
            {
                self.arrange();
            }
            ui.toggle_value(&mut self.canvas.snap, "Snap")
                .on_hover_text("Boxes are pulled onto the grid. Hold Alt to drag freely.");
            let fold = ui.add_enabled(grouped, egui::Button::new("Fold all"));
            let hint = "Folds all groups into one block each, or unfolds them";
            if fold.on_hover_text(hint).clicked() {
                self.apply(Ask::FoldAll, None, None);
            }
            ui.toggle_value(&mut self.canvas.map, "Map")
                .on_hover_text("The small map in the corner, when not all fits into the window");
            ui.toggle_value(&mut self.wide, "Wide")
                .on_hover_text("Hides the panels at the sides, for more room (W)");
            ui.separator();
            let scale = if self.in_lines() {
                self.lines.view.map_or(1.0, |view| view.scale)
            } else {
                entry_scale(self.library.as_ref().ok(), index)
            };
            if ui
                .button(format!("{:.0} %", scale * 100.0))
                .on_hover_text("Scroll to zoom. Click to show all of it (F).")
                .clicked()
            {
                self.frame(Frame::All);
            }
        });
        ui.add_space(3.0);
    }

    /// The stories, and where the open one begins.
    /// `whole`: with the stories themselves, where no Project panel lists
    /// their files.
    fn list(&mut self, ui: &mut Ui, whole: bool) {
        if whole {
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                ui.strong("Stories");
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if ui.small_button("New story").clicked() {
                        self.ask_new(false);
                    }
                });
            });
        }
        let Ok(library) = &self.library else {
            return;
        };
        let (mut open, mut dialog, mut copy) = (None, None, None);
        let (mut used, mut dragged) = (None, None);
        let mut row = |ui: &mut Ui, index: usize, entry: &library::Entry| {
            let response = story_row(ui, entry, entry.key == self.open);
            if response.clicked() {
                open = Some(entry.key.clone());
            }
            if entry.is_piece() && response.drag_started() {
                dragged = entry.piece_id();
            }
            response.context_menu(|ui| {
                if ui.button("Open").clicked() {
                    open = Some(entry.key.clone());
                }
                if ui.button("Rename").clicked() {
                    dialog = Some(Dialog::rename(entry));
                }
                if ui.button("Duplicate").clicked() {
                    copy = Some(index);
                }
                if ui.button("Where is this used?").clicked() {
                    used = if entry.is_piece() {
                        entry.piece_id().map(Sought::Piece)
                    } else {
                        Some(Sought::Thing(SlotType::Story, entry.key.clone()))
                    };
                }
                ui.separator();
                if ui.button("Delete").clicked() {
                    dialog = Some(Dialog::delete(library, index));
                }
            });
        };
        let entries = || library.entries.iter().enumerate();
        let mut new_piece = false;
        if whole {
            egui::ScrollArea::vertical()
                .id_salt("stories")
                .max_height(ui.available_height() * 0.32)
                .show(ui, |ui| {
                    let mut none = true;
                    for (index, entry) in entries().filter(|(_, entry)| !entry.is_piece()) {
                        row(ui, index, entry);
                        none = false;
                    }
                    if none {
                        ui.weak("There are no stories yet.");
                    }
                });
            ui.separator();
            ui.horizontal(|ui| {
                ui.strong("Pieces")
                    .on_hover_text("Boxes that several stories can use. Drag one into a story.");
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    new_piece = ui.small_button("New piece").clicked();
                });
            });
        } else {
            shell::header(ui, "Pieces", |ui| {
                let hint = "A new piece: boxes that several stories can use";
                new_piece = ui.small_button("+").on_hover_text(hint).clicked();
            });
            ui.add_space(4.0);
        }
        egui::ScrollArea::vertical()
            .id_salt("pieces")
            .max_height(ui.available_height() * 0.22)
            .show(ui, |ui| {
                let mut none = true;
                for (index, entry) in entries().filter(|(_, entry)| entry.is_piece()) {
                    row(ui, index, entry);
                    none = false;
                }
                if none {
                    ui.weak("None yet. Choose boxes in a story and make a piece of them.");
                }
            });
        ui.separator();
        if new_piece {
            dialog = Some(Dialog::NewPiece {
                name: String::new(),
                cut: false,
            });
        }
        if let Some(index) = self.index() {
            ui.horizontal(|ui| {
                let entry = &library.entries[index];
                if ui.button("Rename").clicked() {
                    dialog = Some(Dialog::rename(entry));
                }
                if ui.button("Duplicate").clicked() {
                    copy = Some(index);
                }
                if ui.button("Delete").clicked() {
                    dialog = Some(Dialog::delete(library, index));
                }
            });
        }
        ui.separator();
        let mut go = None;
        let entry = self.index().map(|index| &library.entries[index]);
        if let Some(entry) = entry.filter(|entry| !entry.is_piece()) {
            let title = RichText::new("Outline").strong();
            egui::CollapsingHeader::new(title)
                .default_open(true)
                .show_unindented(ui, |ui| {
                    go = outline_rows(ui, entry, &library.facts);
                });
        }
        if let Some(index) = copy {
            self.duplicate_story(index);
        }
        if let Some(key) = open {
            self.open(&key);
        }
        if dialog.is_some() {
            self.dialog = dialog;
        }
        if dragged.is_some() {
            self.dragged = dragged;
        }
        if let Some(sought) = used {
            self.show_used(sought);
        }
        if let Some(id) = go {
            self.go(id);
        }
    }

    /// Lists all places that use something.
    fn show_used(&mut self, sought: Sought) {
        self.find.used = Some(sought);
        self.tab = Tab::Find;
        self.wide = false;
    }

    /// Opens the search.
    fn search(&mut self, all: bool) {
        self.find.used = None;
        self.find.all = all;
        self.find.focus = true;
        self.tab = Tab::Find;
        self.wide = false;
    }

    /// Shows what a line of the results is about.
    fn show_row(&mut self, row: &find::Row) {
        let tab = self.tab;
        if !self.open(&row.key) {
            return;
        }
        self.shown = Shown::Boxes;
        self.tab = tab;
        match row.to {
            To::Node(id) => self.go(id),
            To::Extra(on) => {
                self.with_story(|history, look| {
                    look.choose_extra(on);
                    look.frame = canvas::place_of(&history.story, on).map(Frame::Show);
                });
            }
            To::Story => self.tab = Tab::Story,
        }
    }

    /// Puts a piece that is dragged from the list onto the canvas.
    fn drop_piece(&mut self, ctx: &egui::Context) {
        let Some(id) = self.dragged else {
            return;
        };
        let (at, down) = ctx.input(|i| (i.pointer.latest_pos(), i.pointer.any_down()));
        let name = self.library.as_ref().ok().and_then(|library| {
            let piece = library.facts.piece(id)?;
            Some(piece.name.clone())
        });
        let on = at.filter(|at| self.canvas.space.contains(*at) && !self.in_lines());
        if down {
            if let Some(at) = at {
                let layer = LayerId::new(egui::Order::Tooltip, Id::unique("dragged piece"));
                let painter = ctx.layer_painter(layer);
                let color = canvas::color(graph::Group::Pieces);
                let color = if on.is_some() {
                    color
                } else {
                    color.gamma_multiply(0.6)
                };
                paint::chip(&painter, at, &name.unwrap_or_default(), color, 1.4);
            }
            ctx.request_repaint();
            return;
        }
        self.dragged = None;
        let view = self.with_story(|_, look| look.view).flatten();
        if let Some((at, view)) = on.zip(view) {
            self.apply(Ask::AddPiece(id), Some(view.to_canvas(at)), None);
        }
    }

    fn side(&mut self, ui: &mut Ui) {
        ui.add_space(4.0);
        ui.horizontal(|ui| {
            ui.selectable_value(&mut self.tab, Tab::Box, "Box");
            if self.open_is_piece() {
                ui.selectable_value(&mut self.tab, Tab::Story, "Piece")
                    .on_hover_text("Its name, what it takes, and where it is used");
            } else {
                ui.selectable_value(&mut self.tab, Tab::Story, "Story")
                    .on_hover_text("Its name, the quest, and what it remembers");
            }
            let find = ui.selectable_label(self.tab == Tab::Find, "Find");
            let hint = "Words in the stories, and what is used where (Ctrl+F)";
            if find.on_hover_text(hint).clicked() {
                self.tab = Tab::Find;
                self.find.focus = true;
            }
            ui.selectable_value(&mut self.tab, Tab::Try, "Try it")
                .on_hover_text("Play the story here, without the game");
        });
        ui.separator();
        let index = self.index();
        let focus = std::mem::take(&mut self.focus);
        if self.tab == Tab::Find {
            let row = match &self.library {
                Ok(library) => self.find.show(ui, library, &self.open),
                Err(_) => None,
            };
            if let Some(row) = row {
                self.show_row(&row);
            }
            return;
        }
        let Self {
            library: Ok(library),
            play,
            ..
        } = self
        else {
            return;
        };
        let Some(index) = index else {
            ui.weak("No story is open.");
            return;
        };
        if self.tab == Tab::Try && library.entries[index].is_piece() {
            ui.weak("A piece is tried out in a story that uses it.");
            return;
        }
        if self.tab == Tab::Story && library.entries[index].is_piece() {
            self.piece_side(ui, index);
            return;
        }
        if self.tab == Tab::Try {
            play.prepare(library, index);
            if let Some(key) = playing::show(ui, play, library, index) {
                self.open(&key);
                self.shown = Shown::Boxes;
            }
            return;
        }
        let among = among(library, index);
        let Library { entries, facts, .. } = library;
        let entry = &mut entries[index];
        let Some(history) = &mut entry.history else {
            ui.colored_label(skin::PROBLEM, "The file of this story cannot be read.");
            return;
        };
        let (mut wished, mut asked): (Option<(NodeId, Wish)>, _) = (None, None);
        let mut extra = None;
        let write = std::mem::take(&mut self.canvas.write);
        egui::ScrollArea::vertical()
            .id_salt(("story fields", self.tab == Tab::Box))
            .auto_shrink(false)
            .show(ui, |ui| {
                if self.tab == Tab::Story {
                    asked = inspector::settings(ui, &mut history.story, &among);
                } else if let Some(on) = entry.look.on {
                    extra = extras::show(ui, &mut history.story, on, write);
                } else if let Some(id) = entry.look.only() {
                    let wish = inspector::node(ui, &mut history.story, id, facts, focus);
                    wished = wish.map(|wish| (id, wish));
                } else {
                    let many = entry.look.chosen.len();
                    pick::card(
                        ui,
                        if many > 1 {
                            "Several boxes are chosen"
                        } else {
                            "No box is chosen"
                        },
                        |ui| {
                            if many > 1 {
                                ui.weak(format!(
                                    "{many} boxes. They can be moved, copied and deleted together."
                                ));
                            } else {
                                ui.weak("Click a box to change it.");
                                ui.weak("Right click beside the boxes adds one there.");
                                ui.weak("Drag from a dot at the right side of a box to say what comes next.");
                                ui.weak("Drag from a diamond at a box to say when it is possible.");
                                ui.weak(
                                    "Drag from a square at the left of a box to let another \
                                     box give what is written there.",
                                );
                            }
                        },
                    );
                }
            });
        let key = entry.key.clone();
        match asked {
            None => {}
            Some(Asked::ChangeKey) => self.dialog = Some(Dialog::rename(entry)),
            Some(Asked::NewLine) => {
                self.dialog = Some(Dialog::Line {
                    of: None,
                    name: String::new(),
                    put: Some(key),
                });
            }
            Some(Asked::Line(line, place)) => {
                self.edit(|library| story::put_in_line(library.stories(), &key, &line, place));
            }
            Some(Asked::Require(other)) => {
                self.edit(|library| story::require(library.stories(), &key, &other));
            }
            Some(Asked::Used(sought)) => self.show_used(sought),
            Some(Asked::RemoveRequired(other)) => {
                self.edit(|library| story::remove_requirement(library.stories(), &key, &other));
            }
        }
        if let Some((id, wish)) = wished {
            self.grant(id, wish);
        }
        if let Some(asked) = extra {
            let ask = match asked {
                extras::Asked::Fold(id) => Ask::Fold(id),
                extras::Asked::Choose(id) => Ask::ChooseGroup(id),
                extras::Asked::Ungroup(id) => Ask::Ungroup(id),
                extras::Asked::DeleteNote(id) => Ask::DeleteNote(id),
            };
            self.apply(ask, None, None);
        }
    }

    fn open_is_piece(&self) -> bool {
        let entry = self.library.as_ref().ok().zip(self.index());
        entry.is_some_and(|(library, index)| library.entries[index].is_piece())
    }

    /// The side while a piece is open.
    fn piece_side(&mut self, ui: &mut Ui, index: usize) {
        let Ok(library) = &mut self.library else {
            return;
        };
        let entry = &library.entries[index];
        let own = entry.history.is_some().then(|| entry.piece_id()).flatten();
        let own = own.filter(|id| library.position_of_piece(*id) == Some(index));
        let Some(piece) = library.facts.piece(own).cloned() else {
            let text = "This piece cannot be used: see what is wrong with it.";
            ui.colored_label(skin::PROBLEM, text);
            return;
        };
        let users = pieces::users(library, &piece);
        let Library { entries, facts, .. } = library;
        let entry = &mut entries[index];
        let Some(history) = &mut entry.history else {
            return;
        };
        let before = history.story.clone();
        let words = Words {
            story: &before,
            facts,
        };
        let asked = egui::ScrollArea::vertical()
            .id_salt("piece fields")
            .auto_shrink(false)
            .show(ui, |ui| pieces::settings(ui, history, words, &users))
            .inner;
        match asked {
            None => {}
            Some(pieces::Asked::ChangeKey) => self.dialog = Some(Dialog::rename(entry)),
            Some(pieces::Asked::Go(id)) => self.go(id),
            Some(pieces::Asked::Show(usage)) => {
                let key = library.key_in(&usage.file);
                if self.open(&key) {
                    if let Some(id) = usage.node {
                        self.go(id);
                    }
                }
            }
            Some(pieces::Asked::Renew) => {
                let many = library.renew_boxes(&piece);
                self.note = format!(
                    "Brought the boxes in {} up to date. Save them, too.",
                    count(many, "file")
                );
            }
        }
    }

    /// Does what was clicked at the side and is about more than one box.
    fn grant(&mut self, id: NodeId, wish: Wish) {
        match wish {
            Wish::Used(sought) => return self.show_used(sought),
            Wish::OpenPiece(id) => return self.open_piece(id),
            _ => {}
        }
        let new = matches!(wish, Wish::Turn(..));
        let boxes = &self.canvas.boxes;
        let index = self
            .library
            .as_ref()
            .ok()
            .and_then(|l| l.position(&self.open));
        let Some((library, index)) = self.library.as_mut().ok().zip(index) else {
            return;
        };
        let Some(history) = &mut library.entries[index].history else {
            return;
        };
        let done = inspector::grant(&mut history.story, id, wish, |id| boxes.size(id));
        if let Some(words) = done.say {
            self.note = words;
        } else if new {
            self.note = "It is a box now, and feeds the slot. Ctrl+Z takes it back.".to_owned();
        }
        if let Some(id) = done.go {
            self.go(id);
        }
    }

    fn problems(&mut self, ui: &mut Ui) {
        let Some((library, index)) = self.library.as_ref().ok().zip(self.index()) else {
            return;
        };
        if self.walks.go_on(library, false) {
            ui.ctx().request_repaint();
        }
        let entry = &library.entries[index];
        let errors = entry.errors();
        let warnings = entry.problems.len() - errors;
        let mut walk = Vec::new();
        ui.add_space(3.0);
        ui.horizontal(|ui| {
            ui.strong("Problems");
            if entry.problems.is_empty() {
                ui.label(RichText::new("none").color(skin::GAIN));
            }
            if errors > 0 {
                ui.colored_label(skin::PROBLEM, count(errors, "error"));
            }
            if warnings > 0 {
                ui.colored_label(CHOSEN, count(warnings, "warning"));
            }
            if entry.history.is_none() {
                ui.label(
                    "The file cannot be read completely. It has to be repaired first, and \
                     is not written from here.",
                );
            } else if errors > 0 {
                ui.label("The game server refuses to start with a story that has errors.");
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let hint = "Plays every story in every possible way";
                if ui.button("Walk through all").on_hover_text(hint).clicked() {
                    walk.extend(library.stories().map(|story| story.key.clone()));
                }
                let button = egui::Button::new("Walk through");
                let hint = "Plays this story in every possible way, and says where it gets \
                            stuck and what nobody ever reaches";
                let button = ui.add_enabled(!entry.is_piece(), button);
                if button.on_hover_text(hint).clicked() {
                    walk.push(entry.key.clone());
                }
                if let Some((key, open)) = self.walks.busy() {
                    let name = library.position(key);
                    let name = name.map_or("", |index| library.entries[index].name());
                    let more = match open {
                        0 => String::new(),
                        many => format!(", {many} more"),
                    };
                    ui.label(format!("Walks through \"{name}\"{more}..."));
                    ui.spinner();
                }
            });
        });
        let mut go = None;
        let mut clicked = None;
        let played = !self.walks.results.is_empty();
        if !entry.problems.is_empty() || played {
            let high = if played { 240.0 } else { 120.0 };
            egui::ScrollArea::vertical()
                .id_salt("problems")
                .max_height(high)
                .min_scrolled_height(high)
                .auto_shrink([false, true])
                .show(ui, |ui| {
                    // What was just asked for comes first: of the open story,
                    // then of the others.
                    let others = library
                        .entries
                        .iter()
                        .filter(|other| other.key != entry.key);
                    for entry in std::iter::once(entry).chain(others) {
                        found_rows(ui, &self.walks, library, entry, &mut clicked);
                    }
                    for problem in &entry.problems {
                        let color = if problem.is_error() {
                            skin::PROBLEM
                        } else {
                            CHOSEN
                        };
                        let place = match problem.node {
                            Some(id) => format!("Box {id}"),
                            None if entry.is_piece() => "Piece".to_owned(),
                            None => "Story".to_owned(),
                        };
                        ui.horizontal(|ui| {
                            ui.colored_label(color, place);
                            let words = words::problem(problem);
                            let label = egui::Button::selectable(false, words).truncate();
                            if ui.add(label).clicked() {
                                go = problem.node.map(|id| (entry.key.clone(), id));
                            }
                        });
                    }
                });
        }
        ui.add_space(3.0);
        if !walk.is_empty() {
            self.walks.ask(walk);
        }
        if let Some((key, id)) = go {
            self.open(&key);
            self.go(id);
        }
        match clicked {
            Some(FoundAt::Way(key, place)) => self.follow(&key, place),
            Some(FoundAt::Box(key, id)) => {
                self.open(&key);
                self.go(id);
            }
            None => {}
        }
    }

    /// Walks the way to something that was found, in "Try it".
    fn follow(&mut self, key: &str, place: usize) {
        self.open(key);
        let Some((library, index)) = self.library.as_ref().ok().zip(self.index()) else {
            return;
        };
        let Some(result) = self.walks.results.get(key) else {
            return;
        };
        let Some(row) = result.rows.get(place) else {
            return;
        };
        let title = format!("{}: {}", row.place, row.text);
        let way = row.way.clone().unwrap_or_default();
        let start = result.start.clone();
        self.play.follow(title, start, way, library, index);
        if let Some(id) = row.node {
            self.go(id);
        }
        self.shown = Shown::Boxes;
        self.wide = false;
        self.tab = Tab::Try;
    }

    /// What is shown in the middle, and all storylines if they are.
    fn views(&mut self, ui: &mut Ui) {
        ui.add_space(4.0);
        ui.horizontal(|ui| {
            ui.add_space(8.0);
            let name = self.index().zip(self.library.as_ref().ok());
            let name = name.map_or("Story", |(index, library)| library.entries[index].name());
            let (kind, hint) = if self.open_is_piece() {
                ("Piece", "The boxes of the open piece")
            } else {
                ("Story", "The boxes of the open story")
            };
            let story = RichText::new(format!("{kind}: {name}")).size(15.0);
            if ui
                .selectable_label(self.shown == Shown::Boxes, story)
                .on_hover_text(hint)
                .clicked()
            {
                self.shown = Shown::Boxes;
            }
            let lines = RichText::new("Storylines").size(15.0);
            let hint = "All quests, and which come after which";
            if ui
                .selectable_label(self.shown == Shown::Storylines, lines)
                .on_hover_text(hint)
                .clicked()
            {
                self.show_lines();
            }
            let rewards = RichText::new("Rewards").size(15.0);
            let hint = "What all quests give, as a table";
            if ui
                .selectable_label(self.shown == Shown::Rewards, rewards)
                .on_hover_text(hint)
                .clicked()
            {
                self.show_lines();
                self.shown = Shown::Rewards;
            }
            if self.shown == Shown::Storylines {
                ui.separator();
                if ui.button("+ New storyline").clicked() {
                    self.dialog = Some(Dialog::Line {
                        of: None,
                        name: String::new(),
                        put: None,
                    });
                }
            }
        });
        ui.add_space(4.0);
    }

    fn show_lines(&mut self) {
        self.shown = Shown::Storylines;
        self.canvas.menu = None;
        if self.tab == Tab::Box {
            self.tab = Tab::Story;
        }
    }

    fn storylines(&mut self, ui: &mut Ui) {
        let Ok(library) = &self.library else {
            return;
        };
        let marks = library.entries.iter().map(|entry| {
            let story = entry.story().and_then(|story| story.quest.as_ref());
            let mark = storylines::Mark {
                problem: (!entry.problems.is_empty()).then_some(entry.errors() > 0),
                unsaved: entry.changed(),
                summary: story.map_or_else(String::new, |quest| quest.summary.clone()),
            };
            (entry.key.clone(), mark)
        });
        let ask = self
            .lines
            .show(ui, &library.overview(), &marks.collect(), &self.open);
        match ask {
            None => {}
            Some(storylines::Ask::Choose(key)) => {
                self.open(&key);
                if self.tab == Tab::Box {
                    self.tab = Tab::Story;
                }
            }
            Some(storylines::Ask::Open(key)) => {
                self.open(&key);
                self.shown = Shown::Boxes;
            }
            Some(storylines::Ask::Put { key, line, place }) => {
                self.edit(|library| story::put_in_line(library.stories(), &key, &line, place));
            }
            Some(storylines::Ask::Require(arrow)) => {
                let done =
                    self.edit(|library| story::require(library.stories(), &arrow.to, &arrow.from));
                if done {
                    self.lines.arrow = Some(arrow);
                }
            }
            Some(storylines::Ask::Rename(name)) => {
                self.dialog = Some(Dialog::Line {
                    of: Some(name.clone()),
                    name,
                    put: None,
                });
            }
            Some(storylines::Ask::Say(words)) => words.clone_into(&mut self.note),
        }
    }

    fn rewards(&mut self, ui: &mut Ui) {
        let Ok(library) = &mut self.library else {
            return;
        };
        let Some(asked) = self.rewards.show(ui, library) else {
            return;
        };
        let story = |key: &str| library.stories().find(|story| story.key == key);
        match asked {
            rewards::Asked::Open(key, node) => {
                self.open(&key);
                self.shown = Shown::Boxes;
                if let Some(node) = node {
                    self.go(node);
                }
            }
            rewards::Asked::Level(key, level) => {
                let quest = story(&key).and_then(|story| story::set_level(story, level));
                if let Some(quest) = quest {
                    library.edit(vec![story::Edit { key, quest }]);
                }
            }
            rewards::Asked::Reward(key, at, number) => {
                match story(&key).map(|story| story::set_reward(story, at, number)) {
                    Some(Ok(edit)) => {
                        library.change_all([(key, edit)].into_iter().collect());
                    }
                    Some(Err(why)) => self.note = words::capital(&why),
                    None => {}
                }
            }
            rewards::Asked::Out => {
                self.note = match rewards::write_out(library, &self.rewards.path) {
                    Ok(()) => format!("Wrote the table to {}.", self.rewards.path),
                    Err(why) => format!("The table was not written. {why}"),
                };
            }
            rewards::Asked::In => match rewards::read_in(library, &self.rewards.path) {
                Ok(0) => {
                    self.rewards.refused.clear();
                    self.note = "The table says the same as the stories.".to_owned();
                }
                Ok(many) => {
                    self.rewards.refused.clear();
                    let many = if many == 1 {
                        "1 story".to_owned()
                    } else {
                        format!("{many} stories")
                    };
                    self.note = format!(
                        "Took over the numbers of {many}. Ctrl+Z takes it back. They still have \
                         to be saved."
                    );
                }
                Err(why) => self.rewards.refused = why,
            },
            rewards::Asked::SaveAll => {
                self.save_all();
            }
        }
    }

    /// Changes what quests say about each other, as one step. What the rules
    /// refuse is said at the bottom.
    fn edit(
        &mut self,
        what: impl FnOnce(&Library) -> Result<Vec<story::Edit>, story::Refused>,
    ) -> bool {
        let Ok(library) = &mut self.library else {
            return false;
        };
        match what(library) {
            Ok(edits) => {
                let many = edits.len();
                if library.edit(edits) {
                    self.note = format!("Changed {}. Ctrl+Z takes it back.", count(many, "quest"));
                }
                true
            }
            Err(refused) => {
                self.note = refused.to_string();
                false
            }
        }
    }

    /// Makes a storyline, or gives one another name.
    fn name_line(&mut self, of: Option<String>, name: &str, put: Option<String>) {
        if let Some(of) = of {
            let new = self.lines.new_lines.iter().position(|line| *line == of);
            if let Some(line) = new.and_then(|at| self.lines.new_lines.get_mut(at)) {
                name.clone_into(line);
            } else {
                self.edit(|library| story::rename_line(library.stories(), &of, name));
            }
        } else if let Some(key) = put {
            self.edit(|library| story::put_in_line(library.stories(), &key, name, usize::MAX));
        } else {
            let known = self.library.as_ref().map(Library::overview);
            let known = known.is_ok_and(|all| all.lines.iter().any(|line| line.name == name));
            if known || self.lines.new_lines.iter().any(|line| line == name) {
                self.note = format!("There is a storyline \"{name}\" already.");
                return;
            }
            self.lines.new_lines.push(name.to_owned());
            self.lines.view = None;
            self.note = "Drag a quest into the new storyline: it is kept only with one.".to_owned();
        }
    }

    fn middle(&mut self, ui: &mut Ui) {
        self.views(ui);
        if self.shown == Shown::Rewards {
            self.rewards(ui);
            return;
        }
        if self.in_lines() {
            self.storylines(ui);
            return;
        }
        let index = self.index();
        let Self {
            library: Ok(library),
            canvas,
            play,
            ..
        } = self
        else {
            return;
        };
        let Some(index) = index else {
            ui.centered_and_justified(|ui| ui.weak("Make a new story, or open one."));
            return;
        };
        let generation = library.generation;
        let Library { entries, facts, .. } = library;
        let entry = &mut entries[index];
        let Some(history) = &mut entry.history else {
            ui.centered_and_justified(|ui| {
                ui.label(
                    "This file cannot be read completely, so it is not shown: saving it would \
                     lose what could not be read.\nThe problems are listed below. Repair the \
                     file and press \"Reload\".",
                )
            });
            return;
        };
        // As it was before this frame: the boxes are measured by it.
        let story = history.story.clone();
        let around = Around {
            words: Words {
                story: &story,
                facts,
            },
            generation,
            problems: &entry.problems,
            lit: (self.tab == Tab::Try).then_some(&play.lit),
        };
        let chosen = entry.look.chosen.clone();
        let on = entry.look.on;
        if let Some(note) = canvas.show(ui, history, &mut entry.look, &around) {
            self.note = note;
        }
        // While a story is tried out, that stays in view.
        let new = chosen != entry.look.chosen && !entry.look.chosen.is_empty();
        let new = new || on != entry.look.on && entry.look.on.is_some();
        if new && matches!(self.tab, Tab::Story) || canvas.write {
            self.tab = Tab::Box;
        }
        if let Some(id) = canvas.open_piece.take() {
            self.open_piece(id);
        }
    }

    fn menus(&mut self, ctx: &egui::Context) {
        let Some(mut menu) = self.canvas.menu.take() else {
            return;
        };
        let library = self.library.as_ref().ok().zip(self.index());
        let words = library.and_then(|(library, index)| {
            Some(Words {
                story: library.entries[index].story()?,
                facts: &library.facts,
            })
        });
        let (ask, stays) = menu.show(ctx, self.clip.len(), words);
        let (what, at) = (menu.what, menu.canvas);
        if stays {
            self.canvas.menu = Some(menu);
        }
        if let Some(ask) = ask {
            match (ask, what) {
                (Ask::Join(how), What::Join { pin, logic }) => self.join(pin, logic, how),
                (ask, What::Add { from }) => self.apply(ask, Some(at), from),
                (Ask::Choose(key), What::Pick { id, field }) => self.choose(id, field, &key),
                (Ask::Write(number), What::Write { id, field, .. }) => {
                    self.with_story(|history, _| {
                        if let Some(node) = graph::node_mut(&mut history.story, id) {
                            fields::set_number(&mut node.kind, field, number);
                        }
                    });
                }
                (Ask::TurnIntoBox, What::Slot { id, at: slot }) => self.turn(id, slot, at),
                (Ask::Same(all), What::Same { id, at, place }) => {
                    let made = self.with_story(|history, look| {
                        let new = graph::turn(&mut history.story, (id, at), all, place)?;
                        look.choose([new]);
                        Ok(())
                    });
                    self.refused(made);
                }
                (Ask::WriteIn, What::Slot { id, at }) => self.grant(id, Wish::WriteIn(at)),
                (Ask::WriteInAll, What::Boxes { only: Some(id) }) => {
                    let done = self.with_story(|h, _| graph::write_in(&mut h.story, id, None));
                    self.refused(done);
                }
                (ask, _) => self.apply(ask, Some(at), None),
            }
        }
    }

    /// Says why something was not possible.
    fn refused(&mut self, done: Option<Result<(), graph::Refused>>) {
        if let Some(Err(refused)) = done {
            self.note = refused.words();
        }
    }

    /// Puts what was chosen from the list of a field into it.
    fn choose(&mut self, id: NodeId, field: Field, key: &str) {
        let index = self.index();
        let Some((library, index)) = self.library.as_mut().ok().zip(index) else {
            return;
        };
        let Library { entries, facts, .. } = library;
        if let Some(history) = &mut entries[index].history {
            let before = history.story.clone();
            let words = Words {
                story: &before,
                facts,
            };
            if let Some(node) = graph::node_mut(&mut history.story, id) {
                fields::choose(words, &mut node.kind, field, key);
            }
        }
    }

    /// Makes a box of what is written in a slot. If the same is written in
    /// others, it is asked first which of them are meant.
    fn turn(&mut self, id: NodeId, slot: SlotAt, at: egui::Pos2) {
        let boxes = &self.canvas.boxes;
        let story = self.library.as_ref().ok().zip(self.index());
        let story = story.and_then(|(library, index)| {
            let entry = &library.entries[index];
            entry.story().zip(entry.look.view)
        });
        let Some((story, view)) = story else {
            return;
        };
        let Some(kind) = graph::boxed(story, id, slot) else {
            return;
        };
        let place = inspector::beside(story, id, slot, &kind, |id| boxes.size(id));
        let place = place.unwrap_or_default();
        if story.same_written(id, slot).len() > 1 {
            let what = What::Same {
                id,
                at: slot,
                place,
            };
            self.canvas.menu = Some(Menu::new(what, view.to_window(at), at));
            return;
        }
        let made = self.with_story(|history, look| {
            let new = graph::turn(&mut history.story, (id, slot), false, place)?;
            look.choose([new]);
            Ok(())
        });
        self.refused(made);
    }

    // ------------------------------------------------------- what is done ---

    fn keys(&mut self, ctx: &egui::Context) {
        let pressed = |modifiers, key| ctx.input_mut(|input| input.consume_key(modifiers, key));
        if pressed(Modifiers::COMMAND, Key::S) {
            self.save(false);
        }
        if pressed(Modifiers::COMMAND | Modifiers::SHIFT, Key::F) {
            self.search(true);
        } else if pressed(Modifiers::COMMAND, Key::F) {
            self.search(false);
        }
        if ctx.egui_wants_keyboard_input() || self.canvas.menu.is_some() {
            return;
        }
        if pressed(Modifiers::NONE, Key::W) {
            self.wide = !self.wide;
        }
        if self.in_lines() {
            self.line_keys(&pressed);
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
        if copy || cut {
            self.apply(if cut { Ask::Cut } else { Ask::Copy }, None, None);
            // The system tells the editor to paste only if there is a text.
            if !self.clip.is_empty() {
                ctx.copy_text(format!("{} from the story editor", self.boxes_copied()));
            }
        }
        if paste {
            self.apply(Ask::Paste, self.canvas.pointer, None);
        }
        if pressed(Modifiers::COMMAND | Modifiers::SHIFT, Key::Z)
            || pressed(Modifiers::COMMAND, Key::Y)
        {
            self.step(true);
        } else if pressed(Modifiers::COMMAND, Key::Z) {
            self.step(false);
        }
        if pressed(Modifiers::COMMAND, Key::G) {
            self.apply(Ask::Group, None, None);
        }
        if pressed(Modifiers::NONE, Key::M) {
            self.canvas.map = !self.canvas.map;
        }
        if pressed(Modifiers::COMMAND, Key::D) {
            self.apply(Ask::Duplicate, None, None);
        }
        if pressed(Modifiers::NONE, Key::Delete) || pressed(Modifiers::NONE, Key::Backspace) {
            self.apply(Ask::Delete, None, None);
        }
        if pressed(Modifiers::SHIFT, Key::F) {
            self.frame(Frame::Chosen);
        } else if pressed(Modifiers::NONE, Key::F) || pressed(Modifiers::COMMAND, Key::Num0) {
            self.frame(Frame::All);
        }
        if pressed(Modifiers::NONE, Key::N) {
            let pointer = ctx.input(|i| i.pointer.hover_pos());
            let on = pointer.filter(|at| self.canvas.space.contains(*at));
            self.add_menu(on.unwrap_or(self.canvas.space.center()));
        }
        let all = pressed(Modifiers::COMMAND, Key::A);
        let none = pressed(Modifiers::NONE, Key::Escape);
        let mut by = [0, 0];
        for (key, x, y) in [
            (Key::ArrowLeft, -1, 0),
            (Key::ArrowRight, 1, 0),
            (Key::ArrowUp, 0, -1),
            (Key::ArrowDown, 0, 1),
        ] {
            if pressed(Modifiers::NONE, key) {
                by = [x * graph::GRID, y * graph::GRID];
            }
        }
        self.with_story(|history, look| {
            if all {
                look.choose(history.story.nodes.iter().map(|node| node.id));
            } else if none {
                look.choose([]);
            }
            for node in &mut history.story.nodes {
                if by != [0, 0] && look.chosen.contains(&node.id) {
                    node.at = [
                        node.at[0].saturating_add(by[0]),
                        node.at[1].saturating_add(by[1]),
                    ];
                }
            }
        });
    }

    /// The keys while all storylines are shown.
    fn line_keys(&mut self, pressed: &impl Fn(Modifiers, Key) -> bool) {
        if pressed(Modifiers::COMMAND | Modifiers::SHIFT, Key::Z)
            || pressed(Modifiers::COMMAND, Key::Y)
        {
            self.step(true);
        } else if pressed(Modifiers::COMMAND, Key::Z) {
            self.step(false);
        }
        if pressed(Modifiers::NONE, Key::Delete) || pressed(Modifiers::NONE, Key::Backspace) {
            if let Some(arrow) = self.lines.arrow.take() {
                self.edit(|library| {
                    story::remove_requirement(library.stories(), &arrow.to, &arrow.from)
                });
            }
        }
        if pressed(Modifiers::NONE, Key::F) || pressed(Modifiers::COMMAND, Key::Num0) {
            self.frame(Frame::All);
        }
        if pressed(Modifiers::NONE, Key::Escape) {
            self.lines.arrow = None;
        }
    }

    fn boxes_copied(&self) -> String {
        count(self.clip.len(), "box")
    }

    fn with_story<T>(
        &mut self,
        with: impl FnOnce(&mut history::History, &mut canvas::Look) -> T,
    ) -> Option<T> {
        let index = self.index()?;
        let entry = &mut self.library.as_mut().ok()?.entries[index];
        let history = entry.history.as_mut()?;
        Some(with(history, &mut entry.look))
    }

    fn step(&mut self, redo: bool) {
        let in_lines = self.in_lines();
        let index = self.index().filter(|_| !in_lines);
        let Ok(library) = &mut self.library else {
            return;
        };
        if index.is_none() && !in_lines {
            return;
        }
        let shown = library.position(&self.open).filter(|_| !in_lines);
        let before = shown.and_then(|index| library.entries[index].story().cloned());
        if let Err(problem) = library.step(index, redo) {
            self.note = problem;
        }
        let boxes = &self.canvas.boxes;
        let entry = shown.map(|index| &mut library.entries[index]);
        if let Some(entry) = entry {
            if let Some(history) = &entry.history {
                entry.look.keep(&history.story);
                let size = |id| boxes.size(id);
                let changed = before.and_then(|before| changed(&before, &history.story, size));
                entry.look.frame = changed.map(Frame::Show);
            }
        }
    }

    fn frame(&mut self, frame: Frame) {
        if self.in_lines() {
            self.lines.view = None;
            return;
        }
        self.with_story(|_, look| look.frame = Some(frame));
    }

    /// Chooses a box and brings it into view.
    fn go(&mut self, id: NodeId) {
        self.shown = Shown::Boxes;
        self.with_story(|history, look| {
            look.uncover(&history.story, id);
            look.choose([id]);
            look.frame = Some(Frame::Reveal);
        });
        if self.tab == Tab::Story {
            self.tab = Tab::Box;
        }
    }

    fn add_menu(&mut self, at: egui::Pos2) {
        let view = self.with_story(|_, look| look.view).flatten();
        let Some(view) = view else {
            return;
        };
        // From the button in the bar: into the middle of what is shown.
        let on = if self.canvas.space.contains(at) {
            at
        } else {
            self.canvas.space.center()
        };
        let menu = Menu::new(What::Add { from: None }, at, view.to_canvas(on));
        self.canvas.menu = Some(menu);
    }

    fn arrange(&mut self) {
        let index = self.index();
        let Some((library, index)) = self.library.as_mut().ok().zip(index) else {
            return;
        };
        let Library { entries, facts, .. } = library;
        let entry = &mut entries[index];
        if let Some(history) = &mut entry.history {
            // Anew: where the boxes stand says which entry is the first.
            let plan = plan::Plan::of(&history.story, &facts.titles);
            let boxes = &self.canvas.boxes;
            layout::arrange(&mut history.story, &plan, |id| boxes.size(id));
            entry.look.frame = Some(Frame::All);
        }
        self.note = "Put all boxes in order. Ctrl+Z takes it back.".to_owned();
    }

    fn join(&mut self, pin: (NodeId, SlotAt), logic: NodeId, how: graph::Join) {
        let joined = self.with_story(|history, look| {
            let joined = graph::join(&mut history.story, pin, logic, how)?;
            look.choose(joined);
            if joined.is_none() {
                look.line = Some(Wire::Value(pin.0, pin.1));
            }
            Ok(())
        });
        self.refused(joined);
    }

    /// Adds a box that is not in the list of all kinds.
    fn add_box(&mut self, kind: story::file::Kind, at: Option<egui::Pos2>, from: Option<End>) {
        let on = at.unwrap_or_default();
        let added = self.with_story(|history, look| {
            let place = canvas::place(on, from, &kind);
            let id = graph::add(&mut history.story, kind, place, from)?;
            look.choose([id]);
            Some(id)
        });
        if added.flatten().is_some() {
            self.tab = Tab::Box;
        } else {
            self.note = "There are no more numbers for boxes.".to_owned();
        }
    }

    fn apply(&mut self, ask: Ask, at: Option<egui::Pos2>, from: Option<End>) {
        match ask {
            Ask::AddPiece(id) => {
                let piece = self.library.as_ref().ok();
                let piece = piece.and_then(|library| library.facts.piece(id));
                if let Some(kind) = piece.map(story::PieceFile::new_box) {
                    self.add_box(kind, at, from);
                }
            }
            Ask::AddInput(id) => {
                let takes = self.library.as_ref().ok().zip(self.index());
                let takes = takes.and_then(|(library, index)| {
                    let history = library.entries[index].history.as_ref()?;
                    Some(history.own.as_ref()?.input(id)?.takes)
                });
                if let Some(gives) = takes {
                    let kind = story::file::Kind::PieceInput { input: id, gives };
                    self.add_box(kind, at, from);
                }
            }
            Ask::AddNote => {
                let place =
                    canvas::place(at.unwrap_or_default(), None, &story::file::Kind::Shop {});
                self.with_story(|history, look| {
                    let id = extras::add_note(&mut history.story, place);
                    look.choose_extra(Extra::Note(id));
                });
                self.canvas.write = true;
                self.tab = Tab::Box;
            }
            Ask::Group => {
                let made = self.with_story(|history, look| {
                    let id = groups::make(&mut history.story, &look.chosen)?;
                    look.choose_extra(Extra::Group(id));
                    Some(id)
                });
                if made.flatten().is_some() {
                    self.canvas.write = true;
                    self.tab = Tab::Box;
                    self.note = "Made a group. Give it a name at the side.".to_owned();
                } else {
                    self.note = "Choose the boxes first that are to be a group.".to_owned();
                }
            }
            Ask::Fold(id) => {
                self.with_story(|history, look| canvas::fold(&mut history.story, look, id));
            }
            Ask::FoldAll => {
                self.with_story(|history, look| {
                    look.open.clear();
                    groups::fold_all(&mut history.story);
                });
            }
            Ask::Ungroup(id) => {
                self.with_story(|history, _| {
                    history.story.canvas.groups.retain(|group| group.id != id);
                });
            }
            Ask::ChooseGroup(id) => {
                self.with_story(|history, look| {
                    let members = extras::members(&history.story, id);
                    if let Some(first) = members.first() {
                        look.uncover(&history.story, *first);
                    }
                    look.choose(members);
                });
            }
            Ask::DeleteNote(id) => {
                self.with_story(|history, _| {
                    history.story.canvas.notes.retain(|note| note.id != id);
                });
            }
            Ask::CutOut => {
                self.dialog = Some(Dialog::NewPiece {
                    name: String::new(),
                    cut: true,
                });
            }
            Ask::OpenPiece(id) => self.open_piece(id),
            Ask::Used(sought) => self.show_used(sought),
            Ask::Add(name) => {
                let Ok(library) = &self.library else {
                    return;
                };
                let defaults = library.facts.defaults();
                let on = at.unwrap_or_default();
                let part = self.canvas.lane_at(on).and_then(plan::Part::during);
                let wanted = graph::OFFERS.iter().find(|offer| offer.name == name);
                let boxes = &self.canvas.boxes;
                let index = self
                    .library
                    .as_ref()
                    .ok()
                    .and_then(|l| l.position(&self.open));
                let entry = self.library.as_mut().ok().zip(index);
                let entry = entry.map(|(library, index)| &mut library.entries[index]);
                let added = entry.and_then(|entry| {
                    let (history, look) = (entry.history.as_mut()?, &mut entry.look);
                    let story = &mut history.story;
                    let ready = wanted.and_then(|offer| offer.ready(story, &defaults));
                    let id = if let Some(ready) = ready {
                        graph::add_ready(story, &ready, [0, 0], None).inspect(|id| {
                            // Beside each other, and where the last one is
                            // wanted.
                            if let Some(node) = graph::node_mut(story, *id) {
                                node.at = canvas::place(on, from, &node.kind);
                            }
                            layout::gather(story, *id, |id| boxes.size(id));
                            if let Some(End::Slot(to, slot)) = from {
                                // What does not fit stays alone, and is asked
                                // about.
                                let _ = graph::plug_new(story, (to, slot), *id);
                            }
                        })
                    } else {
                        let mut kind = graph::new_kind(name, story, &defaults)?;
                        // In the part of the quest in whose lane it is put.
                        if let (Some(during), Some(part)) = (graph::during_mut(&mut kind), part) {
                            *during = part;
                        }
                        let at = canvas::place(on, from, &kind);
                        graph::add(story, kind, at, from)
                    }?;
                    look.choose([id]);
                    Some(id)
                });
                if let Some(new) = added {
                    self.ask_join(new, from, on);
                    self.tab = Tab::Box;
                    self.focus = true;
                } else {
                    self.note = "The story has no more numbers for boxes.".to_owned();
                }
            }
            Ask::Copy | Ask::Cut => {
                let clip = self.with_story(|h, look| graph::copy(&h.story, &look.chosen));
                if let Some(clip) = clip.filter(|clip| !clip.is_empty()) {
                    self.clip = clip;
                    self.note = format!("Copied {}.", self.boxes_copied());
                    if ask == Ask::Cut {
                        self.delete_chosen(false);
                    }
                }
            }
            Ask::Paste => self.paste(at),
            Ask::Duplicate => {
                self.with_story(|history, look| {
                    let clip = graph::copy(&history.story, &look.chosen);
                    let new = graph::paste(&mut history.story, &clip, [40, 40]);
                    if !new.is_empty() {
                        look.choose(new);
                    }
                });
            }
            Ask::Delete => self.delete_chosen(false),
            Ask::Isolate => {
                self.with_story(|history, look| {
                    for id in &look.chosen {
                        graph::isolate(&mut history.story, *id);
                    }
                });
            }
            Ask::Disconnect(line) => {
                self.with_story(|h, _| graph::disconnect(&mut h.story, line));
            }
            Ask::Go(id) => self.go(id),
            // Done by `menus`, which knows of what.
            Ask::Join(_)
            | Ask::Choose(_)
            | Ask::Write(_)
            | Ask::TurnIntoBox
            | Ask::Same(_)
            | Ask::WriteIn
            | Ask::WriteInAll => {}
            Ask::FrameChosen => self.frame(Frame::Chosen),
        }
    }

    /// A new check was drawn from a condition pin that has something already.
    fn ask_join(&mut self, new: NodeId, from: Option<End>, at: egui::Pos2) {
        let Some(End::Slot(id, slot)) = from else {
            return;
        };
        let pin = (id, slot);
        let waits = self.with_story(|history, look| {
            let alone = history.story.fed_from(new).is_empty();
            let view = look.view?;
            (alone && graph::is_taken(&history.story, pin)).then(|| view.to_window(at))
        });
        if let Some(window) = waits.flatten() {
            self.canvas.menu = Some(Menu::new(What::Join { pin, logic: new }, window, at));
        }
    }

    fn paste(&mut self, at: Option<egui::Pos2>) {
        let clip = std::mem::take(&mut self.clip);
        let center = self.canvas.space.center();
        self.with_story(|history, look| {
            let middle = look.view.map(|view| view.to_canvas(center));
            let to = at.or(middle).unwrap_or_default();
            let by = clip
                .bounds(vec2(boxes::WIDTH, 100.0))
                .map_or([0, 0], |bounds| canvas::paste_by(bounds, to));
            let new = graph::paste(&mut history.story, &clip, by);
            if !new.is_empty() {
                look.choose(new);
            }
        });
        self.clip = clip;
    }

    /// Deletes the chosen boxes or line. Players may be in a stage, so that is
    /// asked about first, unless `sure`.
    fn delete_chosen(&mut self, sure: bool) {
        let Some((library, index)) = self.library.as_ref().ok().zip(self.index()) else {
            return;
        };
        let entry = &library.entries[index];
        let stages: Vec<NodeId> = entry
            .look
            .chosen
            .iter()
            .copied()
            .filter(|id| entry.is_saved_stage(*id))
            .collect();
        if !stages.is_empty() && !sure {
            self.dialog = Some(Dialog::DeleteStages(stages));
            return;
        }
        self.with_story(|history, look| {
            let canvas = &mut history.story.canvas;
            match look.on.take() {
                Some(Extra::Group(id)) => canvas.groups.retain(|group| group.id != id),
                Some(Extra::Note(id)) => canvas.notes.retain(|note| note.id != id),
                None => {}
            }
            if let Some(line) = look.line.take() {
                graph::disconnect(&mut history.story, line);
            } else {
                graph::delete(&mut history.story, &look.chosen);
                look.choose([]);
            }
        });
    }

    /// Writes the open story to its file. `anyway`: also over changes that
    /// somebody else made there.
    fn save(&mut self, anyway: bool) -> bool {
        let Some(index) = self.index() else {
            return false;
        };
        let Ok(library) = &mut self.library else {
            return false;
        };
        library.check();
        // The game cannot load a story whose piece has no file.
        for piece in library.new_pieces_of(index) {
            if let Err(NotSaved::Failed(reason)) = library.save(piece, false) {
                self.note = format!("Not saved. {reason}");
                return false;
            }
        }
        let saved = library.save(index, anyway);
        self.note = match saved {
            Ok(path) => {
                let errors = library.entries[index].errors();
                if errors > 0 {
                    format!(
                        "Saved {}, but it has {}: the game server refuses to start until they \
                         are corrected.",
                        path.display(),
                        count(errors, "error")
                    )
                } else {
                    let mut words = format!("Saved {}.", path.display());
                    let piece = &library.entries[index];
                    let piece = library.facts.piece(piece.piece_id());
                    let old = piece.map_or(0, |piece| pieces::users(library, piece).old);
                    if old > 0 {
                        words += &format!(
                            " {} in the stories still {} the inputs or ways out from before: see \
                             \"Piece\" at the side.",
                            capital_count(old),
                            if old == 1 { "has" } else { "have" },
                        );
                    }
                    words
                }
            }
            Err(NotSaved::ChangedOnDisk) => {
                self.dialog = Some(Dialog::ChangedOnDisk);
                return false;
            }
            Err(NotSaved::Failed(reason)) => {
                self.note = format!("Not saved. {reason}");
                return false;
            }
        };
        true
    }

    fn save_all(&mut self) -> bool {
        let Ok(library) = &self.library else {
            return false;
        };
        let changed = library.entries.iter().filter(|entry| entry.changed());
        let keys: Vec<String> = changed.map(|entry| entry.key.clone()).collect();
        let was_open = self.open.clone();
        for key in keys {
            self.open = key;
            if !self.save(false) {
                return false;
            }
        }
        self.open = was_open;
        true
    }

    fn reload(&mut self, sure: bool) {
        let index = self.index();
        let Ok(library) = &mut self.library else {
            *self = Self::at(self.folder.clone());
            return;
        };
        let changed = index.is_some_and(|index| library.entries[index].changed());
        if changed && !sure {
            self.dialog = Some(Dialog::Reload);
            return;
        }
        if self.read_again(index) {
            self.note = "Read everything again.".to_owned();
        }
    }

    /// Reads the files again: what is not saved stays, but for `drop`. What was open stays
    /// open, also a piece whose file is somewhere else now. False: they cannot be read, and
    /// everything stays as it was.
    fn read_again(&mut self, drop: Option<usize>) -> bool {
        let index = self.index();
        let Ok(library) = &mut self.library else {
            return false;
        };
        let piece = index.and_then(|index| library.entries[index].piece_id());
        let read = library.reload(drop);
        if let Err(problem) = &read {
            self.note = format!("Cannot read the game data: {problem}");
        }
        if library.position(&self.open).is_none() {
            let same = piece.and_then(|id| library.position_of_piece(id));
            let entry = library.entries.get(same.unwrap_or(0));
            self.open = entry.map_or_else(String::new, |entry| entry.key.clone());
        }
        read.is_ok()
    }

    fn duplicate_story(&mut self, index: usize) {
        let Ok(library) = &mut self.library else {
            return;
        };
        match library.duplicate(index) {
            Ok(new) => {
                let key = library.entries[new].key.clone();
                self.open(&key);
                self.tab = Tab::Story;
                self.note = "Made a copy. Give it a name, and save it.".to_owned();
            }
            Err(problem) => self.note = problem,
        }
    }
}

/// Around all boxes that are not the same in both, where they are now, or were
/// if they are gone.
fn changed(
    before: &story::file::StoryFile,
    now: &story::file::StoryFile,
    size: impl Fn(NodeId) -> egui::Vec2,
) -> Option<egui::Rect> {
    let rect = |node: &story::file::Node| {
        let size = boxes::small_size(&node.kind).unwrap_or_else(|| size(node.id));
        egui::Rect::from_min_size(boxes::corner(node.at), size)
    };
    let others = |from: &story::file::StoryFile| {
        let nodes = from.nodes.iter().map(|node| (node.id, node.clone()));
        nodes.collect::<std::collections::HashMap<_, _>>()
    };
    let (old, new) = (others(before), others(now));
    let here = now
        .nodes
        .iter()
        .filter(|node| old.get(&node.id) != Some(*node));
    let gone = before
        .nodes
        .iter()
        .filter(|node| !new.contains_key(&node.id));
    here.chain(gone).map(rect).reduce(egui::Rect::union)
}

/// The story told as text. Returns the box of a line that was clicked.
fn outline_rows(ui: &mut Ui, entry: &library::Entry, facts: &facts::Facts) -> Option<NodeId> {
    let story = entry.story()?;
    let mut go = None;
    let lines = outline(story, &facts.titles).lines();
    if lines.is_empty() {
        ui.weak("Nothing happens in this story yet.");
    }
    egui::ScrollArea::vertical()
        .id_salt("outline")
        .auto_shrink(false)
        .show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 1.0;
            for line in lines {
                // The marks of the checks, where the box is told about.
                let problems = entry.problems.iter().filter(|p| p.node.is_some());
                let mut problems = problems.filter(|p| p.node == line.node);
                let problem = problems.next();
                let size = if line.indent == 0 { 14.0 } else { 12.5 };
                let mut text = RichText::new(&line.text).size(size);
                if line.indent == 0 {
                    ui.add_space(6.0);
                    text = text.strong().color(CHOSEN);
                }
                if line.problem || problem.is_some_and(story::Problem::is_error) {
                    text = text.color(skin::PROBLEM);
                }
                let chosen = line.node.is_some_and(|id| entry.look.chosen.contains(&id));
                ui.horizontal(|ui| {
                    ui.add_space(f32::from(line.indent) * 13.0);
                    let Some(id) = line.node else {
                        // As far in as the text of the buttons.
                        ui.add_space(ui.spacing().button_padding.x);
                        ui.add(egui::Label::new(text).wrap());
                        return;
                    };
                    if line.problem || problem.is_some() {
                        ui.label(RichText::new("!").strong().color(skin::PROBLEM));
                    }
                    let row = egui::Button::selectable(chosen, text).wrap();
                    let row = ui.add(row).on_hover_ui(|ui| {
                        ui.label(format!("Shows box {id}"));
                        if let Some(problem) = problem {
                            ui.colored_label(skin::PROBLEM, words::problem(problem));
                        }
                    });
                    ui.data_mut(|d| d.insert_temp(outline_id(id), row.rect));
                    if row.clicked() {
                        go = Some(id);
                    }
                });
            }
        });
    go
}

/// For tests: where the last line about a box is.
fn outline_id(id: NodeId) -> Id {
    Id::unique(("outline", id.0))
}

/// For tests: where the row of a story or piece is.
fn entry_id(key: &str) -> Id {
    Id::unique(("story entry", key.to_owned()))
}

/// How the quest of a story stands among all others.
fn among(library: &Library, index: usize) -> Among {
    let key = &library.entries[index].key;
    let all = library.overview();
    let mut among = Among {
        lines: all.lines.iter().map(|line| line.name.clone()).collect(),
        ..Among::default()
    };
    for line in &all.lines {
        if let Some(place) = line.quests.iter().position(|quest| quest.key == *key) {
            among.place = (place, line.quests.len());
        }
    }
    let others = library.stories();
    let others = others.filter(|story| story.quest.is_some() && story.key != *key);
    among.quests = others.map(|s| (s.key.clone(), s.name.clone())).collect();
    among
}

fn entry_scale(library: Option<&Library>, index: Option<usize>) -> f32 {
    let entry = library.zip(index).map(|(l, index)| &l.entries[index]);
    let view = entry.and_then(|entry| entry.look.view);
    view.map_or(1.0, |view| view.scale)
}

/// What was clicked at something that was found.
enum FoundAt {
    /// Its box, in the story with this key.
    Box(String, NodeId),
    /// The way that leads to it, by its place in the list.
    Way(String, usize),
}

/// What was found when a story was walked through.
fn found_rows(
    ui: &mut Ui,
    walks: &walking::Walks,
    library: &Library,
    entry: &library::Entry,
    clicked: &mut Option<FoundAt>,
) {
    let Some((result, same)) = walks.of(library, entry) else {
        return;
    };
    ui.horizontal(|ui| {
        ui.strong(entry.name());
        if !result.played {
            ui.colored_label(
                skin::PROBLEM,
                "It has errors, so it cannot be walked through.",
            );
            return;
        }
        if result.rows.is_empty() && !result.stopped {
            ui.colored_label(skin::GAIN, "Walked through: it never gets stuck.");
        } else if result.rows.is_empty() {
            ui.label("Walked through: nothing was found.");
        } else {
            ui.colored_label(CHOSEN, count(result.rows.len(), "finding"));
        }
        if result.stopped {
            ui.colored_label(
                CHOSEN,
                format!(
                    "It gave up after {} different states, so there can be more.",
                    result.states
                ),
            );
        }
        if !same {
            ui.weak("The stories have been changed since.");
        }
    });
    for (place, row) in result.rows.iter().enumerate() {
        ui.horizontal(|ui| {
            ui.add_space(12.0);
            if row.way.is_some() {
                let hint = "Walks the way that leads there step by step, in \"Try it\"";
                if ui
                    .small_button("Show the way")
                    .on_hover_text(hint)
                    .clicked()
                {
                    *clicked = Some(FoundAt::Way(entry.key.clone(), place));
                }
            }
            ui.colored_label(CHOSEN, &row.place);
            let label = egui::Button::selectable(false, row.text.as_str()).truncate();
            if ui.add(label).clicked() {
                *clicked = row.node.map(|id| FoundAt::Box(entry.key.clone(), id));
            }
        });
    }
}

fn story_row(ui: &mut Ui, entry: &library::Entry, open: bool) -> egui::Response {
    let quest = entry.story().is_some_and(|story| story.quest.is_some());
    let (errors, all) = (entry.errors(), entry.problems.len());
    let row = ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 6.0;
        let name = words::short(entry.name(), 26);
        let label = egui::Button::selectable(open, name);
        // A piece can be dragged into a story.
        let label = if entry.is_piece() {
            label.sense(egui::Sense::click_and_drag())
        } else {
            label
        };
        let label = ui.add(label);
        if quest {
            ui.label(RichText::new("quest").small().color(skin::NPC_NAME));
        }
        if let Some(own) = entry.history.as_ref().and_then(history::History::piece) {
            ui.label(pieces::about(&own).color(ui.visuals().weak_text_color()));
        }
        if errors > 0 {
            let mark = RichText::new(count(errors, "error")).small();
            ui.label(mark.color(skin::PROBLEM));
        } else if all > 0 {
            let mark = RichText::new(count(all, "warning")).small();
            ui.label(mark.color(CHOSEN));
        }
        if entry.changed() {
            ui.label(RichText::new("not saved").color(CHOSEN).small());
        }
        label
    });
    let hint = match (entry.id(), entry.piece_id()) {
        (Some(id), _) => format!("{}.json, number {id}", entry.key),
        (None, Some(id)) => format!("{}.json, id {id}", entry.key),
        (None, None) => format!("{}.json", entry.key),
    };
    let place = row.inner.rect;
    ui.data_mut(|d| d.insert_temp(entry_id(&entry.key), place));
    let label = row.inner.on_hover_text(hint);
    // Close below the name.
    let font = egui::FontId::proportional(10.5);
    let size = vec2(ui.available_width(), 12.0);
    let (rect, _) = ui.allocate_exact_size(size, egui::Sense::hover());
    let at = rect.left_top() + vec2(8.0, -5.0);
    let color = ui.visuals().weak_text_color();
    ui.painter()
        .text(at, egui::Align2::LEFT_TOP, entry.bare_key(), font, color);
    label
}

fn capital_count(boxes: usize) -> String {
    match boxes {
        1 => "One box".to_owned(),
        many => format!("{many} boxes"),
    }
}

/// "1 error", "2 errors".
fn count(many: usize, what: &str) -> String {
    match (many, what) {
        (1, _) => format!("1 {what}"),
        (_, "box") => format!("{many} boxes"),
        _ => format!("{many} {what}s"),
    }
}

#[cfg(test)]
pub(crate) mod testing;
#[cfg(test)]
mod tests;
