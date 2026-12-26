//! Every `.vfx` file of a folder, and the pictures that they name. Files that
//! change are read again; one that is wrong keeps what it was before and says
//! why.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime};

use engine::{Context, EffectPicture};

use crate::effect::Effect;
use crate::variables::{read_variants, write_variants, Settings, Variants};

/// How often [`Library::refresh`] really looks at the folder.
const INTERVAL: Duration = Duration::from_millis(400);

/// What a file was like when it was read: it is read again when this differs.
type Stamp = (Option<SystemTime>, u64);

fn stamp(path: &Path) -> Stamp {
    match std::fs::metadata(path) {
        Ok(data) => (data.modified().ok(), data.len()),
        Err(_) => (None, 0),
    }
}

/// What there is to say about one file.
#[derive(Debug, Clone, PartialEq)]
pub struct Report {
    /// The name of the effect: that of the file without `.vfx`.
    pub name: String,
    pub file: PathBuf,
    /// Why the file is not used. Each begins with the name of the file.
    pub errors: Vec<String>,
    /// What was put right in it; it is used.
    pub warnings: Vec<String>,
}

struct Entry {
    report: Report,
    /// Of the file and of its `.variants` file.
    stamp: (Stamp, Stamp),
    /// The text of the file, to read it again with other settings.
    text: String,
    /// As its `.variants` file says, and each of them as an effect.
    variants: Variants,
    varied: BTreeMap<String, Arc<Effect>>,
    /// The last sound version.
    effect: Option<Arc<Effect>>,
    /// Given with [`Library::insert`], not read from a file.
    made_up: bool,
}

pub struct Library {
    folder: PathBuf,
    pictures_folder: PathBuf,
    /// By the name of the effect.
    entries: BTreeMap<String, Entry>,
    /// What is played instead of the file, see [`Library::try_out`].
    tried: HashMap<String, Arc<Effect>>,
    /// The pictures that there are as files.
    known_pictures: BTreeMap<String, Stamp>,
    loaded: HashMap<String, (Stamp, EffectPicture)>,
    /// Why the folder could not be read, and pictures that could not be loaded.
    other_errors: Vec<String>,
    picture_errors: BTreeMap<String, String>,
    looked: Instant,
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
            entries: BTreeMap::new(),
            tried: HashMap::new(),
            known_pictures: BTreeMap::new(),
            loaded: HashMap::new(),
            other_errors: Vec::new(),
            picture_errors: BTreeMap::new(),
            looked: Instant::now(),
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
            tried: HashMap::new(),
            known_pictures: BTreeMap::new(),
            loaded: HashMap::new(),
            other_errors: Vec::new(),
            picture_errors: BTreeMap::new(),
            looked: Instant::now(),
        }
    }

    /// Adds or replaces an effect that is in no file: one that an editor has
    /// not saved yet, or one of a test. A file of the same name takes its
    /// place when it is read.
    pub fn insert(&mut self, name: &str, effect: Effect) {
        let entry = Entry {
            report: Report {
                name: name.to_owned(),
                file: PathBuf::new(),
                errors: Vec::new(),
                warnings: Vec::new(),
            },
            stamp: ((None, 0), (None, 0)),
            text: String::new(),
            variants: Variants::new(),
            varied: BTreeMap::new(),
            effect: Some(Arc::new(effect)),
            made_up: true,
        };
        self.entries.insert(name.to_owned(), entry);
    }

    pub fn folder(&self) -> &Path {
        &self.folder
    }

    /// Reads changed, new and removed files again, at most every 0.4 seconds:
    /// call it in every frame. `true` if something changed.
    pub fn refresh(&mut self) -> bool {
        if self.looked.elapsed() < INTERVAL {
            return false;
        }
        self.refresh_now()
    }

    /// The same without waiting.
    pub fn refresh_now(&mut self) -> bool {
        self.looked = Instant::now();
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

        let files = match files_of(&self.folder, "vfx") {
            Ok(files) => files,
            Err(error) => {
                let folder = self.folder.display();
                self.other_errors
                    .push(format!("cannot read the folder {folder}: {error}"));
                BTreeMap::new()
            }
        };
        let before = self.entries.len();
        self.entries
            .retain(|name, entry| entry.made_up || files.contains_key(name));
        changed |= self.entries.len() != before;
        for (name, path) in files {
            let now = (stamp(&path), stamp(&path.with_extension("variants")));
            let known = self.entries.get(&name);
            if known.is_some_and(|entry| entry.stamp == now) && !other_names {
                continue;
            }
            changed = true;
            let before = known.and_then(|entry| entry.effect.clone());
            let entry = read(&name, &path, now, before, (&names, sounds.as_ref()));
            for warning in &entry.report.warnings {
                tracing::warn!("{warning}");
            }
            for error in &entry.report.errors {
                tracing::error!("{error}");
            }
            self.entries.insert(name, entry);
        }
        changed
    }

    /// The effect of this name, if its file is or was sound. `NAME:VARIANT`
    /// is the effect with the settings of one of its variants.
    pub fn get(&self, name: &str) -> Option<&Arc<Effect>> {
        if let Some(tried) = self.tried.get(name) {
            return Some(tried);
        }
        match name.split_once(':') {
            Some((name, variant)) => self.entries.get(name)?.varied.get(variant),
            None => self.entries.get(name)?.effect.as_ref(),
        }
    }

    /// The variants of an effect and what each sets, as its `.variants` file
    /// says.
    pub fn variants(&self, name: &str) -> Option<&Variants> {
        self.entries.get(name).map(|entry| &entry.variants)
    }

    /// The effect as its file says, with these settings for its variables.
    /// `None` if there is no such file or it does not make an effect so.
    pub fn with_settings(&self, name: &str, settings: &Settings) -> Option<Effect> {
        let entry = self.entries.get(name).filter(|entry| !entry.made_up)?;
        let names: BTreeSet<String> = self.known_pictures.keys().cloned().collect();
        Effect::parse_with(&entry.text, Some(&names), settings).0
    }

    /// Plays this instead of what the file of that name says, until `None` is
    /// given: for an editor that changes settings that are not saved yet.
    pub fn try_out(&mut self, name: &str, effect: Option<Effect>) {
        match effect {
            Some(effect) => self.tried.insert(name.to_owned(), Arc::new(effect)),
            None => self.tried.remove(name),
        };
    }

    /// Writes the variants of an effect into `NAME.variants` beside its file,
    /// or removes that file if there are none, and reads it again.
    pub fn save_variants(&mut self, name: &str, variants: &Variants) -> std::io::Result<()> {
        let path = self.folder.join(format!("{name}.variants"));
        if variants.is_empty() {
            if path.exists() {
                std::fs::remove_file(&path)?;
            }
        } else {
            std::fs::write(&path, write_variants(variants))?;
        }
        self.refresh_now();
        Ok(())
    }

    /// The names of the effects that can be played, in the order of the alphabet.
    pub fn names(&self) -> impl Iterator<Item = &str> {
        let playable = self
            .entries
            .iter()
            .filter(|(_, entry)| entry.effect.is_some());
        playable.map(|(name, _)| name.as_str())
    }

    /// One for every file, sound or not, in the order of the alphabet.
    pub fn reports(&self) -> impl Iterator<Item = &Report> {
        self.entries.values().map(|entry| &entry.report)
    }

    /// Everything that is wrong: with the folder, with files and with
    /// pictures. Each message says where.
    pub fn errors(&self) -> Vec<String> {
        let files = self.reports().flat_map(|report| report.errors.iter());
        let all = self.other_errors.iter().chain(files);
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
    for entry in std::fs::read_dir(folder)? {
        let path = entry?.path();
        let fits = path.extension().and_then(|e| e.to_str()) == Some(ending);
        let name = path.file_stem().and_then(|name| name.to_str());
        if let (true, Some(name), true) = (fits, name, path.is_file()) {
            files.insert(name.to_owned(), path.clone());
        }
    }
    Ok(files)
}

fn read(
    name: &str,
    path: &Path,
    stamp: (Stamp, Stamp),
    before: Option<Arc<Effect>>,
    (pictures, sounds): (&BTreeSet<String>, Option<&BTreeSet<String>>),
) -> Entry {
    let file = path
        .file_name()
        .map(|file| file.to_string_lossy().into_owned())
        .unwrap_or_else(|| format!("{name}.vfx"));
    let mut kept = String::new();
    let mut variants = Variants::new();
    let mut varied = BTreeMap::new();
    let mut report = Report {
        name: name.to_owned(),
        file: path.to_owned(),
        errors: Vec::new(),
        warnings: Vec::new(),
    };
    let effect = match std::fs::read_to_string(path) {
        Err(error) => {
            report
                .errors
                .push(format!("{file}: cannot be read: {error}"));
            None
        }
        Ok(text) => {
            let (effect, problems) = Effect::parse(&text, Some(pictures));
            let named = |message: String| format!("{file}: {message}");
            report.errors = problems.errors.into_iter().map(named).collect();
            report.warnings = problems.warnings.into_iter().map(named).collect();
            let missing: Vec<String> = match (&effect, sounds) {
                (Some(effect), Some(sounds)) => {
                    let named = effect.sounds().into_iter();
                    let missing = named.filter(|name| !sounds.contains(*name));
                    missing.map(str::to_owned).collect()
                }
                _ => Vec::new(),
            };
            for name in &missing {
                report.errors.push(format!(
                    "{file}: there is no sound \"{name}\": no file {name}.wav in the folder \"sounds\" beside the effects"
                ));
            }
            let effect = effect.filter(|_| missing.is_empty());
            if effect.is_some() {
                let beside = path.with_extension("variants");
                let read = match std::fs::read_to_string(&beside) {
                    Ok(text) => read_variants(&text),
                    // Most effects have none.
                    Err(_) => Ok(Variants::new()),
                };
                match read {
                    Ok(read) => variants = read,
                    Err(error) => report.errors.push(format!("{name}.variants: {error}")),
                }
                for (variant, settings) in &variants {
                    let (made, problems) = Effect::parse_with(&text, Some(pictures), settings);
                    let said = problems.warnings.into_iter().chain(problems.errors);
                    // What the file itself has to say was said above.
                    let new = said.filter(|message| {
                        let whole = format!("{file}: {message}");
                        !report.warnings.contains(&whole)
                    });
                    for message in new.collect::<Vec<_>>() {
                        report
                            .warnings
                            .push(format!("{name}.variants: variant \"{variant}\": {message}"));
                    }
                    if let Some(made) = made {
                        varied.insert(variant.clone(), Arc::new(made));
                    }
                }
            }
            kept = text;
            effect.map(Arc::new)
        }
    };
    Entry {
        report,
        stamp,
        text: kept,
        variants,
        varied,
        // A file that went wrong keeps what it was.
        effect: effect.or(before),
        made_up: false,
    }
}
