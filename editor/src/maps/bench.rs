//! Components of maps in tabs of their own. One is shown as a small map: its model stands in
//! the middle, its parts are instances, its solid shapes the walls and its marks the spots.
//! So all that works on a map works on it: handles, copies, steps back.
//!
//! The bench is a second set of maps beside the real ones, which only holds such components.
//! It checks them with all real maps as they are in their files.

use std::path::{Path, PathBuf};
use std::sync::mpsc::{channel, Receiver, TryRecvError};
use std::sync::Arc;
use std::time::Instant;

use engine::egui::{self, Ui};
use gamedata::map::component::{Component, Components, Mark, MarkKind, Part};
use gamedata::map::edit::{Entry, MapEdit};
use gamedata::map::file::{Bridge, Changes, MapFile, Spot, Thing};
use gamedata::map::look::{Beyond, Border};
use gamedata::map::problem::At;
use gamedata::map::ways::Ways;
use gamedata::map::Draft;
use gamedata::Pose;
use ids::{AssetId, MapId, SpotId};

use super::doc::{Doc, Item};
use super::inspector::{
    self, angle, does_and_moves, key_field, metres, number, place, solid, tools, when_stretched,
    words, Wish,
};
use super::store::{found_in, search, stamps, Base, Checked, Found, Store, Subject};
use super::{names, Maps, Tool};
use crate::stories::pick::{card, field, one_of};

/// The number of the component itself among its parts.
pub const CORE: u32 = 1;
/// Metres of each side of the floor that it stands on.
const FLOOR: f32 = 60.0;

const KINDS: [(&str, &str, MarkKind); 3] = [
    ("door", "door", MarkKind::Door),
    ("seat", "seat", MarkKind::Seat),
    ("work", "place to do something", MarkKind::Work),
];
const MOUNTS: [(&str, &str); 4] = [
    ("ground", "on the ground"),
    ("wall", "at a wall"),
    ("hung", "hung up"),
    ("sill", "on a sill"),
];

/// What a component has besides all that is seen in the scene.
#[derive(Clone, Debug, PartialEq)]
pub struct Card {
    pub title: Option<String>,
    pub category: String,
    pub mount: String,
}

/// What the bench knows of the real maps.
pub struct Bench {
    maps: Arc<Vec<Draft>>,
    /// The components as they are in their files.
    real: Arc<Components>,
    /// Stands for the one that is worked on: only what its model does.
    core: AssetId,
    /// What was wrong with the maps before.
    known: Option<Arc<Vec<Found>>>,
    /// The component that is shown.
    open: String,
    trial: Option<Trial>,
    trying: Option<Receiver<Trial>>,
}

/// All maps with the component as it is worked on.
struct Trial {
    /// Of which one, and at which revision of all.
    of: (String, u64),
    known: Arc<Vec<Found>>,
    checked: Checked,
    /// The ways that are others because of it.
    ways: Vec<(String, Ways)>,
}

fn to_map(component: &Component, core: AssetId) -> (MapFile, Card) {
    let id = component.id.to_string();
    let mut map = MapFile::new(MapId(0), id, names::words(component.shown()), FLOOR);
    map.safe = true;
    map.look.border = Border::Open;
    map.look.beyond = Beyond::Grass;
    let mut itself = Thing::new(CORE, core, "", [0.0; 2]);
    itself.set = Changes {
        model: component.model.as_ref().map(|model| model.to_string()),
        sway: component.sway,
        behaviour: component.behaviour,
        solid: Some(Vec::new()),
    };
    map.things = vec![itself];
    for (n, part) in (CORE + 1..).zip(&component.parts) {
        let mut thing = Thing::new(n, part.is, part.name.as_str(), part.at);
        (thing.yaw, thing.lift, thing.scale) = (part.yaw, part.lift, part.scale);
        map.things.push(thing);
    }
    map.next = map.things.len() as u32 + 1;
    map.walls.clone_from(&component.solid);
    for (n, mark) in (1..).zip(&component.marks) {
        let kind = KINDS.iter().find(|(_, _, kind)| *kind == mark.kind);
        map.spots.push(Spot {
            id: SpotId(n),
            key: mark.key.clone(),
            name: String::new(),
            at: Some(mark.at),
            yaw: mark.yaw,
            beside: mark.beside.clone(),
            of: None,
            mark: None,
            group: None,
            pose: match mark.kind {
                MarkKind::Seat => Pose::Seat,
                _ => Pose::Ground,
            },
            roof: false,
            doing: kind.map_or("work", |(key, ..)| key).to_owned(),
        });
    }
    let bare = component.bare.iter();
    map.bridges = bare.map(|[min, max]| (*min, *max)).map(ground).collect();
    let card = Card {
        title: component.title.clone(),
        category: component.category.clone(),
        mount: component.mount.clone(),
    };
    (map, card)
}

fn ground((min, max): ([f32; 2], [f32; 2])) -> Bridge {
    Bridge { min, max }
}

/// `was`: as it is in its file.
fn to_component(map: &MapFile, card: &Card, was: &Component, all: &Components) -> Component {
    let itself = map.thing(CORE).map(|thing| thing.set.clone());
    let itself = itself.unwrap_or_default();
    let parts = map.things.iter().filter(|thing| thing.n != CORE);
    let parts = parts.map(|thing| Part {
        is: thing.is,
        name: all.name(thing.is).unwrap_or(&thing.name).to_owned(),
        at: thing.at,
        yaw: thing.yaw,
        lift: thing.lift,
        scale: thing.scale,
    });
    let marks = map.spots.iter().map(|spot| Mark {
        key: spot.key.clone(),
        kind: kind_of(spot),
        at: spot.at.unwrap_or_default(),
        yaw: spot.yaw,
        beside: spot.beside.clone(),
    });
    Component {
        id: was.id,
        name: was.name.clone(),
        title: card.title.clone(),
        category: card.category.clone(),
        model: itself.model.map(Arc::from),
        mount: card.mount.clone(),
        sway: itself.sway,
        solid: map.walls.clone(),
        bare: map.bridges.first().map(|one| [one.min, one.max]),
        marks: marks.collect(),
        behaviour: itself.behaviour,
        parts: parts.collect(),
    }
}

fn kind_of(spot: &Spot) -> MarkKind {
    let known = KINDS.iter().find(|(key, ..)| *key == spot.doing);
    known.map_or(MarkKind::Work, |(_, _, kind)| *kind)
}

/// The components with one more that only stands for the one in the middle.
fn with_core(real: &Components, core: AssetId) -> Components {
    let itself = Component {
        id: core,
        name: "itself".to_owned(),
        title: None,
        category: String::new(),
        model: None,
        mount: "ground".to_owned(),
        sway: None,
        solid: Vec::new(),
        bare: None,
        marks: Vec::new(),
        behaviour: None,
        parts: Vec::new(),
    };
    real.with("", itself).unwrap_or_else(|_| real.clone())
}

/// The components and the maps as they are, and what is wrong with them, if that is known.
type Given = (Arc<Components>, Arc<Vec<Draft>>, Option<Arc<Vec<Found>>>);

/// Checks all maps with another state of a component, and finds the ways that it changes.
fn attempt(
    base: Arc<Base>,
    (real, maps, known): Given,
    component: Component,
    of: (String, u64),
) -> Trial {
    let check = |components: Arc<Components>| {
        let base = Base {
            components,
            ..(*base).clone()
        };
        let subject = Subject::of(Arc::new(base), maps.to_vec());
        subject.check()
    };
    let known = known.unwrap_or_else(|| Arc::new(check(real.clone()).problems));
    let itself = |reason: String| Found {
        map: of.0.clone(),
        item: Some(Item::Of(At::Map)),
        reason,
        error: true,
    };
    let wrong = component.problem();
    let file = real.file(component.id).unwrap_or_default().to_owned();
    let (components, wrong) = match real.with(&file, component) {
        Ok(components) => (Arc::new(components), wrong),
        Err(reason) => (real, wrong.or(Some(reason))),
    };
    let mut checked = check(components);
    let mut ways = Vec::new();
    for (key, map, people) in checked.strangers() {
        let searched = search(&map, &people);
        checked.problems.extend(searched.problems.iter().cloned());
        let doubts = gamedata::map::days::doubts(&key, &people, &searched.ways, &base.data.game);
        checked.problems.extend(doubts.into_iter().map(found_in));
        ways.push((key, searched.ways));
    }
    checked.problems.retain(|found| !known.contains(found));
    let own = wrong.map(itself).into_iter();
    checked.problems.splice(0..0, own);
    Trial {
        of,
        known,
        checked,
        ways,
    }
}

impl Store {
    /// A store of components. No one is open yet.
    pub fn bench(folder: &Path) -> Result<Self, String> {
        let mut store = Self::load(folder)?;
        let maps = std::mem::take(&mut store.docs);
        let maps = maps.into_iter().map(|doc| doc.draft).collect();
        let bench = Bench {
            maps: Arc::new(maps),
            real: store.base.components.clone(),
            core: AssetId::new_random(),
            known: None,
            open: String::new(),
            trial: None,
            trying: None,
        };
        store.set_core(&bench);
        store.bench = Some(bench);
        Ok(store)
    }

    fn set_core(&mut self, bench: &Bench) {
        let base = Arc::make_mut(&mut self.base);
        base.components = Arc::new(with_core(&bench.real, bench.core));
    }

    fn component_path(&self, bench: &Bench, id: AssetId) -> Option<PathBuf> {
        let folder = self.maps().join(gamedata::map::component::FOLDER);
        Some(folder.join(bench.real.file(id)?))
    }

    /// The component of a file as a small map. None: there is no such component.
    pub fn open_component(&mut self, path: &Path) -> Option<usize> {
        let mut bench = self.bench.take()?;
        let found = bench
            .real
            .iter()
            .find(|component| self.component_path(&bench, component.id).as_deref() == Some(path));
        let index = found.map(|component| {
            bench.open = component.id.to_string();
            self.by_key(&bench.open).unwrap_or_else(|| {
                let (map, card) = to_map(component, bench.core);
                let mut doc = Doc::new(path.to_owned(), Draft::new(map));
                doc.set_card(card);
                self.docs.push(doc);
                self.docs.len() - 1
            })
        });
        self.bench = Some(bench);
        index
    }

    /// The key of the one that is shown.
    pub fn open_at_bench(&self) -> Option<&str> {
        self.bench.as_ref().map(|bench| bench.open.as_str())
    }

    /// What is worked on, and the revision of it.
    fn component_now(&self, key: &str) -> Option<(Component, u64)> {
        let bench = self.bench.as_ref()?;
        let doc = self.docs.get(self.by_key(key)?)?;
        let was = bench.real.iter().find(|c| c.id.to_string() == key)?;
        let component = to_component(&doc.map, doc.card.as_deref()?, was, &bench.real);
        Some((component, doc.revision))
    }

    fn trial_of(&self, key: &str) -> Option<impl FnOnce() -> Trial> {
        let bench = self.bench.as_ref()?;
        let (component, revision) = self.component_now(key)?;
        let of = (key.to_owned(), revision);
        let given = (bench.real.clone(), bench.maps.clone(), bench.known.clone());
        let base = self.base.clone();
        Some(move || attempt(base, given, component, of))
    }

    /// All maps are checked beside the window a moment after a change. True while something
    /// is still to be waited for.
    pub fn keep_tried(&mut self, calm: bool) -> bool {
        let key = self.open_at_bench().unwrap_or_default().to_owned();
        let Some((_, revision)) = self.component_now(&key) else {
            return false;
        };
        let Some(bench) = &mut self.bench else {
            return false;
        };
        if let Some(trying) = &bench.trying {
            match trying.try_recv() {
                Ok(trial) => {
                    bench.known = Some(trial.known.clone());
                    self.checked = Some(trial.checked.clone());
                    bench.trial = Some(trial);
                    bench.trying = None;
                }
                Err(TryRecvError::Empty) => return true,
                Err(TryRecvError::Disconnected) => bench.trying = None,
            }
        }
        let tried = bench.trial.as_ref().map(|trial| &trial.of);
        if tried.is_some_and(|(of, at)| *of == key && *at == revision) {
            return false;
        }
        if !calm {
            return true;
        }
        let Some(trial) = self.trial_of(&key) else {
            return false;
        };
        let (give, take) = channel();
        std::thread::spawn(move || {
            let _ = give.send(trial());
        });
        if let Some(bench) = &mut self.bench {
            bench.trying = Some(take);
        }
        true
    }

    /// Writes a component, and the ways of the maps that it changes.
    pub fn save_component(&mut self, key: &str) -> Result<String, Vec<Found>> {
        let failed = |reason: String| {
            vec![Found {
                map: key.to_owned(),
                item: None,
                reason,
                error: true,
            }]
        };
        let missing = || failed("the component is not there any more".to_owned());
        let (component, revision) = self.component_now(key).ok_or_else(missing)?;
        let tried = self.bench.as_mut().and_then(|bench| {
            bench.trying = None;
            let trial = bench.trial.take();
            trial.filter(|trial| trial.of == (key.to_owned(), revision))
        });
        let trial = match tried {
            Some(trial) => trial,
            None => self.trial_of(key).ok_or_else(missing)?(),
        };
        self.checked = Some(trial.checked.clone());
        let wrong = trial.checked.problems.iter().filter(|found| found.error);
        let wrong: Vec<Found> = wrong.cloned().collect();
        if !wrong.is_empty() {
            if let Some(bench) = &mut self.bench {
                bench.trial = Some(trial);
            }
            return Err(wrong);
        }
        let Some(mut bench) = self.bench.take() else {
            return Err(missing());
        };
        let path = self.component_path(&bench, component.id);
        let mut written = Vec::new();
        let result = path.ok_or_else(missing).and_then(|path| {
            let mut write = |path: PathBuf, text: String| {
                let done = std::fs::write(&path, text);
                written.push(path.clone());
                done.map_err(|error| failed(format!("{}: {error}", path.display())))
            };
            write(path, component.to_text())?;
            for (map, ways) in &trial.ways {
                write(self.maps().join(format!("{map}.ways")), ways.to_text())?;
            }
            Ok(())
        });
        if result.is_ok() {
            let file = bench.real.file(component.id).unwrap_or_default().to_owned();
            if let Ok(real) = bench.real.with(&file, component) {
                bench.real = Arc::new(real);
            }
            for draft in Arc::make_mut(&mut bench.maps) {
                let ways = trial.ways.iter().find(|(key, _)| *key == draft.file.key);
                if let Some((_, ways)) = ways {
                    draft.ways = Some(ways.clone());
                }
            }
            // The maps are now what they were tried with.
            bench.known = None;
            self.set_core(&bench);
            if let Some(index) = self.by_key(key) {
                let doc = &mut self.docs[index];
                let (map, ground) = (doc.map.clone(), doc.ground.clone());
                doc.mark_saved(map, None, ground);
            }
            self.set_stamps(stamps(&self.folder));
        }
        self.bench = Some(bench);
        result?;
        let ways = match trial.ways.len() {
            0 => String::new(),
            _ => " The ways of the people around it were found again.".to_owned(),
        };
        Ok(format!("Saved.{ways}"))
    }

    /// Everything is read again; components with changes stay as they are.
    pub fn reload_bench(&mut self) -> Result<Vec<String>, String> {
        let fresh = Self::bench(&self.folder)?;
        let mut before = std::mem::replace(self, fresh);
        let mut kept = Vec::new();
        let core = before.bench.as_ref().map(|bench| bench.core);
        if let (Some(bench), Some(core)) = (&mut self.bench, core) {
            bench.core = core;
            bench.open = before
                .open_at_bench()
                .map(str::to_owned)
                .unwrap_or_default();
        }
        if let Some(bench) = self.bench.take() {
            self.set_core(&bench);
            for mut doc in before.docs.drain(..) {
                let known = bench.real.iter().find(|c| c.id.to_string() == doc.key());
                let Some(component) = known else { continue };
                let (map, card) = to_map(component, bench.core);
                // Its file may have another name now.
                if let Some(path) = self.component_path(&bench, component.id) {
                    doc.path = path;
                }
                if doc.changed() {
                    let same = **doc.saved() == map && doc.saved_card() == Some(&card);
                    if !same {
                        kept.push(doc.key().to_owned());
                    }
                } else if *doc.map != map || doc.card.as_deref() != Some(&card) {
                    let mut new = Doc::new(doc.path.clone(), Draft::new(map));
                    new.set_card(card);
                    (new.view, new.revision) = (doc.view, doc.revision + 1);
                    doc = new;
                }
                self.docs.push(doc);
            }
            self.bench = Some(bench);
        }
        Ok(kept)
    }

    /// The real maps, also at the bench.
    pub fn real_maps(&self) -> Vec<Draft> {
        match &self.bench {
            Some(bench) => bench.maps.to_vec(),
            None => self.docs.iter().map(Doc::as_draft).collect(),
        }
    }

    /// What a map is called. None: there is none with this key.
    pub fn map_name(&self, key: &str) -> Option<String> {
        if let Some(index) = self.by_key(key) {
            return Some(self.docs[index].map.name.clone());
        }
        let bench = self.bench.as_ref()?;
        let map = bench.maps.iter().find(|draft| draft.file.key == key)?;
        Some(map.file.name.clone())
    }

    pub fn map_file(&self, key: &str) -> Option<&MapFile> {
        if let Some(index) = self.by_key(key) {
            return Some(&self.docs[index].map);
        }
        let bench = self.bench.as_ref()?;
        let map = bench.maps.iter().find(|draft| draft.file.key == key)?;
        Some(&map.file)
    }
}

/// What a menu of the bench makes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Make {
    Box,
    Cylinder,
    Mark,
    Ground,
}

impl Maps {
    pub(super) fn is_bench(&self) -> bool {
        self.store.bench.is_some()
    }

    /// The component of a file is opened at the bench. False: it cannot be.
    pub(super) fn open_component(&mut self, path: &Path) -> bool {
        self.stop_walk();
        self.finish_change();
        if self.bench.is_none() {
            match Self::at_bench(&self.store.folder, self.assets.clone()) {
                Ok(bench) => self.bench = Some(Box::new(bench)),
                Err(problem) => {
                    self.note = format!("The components cannot be read: {problem}");
                    return false;
                }
            }
        }
        let Some(bench) = &mut self.bench else {
            return false;
        };
        if bench.store.open_component(path).is_none() {
            // It was made by somebody else a moment ago.
            bench.reload(false);
        }
        let Some(index) = bench.store.open_component(path) else {
            return false;
        };
        let doc = &bench.store.docs[index];
        if bench.open != doc.key() {
            bench.note = format!("Opened {}.", doc.map.name);
            bench.open = doc.key().to_owned();
            bench.ghost = None;
            // Where it is used is shown beside the list.
            if let Ok(id) = bench.open.parse() {
                bench.shelf.choose(id);
            }
        }
        self.go_to_bench(true);
        true
    }

    /// What is needed for the scene is there once, and goes along.
    pub(super) fn go_to_bench(&mut self, there: bool) {
        if self.is_at_bench == there {
            return;
        }
        self.is_at_bench = there;
        let Some(bench) = &mut self.bench else {
            return;
        };
        std::mem::swap(&mut self.workshop, &mut bench.workshop);
        std::mem::swap(&mut self.thumbs, &mut bench.thumbs);
        // What was saved on one side is read by the other at once.
        self.store.look_soon();
        bench.store.look_soon();
        bench.room = self.room;
    }

    fn at_bench(data: &Path, assets: Option<PathBuf>) -> Result<Self, String> {
        let store = Store::bench(data)?;
        let mut maps = Self::with(store, assets);
        maps.thumbs = None;
        maps.show.blocks = true;
        maps.show.spots = true;
        maps.show.portals = false;
        maps.snap.grid = 0.1;
        maps.tool = Tool::Move;
        Ok(maps)
    }

    pub(super) fn bench_tools(&mut self, ui: &mut Ui) {
        ui.menu_button("Add  +", |ui| {
            ui.set_min_width(190.0);
            for (make, name) in [
                (Make::Box, "Solid shape, a box"),
                (Make::Cylinder, "Solid shape, a cylinder"),
                (Make::Mark, "Mark"),
                (Make::Ground, "Ground without grass"),
            ] {
                let is_there = self.doc().is_some_and(|doc| !doc.map.bridges.is_empty());
                let can = make != Make::Ground || !is_there;
                if ui.add_enabled(can, egui::Button::new(name)).clicked() {
                    self.make(make);
                    ui.close();
                }
            }
        });
    }

    pub(super) fn make(&mut self, make: Make) {
        use super::acts::New;
        let at = self.view_middle();
        let new = match make {
            Make::Box => New::BoxWall,
            Make::Cylinder => New::RoundWall,
            Make::Mark => New::Spot,
            Make::Ground => New::Bridge,
        };
        let Some(doc) = self.doc() else { return };
        let entry = super::acts::new_entry(&self.store, &doc.map, new, [at.x, at.z], 0.0);
        let Some(mut entry) = entry else { return };
        if let Entry::Spot(spot) = &mut entry {
            let at = At::Spot(spot.id);
            spot.key = self.store.free_key(at, "work");
            spot.name.clear();
            "work".clone_into(&mut spot.doing);
        }
        let edit = gamedata::map::edit::add(&doc.map, entry);
        self.change(edit);
    }

    /// The fields of the component itself.
    pub(super) fn whole_component(&mut self, ui: &mut Ui, map: &MapFile) -> Option<MapEdit> {
        self.wrong(ui, Item::Of(At::Map));
        let (mut now, name, mut itself) = {
            let doc = self.doc()?;
            let card = doc.card.as_deref()?.clone();
            let name = doc.path.file_name().unwrap_or_default();
            let name = name.to_string_lossy().into_owned();
            (card, name, map.thing(CORE)?.clone())
        };
        let (before, was) = (now.clone(), itself.clone());
        let categories: std::collections::BTreeSet<String> = {
            let all = self.store.base.components.iter();
            let all = all.map(|c| c.category.clone());
            all.filter(|category| !category.is_empty()).collect()
        };
        card(ui, "Component", |ui| {
            let mut title = now.title.clone().unwrap_or_default();
            let usual = map_label(&name);
            words(ui, "Title", &mut title, &usual, &mut false);
            now.title = (!title.trim().is_empty()).then_some(title);
            field(ui, "File", |ui| ui.weak(name));
            let mut all: Vec<(String, String)> = categories
                .iter()
                .map(|category| (category.clone(), names::words(category)))
                .collect();
            all.sort_by(|a, b| a.1.cmp(&b.1));
            field(ui, "Category", |ui| {
                one_of(ui, "category", 200.0, &mut now.category, &all, "unknown");
            });
            let mounts = MOUNTS.map(|(key, name)| (key.to_owned(), name.to_owned()));
            field(ui, "Belongs", |ui| {
                one_of(ui, "mount", 200.0, &mut now.mount, &mounts, "unknown");
            });
        });
        card(ui, "What it is", |ui| {
            let words = ["Has a model", "Does something", "Moves in the wind"];
            does_and_moves(ui, &mut itself, &self.lists, words, (None, None, None));
        });
        if now != before {
            let tag = inspector::hash(("card", ui.memory(egui::Memory::focused)));
            if let Some(doc) = self.doc_mut() {
                doc.adjust_card(tag, now);
            }
            return None;
        }
        (itself != was).then(|| MapEdit {
            changed: vec![(At::Thing(CORE), Entry::Thing(itself))],
            ..MapEdit::default()
        })
    }

    /// The fields of a part, a solid shape or a mark.
    pub(super) fn of_component(
        &mut self,
        ui: &mut Ui,
        map: &MapFile,
        at: At,
        wish: &mut Option<Wish>,
    ) -> Option<MapEdit> {
        let before = map.entry(at)?;
        let mut entry = before.clone();
        ui.add_space(6.0);
        self.wrong(ui, Item::Of(at));
        tools(ui, false, false, wish);
        let store = &self.store;
        let key = &mut self.inspector.key;
        match &mut entry {
            Entry::Thing(e) => card(ui, "Part", |ui| {
                field(ui, "Component", |ui| {
                    let name = names::component(&store.base, e.is, &e.name);
                    if ui.link(name).clicked() {
                        *wish = Some(Wish::Component(e.is));
                    }
                });
                place(ui, "Place", &mut e.at);
                metres(ui, "Height", &mut e.lift, -100.0..=100.0);
                angle(ui, "Direction", &mut e.yaw);
                field(ui, "Size", |ui| {
                    number(ui, &mut e.scale, 0.01..=100.0, "");
                });
            }),
            Entry::Wall(one) => card(ui, "Solid shape", |ui| {
                solid(ui, one);
                when_stretched(ui, one);
            }),
            Entry::Spot(e) => card(ui, "Mark", |ui| {
                key_field(ui, key, at, &e.key, wish);
                let kinds = KINDS.map(|(key, name, _)| (key.to_owned(), name.to_owned()));
                field(ui, "Is a", |ui| {
                    if one_of(ui, "mark kind", 200.0, &mut e.doing, &kinds, "unknown") {
                        e.pose = match kind_of(e) {
                            MarkKind::Seat => Pose::Seat,
                            _ => Pose::Ground,
                        };
                    }
                });
                if let Some(at) = &mut e.at {
                    place(ui, "Place", at);
                    let at = *at;
                    angle(ui, "Looks to", &mut e.yaw);
                    inspector::beside(ui, at, &mut e.beside);
                }
            }),
            Entry::Bridge(e) => card(ui, "Ground without grass", |ui| {
                place(ui, "From", &mut e.min);
                place(ui, "To", &mut e.max);
            }),
            _ => {}
        }
        (entry != before).then(|| MapEdit {
            changed: vec![(at, entry)],
            ..MapEdit::default()
        })
    }
}

/// "old_mill.component" is shown as "Old mill" when it has no title.
fn map_label(file: &str) -> String {
    names::words(file.trim_end_matches(".component"))
}

/// What the sorts of entries are on a component.
pub fn kind(at: At) -> &'static str {
    match at {
        At::Thing(_) => "Part",
        At::Wall(_) => "Solid shape",
        At::Spot(_) => "Mark",
        _ => "Ground without grass",
    }
}

/// Waits so long after the last change.
pub fn is_calm(changed: Instant) -> bool {
    changed.elapsed() >= super::store::CALM
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_component_comes_back_as_it_was() {
        let folder = crate::stories::testing::data().join("maps/components");
        let all = Components::load(&folder).unwrap();
        let core = AssetId::new_random();
        for component in all.iter() {
            let (map, card) = to_map(component, core);
            let back = to_component(&map, &card, component, &all);
            assert_eq!(&back, &**component, "{}", component.name);
        }
    }
}
