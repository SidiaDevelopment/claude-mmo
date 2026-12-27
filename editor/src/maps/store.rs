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
use super::doc::{Doc, Item};

/// How long nothing must have changed before all is checked again.
pub const CALM: Duration = Duration::from_millis(250);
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
    drafts: Vec<Draft>,
    searched: AllSearched,
    /// The sum of the revisions, to know which changes were looked at.
    revision: u64,
}

#[derive(Clone)]
pub struct Checked {
    pub revision: u64,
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
    pub fn of(base: Arc<Base>, drafts: Vec<Draft>) -> Self {
        Self {
            base,
            drafts,
            searched: AllSearched::new(),
            revision: 0,
        }
    }

    fn files(&self) -> MapFiles {
        MapFiles {
            components: self.base.components.clone(),
            drafts: self.drafts.clone(),
        }
    }

    pub fn check(&self) -> Checked {
        let base = &self.base;
        let resolved = base.data.check_maps(&self.files(), &base.retired);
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
        for draft in &self.drafts {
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
            problems,
            stale,
            unknown,
            people: data.people,
            maps: data.maps,
        }
    }
}

/// One map without the others, on any thread.
pub struct Alone {
    base: Arc<Base>,
    draft: Draft,
}

impl Alone {
    /// The map as the game would have it, and its people. Takes some hundredths of a second.
    pub fn define(self) -> Option<(MapDef, Option<People>)> {
        let key = self.draft.file.key.clone();
        let files = MapFiles {
            components: self.base.components.clone(),
            drafts: vec![self.draft],
        };
        let resolved = self.base.data.check_maps(&files, &self.base.retired);
        let people = resolved.people.by_key(&key).cloned();
        let map = resolved.maps.by_key(&key).cloned()?;
        Some((map, people))
    }
}

/// A map that may be written.
pub struct Ready {
    pub map: Arc<MapFile>,
    pub ways: Option<Ways>,
    pub ground: Pictures,
}

/// What saving came to.
pub struct Outcome {
    /// Err: why nothing may be written.
    pub ready: Result<Vec<Ready>, Vec<Found>>,
    /// How long the ways took, if some had to be found.
    pub took: Option<Duration>,
}

/// What is to be saved.
pub struct Order {
    /// All maps as they will be on the disk afterwards.
    after: Subject,
    /// And as they are there now.
    before: Subject,
    /// The keys of those that are written.
    keys: Vec<String>,
}

impl Order {
    /// Checks all maps and finds the ways that are needed. `tell`: what is being done.
    pub fn run(mut self, tell: impl Fn(String)) -> Outcome {
        for draft in &mut self.after.drafts {
            if self.keys.contains(&draft.file.key) {
                draft.file.refresh_labels(&self.after.base.components);
            }
        }
        tell("Checking all maps…".to_owned());
        let checked = self.after.check();
        // What was wrong elsewhere before is no reason not to save this map.
        let known = self.before.check().problems;
        let wrong = checked.problems.iter().filter(|found| {
            found.error && (self.keys.contains(&found.map) || !known.contains(found))
        });
        let mut wrong: Vec<Found> = wrong.cloned().collect();
        let mut ready = Vec::new();
        let mut took = None;
        let after = std::mem::take(&mut self.after.drafts);
        for draft in after
            .into_iter()
            .filter(|d| self.keys.contains(&d.file.key))
        {
            let key = draft.file.key.clone();
            let mut ways = draft.ways;
            let lives = checked.maps.by_key(&key).zip(checked.people.by_key(&key));
            if let Some((map, people)) = lives.filter(|_| wrong.is_empty()) {
                if checked.stale.contains(&key) {
                    // Mostly they were already searched while the map was changed.
                    let known = self.after.searched.get(&key);
                    let known = known.filter(|_| !checked.unknown.contains_key(&key));
                    let searched = known.cloned().unwrap_or_else(|| {
                        tell(format!("Finding the ways of the people of {}…", map.name));
                        Arc::new(search(map, people))
                    });
                    took = Some(took.unwrap_or_default() + searched.took);
                    let errors = searched.problems.iter().filter(|p| p.error);
                    wrong.extend(errors.cloned());
                    let found = searched.ways.clone();
                    // The game must be able to read what is written.
                    if let Err(reason) = people.clone().walk(map, &found) {
                        wrong.push(Found {
                            map: key.clone(),
                            item: Some(Item::Of(At::Map)),
                            reason,
                            error: true,
                        });
                    }
                    ways = Some(found);
                }
            }
            ready.push(Ready {
                ground: Pictures {
                    terrain: draft.terrain,
                    painted: draft.painted,
                },
                map: Arc::new(draft.file),
                ways,
            });
        }
        Outcome {
            ready: if wrong.is_empty() {
                Ok(ready)
            } else {
                Err(wrong)
            },
            took,
        }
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

/// What somebody else has changed besides maps and tables.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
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
}

fn sources(folder: &Path) -> Result<(Base, Vec<Draft>), String> {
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
        };
        let docs = self.docs.iter().map(|doc| store.doc(doc.in_file()));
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
            drafts: self.docs.iter().map(Doc::as_draft).collect(),
            searched: self.searched.clone(),
            revision: self.revision(),
        }
    }

    /// What it takes to have one map alone as the game would have it.
    pub fn alone(&self, doc: &Doc, map: &MapFile) -> Alone {
        Alone {
            base: self.base.clone(),
            draft: doc.draft_with(map),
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
        if known.is_some() && self.changed.0.elapsed() < CALM {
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
        let own = self.docs.get(self.by_key(key)?)?.draft.ways.as_ref();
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
        let files = |after: bool| {
            let drafts = self.docs.iter().map(|doc| {
                if after && keys.iter().any(|key| key == doc.key()) {
                    doc.as_draft()
                } else {
                    doc.in_file()
                }
            });
            Subject {
                base: self.base.clone(),
                drafts: drafts.collect(),
                searched: self.searched.clone(),
                revision: 0,
            }
        };
        Order {
            after: files(true),
            before: files(false),
            keys,
        }
    }

    /// Begins to save these maps. False if that is going on already.
    pub fn save(&mut self, keys: Vec<String>) -> bool {
        if self.saving.is_some() || keys.is_empty() || self.bench.is_some() {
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
        self.write(outcome)
    }

    /// What is being done for saving.
    pub fn doing(&self) -> Option<&str> {
        self.saving.as_ref().map(|saving| saving.doing.as_str())
    }

    /// Writes what is ready. Some: saving has ended, with what is to be said about it, or
    /// with why nothing was written.
    pub fn keep_saving(&mut self) -> Option<Result<String, Vec<Found>>> {
        let saving = self.saving.as_mut()?;
        loop {
            match saving.reports.try_recv() {
                Ok(Report::Doing(doing)) => saving.doing = doing,
                Ok(Report::Done(outcome)) => {
                    self.saving = None;
                    return Some(self.write(*outcome));
                }
                Err(TryRecvError::Empty) => return None,
                Err(TryRecvError::Disconnected) => {
                    self.saving = None;
                    return Some(Err(vec![failed("Checking the maps failed.".to_owned())]));
                }
            }
        }
    }

    fn write(&mut self, outcome: Outcome) -> Result<String, Vec<Found>> {
        let ready = outcome.ready?;
        let mut names = Vec::new();
        for Ready { map, ways, ground } in ready {
            let Some(index) = self.by_key(&map.key) else {
                continue;
            };
            self.write_one(index, &map, ways.as_ref(), &ground)
                .map_err(|e| vec![failed(e)])?;
            names.push(map.name.clone());
            self.docs[index].mark_saved(map, ways, ground);
        }
        self.stamps = stamps(&self.folder);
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

    fn write_one(
        &mut self,
        index: usize,
        map: &MapFile,
        ways: Option<&Ways>,
        ground: &Pictures,
    ) -> Result<(), String> {
        let doc = &self.docs[index];
        let path = doc.path.clone();
        let failed = |path: &Path, e: std::io::Error| format!("{}: {e}", path.display());
        // The numbers of what is gone come first: a file with a number too many there is
        // refused, one with a number too few is not.
        let gone = |old: Vec<u16>, new: Vec<u16>| -> Vec<u16> {
            old.into_iter().filter(|id| !new.contains(id)).collect()
        };
        let areas = |map: &MapFile| map.areas.iter().map(|a| a.id.0).collect();
        let objects = |map: &MapFile| map.objects.iter().map(|o| o.id.0).collect();
        let saved = doc.saved().clone();
        let areas = gone(areas(&saved), areas(map));
        let objects = gone(objects(&saved), objects(map));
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
            let retired = &mut Arc::make_mut(&mut self.base).retired;
            retired.areas.extend(areas.into_iter().map(AreaId));
            retired.objects.extend(objects.into_iter().map(ObjectId));
        }
        let there = Pictures::of(&doc.draft);
        if !there.changes(ground).is_empty() {
            ground.write(&there, &self.maps(), &map.key, map.terrain.as_ref())?;
        }
        std::fs::write(&path, map.to_text()).map_err(|e| failed(&path, e))?;
        if let Some(ways) = ways {
            let path = path.with_extension("ways");
            let text = ways.to_text();
            if std::fs::read_to_string(&path).ok().as_ref() != Some(&text) {
                std::fs::write(&path, text).map_err(|e| failed(&path, e))?;
            }
        }
        Ok(())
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
        if self.saving.is_some() || self.looked.elapsed() < LOOK {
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
        let (base, drafts) = sources(&self.folder)?;
        self.base = Arc::new(base);
        let mut before = std::mem::take(&mut self.docs);
        let mut kept = Vec::new();
        for draft in drafts {
            let index = before.iter().position(|doc| doc.key() == draft.file.key);
            let old = index.map(|index| before.swap_remove(index));
            let doc = match old {
                None => self.doc(draft),
                Some(mut old) if is_saved(&old, &draft) => {
                    // Its ways may be others.
                    old.draft.ways = draft.ways;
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
        Ok(kept)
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
fn is_saved(doc: &Doc, disk: &Draft) -> bool {
    let ground = Pictures::of(&doc.draft).changes(&Pictures::of(disk));
    **doc.saved() == disk.file && ground.is_empty()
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
