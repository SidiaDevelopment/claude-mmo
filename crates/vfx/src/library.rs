//! Every `.vfx` file of a folder and the folders in it, and the pictures that they
//! name. Files that change are read again; one that is wrong keeps what it was before
//! and says why.
//!
//! An effect goes by the random id in its file. Its name is for people; the file can be
//! renamed and moved.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{channel, Receiver, RecvTimeoutError, Sender};
use std::sync::Arc;
use std::time::{Duration, SystemTime};

use engine::{Context, EffectPicture};
use ids::asset::{file_in, files, missing, AssetId, Claimed};
use serde_json::Value;

use crate::effect::Effect;
use crate::variables::{read_variants, write_variants, Settings, Variants, VariantsFile};

/// How often the thread behind [`Library::refresh`] looks at the folder.
const INTERVAL: Duration = Duration::from_millis(400);

/// What a file was like when it was read: it is read again when this differs.
type Stamp = (Option<SystemTime>, u64);

fn stamp(path: &Path) -> Stamp {
    vfs::stamp(path).unwrap_or((None, 0))
}

/// The files there are, and how each was at that time.
#[derive(Debug, Clone, Default, PartialEq)]
struct Found {
    /// Whether the folder can be read at all.
    there: bool,
    pictures: BTreeMap<String, Stamp>,
    /// By the file within the folder.
    effects: BTreeMap<String, Stamp>,
    variants: BTreeMap<PathBuf, Stamp>,
}

impl Found {
    fn look(folder: &Path, pictures: &Path) -> Self {
        let stamped = |(name, path): (String, PathBuf)| (name, stamp(&path));
        let pictures = files_of(pictures, "png").unwrap_or_default();
        let effects = vfs::read_dir(folder).and_then(|_| files(folder, "vfx"));
        let there = effects.is_ok();
        let effects = effects.unwrap_or_default().into_iter();
        let variants = files(folder, "variants").unwrap_or_default().into_iter();
        Self {
            there,
            pictures: pictures.into_iter().map(stamped).collect(),
            effects: effects
                .map(|path| stamped((file_in(folder, &path), path)))
                .collect(),
            variants: variants.map(|path| (path.clone(), stamp(&path))).collect(),
        }
    }
}

/// A thread that looks at the files: hundreds of them take several milliseconds, which
/// would be a hitch in every one of these frames.
struct Watcher {
    /// What it found whenever that was something else than before.
    found: Receiver<Found>,
    /// It ends once this is gone.
    _end: Sender<()>,
}

impl Watcher {
    /// `None`: nothing there ever changes, or there is no thread to be had.
    fn new(folder: &Path, pictures: &Path) -> Option<Self> {
        if vfs::is_mounted(folder) && vfs::is_mounted(pictures) {
            return None;
        }
        let (folder, pictures) = (folder.to_owned(), pictures.to_owned());
        let (send, found) = channel();
        let (end, ended) = channel::<()>();
        let work = move || {
            let mut before = None;
            while ended.recv_timeout(INTERVAL) == Err(RecvTimeoutError::Timeout) {
                let now = Found::look(&folder, &pictures);
                if before.as_ref() != Some(&now) {
                    before = Some(now.clone());
                    if send.send(now).is_err() {
                        break;
                    }
                }
            }
        };
        let thread = std::thread::Builder::new().name("effect files".into());
        thread
            .spawn(work)
            .inspect_err(|problem| tracing::warn!(%problem, "changed effects are not noticed"))
            .ok()?;
        Some(Self { found, _end: end })
    }
}

/// What is played: an effect, and which of its variants.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct EffectRef {
    pub id: AssetId,
    /// None: as its file says.
    pub variant: Option<String>,
}

impl From<AssetId> for EffectRef {
    fn from(id: AssetId) -> Self {
        Self { id, variant: None }
    }
}

/// What there is to say about one file.
#[derive(Debug, Clone, PartialEq)]
pub struct Report {
    /// None: it cannot be read, or its id is that of another file.
    pub id: Option<AssetId>,
    /// What the effect is called; as the file is if that says nothing.
    pub name: String,
    pub file: PathBuf,
    /// Why the file is not used. Each begins with the name of the file.
    pub errors: Vec<String>,
    /// What was put right in it; it is used.
    pub warnings: Vec<String>,
}

struct Entry {
    report: Report,
    stamp: Stamp,
    /// The text of the file, to read it again with other settings.
    text: String,
    /// As its `.variants` file says, and each of them as an effect.
    variants: Variants,
    varied: BTreeMap<String, Arc<Effect>>,
    /// The last sound version.
    effect: Option<Arc<Effect>>,
    /// As its file says, also if another file has the same.
    id: Option<AssetId>,
    /// What was said about that.
    copy_of: Option<String>,
    /// So many of the warnings are about the file itself, the others about its variants.
    own_warnings: usize,
    /// Given with [`Library::insert`], not read from a file.
    made_up: bool,
}

pub struct Library {
    folder: PathBuf,
    pictures_folder: PathBuf,
    /// By the file within the folder; those that are in none by their id.
    entries: BTreeMap<String, Entry>,
    /// Which entry has an id.
    by_id: HashMap<AssetId, String>,
    /// The `.variants` files as they were read last.
    variant_files: BTreeMap<PathBuf, (Stamp, Result<VariantsFile, String>)>,
    /// What is played instead of the file, see [`Library::try_out`].
    tried: HashMap<EffectRef, Arc<Effect>>,
    /// The pictures that there are as files.
    known_pictures: BTreeMap<String, Stamp>,
    loaded: HashMap<String, (Stamp, EffectPicture)>,
    /// Why the folder could not be read, and pictures that could not be loaded.
    other_errors: Vec<String>,
    /// What is wrong with `.variants` files.
    variant_errors: Vec<String>,
    picture_errors: BTreeMap<String, String>,
    /// Whether the folder could be read.
    there: bool,
    /// From the first [`refresh`](Self::refresh) on; `Some(None)` where none is needed.
    watcher: Option<Option<Watcher>>,
}

impl Library {
    /// Reads every `.vfx` file in `folder`; the pictures are in its folder
    /// `pictures`. This never fails: what is wrong is in
    /// [`errors`](Self::errors).
    pub fn open(folder: impl Into<PathBuf>) -> Self {
        let folder = folder.into();
        let pictures = folder.join("pictures");
        Self::open_with_pictures(folder, pictures)
    }

    /// The same with the pictures in another folder.
    pub fn open_with_pictures(folder: impl Into<PathBuf>, pictures: impl Into<PathBuf>) -> Self {
        let mut library = Self {
            folder: folder.into(),
            pictures_folder: pictures.into(),
            ..Self::empty()
        };
        library.refresh_now();
        library
    }

    /// Without a folder: for effects that are given with
    /// [`insert`](Self::insert).
    pub fn empty() -> Self {
        Self {
            folder: PathBuf::new(),
            pictures_folder: PathBuf::new(),
            entries: BTreeMap::new(),
            by_id: HashMap::new(),
            variant_files: BTreeMap::new(),
            tried: HashMap::new(),
            known_pictures: BTreeMap::new(),
            loaded: HashMap::new(),
            other_errors: Vec::new(),
            variant_errors: Vec::new(),
            picture_errors: BTreeMap::new(),
            there: false,
            watcher: None,
        }
    }

    /// Adds or replaces an effect that is in no file: one that an editor has
    /// not saved yet, or one of a test. `id`: one that no file has.
    pub fn insert(&mut self, id: AssetId, name: &str, effect: Effect) {
        let entry = Entry {
            report: Report {
                id: Some(id),
                name: name.to_owned(),
                file: PathBuf::new(),
                errors: Vec::new(),
                warnings: Vec::new(),
            },
            stamp: (None, 0),
            text: String::new(),
            variants: Variants::new(),
            varied: BTreeMap::new(),
            effect: Some(Arc::new(effect)),
            id: Some(id),
            copy_of: None,
            own_warnings: 0,
            made_up: true,
        };
        self.entries.insert(id.to_string(), entry);
        self.by_id.insert(id, id.to_string());
    }

    pub fn folder(&self) -> &Path {
        &self.folder
    }

    /// Reads changed, new and removed files again, about half a second after they
    /// changed: call it in every frame, a thread does the looking. `true` if something
    /// changed.
    pub fn refresh(&mut self) -> bool {
        if self.folder.as_os_str().is_empty() {
            return false;
        }
        let new = || Watcher::new(&self.folder, &self.pictures_folder);
        let watcher = self.watcher.get_or_insert_with(new);
        let found = watcher.as_ref().and_then(|w| w.found.try_iter().last());
        found.is_some_and(|found| found != self.known()) && self.refresh_now()
    }

    /// The files as they were read.
    fn known(&self) -> Found {
        let read = self.entries.iter().filter(|(_, entry)| !entry.made_up);
        let variants = self.variant_files.iter();
        Found {
            there: self.there,
            pictures: self.known_pictures.clone(),
            effects: read.map(|(file, e)| (file.clone(), e.stamp)).collect(),
            variants: variants
                .map(|(path, (at, _))| (path.clone(), *at))
                .collect(),
        }
    }

    /// The same at once, without the thread.
    pub fn refresh_now(&mut self) -> bool {
        if self.folder.as_os_str().is_empty() {
            return false;
        }
        let mut changed = false;
        self.other_errors.clear();

        let pictures = files_of(&self.pictures_folder, "png").unwrap_or_default();
        let pictures: BTreeMap<String, Stamp> = pictures
            .into_iter()
            .map(|(name, path)| (name, stamp(&path)))
            .collect();
        // With other pictures, a file can be right or wrong that was not before.
        let other_names = !pictures.keys().eq(self.known_pictures.keys());
        changed |= pictures != self.known_pictures;
        self.known_pictures = pictures;
        let names: BTreeSet<String> = self.known_pictures.keys().cloned().collect();
        // The sounds are beside the folder of the effects. Where there is no such
        // folder, nothing is said about them. A sound that comes or goes is only
        // noticed when the effect's own file is read again.
        let sounds = self.folder.parent().map(|above| above.join("sounds"));
        let sounds = sounds.and_then(|folder| files_of(&folder, "wav").ok());
        let sounds: Option<BTreeSet<String>> = sounds.map(|files| files.into_keys().collect());

        // Not there at all is an error here, although nothing is in it either way.
        let found = vfs::read_dir(&self.folder).and_then(|_| files(&self.folder, "vfx"));
        self.there = found.is_ok();
        let paths = found.unwrap_or_else(|error| {
            let folder = self.folder.display();
            self.other_errors
                .push(format!("cannot read the folder {folder}: {error}"));
            Vec::new()
        });
        let paths = paths.into_iter();
        let paths: BTreeMap<String, PathBuf> = paths
            .map(|path| (file_in(&self.folder, &path), path))
            .collect();
        let other_variants = self.read_variant_files();
        let before = self.entries.len();
        self.entries
            .retain(|file, entry| entry.made_up || paths.contains_key(file));
        changed |= self.entries.len() != before;
        let mut other_files = false;
        for (file, path) in paths {
            let now = stamp(&path);
            let known = self.entries.get(&file);
            if known.is_some_and(|entry| entry.stamp == now) && !other_names {
                continue;
            }
            other_files = true;
            let entry = read(&file, &path, now, known, (&names, sounds.as_ref()));
            self.entries.insert(file, entry);
        }
        changed |= other_files || other_variants;
        if changed {
            let said = self.said();
            self.find_ids();
            self.vary(&names);
            for (message, is_error) in self.said() {
                match (said.contains(&(message.clone(), is_error)), is_error) {
                    (true, _) => {}
                    (false, true) => tracing::error!("{message}"),
                    (false, false) => tracing::warn!("{message}"),
                }
            }
        }
        changed
    }

    /// Reads the `.variants` files that are new or have changed. `true` if there was one,
    /// or one is gone.
    fn read_variant_files(&mut self) -> bool {
        let paths = files(&self.folder, "variants").unwrap_or_default();
        let mut before = std::mem::take(&mut self.variant_files);
        let mut changed = false;
        for path in paths {
            let now = stamp(&path);
            let known = before.remove(&path).filter(|(then, _)| *then == now);
            let read = known.unwrap_or_else(|| {
                changed = true;
                let text = vfs::read_to_string(&path).map_err(|e| format!("cannot be read: {e}"));
                (now, text.and_then(|text| read_variants(&text)))
            });
            self.variant_files.insert(path, read);
        }
        changed || !before.is_empty()
    }

    /// Everything that was said about files, and whether it is an error.
    fn said(&self) -> BTreeSet<(String, bool)> {
        let reports = self.reports();
        let warnings = reports.flat_map(|r| r.warnings.iter().map(|w| (w.clone(), false)));
        let errors = self.reports().flat_map(|r| r.errors.iter());
        let errors = errors
            .chain(&self.other_errors)
            .chain(&self.variant_errors)
            .map(|e| (e.clone(), true));
        warnings.chain(errors).collect()
    }

    /// Which file has which id. Of two with the same one, the second is not used.
    fn find_ids(&mut self) {
        let mut claimed = Claimed::default();
        self.by_id.clear();
        for (file, entry) in &mut self.entries {
            entry
                .report
                .errors
                .retain(|e| Some(e) != entry.copy_of.as_ref());
            entry.copy_of = None;
            entry.report.id = entry.id;
            let Some(id) = entry.id else {
                continue;
            };
            match claimed.claim(id, file) {
                Ok(()) => {
                    self.by_id.insert(id, file.clone());
                }
                Err(error) => {
                    entry.report.id = None;
                    entry.report.errors.push(error.clone());
                    entry.copy_of = Some(error);
                }
            }
        }
    }

    /// Gives every effect its variants.
    fn vary(&mut self, pictures: &BTreeSet<String>) {
        for entry in self.entries.values_mut() {
            entry.variants.clear();
            entry.varied.clear();
            entry.report.warnings.truncate(entry.own_warnings);
        }
        self.variant_errors.clear();
        let mut taken: HashMap<AssetId, String> = HashMap::new();
        for (path, (_, read)) in &self.variant_files {
            let file = file_in(&self.folder, path);
            let mut wrong =
                |message: String| self.variant_errors.push(format!("{file}: {message}"));
            let read = match read {
                Ok(read) => read,
                Err(error) => {
                    wrong(error.clone());
                    continue;
                }
            };
            let entry = self.by_id.get(&read.effect);
            let Some(entry) = entry.and_then(|file| self.entries.get_mut(file)) else {
                wrong(missing("effect", read.effect, &read.name));
                continue;
            };
            if let Some(other) = taken.insert(read.effect, file.clone()) {
                let name = &entry.report.name;
                wrong(format!(
                    "the effect {name:?} has its variants in {other} already"
                ));
                taken.insert(read.effect, other);
                continue;
            }
            entry.variants = read.variants.clone();
            entry.vary(&file, pictures);
        }
    }

    fn entry(&self, id: AssetId) -> Option<&Entry> {
        self.entries.get(self.by_id.get(&id)?)
    }

    /// The effect, if its file is or was sound, with the settings of its variant.
    pub fn get(&self, effect: &EffectRef) -> Option<&Arc<Effect>> {
        if let Some(tried) = self.tried.get(effect) {
            return Some(tried);
        }
        let entry = self.entry(effect.id)?;
        match &effect.variant {
            Some(variant) => entry.varied.get(variant),
            None => entry.effect.as_ref(),
        }
    }

    /// What is called this: `NAME` or `NAME:VARIANT`, for people who type it. The id can
    /// stand in the place of the name. Err says what there is instead.
    pub fn find(&self, text: &str) -> Result<EffectRef, String> {
        let (name, variant) = match text.split_once(':') {
            Some((name, variant)) => (name, Some(variant)),
            None => (text, None),
        };
        let id = name.parse::<AssetId>().ok();
        let is_it = |report: &&Report| match id {
            Some(id) => report.id == Some(id),
            None => report.id.is_some() && report.name == name,
        };
        let found: Vec<&Report> = self.reports().filter(is_it).collect();
        let [report] = found[..] else {
            if found.is_empty() {
                let names: Vec<&str> = self.names().collect();
                let known = if names.is_empty() {
                    "there are none".to_owned()
                } else {
                    format!("there are {}", names.join(", "))
                };
                return Err(format!("there is no effect {name:?}; {known}"));
            }
            let files = found.iter().filter_map(|report| {
                Some(format!(
                    "{} ({})",
                    file_in(&self.folder, &report.file),
                    report.id?
                ))
            });
            let files: Vec<String> = files.collect();
            return Err(format!(
                "several effects are called {name:?}; say which one by its id: {}",
                files.join(", ")
            ));
        };
        let entry = report.id.and_then(|id| Some((id, self.entry(id)?)));
        let Some((id, entry)) = entry.filter(|(_, entry)| entry.effect.is_some()) else {
            return Err(format!("the file of the effect {name:?} has errors"));
        };
        if let Some(variant) = variant.filter(|variant| !entry.varied.contains_key(*variant)) {
            let known: Vec<&str> = entry.varied.keys().map(String::as_str).collect();
            let known = if known.is_empty() {
                "it has none".to_owned()
            } else {
                format!("it has {}", known.join(", "))
            };
            return Err(format!(
                "the effect {name:?} has no variant {variant:?}; {known}"
            ));
        }
        Ok(EffectRef {
            id,
            variant: variant.map(str::to_owned),
        })
    }

    /// What it is called: `NAME` or `NAME:VARIANT`.
    pub fn name(&self, effect: &EffectRef) -> Option<String> {
        let name = &self.entry(effect.id)?.report.name;
        Some(match &effect.variant {
            Some(variant) => format!("{name}:{variant}"),
            None => name.clone(),
        })
    }

    pub fn report(&self, id: AssetId) -> Option<&Report> {
        self.entry(id).map(|entry| &entry.report)
    }

    /// The variants of an effect and what each sets, as its `.variants` file
    /// says.
    pub fn variants(&self, id: AssetId) -> Option<&Variants> {
        self.entry(id).map(|entry| &entry.variants)
    }

    /// Its `.variants` file, if it has one.
    pub fn variants_file(&self, id: AssetId) -> Option<&Path> {
        let mut files = self.variant_files.iter();
        let is_its =
            |read: &Result<VariantsFile, String>| read.as_ref().is_ok_and(|read| read.effect == id);
        let found = files.find(|(_, (_, read))| is_its(read));
        found.map(|(path, _)| path.as_path())
    }

    /// The effect as its file says, with these settings for its variables.
    /// `None` if there is no such file or it does not make an effect so.
    pub fn with_settings(&self, id: AssetId, settings: &Settings) -> Option<Effect> {
        let entry = self.entry(id).filter(|entry| !entry.made_up)?;
        let names: BTreeSet<String> = self.known_pictures.keys().cloned().collect();
        Effect::parse_with(&entry.text, Some(&names), settings).0
    }

    /// Plays this instead of what the file of the effect says, until `None` is
    /// given: for an editor that changes settings that are not saved yet.
    pub fn try_out(&mut self, what: &EffectRef, effect: Option<Effect>) {
        match effect {
            Some(effect) => self.tried.insert(what.clone(), Arc::new(effect)),
            None => self.tried.remove(what),
        };
    }

    /// Writes the variants of an effect into its `.variants` file, a new one beside its
    /// own if it has none yet, or removes that file if there are no variants, and reads it
    /// again.
    pub fn save_variants(&mut self, id: AssetId, variants: &Variants) -> std::io::Result<()> {
        use std::io::{Error, ErrorKind};
        let Some(report) = self.report(id) else {
            let message = missing("effect", id, "");
            return Err(Error::new(ErrorKind::NotFound, message));
        };
        let path = match self.variants_file(id) {
            Some(path) => path.to_owned(),
            None => {
                let new = report.file.with_extension("variants");
                if new.exists() {
                    let message = format!("{} is not of this effect", new.display());
                    return Err(Error::new(ErrorKind::AlreadyExists, message));
                }
                new
            }
        };
        if variants.is_empty() {
            if path.exists() {
                std::fs::remove_file(&path)?;
            }
        } else {
            std::fs::write(&path, write_variants(id, &report.name, variants))?;
        }
        self.refresh_now();
        Ok(())
    }

    /// The names of the effects that can be played, in the order of the alphabet.
    pub fn names(&self) -> impl Iterator<Item = &str> {
        self.playable().map(|(_, name)| name)
    }

    /// The effects that can be played, by their names.
    pub fn playable(&self) -> impl Iterator<Item = (AssetId, &str)> {
        let entries = self.entries.values();
        let playable = entries.filter(|entry| entry.effect.is_some());
        let named = playable.filter_map(|e| Some((e.report.id?, e.report.name.as_str())));
        let mut all: Vec<_> = named.collect();
        all.sort_by_key(|(id, name)| (*name, *id));
        all.into_iter()
    }

    /// One for every file, sound or not, in the order of the files.
    pub fn reports(&self) -> impl Iterator<Item = &Report> {
        self.entries.values().map(|entry| &entry.report)
    }

    /// Everything that is wrong: with the folder, with files and with
    /// pictures. Each message says where.
    pub fn errors(&self) -> Vec<String> {
        let files = self.reports().flat_map(|report| report.errors.iter());
        let all = self
            .other_errors
            .iter()
            .chain(files)
            .chain(&self.variant_errors);
        all.chain(self.picture_errors.values()).cloned().collect()
    }

    /// What was put right in the files that are used.
    pub fn warnings(&self) -> Vec<String> {
        let all = self.reports().flat_map(|report| report.warnings.iter());
        all.cloned().collect()
    }

    /// The names of the pictures that there are, without `.png`.
    pub fn picture_names(&self) -> impl Iterator<Item = &str> {
        self.known_pictures.keys().map(String::as_str)
    }

    /// Loads the pictures that the effects name and that are not loaded yet or
    /// have changed. Call it after [`open`](Self::open) and whenever
    /// [`refresh`](Self::refresh) says `true`; with nothing to do it costs
    /// next to nothing.
    pub fn load_pictures(&mut self, ctx: &Context) {
        let mut wanted: BTreeSet<&str> = BTreeSet::new();
        for entry in self.entries.values() {
            if let Some(effect) = &entry.effect {
                wanted.extend(effect.pictures());
            }
        }
        for name in wanted {
            let Some(now) = self.known_pictures.get(name) else {
                continue;
            };
            if self.loaded.get(name).is_some_and(|(then, _)| then == now) {
                continue;
            }
            let path = self.pictures_folder.join(format!("{name}.png"));
            match ctx.load_effect_picture(&path) {
                Ok(picture) => {
                    self.loaded.insert(name.to_owned(), (*now, picture));
                    self.picture_errors.remove(name);
                }
                Err(error) => {
                    let message = format!("cannot load the picture {}: {error}", path.display());
                    // Once, not in every frame.
                    if self.picture_errors.get(name) != Some(&message) {
                        tracing::error!("{message}");
                    }
                    self.picture_errors.insert(name.to_owned(), message);
                }
            }
        }
    }

    /// A loaded picture.
    pub fn picture(&self, name: &str) -> Option<&EffectPicture> {
        self.loaded.get(name).map(|(_, picture)| picture)
    }
}

/// The files of a folder with this ending, by their names without it.
fn files_of(folder: &Path, ending: &str) -> std::io::Result<BTreeMap<String, PathBuf>> {
    let mut files = BTreeMap::new();
    for (path, is_folder) in vfs::read_dir(folder)? {
        let fits = path.extension().and_then(|e| e.to_str()) == Some(ending);
        let name = path.file_stem().and_then(|name| name.to_str());
        if let (true, Some(name), false) = (fits, name, is_folder) {
            files.insert(name.to_owned(), path.clone());
        }
    }
    Ok(files)
}

impl Entry {
    /// Makes an effect of each of its variants. `file`: where they are written.
    fn vary(&mut self, file: &str, pictures: &BTreeSet<String>) {
        if self.effect.is_none() {
            return;
        }
        for (variant, settings) in &self.variants {
            let (made, problems) = Effect::parse_with(&self.text, Some(pictures), settings);
            let said = problems.warnings.into_iter().chain(problems.errors);
            for message in said {
                // What the file itself has to say was said already.
                let own = &self.report.warnings[..self.own_warnings];
                if !own.iter().any(|known| known.ends_with(&message)) {
                    let message = format!("{file}: variant \"{variant}\": {message}");
                    self.report.warnings.push(message);
                }
            }
            if let Some(made) = made {
                self.varied.insert(variant.clone(), Arc::new(made));
            }
        }
    }
}

/// The id and the name in the text of an effect, and what is wrong with them.
fn head(text: &str) -> (Option<AssetId>, Option<String>, Vec<String>) {
    let mut wrong = Vec::new();
    let Ok(Value::Object(fields)) = serde_json::from_str(text) else {
        return (None, None, wrong); // It is said where the layers are read.
    };
    let id = match fields.get("id") {
        Some(Value::String(id)) => id.parse().map_err(|e| format!("\"id\": {e}")),
        Some(_) => Err("\"id\": expected a random uuid in quotes".to_owned()),
        None => Err(format!(
            "\"id\": is missing; this one is new and can be taken: {}",
            AssetId::new_random()
        )),
    };
    let id = id.map_err(|error| wrong.push(error)).ok();
    let name = match fields.get("name") {
        Some(Value::String(name)) if is_name(name) => Some(name.clone()),
        _ => {
            wrong.push(
                "\"name\": expected what the effect is called, in small letters, digits and _"
                    .to_owned(),
            );
            None
        }
    };
    (id, name, wrong)
}

/// Whether an effect can be called this: a script takes it as one word.
pub fn is_name(name: &str) -> bool {
    crate::variables::variant_name(name)
}

fn read(
    file: &str,
    path: &Path,
    stamp: Stamp,
    before: Option<&Entry>,
    (pictures, sounds): (&BTreeSet<String>, Option<&BTreeSet<String>>),
) -> Entry {
    let mut text = String::new();
    let mut report = Report {
        id: None,
        name: String::new(),
        file: path.to_owned(),
        errors: Vec::new(),
        warnings: Vec::new(),
    };
    let (mut id, mut name, mut effect) = (None, None, None);
    match vfs::read_to_string(path) {
        Err(error) => report
            .errors
            .push(format!("{file}: cannot be read: {error}")),
        Ok(read) => {
            text = read;
            let wrong;
            (id, name, wrong) = head(&text);
            let (made, problems) = Effect::parse(&text, Some(pictures));
            let named = |message: String| format!("{file}: {message}");
            report.errors = wrong
                .into_iter()
                .chain(problems.errors)
                .map(named)
                .collect();
            report.warnings = problems.warnings.into_iter().map(named).collect();
            if let (Some(effect), Some(sounds)) = (&made, sounds) {
                let missing = effect.sounds().into_iter().filter(|s| !sounds.contains(*s));
                report.errors.extend(missing.map(|name| {
                    format!(
                        "{file}: there is no sound \"{name}\": no file {name}.wav in the folder \"sounds\" beside the effects"
                    )
                }));
            }
            effect = made.filter(|_| report.errors.is_empty()).map(Arc::new);
        }
    }
    // A file that went wrong keeps what it was.
    let effect = effect.or_else(|| before.and_then(|entry| entry.effect.clone()));
    let id = id.or_else(|| before.and_then(|entry| entry.id));
    let stem = path.file_stem().unwrap_or_default().to_string_lossy();
    report.name = name
        .or_else(|| before.map(|entry| entry.report.name.clone()))
        .unwrap_or_else(|| stem.into_owned());
    Entry {
        own_warnings: report.warnings.len(),
        report,
        stamp,
        text,
        variants: Variants::new(),
        varied: BTreeMap::new(),
        effect,
        id,
        copy_of: None,
        made_up: false,
    }
}
