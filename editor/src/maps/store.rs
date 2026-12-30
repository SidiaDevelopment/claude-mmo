//! All maps of the game with what they are checked against: reading, checking and saving
//! them. The checks and the search for ways run beside the window.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{channel, Receiver, Sender, TryRecvError};
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime};

use gamedata::map::component::Components;
use gamedata::map::days;
use gamedata::map::edit::next_id;
use gamedata::map::file::MapFile;
use gamedata::map::pictures::Pictures;
use gamedata::map::problem::{At, Problem};
use gamedata::map::resolve::RetiredIds;
use gamedata::map::ways::{fingerprint, Ways};
use gamedata::map::{Draft, MapFiles};
use gamedata::StoryFiles;
use gamedata::{GameData, MapDef, People, Registry};
use ids::{AreaId, Id, MapId, ObjectId, PersonId, SpotId};

use super::bench::{self, Bench};
use super::doc::{Doc, Item, State};
use super::fresh::{self, Wish};

/// How long nothing must have changed before all is checked again.
pub const CALM: Duration = Duration::from_millis(250);
/// The same where a check takes long.
const LONG: Duration = Duration::from_secs(4);
/// How often the files are looked at.
const LOOK: Duration = Duration::from_millis(1000);

/// What no change of a map changes.
#[derive(Clone)]
pub struct Base {
    pub data: GameData,
    pub components: Arc<Components>,
    pub retired: RetiredIds,
    pub stories: StoryFiles,
}

/// Something that is wrong with a map.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Found {
    /// The key of the map. Empty: it is about a story.
    pub map: String,
    /// What it is about. None: nothing on a map.
    pub item: Option<Item>,
    pub reason: String,
    /// The game would refuse the map.
    pub error: bool,
}

/// The ways that were found for a state of a map without writing them, to know whether
/// everybody gets everywhere.
pub struct Searched {
    fingerprint: String,
    pub ways: Ways,
    /// All of them, also those that are only warnings.
    pub problems: Vec<Found>,
    took: Duration,
}

/// The last ones of each map, by its key.
type AllSearched = HashMap<String, Arc<Searched>>;

/// All maps as they are at a moment.
pub struct Subject {
    base: Arc<Base>,
    maps: Vec<State>,
    searched: AllSearched,
    /// The sum of the revisions, to know which changes were looked at.
    revision: u64,
}

#[derive(Clone)]
pub struct Checked {
    pub revision: u64,
    /// How long it took.
    took: Duration,
    pub problems: Vec<Found>,
    /// The maps whose people have ways that were found for another state of it.
    pub stale: BTreeSet<String>,
    /// Those of them whose ways were not even searched yet, and for which state.
    unknown: BTreeMap<String, String>,
    people: Registry<People>,
    maps: Registry<MapDef>,
}

/// In plain words, without the names of the fields of a file.
fn plain(reason: &str) -> String {
    let words = [
        (
            "its number must be below `next`, the next free one",
            "its number is too high",
        ),
        (
            "needs either `at` or `of`, the number of a thing",
            "needs a place or an instance",
        ),
        (
            "needs either `at`, or `of` and `mark`: a thing and its mark",
            "needs a place, or an instance and one of its marks",
        ),
        ("min must be below max", "its size must be above 0"),
        ("there is no thing", "there is no instance"),
        ("look: ", ""),
    ];
    let mut plain = reason.to_owned();
    for (from, to) in words {
        plain = plain.replace(from, to);
    }
    plain
}

pub fn found_in(problem: Problem) -> Found {
    Found {
        map: problem.map,
        item: Some(Item::Of(problem.at)),
        reason: plain(&problem.reason),
        error: !problem.is_warning,
    }
}

/// Finds the ways of everybody on a map.
pub fn search(map: &MapDef, people: &People) -> Searched {
    let start = Instant::now();
    let (ways, problems) = collision::ways::find(map, people);
    Searched {
        fingerprint: ways.fingerprint.clone(),
        ways,
        problems: problems.into_iter().map(found_in).collect(),
        took: start.elapsed(),
    }
}

impl Checked {
    /// The maps whose ways nobody knows, with their people.
    pub fn strangers(&self) -> Vec<(String, MapDef, People)> {
        let unknown = self.unknown.keys().filter_map(|key| {
            let lives = self.maps.by_key(key).zip(self.people.by_key(key));
            lives.map(|(map, people)| (key.clone(), map.clone(), people.clone()))
        });
        unknown.collect()
    }
}

impl Subject {
    pub fn of(base: Arc<Base>, maps: Vec<State>) -> Self {
        Self {
            base,
            maps,
            searched: AllSearched::new(),
            revision: 0,
        }
    }

    pub fn check(&self) -> Checked {
        let start = Instant::now();
        let base = &self.base;
        let files = MapFiles {
            components: base.components.clone(),
            drafts: self.maps.iter().map(State::draft).collect(),
        };
        let resolved = base.data.check_maps(&files, &base.retired);
        let mut problems: Vec<Found> = resolved.problems.into_iter().map(found_in).collect();
        let data = GameData {
            maps: resolved.maps,
            people: resolved.people,
            ..base.data.clone()
        };
        let mut stories = base.stories.clone();
        stories.go_by(&data);
        let of_stories = stories.problems().into_iter();
        let of_stories = of_stories.filter(|problem| problem.problem.is_error());
        problems.extend(of_stories.map(|problem| Found {
            map: String::new(),
            item: None,
            reason: format!("The story {problem}"),
            error: true,
        }));
        let mut stale = BTreeSet::new();
        let mut unknown = BTreeMap::new();
        for draft in &files.drafts {
            let key = &draft.file.key;
            let Some((map, people)) = data.maps.by_key(key).zip(data.people.by_key(key)) else {
                continue;
            };
            let print = fingerprint(map, people);
            let whole = Some(Item::Of(At::Map));
            let broken = problems
                .iter()
                .any(|found| found.error && found.map == *key && found.item == whole);
            let mut ways = draft.ways.as_ref().filter(|ways| ways.fingerprint == print);
            if ways.is_none() {
                stale.insert(key.clone());
                match self.searched.get(key).filter(|s| s.fingerprint == print) {
                    Some(searched) => {
                        problems.extend(searched.problems.iter().cloned());
                        ways = Some(&searched.ways);
                    }
                    // Where the map itself is wrong nobody gets anywhere.
                    None if broken => {}
                    None => {
                        unknown.insert(key.clone(), print);
                    }
                }
            }
            if let Some(ways) = ways {
                let doubts = days::doubts(key, people, ways, &data.game);
                problems.extend(doubts.into_iter().map(found_in));
            }
        }
        Checked {
            revision: self.revision,
            took: start.elapsed(),
            problems,
            stale,
            unknown,
            people: data.people,
            maps: data.maps,
        }
    }
}

/// One map without the others, on any thread: as the game would have it, and its people.
pub fn define(base: &Base, draft: Draft) -> Option<(MapDef, Option<People>)> {
    let key = draft.file.key.clone();
    let files = MapFiles {
        components: base.components.clone(),
        drafts: vec![draft],
    };
    let resolved = base.data.check_maps(&files, &base.retired);
    let people = resolved.people.by_key(&key).cloned();
    let map = resolved.maps.by_key(&key).cloned()?;
    Some((map, people))
}

/// What saving came to.
#[derive(Default)]
pub struct Outcome {
    /// What is in the files now.
    written: Vec<State>,
    /// Numbers that nothing may have any more, which are in their file now.
    areas: Vec<AreaId>,
    objects: Vec<ObjectId>,
    /// Why nothing was written, or not all.
    wrong: Vec<Found>,
    /// How long the ways took, if some had to be found.
    took: Option<Duration>,
    stamps: Stamps,
}

/// What is to be saved.
pub struct Order {
    /// All maps as they will be on the disk afterwards.
    after: Subject,
    /// And as they are there now.
    before: Subject,
    /// Those that are written, and their files.
    files: BTreeMap<String, PathBuf>,
    folder: PathBuf,
}

impl Order {
    /// Checks all maps, finds the ways that are needed, and writes what may be written.
    /// `tell`: what is being done.
    pub fn run(mut self, tell: impl Fn(String)) -> Outcome {
        let is_written = |key: &String| self.files.contains_key(key);
        for state in &mut self.after.maps {
            if is_written(&state.map.key) {
                Arc::make_mut(&mut state.map).refresh_labels(&self.after.base.components);
            }
        }
        tell("Checking all maps…".to_owned());
        let checked = self.after.check();
        let mut wrong: Vec<Found> = checked
            .problems
            .iter()
            .filter(|p| p.error)
            .cloned()
            .collect();
        if wrong.iter().any(|found| !is_written(&found.map)) {
            // What was wrong elsewhere before is no reason not to save this map.
            let known = self.before.check().problems;
            wrong.retain(|found| is_written(&found.map) || !known.contains(found));
        }
        let mut outcome = Outcome::default();
        let mut ready = Vec::new();
        for state in &self.after.maps {
            let key = &state.map.key;
            if !is_written(key) {
                continue;
            }
            let mut state = state.clone();
            let lives = checked.maps.by_key(key).zip(checked.people.by_key(key));
            if let Some((map, people)) = lives.filter(|_| wrong.is_empty()) {
                if checked.stale.contains(key) {
                    // Mostly they were already searched while the map was changed.
                    let known = self.after.searched.get(key);
                    let known = known.filter(|_| !checked.unknown.contains_key(key));
                    let searched = known.cloned().unwrap_or_else(|| {
                        tell(format!("Finding the ways of the people of {}…", map.name));
                        Arc::new(search(map, people))
                    });
                    outcome.took = Some(outcome.took.unwrap_or_default() + searched.took);
                    let errors = searched.problems.iter().filter(|p| p.error);
                    wrong.extend(errors.cloned());
                    // The game must be able to read what is written.
                    if let Err(reason) = people.clone().walk(map, &searched.ways) {
                        wrong.push(Found {
                            map: key.clone(),
                            item: Some(Item::Of(At::Map)),
                            reason,
                            error: true,
                        });
                    }
                    state.ways = Some(Arc::new(searched.ways.clone()));
                }
            }
            ready.push(state);
        }
        outcome.wrong = wrong;
        if !outcome.wrong.is_empty() {
            return outcome;
        }
        for state in ready {
            tell(format!("Writing {}…", state.map.name));
            if let Err(reason) = self.write(&state, &mut outcome) {
                outcome.wrong = vec![failed(reason)];
                break;
            }
            outcome.written.push(state);
        }
        outcome.stamps = stamps(&self.folder);
        outcome
    }

    fn write(&self, state: &State, outcome: &mut Outcome) -> Result<(), String> {
        let State { map, ways, ground } = state;
        let was = self.before.maps.iter().find(|was| was.map.key == map.key);
        let (Some(was), Some(path)) = (was, self.files.get(&map.key)) else {
            return Err(format!("{} is not there any more", map.key));
        };
        let failed = |path: &Path, e: std::io::Error| format!("{}: {e}", path.display());
        // The numbers of what is gone come first: a file with a number too many there is
        // refused, one with a number too few is not.
        let gone = |old: Vec<u16>, new: Vec<u16>| -> Vec<u16> {
            old.into_iter().filter(|id| !new.contains(id)).collect()
        };
        let areas = |map: &MapFile| map.areas.iter().map(|a| a.id.0).collect();
        let objects = |map: &MapFile| map.objects.iter().map(|o| o.id.0).collect();
        let areas = gone(areas(&was.map), areas(map));
        let objects = gone(objects(&was.map), objects(map));
        if !areas.is_empty() || !objects.is_empty() {
            let list = self.folder.join("retired.toml");
            let mut text = std::fs::read_to_string(&list).map_err(|e| failed(&list, e))?;
            for (kind, numbers) in [(AreaId::KIND, &areas), (ObjectId::KIND, &objects)] {
                for number in numbers {
                    text = crate::files::retire(&text, kind, *number)
                        .map_err(|e| format!("{}: {e}", list.display()))?;
                }
            }
            std::fs::write(&list, text).map_err(|e| failed(&list, e))?;
            outcome.areas.extend(areas.into_iter().map(AreaId));
            outcome.objects.extend(objects.into_iter().map(ObjectId));
        }
        if !was.ground.changes(ground).is_empty() {
            let folder = path.parent().unwrap_or(&self.folder);
            ground.write(&was.ground, folder, &map.key, map.terrain.as_ref())?;
        }
        std::fs::write(path, map.to_text()).map_err(|e| failed(path, e))?;
        if let Some(ways) = ways {
            let path = path.with_extension("ways");
            let text = ways.to_text();
            if std::fs::read_to_string(&path).ok().as_ref() != Some(&text) {
                std::fs::write(&path, text).map_err(|e| failed(&path, e))?;
            }
        }
        Ok(())
    }
}

enum Report {
    Doing(String),
    Done(Box<Outcome>),
}

/// Saving goes on beside the window.
struct Saving {
    reports: Receiver<Report>,
    doing: String,
}

type Sources = (Base, Vec<Draft>);

/// What reading the files again came to: the maps, each with whether it is as it was known
/// here.
type Read = Result<(Base, Vec<(Draft, bool)>), String>;

/// The files are read again beside the window.
struct Reading {
    read: Receiver<Read>,
    /// A new map that is made before.
    made: Option<Wish>,
    outside: Outside,
}

/// What somebody else has changed besides maps and tables.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Outside {
    pub components: bool,
    /// The ground of a map.
    pub pictures: bool,
}

pub type Stamps = HashMap<PathBuf, (Option<SystemTime>, u64)>;

pub struct Store {
    /// The folder of the game data.
    pub folder: PathBuf,
    pub base: Arc<Base>,
    pub docs: Vec<Doc>,
    /// Some: the docs are components, see [`super::bench`].
    pub bench: Option<Bench>,
    pub checked: Option<Checked>,
    checking: Option<Receiver<Checked>>,
    searched: AllSearched,
    /// The ways of a map are being found, for this state of it.
    searching: Option<(String, Receiver<Searched>)>,
    saving: Option<Saving>,
    /// The maps are to be checked again though nobody changed them.
    look_again: bool,
    /// When a map was last changed, and what the sum of the revisions was then.
    changed: (Instant, u64),
    stamps: Stamps,
    looked: Instant,
    reading: Option<Reading>,
}

fn sources(folder: &Path) -> Result<Sources, String> {
    let sources = GameData::load_maps_to_repair(folder).map_err(|e| e.to_string())?;
    let base = Base {
        data: sources.data,
        components: sources.files.components,
        retired: sources.retired,
        stories: sources.stories,
    };
    Ok((base, sources.files.drafts))
}

impl Store {
    pub fn load(folder: &Path) -> Result<Self, String> {
        let (base, drafts) = sources(folder)?;
        let mut store = Self {
            folder: folder.to_owned(),
            base: Arc::new(base),
            docs: Vec::new(),
            bench: None,
            checked: None,
            checking: None,
            searched: AllSearched::new(),
            searching: None,
            saving: None,
            look_again: false,
            changed: (Instant::now(), 0),
            stamps: Stamps::new(),
            looked: Instant::now(),
            reading: None,
        };
        let docs = drafts.into_iter().map(|draft| store.doc(draft));
        store.docs = docs.collect();
        store.stamps = stamps(folder);
        Ok(store)
    }

    /// The same maps as they are in their files.
    pub fn as_read(&self) -> Self {
        let mut store = Self {
            folder: self.folder.clone(),
            base: self.base.clone(),
            docs: Vec::new(),
            bench: None,
            checked: None,
            checking: None,
            searched: AllSearched::new(),
            searching: None,
            saving: None,
            look_again: false,
            changed: (Instant::now(), 0),
            stamps: self.stamps.clone(),
            looked: Instant::now(),
            reading: None,
        };
        let docs = (self.docs.iter()).map(|doc| Doc::of(doc.path.clone(), doc.in_file()));
        store.docs = docs.collect();
        store
    }

    fn doc(&self, draft: Draft) -> Doc {
        let path = self.maps().join(format!("{}.map", draft.file.key));
        Doc::new(path, draft)
    }

    pub fn maps(&self) -> PathBuf {
        self.folder.join("maps")
    }

    pub fn by_path(&self, path: &Path) -> Option<usize> {
        self.docs.iter().position(|doc| doc.path == path)
    }

    pub fn by_key(&self, key: &str) -> Option<usize> {
        self.docs.iter().position(|doc| doc.key() == key)
    }

    pub fn revision(&self) -> u64 {
        self.docs.iter().map(|doc| doc.revision).sum()
    }

    /// All maps as they are worked on.
    fn now(&self) -> Subject {
        Subject {
            base: self.base.clone(),
            maps: self.docs.iter().map(Doc::state).collect(),
            searched: self.searched.clone(),
            revision: self.revision(),
        }
    }

    /// Checks all maps again a moment after the last change. Call it every frame. True
    /// while something is still to be waited for.
    pub fn keep_checked(&mut self) -> bool {
        let revision = self.revision();
        if self.changed.1 != revision {
            self.changed = (Instant::now(), revision);
        }
        if self.bench.is_some() {
            return self.keep_tried(bench::is_calm(self.changed.0));
        }
        if let Some(checking) = &self.checking {
            match checking.try_recv() {
                Ok(checked) => {
                    self.checked = Some(checked);
                    self.checking = None;
                }
                Err(TryRecvError::Empty) => return true,
                Err(TryRecvError::Disconnected) => self.checking = None,
            }
        }
        if let Some((key, searching)) = &self.searching {
            match searching.try_recv() {
                Ok(searched) => {
                    self.searched.insert(key.clone(), Arc::new(searched));
                    self.searching = None;
                    // What was found out is part of what is wrong with the maps.
                    self.look_again = true;
                }
                Err(TryRecvError::Empty) => {}
                Err(TryRecvError::Disconnected) => {
                    // Not again and again.
                    if let Some(checked) = &mut self.checked {
                        checked.unknown.remove(key);
                    }
                    self.searching = None;
                }
            }
        }
        let known = self.checked.as_ref().map(|checked| checked.revision);
        if known == Some(revision) && !self.look_again {
            return self.search_ways();
        }
        // Checking large maps takes a while: not after each of many changes.
        let took = self.checked.as_ref().map(|checked| checked.took);
        let calm = took.map(|took| (took * 2).clamp(CALM, LONG));
        if calm.is_some_and(|calm| self.changed.0.elapsed() < calm) {
            return true;
        }
        self.look_again = false;
        let subject = self.now();
        let (give, take) = channel();
        std::thread::spawn(move || {
            // Nobody waits for it any more if the window is gone.
            let _ = give.send(subject.check());
        });
        self.checking = Some(take);
        true
    }

    /// Finds the ways of a map that nobody knows yet, one map after the other. True while
    /// that goes on.
    fn search_ways(&mut self) -> bool {
        if self.searching.is_some() {
            return true;
        }
        let Some(checked) = &self.checked else {
            return false;
        };
        let Some((key, map, people)) = checked.strangers().into_iter().next() else {
            return false;
        };
        // Where that takes long it waits until one has stopped for a while.
        let took = self.searched.get(&key).map(|searched| searched.took);
        if took.is_some_and(|took| self.changed.0.elapsed() < took.min(LONG)) {
            return true;
        }
        let (give, take) = channel();
        std::thread::spawn(move || {
            let _ = give.send(search(&map, &people));
        });
        self.searching = Some((key, take));
        true
    }

    /// Whether the ways of a map are being found just now.
    pub fn is_searching(&self, key: &str) -> bool {
        self.searching.as_ref().is_some_and(|(of, _)| of == key)
    }

    /// The people of a map with the ways that were found last, which may be a moment older
    /// than the map.
    pub fn walkers(&self, key: &str) -> Option<(&People, &Ways)> {
        let checked = self.checked.as_ref()?;
        let people = checked.people.by_key(key)?;
        let own = self.docs.get(self.by_key(key)?)?.ways.as_deref();
        let searched = self.searched.get(key).map(|searched| &searched.ways);
        let ways = if checked.stale.contains(key) {
            searched.or(own)
        } else {
            own
        };
        Some((people, ways?))
    }

    /// The same at once.
    #[cfg(test)]
    pub fn check_now(&mut self) -> &Checked {
        (self.checking, self.searching) = (None, None);
        let mut checked = self.now().check();
        if !checked.unknown.is_empty() {
            for key in checked.unknown.keys() {
                let lives = checked.maps.by_key(key).zip(checked.people.by_key(key));
                if let Some((map, people)) = lives {
                    let searched = Arc::new(search(map, people));
                    self.searched.insert(key.clone(), searched);
                }
            }
            checked = self.now().check();
        }
        self.look_again = false;
        self.checked.insert(checked)
    }

    fn order(&self, keys: Vec<String>) -> Order {
        let maps = |after: bool| {
            let maps = self.docs.iter().map(|doc| {
                if after && keys.iter().any(|key| key == doc.key()) {
                    doc.state()
                } else {
                    doc.in_file()
                }
            });
            Subject {
                base: self.base.clone(),
                maps: maps.collect(),
                searched: self.searched.clone(),
                revision: 0,
            }
        };
        let docs = self.docs.iter();
        let written = docs.filter(|doc| keys.iter().any(|key| key == doc.key()));
        Order {
            after: maps(true),
            before: maps(false),
            files: written
                .map(|doc| (doc.key().to_owned(), doc.path.clone()))
                .collect(),
            folder: self.folder.clone(),
        }
    }

    /// Begins to save these maps. False if that is going on already.
    pub fn save(&mut self, keys: Vec<String>) -> bool {
        if self.doing().is_some() || keys.is_empty() || self.bench.is_some() {
            return false;
        }
        let order = self.order(keys);
        let (give, take): (Sender<Report>, _) = channel();
        std::thread::spawn(move || {
            let tell = give.clone();
            let outcome = order.run(|doing| {
                let _ = tell.send(Report::Doing(doing));
            });
            let _ = give.send(Report::Done(Box::new(outcome)));
        });
        self.saving = Some(Saving {
            reports: take,
            doing: "Checking all maps…".to_owned(),
        });
        true
    }

    /// Saves them and waits for it.
    pub fn save_now(&mut self, keys: Vec<String>) -> Result<String, Vec<Found>> {
        if self.bench.is_some() {
            let mut said = String::new();
            for key in keys {
                said = self.save_component(&key)?;
            }
            return Ok(said);
        }
        self.saving = None;
        let outcome = self.order(keys).run(|_| {});
        self.wrote(outcome)
    }

    /// What is being done for saving.
    pub fn doing(&self) -> Option<&str> {
        let saving = self.saving.as_ref().map(|saving| saving.doing.as_str());
        saving.or(self.reading.as_ref().map(|reading| match reading.made {
            Some(_) => "Making the map…",
            None => "Reading the maps…",
        }))
    }

    /// Goes on with saving. Some: it has ended, with what is to be said about it, or
    /// with why nothing was written.
    pub fn keep_saving(&mut self) -> Option<Result<String, Vec<Found>>> {
        let saving = self.saving.as_mut()?;
        loop {
            match saving.reports.try_recv() {
                Ok(Report::Doing(doing)) => saving.doing = doing,
                Ok(Report::Done(outcome)) => {
                    self.saving = None;
                    return Some(self.wrote(*outcome));
                }
                Err(TryRecvError::Empty) => return None,
                Err(TryRecvError::Disconnected) => {
                    self.saving = None;
                    return Some(Err(vec![failed("Checking the maps failed.".to_owned())]));
                }
            }
        }
    }

    /// The files are written: the maps go on from there.
    fn wrote(&mut self, outcome: Outcome) -> Result<String, Vec<Found>> {
        let mut names = Vec::new();
        for state in outcome.written {
            if let Some(index) = self.by_key(&state.map.key) {
                names.push(state.map.name.clone());
                self.docs[index].mark_saved(state);
            }
        }
        if !outcome.areas.is_empty() || !outcome.objects.is_empty() {
            let retired = &mut Arc::make_mut(&mut self.base).retired;
            retired.areas.extend(outcome.areas);
            retired.objects.extend(outcome.objects);
        }
        if !outcome.stamps.is_empty() {
            self.stamps = outcome.stamps;
        }
        if !outcome.wrong.is_empty() {
            return Err(outcome.wrong);
        }
        // What stories can name is another now, also for what is checked next.
        self.checked = None;
        let ways = outcome.took.map(|took| {
            let took = took.as_secs_f32();
            format!(" The ways of the people were found again in {took:.1} s.")
        });
        Ok(format!(
            "Saved {}.{}",
            names.join(", "),
            ways.unwrap_or_default()
        ))
    }

    /// The files are looked at in the next picture.
    pub fn look_soon(&mut self) {
        self.looked = Instant::now().checked_sub(LOOK).unwrap_or(self.looked);
    }

    pub fn set_stamps(&mut self, stamps: Stamps) {
        self.stamps = stamps;
    }

    /// Whether files of the maps were changed by somebody else, and what kind. Looks now
    /// and then.
    pub fn changed_outside(&mut self) -> Option<Outside> {
        if self.doing().is_some() || self.looked.elapsed() < LOOK {
            return None;
        }
        self.looked = Instant::now();
        let now = stamps(&self.folder);
        let before = std::mem::replace(&mut self.stamps, now);
        let gone = before
            .keys()
            .filter(|path| !self.stamps.contains_key(*path));
        let changed = self.stamps.iter();
        let changed = changed.filter(|(path, stamp)| before.get(*path) != Some(*stamp));
        let paths: Vec<&PathBuf> = changed.map(|(path, _)| path).chain(gone).collect();
        let any = |ending: &str| {
            let is = |path: &&PathBuf| path.extension().is_some_and(|e| e == ending);
            paths.iter().any(is)
        };
        (!paths.is_empty()).then(|| Outside {
            components: any("component"),
            pictures: any("png"),
        })
    }

    /// Reads everything again. Maps with changes that are not saved stay as they are, and
    /// their keys are given back if their file is another one now, unless `all`.
    pub fn reload(&mut self, all: bool) -> Result<Vec<String>, String> {
        if self.bench.is_some() {
            return self.reload_bench();
        }
        self.reading = None;
        let (base, drafts) = sources(&self.folder)?;
        let drafts = drafts.into_iter().map(|draft| {
            let known = self.by_key(&draft.file.key).map(|i| self.docs[i].in_file());
            let same = known.is_some_and(|known| is_same(&known, &draft));
            (draft, same)
        });
        let drafts = drafts.collect();
        Ok(self.take_read(base, drafts, all))
    }

    /// The same beside the window, see [`Self::keep_reading`]. `made`: a map that is made
    /// before. At the bench it is waited for.
    pub fn read_again(&mut self, made: Option<(MapId, Wish)>, outside: Outside) {
        let known: Vec<State> = self.docs.iter().map(Doc::in_file).collect();
        let folder = self.folder.clone();
        let maps = self.maps();
        let (give, read) = channel();
        let wish = made.as_ref().map(|(_, wish)| wish.clone());
        std::thread::spawn(move || {
            let made = made.map_or(Ok(()), |(id, wish)| fresh::make(&maps, id, &wish));
            let read = made.and_then(|()| sources(&folder)).map(|(base, drafts)| {
                let drafts = drafts.into_iter().map(|draft| {
                    let known = known.iter().find(|known| known.map.key == draft.file.key);
                    let same = known.is_some_and(|known| is_same(known, &draft));
                    (draft, same)
                });
                (base, drafts.collect())
            });
            let _ = give.send(read);
        });
        self.reading = Some(Reading {
            read,
            made: wish,
            outside,
        });
    }

    /// Some: the files were read, with what was made or changed outside, and the keys as of
    /// [`Self::reload`]. `wait`: until then.
    #[allow(clippy::type_complexity)]
    pub fn keep_reading(
        &mut self,
        wait: bool,
    ) -> Option<(Option<Wish>, Outside, Result<Vec<String>, String>)> {
        let reading = self.reading.as_ref()?;
        let read = if wait {
            reading.read.recv().map_err(|_| TryRecvError::Disconnected)
        } else {
            reading.read.try_recv()
        };
        let read = match read {
            Err(TryRecvError::Empty) => return None,
            Err(TryRecvError::Disconnected) => Err("Reading the maps failed.".to_owned()),
            Ok(read) => read,
        };
        let Reading { made, outside, .. } = self.reading.take()?;
        let kept = read.map(|(base, drafts)| self.take_read(base, drafts, false));
        Some((made, outside, kept))
    }

    fn take_read(&mut self, base: Base, drafts: Vec<(Draft, bool)>, all: bool) -> Vec<String> {
        self.base = Arc::new(base);
        let mut before = std::mem::take(&mut self.docs);
        let mut kept = Vec::new();
        for (draft, is_same) in drafts {
            let index = before.iter().position(|doc| doc.key() == draft.file.key);
            let old = index.map(|index| before.swap_remove(index));
            let doc = match old {
                None => self.doc(draft),
                Some(mut old) if is_same => {
                    // Its ways may be others.
                    old.ways = draft.ways.map(Arc::new);
                    old.revision += 1;
                    old
                }
                Some(old) if old.changed() && !all => {
                    kept.push(old.key().to_owned());
                    old
                }
                Some(old) => {
                    let mut doc = self.doc(draft);
                    doc.view = old.view;
                    doc.revision = old.revision + 1;
                    doc.chosen = old.chosen;
                    doc.prune();
                    doc
                }
            };
            self.docs.push(doc);
        }
        self.checked = None;
        // That is known now, also what was written by the editor itself.
        self.stamps = stamps(&self.folder);
        kept
    }

    /// All states of all maps that somebody can still come back to.
    fn states(&self) -> impl Iterator<Item = &Arc<MapFile>> {
        self.docs.iter().flat_map(Doc::states)
    }

    pub fn free_area(&self) -> Option<AreaId> {
        let used = self.states().flat_map(|map| map.areas.iter().map(|a| a.id));
        next_id(used.chain(self.base.retired.areas.iter().copied()))
    }

    pub fn free_object(&self) -> Option<ObjectId> {
        let used = self
            .states()
            .flat_map(|map| map.objects.iter().map(|o| o.id));
        next_id(used.chain(self.base.retired.objects.iter().copied()))
    }

    pub fn free_spot(&self) -> Option<SpotId> {
        let used = self.states().flat_map(|map| {
            let gone = map.retired.spots.iter().copied();
            map.spots.iter().map(|s| s.id).chain(gone)
        });
        next_id(used)
    }

    pub fn free_person(&self) -> Option<PersonId> {
        let used = self.states().flat_map(|map| {
            let gone = map.retired.people.iter().copied();
            map.people.iter().map(|p| p.id).chain(gone)
        });
        next_id(used)
    }

    pub fn free_map(&self) -> Option<MapId> {
        let used = self.docs.iter().map(|doc| doc.map.id);
        next_id(used.chain(self.base.retired.maps.iter().copied()))
    }

    /// Whether something of the same kind has this key, on any map.
    pub fn is_taken(&self, at: At, key: &str) -> bool {
        // The marks of a component are only known on it.
        let open = self.open_at_bench();
        let docs = self.docs.iter();
        let mut docs = docs.filter(|doc| open.is_none_or(|open| open == doc.key()));
        docs.any(|doc| {
            let map = &doc.map;
            match at {
                At::Area(_) => map.areas.iter().any(|a| a.key == key),
                At::Object(_) => map.objects.iter().any(|o| o.key == key),
                At::Spot(_) => map.spots.iter().any(|s| s.key == key),
                At::Person(_) => map.people.iter().any(|p| p.key == key),
                _ => false,
            }
        })
    }

    /// "yard", "yard_2", ...: one that nothing of its kind has yet.
    pub fn free_key(&self, at: At, wanted: &str) -> String {
        let bare = wanted.trim_end_matches(|c: char| c.is_ascii_digit() || c == '_');
        let bare = if bare.is_empty() { "new" } else { bare };
        let mut names = (2..).map(|n| format!("{bare}_{n}"));
        if !self.is_taken(at, wanted) {
            return wanted.to_owned();
        }
        names
            .find(|name| !self.is_taken(at, name))
            .unwrap_or_default()
    }

    /// The stories that would break without this, in words.
    pub fn stories_with(&self, at: At, map: &MapFile) -> Vec<String> {
        if self.bench.is_some() {
            return Vec::new();
        }
        let mut stories = self.base.stories.clone();
        // As the maps are now: a key that was given today is known as well.
        if let Some(checked) = &self.checked {
            let data = GameData {
                maps: checked.maps.clone(),
                people: checked.people.clone(),
                ..self.base.data.clone()
            };
            stories.go_by(&data);
        }
        let needed = match at {
            At::Area(id) => map.areas.iter().find(|a| a.id == id).map(|a| &a.key),
            At::Object(id) => map.objects.iter().find(|o| o.id == id).map(|o| &o.key),
            At::Spot(id) => map.spots.iter().find(|s| s.id == id).map(|s| &s.key),
            At::Person(id) => map.people.iter().find(|p| p.id == id).map(|p| &p.key),
            At::Npc(i) => return self.stories_with_npc(stories, map, i),
            _ => None,
        };
        let problems = needed.map(|key| gamedata::map::uses::in_stories(&stories, at, key));
        files_of(problems.unwrap_or_default())
    }

    /// An NPC is known without a place, but nobody can talk to one that stands nowhere.
    fn stories_with_npc(&self, stories: StoryFiles, map: &MapFile, i: usize) -> Vec<String> {
        let Some(npc) = map.npcs.get(i).map(|npc| npc.npc.as_str()) else {
            return Vec::new();
        };
        let places = self.docs.iter().map(|doc| {
            let npcs = doc.map.npcs.iter();
            npcs.filter(|placed| placed.npc == npc).count()
        });
        if places.sum::<usize>() > 1 {
            return Vec::new();
        }
        let before = stories.problems();
        let mut without = stories;
        without.names.npcs.remove(npc);
        let mut after = without.problems();
        after.retain(|problem| problem.problem.is_error() && !before.contains(problem));
        files_of(after)
    }
}

/// Whether a map is on the disk as it was read or written here.
fn is_same(known: &State, disk: &Draft) -> bool {
    *known.map == disk.file && known.ground.changes(&Pictures::of(disk)).is_empty()
}

/// The stories among problems, each once, as people call them.
fn files_of(problems: Vec<gamedata::StoryProblem>) -> Vec<String> {
    let files = problems.into_iter().map(|problem| problem.file);
    let files: BTreeSet<String> = files.collect();
    let named = files.into_iter().map(|file| {
        let bare = file.trim_end_matches(".json");
        match bare.strip_prefix("pieces/") {
            Some(piece) => format!("the piece {}", piece.replace('_', " ")),
            None => format!("the story {}", bare.replace('_', " ")),
        }
    });
    named.collect()
}

fn failed(reason: String) -> Found {
    Found {
        map: String::new(),
        item: None,
        reason,
        error: true,
    }
}

/// When each file that the maps depend on was changed.
pub fn stamps(folder: &Path) -> Stamps {
    fn read(folder: &Path, depth: usize, into: &mut Stamps) {
        for entry in std::fs::read_dir(folder).into_iter().flatten().flatten() {
            let Ok(meta) = entry.metadata() else {
                continue;
            };
            let path = entry.path();
            if meta.is_dir() {
                if depth > 0 {
                    read(&path, depth - 1, into);
                }
            } else {
                into.insert(path, (meta.modified().ok(), meta.len()));
            }
        }
    }
    let mut stamps = Stamps::new();
    read(folder, 0, &mut stamps);
    read(&folder.join("maps"), 4, &mut stamps);
    read(&folder.join("stories"), 3, &mut stamps);
    stamps
}
