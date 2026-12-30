//! The workspace for maps: a map as the game draws it, with everything on it to be chosen,
//! moved and changed. `docs/maps.md` describes the files.
//!
//! [`store`] has all maps with their checks and saving, [`doc`] one of them with its steps
//! back, [`stage`] its picture. What a person does goes through [`acts`], [`shapes`] and
//! [`gizmo`], which are plain functions; the rest are panels.

mod acts;
mod bench;
mod brush;
mod camera;
mod days;
mod doc;
mod fresh;
mod gizmo;
mod inspector;
mod lines;
mod names;
mod overlay;
mod script;
mod shapes;
mod shelf;
mod stage;
mod store;
#[cfg(test)]
mod tests;
mod thumbs;
mod tree;
mod view;
mod walk;

use std::borrow::Cow;
use std::collections::HashMap;
use std::path::{Path, PathBuf};

use assets::laps::timed;
use assets::{Files, Loading, Progress};
use engine::egui::{self, vec2, Align, Color32, Id, Key, Layout, Modifiers, RichText, Ui};
use engine::{Context, Vec3};
use gamedata::map::edit::{self, tidy, Entry, MapEdit};
use gamedata::map::groups;
use gamedata::map::problem::At;
use ids::AssetId;
use scenery::clock::TimeOfDay;
use scenery::grass::GrassOptions;
use scenery::scene::{Eyes, Workshop};

use crate::effects::Room;
use crate::project::Mark;
use crate::shell::{Can, Command, Keys, BAD, DOUBT};

use acts::{Clip, New, Refusal};
use brush::{Brushes, Mode};
use camera::{Lens, View};
use doc::{Doc, Item};
use gizmo::{Snap, Tool};
use names::Lists;
use overlay::Overlays;
pub use script::MapOptions;
use script::Script;
use stage::{Coming, Stage};
use store::{Found, Store};
use thumbs::Thumbs;

pub const KEYS: Keys = &[
    ("Click", "Choose what is under the mouse, with its group"),
    (
        "Shift + click, Ctrl + click",
        "Choose one more, or one less",
    ),
    ("Drag on empty ground", "Choose all in a frame"),
    ("Double click", "Go inside a group, to choose one of it"),
    ("Esc", "Leave the group; choose nothing"),
    ("Right drag", "Look around"),
    ("Right button + W A S D Q E", "Fly; with Shift faster"),
    ("Alt + drag", "Turn around what is looked at"),
    ("Middle drag", "Move the view"),
    ("Scroll", "Zoom to the mouse"),
    ("F", "Show what is chosen, or the whole map"),
    ("T", "Look from above, and back"),
    ("W, E, R", "Handles to move, to turn, to make larger"),
    ("B", "Brush for what lies on the ground"),
    ("H", "Brush for how high the ground is"),
    ("[ and ]", "A smaller or a larger brush"),
    (
        "Shift with a brush",
        "Lower instead of raise; take the height to flatten to",
    ),
    ("Hold Ctrl", "Without the grid and the steps of angles"),
    ("Arrows, Page up and down", "Move by one step of the grid"),
    ("Ctrl+G, Ctrl+Shift+G", "Make a group, take it apart"),
    (
        "Ctrl+C, X, V, D",
        "Copy, cut, paste at the mouse, duplicate",
    ),
    ("Ctrl+A", "Choose all instances"),
    ("Del", "Delete; a corner of an area if one is chosen"),
    ("F2", "Rename"),
    ("P", "Walk on the map, and stop"),
    ("Walking: W A S D, arrows", "Go"),
    ("Walking: right drag, scroll", "Turn the camera, zoom"),
    ("Walking: Esc", "Back to the view before"),
];

/// A component that is dragged from the list into the scene.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct InstanceDrag(pub AssetId);

/// What is in the lower part of the window.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Lower {
    Components,
    Days,
    Problems,
}

/// A question or an answer over everything.
enum Dialog {
    New(fresh::Dialog),
    /// Something cannot be deleted or renamed.
    Refused(Refusal),
    /// Nothing was saved, for these reasons.
    NotSaved(Vec<Found>),
    /// These maps were changed by somebody else, and here.
    Changed(Vec<String>),
}

/// How long pictures take, for the line at the bottom.
#[derive(Default)]
struct Pace {
    milliseconds: Vec<f32>,
}

impl Pace {
    fn add(&mut self, seconds: f32) {
        // Something was read or made: that is no pace.
        if seconds > 0.25 {
            self.milliseconds.clear();
            return;
        }
        self.milliseconds.push(seconds * 1000.0);
        if self.milliseconds.len() > 60 {
            self.milliseconds.remove(0);
        }
    }

    fn mean(&self) -> f32 {
        self.milliseconds.iter().sum::<f32>() / self.milliseconds.len().max(1) as f32
    }
}

pub struct Maps {
    /// Something was saved, which nobody has asked for yet.
    saved: bool,
    store: Store,
    assets: Option<PathBuf>,
    lists: Lists,
    /// The key of the map that is shown.
    open: String,
    stages: HashMap<String, Stage>,
    /// That of the map that is shown, by its key, while it is not there yet.
    coming: Option<(String, Coming)>,
    workshop: Option<Workshop>,
    /// The renderer was told that there will be a landscape.
    is_expected: bool,
    thumbs: Option<Thumbs>,

    tool: Tool,
    brushes: Brushes,
    snap: Snap,
    show: Overlays,
    hour: f32,
    grass: bool,
    room: Room,
    lens: Lens,
    drag: Option<view::Drag>,
    /// What the mouse is over, for the next frame.
    hover: view::Hover,
    /// Where the mouse is on the ground.
    pointer: Option<Vec3>,
    /// Hangs at the mouse until it is put down.
    ghost: Option<gamedata::map::file::Thing>,
    gestures: u64,
    clip: Option<Clip>,

    tree: tree::Tree,
    shelf: shelf::Shelf,
    lower: Lower,
    days: days::Days,
    inspector: inspector::State,
    dialog: Option<Dialog>,
    /// Said about the open map at the bottom.
    pub note: String,
    pace: Pace,
    script: Option<Script>,
    /// What is chosen is to be looked at once the stage is there.
    is_awaited: bool,
    /// Another map to be shown, with the place to look at.
    go_to: Option<(String, [f32; 2])>,
    /// A map that was made or gone to, for the tabs.
    opened: Option<PathBuf>,
    /// Pictures that a script wants of the window as it is.
    pictures: Vec<PathBuf>,
    /// Where components are worked on, once one was opened. It is shown instead of the maps
    /// while [`Self::is_at_bench`].
    bench: Option<Box<Maps>>,
    is_at_bench: bool,
    /// A component that is to be opened.
    edit: Option<ids::AssetId>,
    /// At the bench: something on a map that is to be shown.
    leaves: Option<(String, Option<Item>)>,
    /// Somebody walks on the map: nothing of it is changed meanwhile.
    walk: Option<Box<walk::Walk>>,
    /// Who walks, once it was read. The second: it cannot be.
    player: Option<character::body::PlayerModel>,
    no_player: bool,
    player_comes: Option<Loading<character::body::Made>>,
}

/// All maps as they were read from their files, which any thread can do.
pub struct Read {
    store: Store,
    lists: Lists,
}

impl Read {
    /// `data`: the folder of the game data.
    pub fn new(data: &Path, assets: Option<&Path>) -> Result<Self, String> {
        let store = Store::load(data)?;
        let lists = Lists::of(&store, assets);
        Ok(Self { store, lists })
    }
}

impl Maps {
    /// `data`: the folder of the game data.
    pub fn new(data: &Path, assets: Option<PathBuf>) -> Result<Self, String> {
        Ok(Self::of(Read::new(data, assets.as_deref())?, assets))
    }

    pub fn of(Read { store, lists }: Read, assets: Option<PathBuf>) -> Self {
        let room = Room::whole(1920.0, 1080.0);
        let thumbs = assets.clone().map(|assets| {
            let file = crate::session::file(&assets);
            let cache = file.and_then(|file| Some(file.parent()?.join("components")));
            Thumbs::new(assets, cache)
        });
        Self {
            saved: false,
            open: String::new(),
            lists,
            store,
            stages: HashMap::new(),
            coming: None,
            workshop: None,
            is_expected: false,
            thumbs,
            assets,
            tool: Tool::Move,
            brushes: Brushes::default(),
            snap: Snap::default(),
            show: Overlays::default(),
            hour: 11.0,
            grass: true,
            lens: Lens::new(engine::Camera::default(), &room),
            room,
            drag: None,
            hover: view::Hover::default(),
            pointer: None,
            ghost: None,
            gestures: 0,
            clip: None,
            tree: tree::Tree::default(),
            shelf: shelf::Shelf::default(),
            lower: Lower::Components,
            days: days::Days::default(),
            inspector: inspector::State::default(),
            dialog: None,
            note: String::new(),
            pace: Pace::default(),
            script: None,
            is_awaited: false,
            go_to: None,
            opened: None,
            pictures: Vec::new(),
            bench: None,
            is_at_bench: false,
            edit: None,
            leaves: None,
            walk: None,
            player: None,
            no_player: false,
            player_comes: None,
        }
    }

    /// What the command line asks for.
    pub fn start(&mut self, options: &MapOptions) -> Result<(), String> {
        if let Some(key) = &options.map {
            let path = self.store.maps().join(format!("{key}.map"));
            if !self.open_path(&path) {
                return Err(format!("there is no map \"{key}\""));
            }
        }
        if let Some(text) = &options.map_script {
            self.script = Some(Script::parse(text)?);
        }
        Ok(())
    }

    /// Pictures wait until the scene is there and the script has ended.
    pub fn is_ready(&self) -> bool {
        let shows = self.at_work().is_none() && self.doc().is_some();
        self.script.as_ref().is_none_or(Script::is_done)
            && !(shows && self.is_busy())
            && self.bench.as_ref().is_none_or(|bench| bench.is_ready())
    }

    /// The bench while it is shown.
    fn at_work(&self) -> Option<&Self> {
        self.bench.as_deref().filter(|_| self.is_at_bench)
    }

    fn at_work_mut(&mut self) -> Option<&mut Self> {
        self.bench.as_deref_mut().filter(|_| self.is_at_bench)
    }

    fn index(&self) -> Option<usize> {
        self.store.by_key(&self.open)
    }

    fn doc(&self) -> Option<&Doc> {
        self.store.docs.get(self.index()?)
    }

    fn doc_mut(&mut self) -> Option<&mut Doc> {
        let index = self.index()?;
        self.store.docs.get_mut(index)
    }

    fn stage(&self) -> Option<&Stage> {
        self.stages.get(&self.open)
    }

    /// Nothing is being dragged or held over the map.
    fn is_resting(&self) -> bool {
        !self.doc().is_some_and(Doc::in_gesture) && self.ghost.is_none()
    }

    /// Whether something of the map that is shown is still being worked out.
    fn is_busy(&self) -> bool {
        let drawn = self.assets.is_some();
        let waits = match self.stage() {
            Some(stage) => stage.is_busy(drawn, self.is_resting()),
            None => drawn && self.coming.is_some(),
        };
        let walker = self.walk.is_some() && self.player.is_none() && !self.no_player;
        waits || drawn && walker
    }

    /// What is being made of the picture of the map, while it is.
    fn loading(&self) -> Option<Progress> {
        self.assets.as_ref()?;
        let begins = Progress {
            what: "Map",
            ..Progress::default()
        };
        let Some(stage) = self.stage() else {
            return self.coming.is_some().then_some(begins);
        };
        let progress = stage.progress()?;
        let is_said = !progress.what.is_empty();
        Some(if is_said { progress } else { begins })
    }

    /// A picture of the window that a script wants now.
    pub fn take_picture(&mut self) -> Option<PathBuf> {
        if let Some(bench) = self.at_work_mut() {
            return bench.take_picture();
        }
        self.pictures.pop()
    }

    pub fn current_path(&self) -> Option<PathBuf> {
        if let Some(bench) = self.at_work() {
            return bench.current_path();
        }
        self.doc().map(|doc| doc.path.clone())
    }

    pub fn changed_paths(&self) -> Vec<PathBuf> {
        let changed = self.store.docs.iter().filter(|doc| doc.changed());
        let mut changed: Vec<PathBuf> = changed.map(|doc| doc.path.clone()).collect();
        changed.extend(self.bench.iter().flat_map(|bench| bench.changed_paths()));
        changed
    }

    /// A map that was made or gone to since the last time.
    pub fn take_opened(&mut self) -> Option<PathBuf> {
        self.opened.take()
    }

    pub fn open_path(&mut self, path: &Path) -> bool {
        if !self.is_bench() && path.extension().is_some_and(|e| e == "component") {
            return self.open_component(path);
        }
        self.go_to_bench(false);
        if self.store.by_path(path).is_none() && path.is_file() {
            // It was made by somebody else a moment ago.
            self.reload(false);
        }
        let Some(index) = self.store.by_path(path) else {
            return false;
        };
        let key = self.store.docs[index].key().to_owned();
        if self.open != key {
            self.stop_walk();
            self.finish_change();
            self.open = key;
            self.ghost = None;
            self.note = format!("Opened {}.", self.store.docs[index].map.name);
        }
        true
    }

    /// Forgets the changes of a map.
    pub fn discard(&mut self, path: &Path) {
        if let Some(bench) = &mut self.bench {
            bench.discard(path);
        }
        if let Some(index) = self.store.by_path(path) {
            let doc = &mut self.store.docs[index];
            let mut fresh = Doc::of(doc.path.clone(), doc.in_file());
            if let Some(card) = doc.saved_card() {
                fresh.set_card(card.clone());
            }
            fresh.revision = doc.revision + 1;
            fresh.view = doc.view;
            *doc = fresh;
            let key = doc.key().to_owned();
            // Nobody waits for a picture that is only half there.
            if self.stages.get(&key).is_some_and(Stage::is_building) {
                self.stages.remove(&key);
            }
            self.coming.take_if(|(of, _)| *of == key);
        }
    }

    pub fn save_path(&mut self, path: &Path) -> bool {
        let Some(index) = self.store.by_path(path) else {
            let bench = self.bench.as_mut();
            return bench.is_some_and(|bench| bench.save_path(path));
        };
        self.finish_change();
        let key = self.store.docs[index].key().to_owned();
        let saved = self.store.save_now(vec![key]);
        self.after_save(saved)
    }

    /// Saves all maps with changes and waits for it.
    pub fn save_all_now(&mut self) -> bool {
        // The components first: the maps go by them.
        if let Some(bench) = &mut self.bench {
            if !bench.save_all_now() {
                return false;
            }
            self.reload(false);
        }
        self.finish_change();
        let changed = self.store.docs.iter().filter(|doc| doc.changed());
        let keys: Vec<String> = changed.map(|doc| doc.key().to_owned()).collect();
        if keys.is_empty() {
            return true;
        }
        let saved = self.store.save_now(keys);
        self.after_save(saved)
    }

    fn after_save(&mut self, saved: Result<String, Vec<Found>>) -> bool {
        self.lists = Lists::of(&self.store, self.assets.as_deref());
        match saved {
            Ok(note) => {
                self.note = note;
                self.saved = true;
                true
            }
            Err(reasons) => {
                self.note = "Not saved: the game could not load it like this.".to_owned();
                self.lower = Lower::Problems;
                self.dialog = Some(Dialog::NotSaved(reasons));
                false
            }
        }
    }

    #[cfg(test)]
    pub fn rename_for_test(&mut self, name: &str) {
        let map = &self.doc().expect("a map is open").map;
        let mut head = gamedata::map::edit::Head::of(map);
        name.clone_into(&mut head.name);
        self.change(gamedata::map::edit::change_head(head));
    }

    /// True once after maps were saved: stories name what is on them.
    pub fn take_saved(&mut self) -> bool {
        std::mem::take(&mut self.saved)
    }

    fn reload(&mut self, all: bool) {
        let read = self.store.reload(all);
        self.after_read(read);
    }

    /// The files were read beside the window.
    fn take_read(&mut self, wait: bool) {
        let Some((made, outside, kept)) = self.store.keep_reading(wait) else {
            return;
        };
        let failed = kept.as_ref().err().cloned();
        self.after_read(kept);
        if let Some(wish) = made {
            if let Some(problem) = failed {
                self.note = format!("Not made. {problem}");
                return;
            }
            let path = self.store.maps().join(format!("{}.map", wish.key));
            if self.open_path(&path) {
                self.opened = Some(path);
                self.note = format!("Made {}. It can be walked on already.", wish.name);
            }
        }
        if let Some(walk) = &mut self.walk {
            walk.stale = true;
        }
        if outside.components {
            self.workshop = None;
            self.stages.values_mut().for_each(Stage::outdated);
            if let Some(thumbs) = &mut self.thumbs {
                thumbs.forget();
            }
        } else if outside.pictures {
            self.stages.values_mut().for_each(Stage::outdated);
        }
    }

    fn after_read(&mut self, read: Result<Vec<String>, String>) {
        match read {
            Ok(kept) => {
                self.lists = Lists::of(&self.store, self.assets.as_deref());
                self.note = "The maps were read again, as their files have changed.".to_owned();
                if !kept.is_empty() {
                    self.dialog = Some(Dialog::Changed(kept));
                }
            }
            Err(problem) => self.note = format!("The files cannot be read again: {problem}"),
        }
    }

    pub fn marks(&self, marks: &mut HashMap<PathBuf, Mark>) {
        if let Some(bench) = &self.bench {
            bench.marks(marks);
        }
        for doc in &self.store.docs {
            let map = &doc.map;
            let mut mark = Mark {
                changed: doc.changed(),
                about: format!("{}: a map with {} instances", map.name, map.things.len()),
                ..Mark::default()
            };
            let problems = self.store.checked.iter().flat_map(|c| &c.problems);
            for found in problems.filter(|found| found.map == map.key) {
                let list = if found.error {
                    &mut mark.errors
                } else {
                    &mut mark.warnings
                };
                list.push(self.said(found));
            }
            marks.insert(doc.path.clone(), mark);
        }
    }

    /// A problem with the name of what it is about.
    fn said(&self, found: &Found) -> String {
        let reason = found
            .reason
            .replace("the spawn", "the place where players appear")
            .replace("thing ", "instance ");
        let found = &Found {
            reason,
            ..found.clone()
        };
        let map = self.store.map_file(&found.map);
        match map.zip(found.item) {
            Some((map, item)) if item != Item::Of(At::Map) => {
                let name = names::item(&self.store, map, item);
                let number = match item {
                    Item::Of(At::Thing(n)) => format!(" (number {n})"),
                    _ => String::new(),
                };
                format!("{name}{number}: {}", found.reason)
            }
            _ => found.reason.clone(),
        }
    }

    pub fn can(&self) -> Can {
        if let Some(bench) = self.at_work() {
            return bench.can();
        }
        let Some(doc) = self.doc() else {
            return Can::default();
        };
        if self.walk.is_some() {
            return Can {
                save: doc.changed() && self.store.doing().is_none(),
                file: true,
                new_panel: true,
                ..Can::default()
            };
        }
        Can {
            save: doc.changed() && self.store.doing().is_none(),
            undo: doc.can_undo(),
            redo: doc.can_redo(),
            element: !doc.entries().is_empty(),
            paste: self.clip.is_some(),
            file: true,
            new_panel: true,
            ..Can::default()
        }
    }

    pub fn status(&self) -> Vec<String> {
        if let Some(bench) = self.at_work() {
            return bench.status();
        }
        let Some(doc) = self.doc() else {
            return Vec::new();
        };
        let mut said = Vec::new();
        let walker = self.walk.as_ref().map(|walk| walk.position());
        if let Some(at) = walker.or(self.pointer) {
            said.push(format!("{:.1}, {:.1}  height {:.2}", at.x, at.z, at.y));
        }
        said.push(match doc.chosen.len() {
            0 if doc.card.is_some() => format!("{} parts", doc.map.things.len() - 1),
            0 => format!("{} instances", doc.map.things.len()),
            1 => "1 chosen".to_owned(),
            many => format!("{many} chosen"),
        });
        if self.pace.milliseconds.len() > 10 {
            said.push(format!("{:.1} ms", self.pace.mean()));
        }
        said
    }

    /// What is said at the bottom.
    pub fn told(&self) -> Cow<'_, str> {
        if let Some(bench) = self.at_work() {
            return bench.told();
        }
        if let Some(doing) = self.store.doing() {
            return doing.into();
        }
        match (self.loading(), self.doc()) {
            (Some(Progress { what, done, of }), Some(doc)) => {
                let name = &doc.map.name;
                if of > 0 {
                    format!("Loading {name}: {what} {done} of {of}").into()
                } else {
                    format!("Loading {name}: {what}").into()
                }
            }
            _ => self.note.as_str().into(),
        }
    }

    /// Shows an entry of a map: chooses it and looks at it.
    fn go(&mut self, key: &str, item: Option<Item>) {
        self.stop_walk();
        let Some(index) = self.store.by_key(key) else {
            self.leaves = Some((key.to_owned(), item));
            return;
        };
        if self.open != key {
            let path = self.store.docs[index].path.clone();
            self.open_path(&path);
            self.opened = Some(path);
            self.follow();
        }
        if let Some(item) = item {
            self.store.docs[index].choose(vec![item]);
            self.tree.reveal = Some(item);
            // It may never have been looked at: then once it is known where that stands.
            self.is_awaited = self.stage().is_none();
            self.frame_chosen();
        }
    }

    /// Ends a change that is going on, so that the next one is another step.
    fn finish_change(&mut self) {
        self.drag = None;
        if let Some(doc) = self.doc_mut() {
            timed("rest", || doc.rest());
        }
        self.follow_grass();
    }

    /// Grass grows where things were, and goes where they are: a part of the same step.
    fn follow_grass(&mut self) {
        let Some(index) = self.index() else {
            return;
        };
        let doc = &mut self.store.docs[index];
        if doc.in_gesture() || std::sync::Arc::ptr_eq(&doc.grown, &doc.map) {
            return;
        }
        let was = std::mem::replace(&mut doc.grown, doc.map.clone());
        if !doc.ground.is_painted() {
            return;
        }
        let components = &self.store.base.components;
        let ground = timed("bare", || {
            acts::grass_after(&doc.ground, &was, &doc.map, components)
        });
        if let Some(ground) = ground {
            doc.follow_ground(ground);
        }
    }

    /// Makes a change, and chooses what is new.
    fn change(&mut self, edit: MapEdit) -> Vec<At> {
        let Some(doc) = self.doc_mut() else {
            return Vec::new();
        };
        let added = doc.apply(edit);
        self.follow_grass();
        let Some(doc) = self.doc_mut() else {
            return Vec::new();
        };
        if !added.is_empty() {
            doc.choose(added.iter().map(|at| Item::Of(*at)).collect());
            self.tree.reveal = added.first().map(|at| Item::Of(*at));
        }
        if let Some(doc) = self.doc_mut() {
            doc.prune();
        }
        added
    }

    fn change_or_say(&mut self, edit: Result<MapEdit, edit::Unfit>) {
        match edit {
            Ok(edit) => {
                self.change(edit);
            }
            Err(unfit) => self.note = unfit.to_string(),
        }
    }

    fn add(&mut self, what: New) {
        let at = self.view_middle();
        let entry = self
            .doc()
            .and_then(|doc| acts::new_entry(&self.store, &doc.map, what, [at.x, at.z], at.y));
        let Some(entry) = entry else {
            self.note = match what {
                New::Portal => "There is no other map that it could lead to.".to_owned(),
                _ => "There is no free number for another one.".to_owned(),
            };
            return;
        };
        // What was made has to be seen.
        match &entry {
            Entry::Wall(_) => self.show.blocks = true,
            Entry::Spot(_) => self.show.spots = true,
            Entry::Person(_) => self.lower = Lower::Days,
            Entry::Water(_) | Entry::Bridge(_) => self.show.waters = true,
            _ => {}
        }
        let edit = self.doc().map(|doc| edit::add(&doc.map, entry));
        if let Some(edit) = edit {
            self.change(edit);
            self.inspector.focus_name = true;
        }
    }

    /// Puts an instance of a component down.
    fn place(&mut self, thing: gamedata::map::file::Thing) {
        let name = names::component(&self.store.base, thing.is, &thing.name);
        if let Some(doc) = self.doc() {
            let edit = edit::add(&doc.map, Entry::Thing(thing));
            self.change(edit);
            self.note = format!("Placed: {name}.");
        }
    }

    /// On the ground in the middle of the view.
    fn view_middle(&self) -> Vec3 {
        let mut at = self.ground_in_middle().unwrap_or_default();
        [at.x, at.z] = self.snap.place([at.x, at.z]).map(tidy);
        at
    }

    /// The same without the grid. None: there is no ground.
    fn ground_in_middle(&self) -> Option<Vec3> {
        let [left, top, right, bottom] = self.room.free;
        let middle = engine::Vec2::new((left + right) / 2.0, (top + bottom) / 2.0);
        self.stage().and_then(|stage| {
            let mut at = stage.ground_under(&self.lens.ray(middle))?;
            let map = &stage.def;
            // Not beyond the end of the map.
            at.x = at.x.clamp(map.min[0] + 1.0, map.max[0] - 1.0);
            at.z = at.z.clamp(map.min[1] + 1.0, map.max[1] - 1.0);
            at.y = stage.height(at.x, at.z);
            Some(at)
        })
    }

    fn copy(&mut self) -> bool {
        let clip = self.doc().and_then(|doc| Clip::of(&doc.map, &doc.chosen));
        let Some(clip) = clip else {
            return false;
        };
        self.note = match clip.entries.len() {
            1 => "Copied. Ctrl+V puts it where the mouse is, also on another map.".to_owned(),
            many => format!("Copied {many}. Ctrl+V puts them where the mouse is."),
        };
        self.clip = Some(clip);
        true
    }

    fn paste(&mut self, clip: &Clip, by: [f32; 2]) {
        let Some(doc) = self.doc() else {
            return;
        };
        let edit = clip.paste(&self.store, &doc.map, by);
        let left_out = clip.entries.len() - edit.added.len();
        if edit.added.is_empty() {
            self.note =
                "This cannot be copied: it belongs to an instance on another map.".to_owned();
            return;
        }
        self.change(edit);
        if left_out > 0 {
            self.note = format!("{left_out} were left out: they belong to instances elsewhere.");
        }
    }

    fn paste_at_mouse(&mut self) {
        let Some(clip) = self.clip.clone() else {
            return;
        };
        let at = self.pointer.unwrap_or_else(|| self.view_middle());
        let to = self.snap.place([at.x, at.z]);
        let by = [0, 1].map(|i| to[i] - clip.middle[i]);
        self.paste(&clip, by);
    }

    fn duplicate(&mut self) {
        let clip = self.doc().and_then(|doc| Clip::of(&doc.map, &doc.chosen));
        if let Some(clip) = clip {
            let step = if self.snap.on {
                self.snap.grid.max(0.5)
            } else {
                1.0
            };
            self.paste(&clip, [step * 2.0, step * 2.0]);
        }
    }

    fn delete(&mut self) {
        let Some(doc) = self.doc() else {
            return;
        };
        // A corner of an area, not all of it.
        if let (Some(point), [Item::Of(at)]) = (doc.point, &doc.chosen[..]) {
            if let Some(mut entry) = doc.map.entry(*at) {
                if shapes::remove_point(&mut entry, point) {
                    let edit = edit::change(&doc.map, *at, entry);
                    self.change_or_say(edit);
                } else {
                    self.note = "It needs the corners that are left.".to_owned();
                }
                if let Some(doc) = self.doc_mut() {
                    doc.point = None;
                }
                return;
            }
        }
        let entries = doc.entries();
        if entries.is_empty() {
            if doc.chosen.contains(&Item::Spawn) {
                self.note = "Every map needs a place where players appear.".to_owned();
            }
            return;
        }
        match acts::delete(&self.store, &doc.map, &entries) {
            Ok(edit) => {
                self.change(edit);
                if let Some(doc) = self.doc_mut() {
                    // The places in the lists are others now.
                    doc.choose(Vec::new());
                }
                self.note = match entries.len() {
                    1 => "Deleted.".to_owned(),
                    many => format!("Deleted {many}."),
                };
            }
            Err(refusal) => self.dialog = Some(Dialog::Refused(refusal)),
        }
    }

    /// Deletes instances after what belongs to them was set free.
    fn free_and_delete(&mut self, entries: &[At]) {
        let things: Vec<u32> = entries
            .iter()
            .filter_map(|at| match at {
                At::Thing(n) => Some(*n),
                _ => None,
            })
            .collect();
        let edit = self
            .doc()
            .zip(self.stage())
            .map(|(doc, stage)| acts::set_free(&doc.map, stage, &things));
        if let Some(mut edit) = edit {
            edit.removed = entries.to_vec();
            self.change(edit);
            if let Some(doc) = self.doc_mut() {
                doc.choose(Vec::new());
            }
            self.note = "Deleted. What belonged to it is still there, free.".to_owned();
        }
    }

    /// Gives something that stories go by another key, or says why not.
    fn rename(&mut self, at: At, key: &str) {
        let Some(doc) = self.doc() else {
            return;
        };
        let old = match doc.map.entry(at) {
            Some(Entry::Area(e)) => e.key,
            Some(Entry::Object(e)) => e.key,
            Some(Entry::Spot(e)) => e.key,
            Some(Entry::Person(e)) => e.key,
            _ => return,
        };
        if old == key {
            return;
        }
        let users = self.store.stories_with(at, &doc.map);
        if !users.is_empty() {
            self.dialog = Some(Dialog::Refused(Refusal {
                title: format!("\"{old}\" cannot get another key"),
                users,
                entries: Vec::new(),
                by_freeing: None,
            }));
            return;
        }
        if self.store.is_taken(at, key) {
            self.note = format!("There is already one with the key {key}.");
            return;
        }
        let edit = edit::rename(&doc.map, at, key);
        self.change_or_say(edit);
    }

    fn group(&mut self) {
        let Some(doc) = self.doc().filter(|doc| doc.card.is_none()) else {
            return;
        };
        let things = doc.things();
        if things.len() < 2 {
            self.note = "A group needs two or more chosen instances.".to_owned();
            return;
        }
        let edit = groups::group(&doc.map, &things, &doc.spots(), doc.inside);
        self.change_or_say(edit);
        self.note = format!("{} instances are one group now.", things.len());
    }

    fn ungroup(&mut self) {
        let Some(doc) = self.doc().filter(|doc| doc.card.is_none()) else {
            return;
        };
        let edit = groups::ungroup(&doc.map, &doc.things(), doc.inside);
        self.change_or_say(edit);
        self.note = "The group was taken apart.".to_owned();
    }

    pub fn run(&mut self, command: &Command) {
        if let Some(bench) = self.at_work_mut() {
            return bench.run(command);
        }
        if self.walk.is_some() && !matches!(command, Command::Save | Command::SaveAll) {
            return;
        }
        match command {
            Command::Save => self.save_open(),
            Command::SaveAll => {
                self.save_all_now();
            }
            Command::Undo => {
                if let Some(doc) = self.doc_mut() {
                    doc.undo();
                }
            }
            Command::Redo => {
                if let Some(doc) = self.doc_mut() {
                    doc.redo();
                }
            }
            Command::Copy => {
                self.copy();
            }
            Command::Cut => {
                if self.copy() {
                    self.delete();
                }
            }
            Command::Paste => self.paste_at_mouse(),
            Command::Duplicate => self.duplicate(),
            Command::Delete => self.delete(),
            Command::Rename => self.inspector.focus_name = true,
            _ => {}
        }
    }

    fn save_open(&mut self) {
        self.finish_change();
        if self.is_bench() {
            if self.doc().is_some_and(Doc::changed) {
                let saved = self.store.save_now(vec![self.open.clone()]);
                self.after_save(saved);
            }
            return;
        }
        if self.doc().is_some_and(Doc::changed) && !self.store.save(vec![self.open.clone()]) {
            self.note = "It is being saved already.".to_owned();
        }
    }

    /// Opens a component in a tab.
    fn edit_component(&mut self, id: ids::AssetId) {
        let Some(file) = self.store.base.components.file(id) else {
            return;
        };
        let folder = self.store.maps().join(gamedata::map::component::FOLDER);
        let path = folder.join(file);
        if self.open_path(&path) {
            self.opened = Some(path);
            // A script goes on there.
            if let Some(bench) = &mut self.bench {
                bench.script = self.script.take();
            }
        }
    }

    /// The question for a new map.
    pub fn ask_new(&mut self) {
        self.dialog = Some(Dialog::New(fresh::Dialog::new()));
    }

    fn make_map(&mut self, wish: &fresh::Wish) {
        if self.store.doing().is_some() {
            "Not made: the maps are being saved or read.".clone_into(&mut self.note);
            return;
        }
        match self.store.free_map() {
            Some(id) => {
                let made = Some((id, wish.clone()));
                self.store.read_again(made, store::Outside::default());
            }
            None => "There is no free number for another map.".clone_into(&mut self.note),
        }
    }

    // What is done in every frame.

    /// The keys, and what goes on beside the window. Call it before the panels.
    pub fn begin(&mut self, ctx: &egui::Context) {
        if let Some(bench) = self.at_work_mut() {
            bench.begin(ctx);
            let (leaves, edit) = (bench.leaves.take(), bench.edit.take());
            let script = bench.script.take_if(|_| leaves.is_some());
            self.saved |= std::mem::take(&mut bench.saved);
            if let Some((map, item)) = leaves {
                // A script goes on where it leads.
                self.script = script;
                self.go_to_bench(false);
                // Also when it is the one that was shown last.
                self.opened = self
                    .store
                    .by_key(&map)
                    .map(|i| self.store.docs[i].path.clone());
                self.go(&map, item);
            } else if let Some(id) = edit {
                self.edit_component(id);
            }
            return;
        }
        if let Some(id) = self.edit.take() {
            self.edit_component(id);
            return;
        }
        self.run_script(ctx);
        if let Some(saved) = self.store.keep_saving() {
            self.after_save(saved);
        }
        if let Some(outside) = self.store.changed_outside() {
            if self.is_bench() {
                self.reload(false);
            } else {
                self.store.read_again(None, outside);
            }
        }
        self.take_read(false);
        let busy = timed("check", || self.store.keep_checked()) || self.store.doing().is_some();
        let plays = self.play(ctx.input(|input| input.stable_dt));
        let drawing = self.thumbs.as_mut().is_some_and(|t| t.collect(ctx));
        if busy || drawing || plays {
            ctx.request_repaint();
        }
        // A change ends when nothing is held or typed any more.
        let held = ctx.input(|i| i.pointer.any_down()) || ctx.egui_wants_keyboard_input();
        if !held && self.drag.is_none() {
            if let Some(doc) = self.doc_mut() {
                doc.rest();
            }
            self.follow_grass();
        }
        if let Some((key, at)) = self.go_to.take() {
            self.go(&key, None);
            let height = self
                .doc()
                .map_or(0.0, |doc| doc.ground.height_at(at[0], at[1]));
            let room = self.room;
            if let Some(view) = self.doc_mut().and_then(|doc| doc.view.as_mut()) {
                view.frame(Vec3::new(at[0], height, at[1]), 7.0, &room);
            }
        }
        self.follow();
        if self.dialog.is_none() {
            self.keys(ctx);
        } else {
            self.walk_waits();
        }
        self.dialogs(ctx);
    }

    /// Brings what is worked out from the map up to date.
    fn follow(&mut self) {
        let Some(index) = self.index() else {
            return;
        };
        let resting = self.is_resting();
        let doc = &self.store.docs[index];
        match self.stages.get_mut(&self.open) {
            Some(stage) => {
                if let Some(mode) = self.brushes.mode {
                    stage.expect_brush(mode == Mode::Shape);
                } else if resting {
                    stage.expect_no_brush();
                }
                stage.follow(&self.store, doc, self.ghost.as_ref(), resting);
            }
            None => self.await_stage(index, false),
        }
        if self.is_awaited && self.stage().is_some() {
            self.is_awaited = false;
            self.frame_chosen();
        }
        if self.store.docs[index].view.is_none() {
            let doc = &self.store.docs[index];
            let map = &doc.map;
            let middle = [0, 1].map(|i| (map.min[i] + map.max[i]) / 2.0);
            let height = doc.ground.height_at(middle[0], middle[1]);
            let view = View::of_map(map.min, map.max, height, &self.room);
            self.store.docs[index].view = Some(view);
        }
    }

    /// The stage of a map that was not shown yet is worked out by a thread.
    fn await_stage(&mut self, index: usize, wait: bool) {
        let doc = &self.store.docs[index];
        let is_this = |(key, coming): &(String, Coming)| *key == self.open && coming.is_of(doc);
        if !self.coming.as_ref().is_some_and(is_this) {
            self.coming = Some((self.open.clone(), Coming::new(&self.store, doc)));
        }
        let done = self.coming.as_ref().map(|(_, coming)| coming.done(wait));
        if let Some(Ok(Some(stage))) = done {
            self.stages.insert(self.open.clone(), stage);
            self.coming = None;
        }
    }

    /// The same as [`Self::follow`], and waits until all that is known of the map is that
    /// of now, down to what blocks. Takes some hundredths of a second if it is not.
    fn now(&mut self) {
        self.follow();
        let Some(index) = self.index() else {
            return;
        };
        if self.stage().is_none() {
            self.await_stage(index, true);
        }
        if let Some(stage) = self.stages.get_mut(&self.open) {
            stage.follow_now(&self.store, &self.store.docs[index]);
        }
    }

    /// For tests that are not about what happens in between: waits until nothing is worked
    /// out any more, where the window would only go on.
    #[cfg(test)]
    fn catch_up(&mut self) {
        if let Some(bench) = self.at_work_mut() {
            return bench.catch_up();
        }
        self.take_read(true);
        if self.is_resting() {
            self.now();
        }
    }

    fn keys(&mut self, ctx: &egui::Context) {
        if self.walk.is_some() {
            return self.walk_keys(ctx);
        }
        if ctx.egui_wants_keyboard_input() {
            return;
        }
        let pressed = |modifiers, key| ctx.input_mut(|input| input.consume_key(modifiers, key));
        let ctrl = Modifiers::COMMAND;
        let ctrl_shift = Modifiers::COMMAND | Modifiers::SHIFT;
        let none = Modifiers::NONE;
        if pressed(ctrl, Key::S) {
            self.save_open();
        }
        if pressed(ctrl_shift, Key::Z) || pressed(ctrl, Key::Y) {
            self.run(&Command::Redo);
        }
        if pressed(ctrl, Key::Z) {
            self.run(&Command::Undo);
        }
        if pressed(ctrl_shift, Key::G) {
            self.ungroup();
        }
        if pressed(ctrl, Key::G) {
            self.group();
        }
        if pressed(ctrl, Key::D) {
            self.duplicate();
        }
        if pressed(ctrl, Key::A) {
            if let Some(doc) = self.doc_mut() {
                let all = doc.map.things.iter().map(|t| Item::Of(At::Thing(t.n)));
                let all = all.collect();
                doc.choose(all);
            }
        }
        // The system turns these keys into events of their own.
        let events = ctx.input(|input| input.events.clone());
        for event in events {
            match event {
                egui::Event::Copy => self.run(&Command::Copy),
                egui::Event::Cut => self.run(&Command::Cut),
                egui::Event::Paste(_) => self.run(&Command::Paste),
                _ => {}
            }
        }
        if pressed(ctrl, Key::V) {
            self.run(&Command::Paste);
        }
        if pressed(none, Key::Delete) || pressed(none, Key::Backspace) {
            self.delete();
        }
        if pressed(none, Key::F2) {
            self.inspector.focus_name = true;
        }
        if pressed(none, Key::F) {
            self.frame_chosen();
        }
        let flying = ctx.input(|i| i.pointer.secondary_down());
        if !flying {
            for (key, tool) in [
                (Key::W, Tool::Move),
                (Key::E, Tool::Turn),
                (Key::R, Tool::Scale),
            ] {
                if pressed(none, key) {
                    self.take_tool(tool);
                }
            }
            for (key, mode) in [(Key::B, Mode::Paint), (Key::H, Mode::Shape)] {
                if pressed(none, key) {
                    self.take_brush(mode);
                }
            }
            for (key, larger) in [(Key::OpenBracket, false), (Key::CloseBracket, true)] {
                if pressed(none, key) {
                    self.brushes.resize(larger);
                }
            }
            if pressed(none, Key::T) {
                self.toggle_top();
            }
            if pressed(none, Key::P) {
                return self.start_walk(None);
            }
        }
        if pressed(none, Key::Escape) {
            self.escape();
        }
        let step = self.snap.grid.max(0.05);
        for (key, by) in [
            (Key::ArrowLeft, [-step, 0.0]),
            (Key::ArrowRight, [step, 0.0]),
            (Key::ArrowUp, [0.0, -step]),
            (Key::ArrowDown, [0.0, step]),
        ] {
            if pressed(none, key) {
                self.nudge(by, 0.0);
            }
        }
        if pressed(none, Key::PageUp) {
            self.nudge([0.0; 2], step * 0.2);
        }
        if pressed(none, Key::PageDown) {
            self.nudge([0.0; 2], -step * 0.2);
        }
    }

    /// Pictures of the ground for a map whose paths follow from its portals: at first it
    /// looks the same.
    fn paint_by_hand(&mut self) {
        self.now();
        let Some(stage) = self.stage() else {
            return;
        };
        let Some(terrain) = stage.def.terrain.clone() else {
            return;
        };
        let cover = scenery::layout::cover(&stage.def);
        let painted = gamedata::map::pictures::painted_by(&terrain, cover);
        let scene = &stage.def.scene;
        let things = &scene.things;
        let grown = gamedata::map::bare::follow(&painted, [], things, things, &scene.waters);
        let painted = grown.unwrap_or(painted);
        let ground = gamedata::map::pictures::Pictures::new(Some(terrain), Some(painted.into()));
        if let Some(doc) = self.doc_mut() {
            doc.repaint(ground);
        }
        self.note = "The ground is painted now: paths no longer follow the portals.".to_owned();
    }

    fn take_tool(&mut self, tool: Tool) {
        self.tool = tool;
        self.brushes.mode = None;
    }

    /// The same brush again puts it away.
    fn take_brush(&mut self, mode: Mode) {
        if self.is_bench() {
            return;
        }
        self.finish_change();
        self.ghost = None;
        self.brushes.mode = (self.brushes.mode != Some(mode)).then_some(mode);
    }

    fn escape(&mut self) {
        if std::mem::take(&mut self.days.picking) {
            return;
        }
        self.ghost = None;
        if self.drag.take().is_some() {
            if let Some(doc) = self.doc_mut() {
                doc.give_up();
            }
            return;
        }
        if self.brushes.mode.take().is_some() {
            return;
        }
        let Some(doc) = self.doc_mut() else {
            return;
        };
        if doc.point.take().is_some() {
            return;
        }
        match doc.inside.take() {
            // Out of the group: all of it is chosen again.
            Some(group) => {
                doc.choose(acts::all_in(&doc.map, group));
                doc.inside = doc.map.group(group).and_then(|group| group.within);
            }
            None => doc.choose(Vec::new()),
        }
    }

    /// Up is north in the view from above, whatever the camera looks at.
    fn nudge(&mut self, by: [f32; 2], lift: f32) {
        let Some(doc) = self.doc_mut() else {
            return;
        };
        if doc.chosen.is_empty() {
            return;
        }
        let edit = shapes::change(&doc.map, &doc.chosen, |entry| {
            shapes::move_entry(entry, by);
            if let Entry::Thing(thing) = entry {
                thing.lift = tidy(thing.lift + lift);
            }
        });
        doc.apply(edit);
        self.follow_grass();
    }

    fn toggle_top(&mut self) {
        if let Some(view) = self.doc_mut().and_then(|doc| doc.view.as_mut()) {
            view.toggle_top();
        }
    }

    fn dialogs(&mut self, ctx: &egui::Context) {
        let Some(mut dialog) = self.dialog.take() else {
            return;
        };
        let mut open = true;
        match &mut dialog {
            Dialog::New(new) => {
                let taken = |key: &str| self.store.by_key(key).is_some();
                match new.show(ctx, taken) {
                    fresh::Step::Open => {}
                    fresh::Step::Cancelled => open = false,
                    fresh::Step::Make(wish) => {
                        open = false;
                        self.make_map(&wish);
                    }
                }
            }
            Dialog::Refused(refusal) => open = self.refused(ctx, refusal),
            Dialog::NotSaved(reasons) => {
                let mut go = None;
                let modal = egui::Modal::new(Id::unique("map not saved")).show(ctx, |ui| {
                    ui.set_width(560.0);
                    ui.heading("Not saved");
                    ui.label("The game could not load the map like this:");
                    ui.add_space(6.0);
                    egui::ScrollArea::vertical()
                        .max_height(360.0)
                        .show(ui, |ui| {
                            for found in reasons.iter().take(60) {
                                let said = self.said(found);
                                if ui.link(RichText::new(said).color(BAD)).clicked() {
                                    go = Some(found.clone());
                                }
                            }
                        });
                    ui.add_space(8.0);
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if ui.button("Close").clicked() {
                            open = false;
                        }
                    });
                });
                if let Some(found) = go {
                    open = false;
                    self.go(&found.map, found.item);
                }
                open &= !modal.should_close();
            }
            Dialog::Changed(keys) => {
                let mut answer = None;
                let names = keys.join(", ");
                egui::Modal::new(Id::unique("map changed")).show(ctx, |ui| {
                    ui.set_width(460.0);
                    ui.heading("The file was changed by somebody else");
                    ui.label(format!(
                        "{names} has another content on the disk now, and changes here that are \
                         not saved."
                    ));
                    ui.add_space(10.0);
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if ui.button("Keep mine").clicked() {
                            answer = Some(false);
                        }
                        let theirs = ui.button("Take the file, drop my changes");
                        if theirs.clicked() {
                            answer = Some(true);
                        }
                    });
                });
                if let Some(theirs) = answer {
                    open = false;
                    if theirs {
                        self.reload(true);
                    } else {
                        self.note = "Saving puts yours in the place of the file.".to_owned();
                    }
                }
            }
        }
        if open && self.dialog.is_none() {
            self.dialog = Some(dialog);
        }
    }

    /// False: it was closed.
    fn refused(&mut self, ctx: &egui::Context, refusal: &Refusal) -> bool {
        let mut open = true;
        let mut free = false;
        let mut show = false;
        let modal = egui::Modal::new(Id::unique("map refused")).show(ctx, |ui| {
            ui.set_width(480.0);
            ui.heading(&refusal.title);
            ui.add_space(4.0);
            if !refusal.users.is_empty() {
                ui.label("It is used by:");
            }
            egui::ScrollArea::vertical()
                .max_height(300.0)
                .show(ui, |ui| {
                    for user in &refusal.users {
                        ui.label(format!("  \u{2022}  {user}"));
                    }
                });
            ui.add_space(10.0);
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if ui.button("Close").clicked() {
                    open = false;
                }
                if !refusal.entries.is_empty() {
                    show = ui.button("Choose them").clicked();
                }
                if refusal.by_freeing.is_some() {
                    let button = ui.button("Keep them where they are, and delete");
                    let about = "Spots, homes and objects that belong to it get a place of their \
                                 own, exactly where they are now.";
                    free = button.on_hover_text(about).clicked();
                }
            });
        });
        if free {
            open = false;
            if let Some(entries) = &refusal.by_freeing {
                self.free_and_delete(entries);
            }
        }
        if show {
            open = false;
            let items: Vec<Item> = refusal.entries.iter().map(|at| Item::Of(*at)).collect();
            if let Some(doc) = self.doc_mut() {
                doc.choose(items);
            }
            self.frame_chosen();
        }
        open && !modal.should_close()
    }

    pub fn view_menu(&mut self, ui: &mut Ui) {
        if let Some(bench) = self.at_work_mut() {
            return bench.view_menu(ui);
        }
        ui.separator();
        let edits = self.walk.is_none();
        if ui
            .add_enabled(edits, egui::Button::new("Show all of the map"))
            .clicked()
        {
            self.frame_map();
        }
        let top = egui::Button::new("From above").shortcut_text("T");
        if ui.add_enabled(edits, top).clicked() {
            self.toggle_top();
        }
        let walk = egui::Button::new("Walk").shortcut_text("P");
        if ui
            .add_enabled(!self.is_bench(), walk.selected(!edits))
            .clicked()
        {
            self.toggle_walk();
        }
        ui.separator();
        for (on, name, about, _) in self.show.all() {
            ui.checkbox(on, name).on_hover_text(about);
        }
        ui.checkbox(&mut self.grass, "Grass");
        ui.separator();
        let again = ui.button("Draw the scene again");
        let about = "Makes the whole picture anew";
        if again.on_hover_text(about).clicked() {
            if let Some(stage) = self.stages.get_mut(&self.open) {
                stage.forget();
            }
        }
    }

    pub fn toolbar(&mut self, root: &mut Ui) {
        if let Some(bench) = self.at_work_mut() {
            return bench.toolbar(root);
        }
        // The scene is behind everything: it must not be seen between the panels.
        let [left, top, right, bottom] = self.room.free;
        let whole = root.available_rect_before_wrap();
        let fill = root.visuals().panel_fill;
        let free = egui::Rect::from_min_max(egui::pos2(left, top), egui::pos2(right, bottom));
        for around in [
            whole.with_max_y(free.top()),
            whole.with_min_y(free.bottom()),
            whole.with_max_x(free.left()),
            whole.with_min_x(free.right()),
        ] {
            if around.is_positive() {
                root.painter().rect_filled(around, 0.0, fill);
            }
        }
        let fill = if self.walk.is_some() {
            fill.lerp_to_gamma(overlay::CHOSEN, 0.28)
        } else {
            fill
        };
        let frame = egui::Frame::new()
            .fill(fill)
            .inner_margin(egui::Margin::symmetric(8, 5));
        egui::Panel::top("map tools").frame(frame).show(root, |ui| {
            ui.horizontal(|ui| self.tools(ui));
        });
    }

    fn brush_tools(&mut self, ui: &mut Ui) {
        for (mode, name, about) in [
            (
                Mode::Paint,
                "Paint",
                "Cobbles, earth and grass on the ground. Key B",
            ),
            (Mode::Shape, "Shape", "How high the ground is. Key H"),
        ] {
            let button = egui::Button::new(name).selected(self.brushes.mode == Some(mode));
            let button = ui.add(button.min_size(vec2(52.0, 24.0)));
            if button.on_hover_text(about).clicked() {
                self.take_brush(mode);
            }
        }
    }

    fn add_menu(&mut self, ui: &mut Ui) {
        ui.menu_button("Add  +", |ui| {
            ui.set_min_width(190.0);
            for (what, name, _) in New::ALL {
                if ui.button(name).clicked() {
                    self.add(what);
                    ui.close();
                }
            }
            ui.separator();
            ui.weak("Instances of components are\ndragged from the list below.");
        });
    }

    fn tools(&mut self, ui: &mut Ui) {
        if !self.is_bench() {
            self.walk_button(ui);
            ui.separator();
        }
        if self.walk.is_none() {
            self.edit_tools(ui);
        }
        let blocks = egui::Button::new("What blocks").selected(self.show.blocks);
        if ui.add(blocks).clicked() {
            self.show.blocks = !self.show.blocks;
        }
        if self.walk.is_none() {
            self.view_tools(ui);
        }
        ui.separator();
        self.hour_tools(ui);
    }

    /// What changes the map.
    fn edit_tools(&mut self, ui: &mut Ui) {
        for (tool, name, key) in [
            (Tool::Move, "Move", "W"),
            (Tool::Turn, "Turn", "E"),
            (Tool::Scale, "Size", "R"),
        ] {
            let is_on = self.tool == tool && self.brushes.mode.is_none();
            let button = egui::Button::new(name).selected(is_on);
            let button = ui.add(button.min_size(vec2(52.0, 24.0)));
            if button.on_hover_text(format!("Key {key}")).clicked() {
                self.take_tool(tool);
            }
        }
        if !self.is_bench() {
            ui.separator();
            self.brush_tools(ui);
        }
        ui.separator();
        ui.checkbox(&mut self.snap.on, "Snap")
            .on_hover_text("Hold Ctrl while dragging to go without");
        ui.add_enabled_ui(self.snap.on, |ui| {
            let grid = egui::DragValue::new(&mut self.snap.grid)
                .range(0.05..=20.0)
                .speed(0.05)
                .suffix(" m");
            ui.add(grid).on_hover_text("The grid for places");
            let angle = egui::DragValue::new(&mut self.snap.angle)
                .range(1.0..=90.0)
                .speed(0.5)
                .suffix("°");
            ui.add(angle).on_hover_text("The steps for angles");
        });
        ui.separator();
        if self.is_bench() {
            self.bench_tools(ui);
        } else {
            self.add_menu(ui);
        }
        ui.menu_button("Show", |ui| {
            ui.set_min_width(200.0);
            for (on, name, about, _) in self.show.all() {
                ui.checkbox(on, name).on_hover_text(about);
            }
            ui.checkbox(&mut self.grass, "Grass");
        });
    }

    fn view_tools(&mut self, ui: &mut Ui) {
        let spots = if self.is_bench() { "Marks" } else { "Spots" };
        let spots = egui::Button::new(spots).selected(self.show.spots);
        if ui.add(spots).clicked() {
            self.show.spots = !self.show.spots;
        }
        ui.separator();
        let top = self.doc().and_then(|doc| doc.view);
        let top = top.is_some_and(|view| view.top.is_some());
        let button = egui::Button::new("From above").selected(top);
        if ui.add(button).on_hover_text("Key T").clicked() {
            self.toggle_top();
        }
    }

    fn hour_tools(&mut self, ui: &mut Ui) {
        let hours = self.hour as u32;
        let minutes = (self.hour.fract() * 60.0) as u32;
        let mut hour = RichText::new(format!("{hours:02}:{minutes:02}"));
        if self.walk.is_some() {
            // The bar is another colour then.
            hour = hour.color(Color32::WHITE);
        }
        ui.label(hour)
            .on_hover_text("The hour of the day, only here: nothing of it is saved");
        ui.spacing_mut().slider_width = 200.0;
        ui.add(egui::Slider::new(&mut self.hour, 0.0..=23.99).show_value(false));
        if let Some(doing) = self.store.doing() {
            ui.separator();
            ui.spinner();
            ui.label(RichText::new(doing).color(DOUBT));
            // The dots of the spinner go on turning.
            ui.ctx().request_repaint();
        }
    }

    /// Below the files: what is on the map.
    pub fn lower(&mut self, ui: &mut Ui) {
        if let Some(bench) = self.at_work_mut() {
            return bench.lower(ui);
        }
        if self.walk.is_some() {
            ui.disable();
        }
        self.hierarchy(ui);
    }

    pub fn sides(&mut self, root: &mut Ui, show: bool) {
        if let Some(bench) = self.at_work_mut() {
            return bench.sides(root, show);
        }
        if !show {
            return;
        }
        egui::Panel::right("map inspector")
            .resizable(true)
            .default_size(360.0)
            .size_range(360.0..=560.0)
            .show(root, |ui| {
                if self.walk.is_some() {
                    ui.disable();
                }
                self.inspect(ui);
            });
    }

    pub fn center(&mut self, root: &mut Ui) {
        if let Some(bench) = self.at_work_mut() {
            return bench.center(root);
        }
        egui::Panel::bottom("map lower")
            .resizable(true)
            .default_size(236.0)
            .size_range(110.0..=620.0)
            .show(root, |ui| {
                if self.walk.is_some() {
                    ui.disable();
                }
                self.lower_panel(ui);
            });
        egui::CentralPanel::default()
            .frame(egui::Frame::new())
            .show(root, |ui| self.viewport(ui));
    }

    /// Brings the picture up to date. Call it before the panels.
    pub fn prepare(&mut self, ctx: &mut Context) {
        if let Some(bench) = self.at_work_mut() {
            bench.prepare(ctx);
            if !bench.stage().is_some_and(Stage::is_building) {
                self.load_on(ctx);
            }
            return;
        }
        self.pace.add(ctx.frame_dt());
        if self.script.is_some() {
            // As fast as it goes, to measure it.
            ctx.set_hidden_frame_interval(std::time::Duration::ZERO);
        }
        self.follow();
        self.prepare_walk(ctx);
        let resting = self.is_resting();
        let Some(assets) = &self.assets else {
            return;
        };
        if !std::mem::replace(&mut self.is_expected, true) {
            ctx.make_ahead(GrassOptions::default().scene.water);
        }
        let workshop = self
            .workshop
            .get_or_insert_with(|| Workshop::new(Files::new(assets)));
        if let Some(stage) = self.stages.get_mut(&self.open) {
            stage.pass(self.script.is_none().then(|| ctx.frame_dt()));
            let eye = self.lens.camera.position;
            let afar = View::is_afar(eye.y - stage.height(eye.x, eye.z));
            stage.show(ctx, workshop, resting, afar);
            if stage.is_building() {
                return;
            }
        }
        self.load_on(ctx);
    }

    /// Goes on with pictures of maps that are not shown now.
    pub fn load_on(&mut self, ctx: &Context) {
        let workshop = match &mut self.bench {
            Some(bench) if self.is_at_bench => &mut bench.workshop,
            _ => &mut self.workshop,
        };
        let Some(workshop) = workshop else {
            return;
        };
        let mut begun = self.stages.values_mut().filter(|stage| stage.is_building());
        if let Some(stage) = begun.next() {
            stage.go_on(ctx, workshop);
        }
    }

    /// Another workspace is shown: nothing of the map stays in its scene.
    pub fn leave(ctx: &mut Context) {
        ctx.set_cursor_captured(false);
        ctx.set_water(None);
        ctx.set_surroundings(None);
        ctx.set_grass_pushers([]);
        ctx.set_cloudscape(None);
        ctx.set_sky(None);
        ctx.set_night(None);
        ctx.set_weather(engine::Weather::default());
        ctx.set_light_time(None);
        ctx.clear_particles();
        ctx.set_atmosphere(engine::Atmosphere::default());
        ctx.set_effects(engine::Effects::default());
    }

    /// Draws the map behind the panels. Call it after them.
    pub fn finish(&mut self, ctx: &mut Context) {
        if let Some(bench) = self.at_work_mut() {
            return bench.finish(ctx);
        }
        ctx.set_camera(self.lens.camera);
        ctx.force_level_of_detail(None);
        let Some(stage) = self.stages.get(&self.open) else {
            return;
        };
        let eye = self.lens.camera.position;
        let above = eye.y - stage.height(eye.x, eye.z);
        let eyes = match &self.walk {
            // As far as in the game, and nothing between the camera and who walks.
            Some(walk) => Eyes {
                subject: Some(walk.drawn()),
                reach: 1.0,
                afar: false,
            },
            None => Eyes {
                subject: None,
                reach: View::reach(above),
                afar: stage.afar().is_some() && View::is_afar(above),
            },
        };
        // Pictures of scripts are the same each time.
        let still = self.script.is_some();
        let mut grass = GrassOptions {
            wind_time: still.then_some(12.0),
            ..GrassOptions::default()
        };
        grass.scene.time = TimeOfDay::At {
            second: (self.hour * 3600.0) as u32,
            moon: 50,
        };
        if !self.grass {
            grass.level = scenery::grass::GrassLevel::Off;
        }
        let Some(scenery) = stage.scenery() else {
            if let Some(workshop) = self.workshop.as_ref().filter(|_| stage.is_building()) {
                workshop.draw_sky(ctx, &stage.def, eyes.reach, &grass);
            }
            return;
        };
        let time = stage.sea();
        timed("scene", || scenery.draw_for(ctx, eyes, grass, time));
        if let Some(afar) = stage.afar() {
            afar.draw(ctx, (!eyes.afar).then_some(scenery));
        }
        if let (Some(walk), Some(player)) = (&mut self.walk, &self.player) {
            walk.draw(ctx, scenery.land(), player);
        }
    }
}

/// The colour of a line in the lists of problems.
fn severity(found: &Found) -> Color32 {
    if found.error {
        BAD
    } else {
        DOUBT
    }
}
