//! The editor of the game. The files of the assets are at the left; a file is
//! opened in the workspace that is for it: the screens of the interface, or
//! the effects. `shell` is what the workspaces share. `mmo-editor --help`
//! lists the options; `README.md` describes how to use it.

mod canvas;
mod edit;
mod editing;
mod effects;
mod fields;
mod files;
mod icons;
mod maps;
mod play;
mod preview;
mod project;
mod session;
mod shell;
mod shots;
mod stories;
mod styling;
mod tree;
mod viewer;
mod workspace;

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::mpsc::{channel, Receiver, TryRecvError};

use anyhow::Context as _;
use assets::laps::timed;
use clap::Parser;
use engine::{egui, App, AppConfig, Context, ScreenshotError};
use interface::style::Sort;
use interface::{file, skin};

use effects::{Effects, Orbit, Preset, Start};
use maps::Maps;
use project::Project;
use shell::{Answer, Ask, Can, Command, Shell};
use shots::Shots;
use stories::Stories;
use workspace::Workspace;

#[derive(Parser)]
#[command(about = "The editor of the game")]
struct Options {
    /// The folder of the screens [default: assets/ui, found in the working
    /// directory, next to the program or up to three folders above it]
    #[arg(long, value_name = "FOLDER")]
    folder: Option<PathBuf>,
    /// The screen to open: hud, or the name of a panel.
    #[arg(long, value_name = "NAME", default_value = "hud")]
    screen: String,
    /// Write all screens again as the editor saves them, and end.
    #[arg(long)]
    tidy: bool,
    /// Start with the outlines of all elements shown.
    #[arg(long)]
    outlines: bool,
    /// Window size, as WIDTHxHEIGHT.
    #[arg(long, default_value = "1920x1080", value_parser = parse_size)]
    size: (u32, u32),
    /// Choose this element at the start, by its reference without the name
    /// of the screen: own/health
    #[arg(long, value_name = "REFERENCE")]
    select: Option<String>,
    /// Start on the styles page with this style, as SORT/NAME: button/main,
    /// frame/panel, bar/default, divider/default
    #[arg(long, value_name = "SORT/NAME")]
    style: Option<String>,
    /// Save a picture of the editor to this file and end, without ever
    /// showing a window. For automated checks.
    #[arg(long, value_name = "FILE")]
    picture: Option<PathBuf>,
    /// Start in the effects workspace with this effect: what it is called,
    /// or its id, and :VARIANT behind it for one of its variants
    #[arg(long, value_name = "NAME")]
    effect: Option<String>,
    /// Set a variable of the effect, as the panel would: size=1.5, or
    /// flame=0.2,0.5,1 for a colour. May be given several times.
    #[arg(long = "set", value_name = "NAME=VALUE")]
    set: Vec<String>,
    /// The folder of the effects [default: vfx in the assets]. Their
    /// pictures are in its folder "pictures".
    #[arg(long, value_name = "FOLDER")]
    effects_folder: Option<PathBuf>,
    /// Show the effect standing at this time, in seconds after its beginning
    /// [default with --picture: the middle of the effect]
    #[arg(long, value_name = "SECONDS", value_parser = shots::parse_time)]
    at: Option<f64>,
    /// Save one picture of the effect at each of these times into the folder
    /// of --pictures, as NAME_SECONDS.png, and end, without ever showing a
    /// window: 0.2,0.5,1.0
    #[arg(long, value_name = "SECONDS,...", value_delimiter = ',', value_parser = shots::parse_time)]
    times: Vec<f64>,
    /// The folder for the pictures of --times.
    #[arg(long, value_name = "FOLDER")]
    pictures: Option<PathBuf>,
    /// Effects: hide all panels, so that a picture is only the scene.
    #[arg(long)]
    bare: bool,
    /// Effects: daylight instead of dusk.
    #[arg(long)]
    day: bool,
    /// Effects: without the shake of the camera.
    #[arg(long)]
    no_shake: bool,
    /// Effects: show only the layer of this name.
    #[arg(long, value_name = "LAYER")]
    solo: Option<String>,
    /// Effects: near shows the caster, mid 8 m around it, far the caster,
    /// the target and 20 m around them.
    #[arg(long, value_name = "near|mid|far", default_value = "near", value_parser = Preset::parse)]
    view: Preset,
    /// Effects: metres from the camera to what it looks at [default: so far
    /// that the view fits]
    #[arg(long, value_name = "M")]
    distance: Option<f32>,
    /// Effects: degrees by which the camera is above the horizon.
    #[arg(long, value_name = "DEG", allow_negative_numbers = true)]
    pitch: Option<f32>,
    /// Effects: degrees around the caster; at 0 the camera is in front of it.
    #[arg(long, value_name = "DEG", allow_negative_numbers = true)]
    angle: Option<f32>,
    /// Effects: what the camera looks at, in metres. The caster stands at
    /// 0,0,0 and looks along +Z, the target is at 0,0,12.
    #[arg(long, value_name = "X,Y,Z", value_parser = shots::parse_place, allow_hyphen_values = true)]
    look_at: Option<[f32; 3]>,
    #[command(flatten)]
    stories: stories::StoryOptions,
    #[command(flatten)]
    maps: maps::MapOptions,
    /// Start with this file open, as a click on it in the Project panel
    /// opens it: a picture, a model, a sound, or any file with a workspace.
    /// From the folder above the assets, or a whole path
    #[arg(long, value_name = "FILE")]
    open: Option<PathBuf>,
    /// Import every model and every picture of an effect now, without a
    /// window, and stop: what a run would otherwise do when it first needs
    /// them
    #[arg(long)]
    import_all: bool,
    /// Show a model at this level of detail: 0 is the full one, 3 the
    /// coarsest
    #[arg(long, value_name = "LEVEL")]
    level: Option<u32>,
    /// For pictures of what only shows after a click: question (an element
    /// is deleted and the editor asks about it on closing), new-panel,
    /// shortcuts, or search=TEXT in the Project panel.
    #[arg(long, value_name = "WHAT", hide = true)]
    stage: Option<String>,
}

impl Options {
    /// The camera of the effects workspace.
    fn orbit(&self) -> Result<Orbit, String> {
        let mut orbit = Orbit::of(self.view);
        if let Some(distance) = self.distance {
            let sound = distance.is_finite() && (0.2..=900.0).contains(&distance);
            if !sound {
                return Err(format!("--distance {distance} is not from 0.2 to 900"));
            }
            orbit.distance = Some(distance);
        }
        if let Some(pitch) = self.pitch {
            if !(-89.0..=89.0).contains(&pitch) {
                return Err(format!("--pitch {pitch} is not from -89 to 89"));
            }
            orbit.pitch = pitch;
        }
        if let Some(angle) = self.angle {
            if !angle.is_finite() {
                return Err("--angle is not a number".into());
            }
            orbit.angle = angle.rem_euclid(360.0);
        }
        if let Some(place) = self.look_at {
            orbit.look_at = place.into();
        }
        Ok(orbit)
    }
}

fn parse_size(text: &str) -> Result<(u32, u32), String> {
    let parts = text.split_once(['x', 'X']);
    let size = parts.and_then(|(w, h)| Some((w.parse().ok()?, h.parse().ok()?)));
    size.filter(|&(w, h)| w >= 640 && h >= 360)
        .ok_or_else(|| format!("\"{text}\" is not a size like 1920x1080 (at least 640x360)"))
}

/// Which workspace has the middle of the window.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Active {
    /// No file is open.
    Nothing,
    /// A screen, a component or the styles.
    Interface,
    /// An effect.
    Effects,
    /// A story or a piece of stories.
    Stories,
    /// A map.
    Maps,
    /// A picture, a model or a sound, to look at.
    Viewer,
}

struct Editor {
    workspace: Workspace,
    effects: Effects,
    viewer: viewer::Viewer,
    play: play::Play,
    /// Made when a story is first opened: only then is the game data read.
    stories: Option<Stories>,
    /// Made when a map is first opened.
    maps: Option<Maps>,
    /// A thread reads the maps for that.
    reading: Option<Reading>,
    /// The folder of the game data, with the stories and the maps.
    data: PathBuf,
    /// Where the open files and the layout are kept for the next run, and
    /// what was last written there. None: this run is not remembered.
    session: Option<(PathBuf, session::Session)>,
    /// The folder above the assets: what the files of a session are named
    /// from.
    base: PathBuf,
    /// How wide the left side is.
    left: f32,
    shell: Shell,
    active: Active,
    /// What last happened, for the line at the bottom while the interface
    /// is not shown.
    note: String,
    /// The effects were shown in the last frame.
    was_effects: bool,
    /// The same for the maps.
    was_maps: bool,
    styled: bool,
    shots: Shots,
    /// Pictures that were asked for besides those, and have not arrived.
    beside: Vec<PathBuf>,
    frames: u32,
    pace: assets::laps::Frames,
    title: String,
}

/// All maps are being read, and what is to be done when they are.
struct Reading {
    read: Receiver<Result<maps::Read, String>>,
    /// To be opened then.
    open: Option<PathBuf>,
    ask_new: bool,
}

impl Editor {
    /// The file that is worked on.
    fn current(&self) -> Option<PathBuf> {
        match self.active {
            Active::Nothing => None,
            Active::Interface => Some(self.workspace.current_path()),
            Active::Effects => self.effects.current_path(),
            Active::Stories => self.stories.as_ref().and_then(Stories::current_path),
            Active::Maps => match &self.maps {
                Some(maps) => maps.current_path(),
                None => self.reading.as_ref()?.open.clone(),
            },
            Active::Viewer => self.viewer.current_path(),
        }
    }

    /// The file is a story or a piece.
    fn is_story(&self, path: &Path) -> bool {
        path.starts_with(self.data.join("stories")) && path.extension().is_some_and(|e| e == "json")
    }

    /// A map, or a component of maps.
    fn is_map(&self, path: &Path) -> bool {
        let components = self.data.join("maps").join("components");
        if path.starts_with(components) {
            return path.extension().is_some_and(|e| e == "component");
        }
        path.parent() == Some(self.data.join("maps").as_path())
            && path.extension().is_some_and(|e| e == "map")
    }

    /// The workspace of the maps. None: they cannot be read, which is said.
    fn maps(&mut self) -> Option<&mut Maps> {
        if self.maps.is_none() {
            self.read_maps();
            self.maps_read(true);
        }
        self.maps.as_mut()
    }

    /// Begins to read the maps, unless that is going on already.
    fn read_maps(&mut self) -> &mut Reading {
        let (data, assets) = (&self.data, self.shell.project.assets());
        self.reading.get_or_insert_with(|| {
            let (give, read) = channel();
            let data = data.clone();
            std::thread::spawn(move || {
                // Nobody waits for it any more if the window is gone.
                let _ = give.send(maps::Read::new(&data, assets.as_deref()));
            });
            Reading {
                read,
                open: None,
                ask_new: false,
            }
        })
    }

    /// Goes on once the maps are read. `wait`: until then.
    fn maps_read(&mut self, wait: bool) {
        let Some(reading) = &self.reading else {
            return;
        };
        let failed = || Err("reading them has failed".to_owned());
        let read = match reading.read.try_recv() {
            Ok(read) => read,
            Err(TryRecvError::Empty) if wait => reading.read.recv().unwrap_or_else(|_| failed()),
            Err(TryRecvError::Empty) => return,
            Err(TryRecvError::Disconnected) => failed(),
        };
        let Some(Reading { open, ask_new, .. }) = self.reading.take() else {
            return;
        };
        match read {
            Ok(read) => {
                let mut maps = Maps::of(read, self.shell.project.assets());
                if ask_new {
                    maps.ask_new();
                }
                self.maps = Some(maps);
                if let Some(path) = open {
                    let shown = self.active;
                    self.open(&path, None);
                    // Something else may have been gone to meanwhile.
                    if shown != Active::Maps {
                        self.active = shown;
                    } else if self.current().as_ref() != Some(&path) {
                        self.active = Active::Nothing;
                    }
                }
            }
            Err(problem) => {
                if self.active == Active::Maps {
                    self.active = Active::Nothing;
                }
                self.say(format!("The maps cannot be read: {problem}"));
            }
        }
    }

    fn stories(&mut self) -> &mut Stories {
        let data = &self.data;
        self.stories
            .get_or_insert_with(|| Stories::at(data.clone()))
    }

    /// The files with changes that are not saved.
    fn changed_paths(&self) -> Vec<PathBuf> {
        let mut changed = self.workspace.changed_paths();
        changed.extend(self.stories.iter().flat_map(Stories::changed_paths));
        changed.extend(self.maps.iter().flat_map(Maps::changed_paths));
        changed
    }

    fn save_path(&mut self, path: &Path) -> bool {
        if self.is_story(path) {
            return self.stories().save_path(path);
        }
        if self.is_map(path) {
            return self.maps().is_some_and(|maps| maps.save_path(path));
        }
        self.workspace.save_path(path)
    }

    fn save_all(&mut self) {
        self.workspace.save_all();
        self.note.clone_from(&self.workspace.shared.note);
        if let Some(stories) = &mut self.stories {
            stories.run(&Command::SaveAll);
        }
        if let Some(maps) = &mut self.maps {
            maps.save_all_now();
        }
    }

    fn say(&mut self, note: String) {
        self.workspace.shared.note.clone_from(&note);
        self.note = note;
    }

    /// Opens a file in the workspace that is for it.
    fn open(&mut self, path: &Path, variant: Option<&str>) {
        if self.is_story(path) {
            if self.stories().open_path(path) {
                self.active = Active::Stories;
            } else {
                let short = self.shell.project.short(path);
                self.say(format!("{short} cannot be opened here."));
            }
        } else if self.is_map(path) {
            let short = self.shell.project.short(path);
            match self.maps.as_mut().map(|maps| maps.open_path(path)) {
                Some(true) => self.active = Active::Maps,
                Some(false) => self.say(format!("{short} cannot be opened here.")),
                None => {
                    self.read_maps().open = Some(path.to_owned());
                    self.active = Active::Maps;
                }
            }
        } else if self.viewer.open_path(path) {
            self.active = Active::Viewer;
            self.note = format!("Opened {}.", self.shell.project.short(path));
        } else if self.workspace.open_path(path) {
            self.active = Active::Interface;
        } else if self.effects.open_path(path, variant) {
            self.active = Active::Effects;
            self.note = format!("Opened {}.", self.shell.project.short(path));
        } else {
            let short = self.shell.project.short(path);
            let refusal = self.workspace.refusal(path);
            let refusal = refusal.or_else(|| self.effects.refusal(path));
            let why =
                refusal.map_or_else(|| format!("{short} cannot be opened here."), str::to_owned);
            self.say(why);
        }
    }

    /// The folder of the screens: what is in it is read by the interface
    /// workspace, which has to read it again when its files change.
    fn in_ui(&self, path: &Path) -> bool {
        path.starts_with(&self.shell.project.places.ui)
    }

    /// What uses this file: screens and components for a component; for an effect, the
    /// files of the game and its code that name its id. None: nobody can tell.
    fn users_of(&self, path: &Path) -> Option<Vec<String>> {
        match self.shell.project.places.sort(path) {
            icons::File::Component => {
                if let Some(component) = files::map_component(path) {
                    let users = files::naming(component.ok()?.id, &[&self.data]);
                    let others = users.into_iter().filter(|file| file != path);
                    return Some(others.map(|file| self.shell.project.short(&file)).collect());
                }
                let id = self.workspace.component_at(path)?;
                Some(self.workspace.users_of(id))
            }
            icons::File::Effect => {
                let id = self.effects.effect_at(path)?;
                let assets = self.base.join("assets");
                let code = self.base.join("client/src");
                let own = [Some(path.to_owned()), self.effects.variants_file(path)];
                let users = files::naming(id, &[&self.data, &assets, &code]);
                let others = users.into_iter().filter(|file| {
                    let file = Some(file);
                    own.iter().all(|own| own.as_ref() != file)
                });
                Some(others.map(|file| self.shell.project.short(&file)).collect())
            }
            _ => None,
        }
    }

    /// What the menu of a file in the Project panel asks for.
    fn ask_file(&mut self, path: &Path, what: project::FileAsk) {
        let sort = self.shell.project.places.sort(path);
        if self.in_ui(path) && !self.workspace.changed_paths().is_empty() {
            self.say("Save the screens first: their files are read again after this.".to_owned());
            return;
        }
        match what {
            project::FileAsk::Rename => {
                let note = match sort {
                    icons::File::Component => {
                        let users = self.users_of(path).unwrap_or_default().len();
                        format!("{users} files use it, and go on doing so.")
                    }
                    icons::File::Screen => {
                        "The game opens a panel by its name: code that names it has to follow."
                            .to_owned()
                    }
                    icons::File::Effect => {
                        "What plays it goes on doing so. Only a script that calls it by its \
                         name has to follow."
                            .to_owned()
                    }
                    _ => "Files that name it are not changed.".to_owned(),
                };
                self.shell.files = Some(files::Dialog::rename(path, vec![note]));
            }
            project::FileAsk::Duplicate => {
                let done = self.duplicate(path);
                self.say(done.unwrap_or_else(|problem| format!("Not copied. {problem}")));
            }
            project::FileAsk::Delete => {
                let known = self.users_of(path);
                let mut notes = Vec::new();
                if self.effects.variants_file(path).is_some() {
                    notes.push("Its variants go with it.".to_owned());
                }
                if known.is_none() {
                    notes.push("Whether something still names it is not checked.".to_owned());
                }
                let users = known.unwrap_or_default();
                self.shell.files = Some(files::Dialog::Delete {
                    path: path.to_owned(),
                    users,
                    notes,
                });
            }
        }
    }

    fn duplicate(&mut self, path: &Path) -> Result<String, String> {
        let copy = files::free_copy(path);
        let failed = |error: std::io::Error| format!("{}: {error}", copy.display());
        match self.shell.project.places.sort(path) {
            icons::File::Component => {
                // It is another component: with an id of its own.
                let id = ids::AssetId::new_random();
                let text = files::named_component(path, &files::stem(&copy), Some(id))?;
                std::fs::write(&copy, text).map_err(failed)?;
            }
            icons::File::Effect => self.effects.duplicate(path, &copy)?,
            _ => {
                std::fs::copy(path, &copy).map_err(failed)?;
            }
        }
        if self.in_ui(path) {
            self.workspace.reload(None);
        }
        self.shell.project.reveal(&copy);
        Ok(format!("Made {}.", self.shell.project.short(&copy)))
    }

    /// Does what a question about a file ended with.
    fn do_file(&mut self, wanted: files::Wanted) -> Result<String, String> {
        let failed = |path: &Path, error: std::io::Error| format!("{}: {error}", path.display());
        match wanted {
            files::Wanted::NewFolder(folder) => {
                std::fs::create_dir(&folder).map_err(|e| failed(&folder, e))?;
                self.shell.project.reveal(&folder);
                Ok(format!("Made {}.", self.shell.project.short(&folder)))
            }
            files::Wanted::Rename { from, to } => {
                let was_current = self.current().as_deref() == Some(from.as_path());
                match self.shell.project.places.sort(&from) {
                    icons::File::Component => files::rename_component(&from, &to)?,
                    icons::File::Effect => self.effects.rename(&from, &to)?,
                    _ => {
                        std::fs::rename(&from, &to).map_err(|e| failed(&from, e))?;
                        // How it is imported goes with it.
                        let meta = engine::import::meta_path(&from);
                        if meta.is_file() {
                            std::fs::rename(&meta, engine::import::meta_path(&to))
                                .map_err(|e| failed(&meta, e))?;
                        }
                    }
                }
                if self.in_ui(&from) {
                    self.workspace.reload(was_current.then_some(to.as_path()));
                }
                for tab in &mut self.shell.tabs {
                    if *tab == from {
                        tab.clone_from(&to);
                    }
                }
                if was_current {
                    self.open(&to, None);
                }
                self.shell.project.reveal(&to);
                Ok(format!("Renamed to {}.", self.shell.project.short(&to)))
            }
            files::Wanted::Delete(path) => {
                let variants = self.effects.variants_file(&path);
                let was_current = self.current().as_deref() == Some(path.as_path());
                trash::delete(&path).map_err(|e| format!("{}: {e}", path.display()))?;
                let meta = engine::import::meta_path(&path);
                if meta.is_file() {
                    trash::delete(&meta).map_err(|e| format!("{}: {e}", meta.display()))?;
                }
                if let Some(variants) = variants {
                    trash::delete(&variants).map_err(|e| format!("{}: {e}", variants.display()))?;
                }
                let index = self.shell.tabs.iter().position(|tab| *tab == path);
                if let Some(index) = index {
                    self.shell.tabs.remove(index);
                }
                if self.in_ui(&path) {
                    self.workspace.reload(None);
                }
                if was_current {
                    self.active = Active::Nothing;
                    let next = index
                        .unwrap_or(0)
                        .min(self.shell.tabs.len().saturating_sub(1));
                    if let Some(next) = self.shell.tabs.get(next).cloned() {
                        self.open(&next, None);
                    }
                }
                Ok(format!(
                    "Moved {} to the recycle bin.",
                    self.shell.project.short(&path)
                ))
            }
        }
    }

    /// Closes the tab of a file. One with changes is asked about first,
    /// unless `sure`.
    fn close(&mut self, path: &Path, sure: bool) {
        if !sure && self.changed_paths().iter().any(|p| p == path) {
            self.shell.ask = Some(Ask::Close(path.to_owned()));
            return;
        }
        let was_current = self.current().as_deref() == Some(path);
        if self.is_story(path) {
            self.stories().discard(path);
        } else if self.is_map(path) {
            if let Some(maps) = &mut self.maps {
                maps.discard(path);
            }
            if let Some(reading) = &mut self.reading {
                reading.open.take_if(|open| open == path);
            }
        } else {
            self.workspace.close_path(path);
        }
        let Some(index) = self.shell.tabs.iter().position(|tab| tab == path) else {
            return;
        };
        self.shell.tabs.remove(index);
        if !was_current {
            return;
        }
        self.active = Active::Nothing;
        let next = index.min(self.shell.tabs.len().saturating_sub(1));
        if let Some(next) = self.shell.tabs.get(next).cloned() {
            self.open(&next, None);
        }
    }

    /// The panels of the window. True if the editor is to end.
    fn panels(&mut self, ctx: &egui::Context) -> bool {
        let egui = ctx;
        let mut root = shell::root(egui);
        let mut quit = false;
        self.maps_read(false);
        if self.reading.is_some() {
            egui.request_repaint();
        }
        // A story that was renamed or deleted has no tab any more.
        if let Some(stories) = &self.stories {
            let folder = self.data.join("stories");
            self.shell
                .tabs
                .retain(|tab| !tab.starts_with(&folder) || stories.knows(tab));
        }
        // Neither has one whose file was renamed or moved, but the same thing goes on being
        // open under its new name.
        let mut moved = self.workspace.take_moved();
        moved.extend(self.effects.take_moved());
        for (from, to) in moved {
            for tab in self.shell.tabs.iter_mut().filter(|tab| **tab == from) {
                tab.clone_from(&to);
            }
        }
        // A map that was made, or gone to through a portal.
        if let Some(path) = self.maps.as_mut().and_then(Maps::take_opened) {
            self.open(&path, None);
        }
        let current = self.current();
        if let Some(path) = &current {
            if !self.shell.tabs.contains(path) {
                self.shell.tabs.push(path.clone());
                self.shell.project.reveal(path);
            }
        }
        if self.active == Active::Effects && self.effects.bare() {
            self.effects.keys(egui);
            self.effects.center(&mut root);
            return false;
        }
        let mut marks = HashMap::new();
        self.workspace.marks(&mut marks);
        self.effects.marks(&mut marks);
        self.viewer.marks(&mut marks);
        if let Some(stories) = &self.stories {
            stories.marks(&mut marks);
        }
        if let Some(maps) = &self.maps {
            maps.marks(&mut marks);
        }
        let save_all = !self.changed_paths().is_empty();

        let active = self.active;
        let can = match active {
            Active::Nothing => Can {
                new_panel: true,
                ..Can::default()
            },
            Active::Interface => self.workspace.can(),
            Active::Effects => Can {
                new_panel: true,
                ..self.effects.can()
            },
            Active::Stories => self.stories.as_ref().map(Stories::can).unwrap_or_default(),
            Active::Maps => self.maps.as_ref().map(Maps::can).unwrap_or_default(),
            Active::Viewer => Can {
                file: true,
                new_panel: true,
                ..Can::default()
            },
        };
        let can = Can { save_all, ..can };
        let (workspace, effects) = (&mut self.workspace, &mut self.effects);
        let (stories, viewer) = (&mut self.stories, &mut self.viewer);
        self.shell.playing = self.play.running();
        if self.shell.maps.is_empty() {
            self.shell.maps = play::maps(&self.base);
        }
        self.shell.play_failure(root.ctx());
        let maps = &mut self.maps;
        let mut commands = self.shell.menu(&mut root, can, |ui| match active {
            Active::Nothing => {}
            Active::Viewer => viewer.view_menu(ui),
            Active::Interface => workspace.view_menu(ui),
            Active::Effects => effects.view_menu(ui),
            Active::Stories => {
                if let Some(stories) = stories {
                    stories.view_menu(ui);
                }
            }
            Active::Maps => {
                if let Some(maps) = maps {
                    maps.view_menu(ui);
                }
            }
        });
        match active {
            Active::Nothing => {}
            Active::Viewer => self.viewer.read(egui),
            Active::Interface => {
                self.workspace.begin(egui);
                self.workspace.toolbar(&mut root);
            }
            Active::Effects => {
                self.effects.keys(egui);
                self.effects.toolbar(&mut root);
            }
            Active::Stories => {
                if let Some(stories) = &mut self.stories {
                    stories.begin(egui);
                    stories.toolbar(&mut root);
                }
            }
            Active::Maps => {
                if let Some(maps) = &mut self.maps {
                    maps.begin(egui);
                    maps.toolbar(&mut root);
                }
            }
        }
        if let (Some(maps), Some(stories)) = (&mut self.maps, &mut self.stories) {
            if maps.take_saved() {
                stories.maps_changed();
            }
        }
        let told;
        let (note, right) = match (active, &self.stories) {
            (Active::Interface, _) => {
                (self.workspace.shared.note.as_str(), self.workspace.status())
            }
            (Active::Effects, _) => (self.note.as_str(), self.effects.status()),
            (Active::Stories, Some(stories)) => (stories.note(), stories.status()),
            (Active::Viewer, _) => (self.note.as_str(), self.viewer.status()),
            (Active::Maps, _) => match &self.maps {
                Some(maps) => {
                    told = maps.told();
                    (&*told, maps.status())
                }
                None => ("Reading the maps…", Vec::new()),
            },
            _ => (self.note.as_str(), Vec::new()),
        };
        let mut right = right;
        if let Some(path) = &current {
            right.push(self.shell.project.short(path).replace('\\', "/"));
        }
        right.reverse();
        Shell::status(&mut root, note, &right);

        let variant = match active {
            Active::Effects => self.effects.current_variant().map(str::to_owned),
            _ => None,
        };
        let shown = current.as_deref().map(|path| (path, variant.as_deref()));
        let mut asked = project::Asked::default();
        // What a workspace has below the files.
        let has_lower = matches!(active, Active::Interface | Active::Stories | Active::Maps);
        let wide = active == Active::Stories && self.stories.as_ref().is_some_and(Stories::wide);
        if (self.shell.show_project || has_lower) && !wide {
            let (shell, workspace) = (&mut self.shell, &mut self.workspace);
            let (stories, maps) = (&mut self.stories, &mut self.maps);
            let mut lower = |ui: &mut egui::Ui| match (active, stories.as_mut()) {
                (Active::Stories, Some(stories)) => stories.lower(ui),
                (Active::Interface, _) => workspace.hierarchy(ui),
                (Active::Maps, _) => {
                    if let Some(maps) = maps {
                        maps.lower(ui);
                    }
                }
                _ => {}
            };
            let left = egui::Panel::left("left")
                .resizable(true)
                .default_size(self.left)
                .size_range(240.0..=640.0)
                .show(&mut root, |ui| {
                    if has_lower {
                        if !shell.show_project {
                            lower(ui);
                            return;
                        }
                        let (top, bottom) = shell.split(ui);
                        let mut below = ui.new_child(egui::UiBuilder::new().max_rect(bottom));
                        below.set_clip_rect(bottom.expand2(egui::vec2(8.0, 0.0)));
                        lower(&mut below);
                        let mut above = ui.new_child(egui::UiBuilder::new().max_rect(top));
                        above.set_clip_rect(top.expand2(egui::vec2(8.0, 0.0)));
                        asked = shell.project.show(&mut above, &marks, shown);
                        return;
                    }
                    asked = shell.project.show(ui, &marks, shown);
                });
            self.left = left.response.rect.width();
        }
        match active {
            Active::Nothing => {}
            Active::Interface => self.workspace.sides(&mut root, self.shell.show_inspector),
            Active::Effects => self.effects.sides(&mut root, self.shell.show_inspector),
            Active::Stories => {
                if let Some(stories) = &mut self.stories {
                    stories.sides(&mut root, self.shell.show_inspector);
                }
            }
            Active::Viewer => self.viewer.sides(&mut root, self.shell.show_inspector),
            Active::Maps => {
                if let Some(maps) = &mut self.maps {
                    maps.sides(&mut root, self.shell.show_inspector);
                }
            }
        }
        commands.extend(self.shell.tab_strip(&mut root, current.as_deref(), &marks));
        // What the menus ask of the open file, before its frame ends.
        for command in &commands {
            match (active, command, &mut self.stories) {
                (_, Command::SaveAll, _) => self.save_all(),
                (Active::Interface, _, _) => self.workspace.run(command),
                (Active::Stories, _, Some(stories)) => stories.run(command),
                (Active::Maps, ..) => {
                    if let Some(maps) = &mut self.maps {
                        maps.run(command);
                    }
                }
                _ => {}
            }
        }
        match (active, &mut self.stories) {
            (Active::Interface, _) => self.workspace.center(&mut root),
            (Active::Effects, _) => self.effects.center(&mut root),
            (Active::Stories, Some(stories)) => stories.center(&mut root),
            (Active::Viewer, _) => self.viewer.center(&mut root),
            (Active::Maps, _) if self.maps.is_some() => {
                if let Some(maps) = &mut self.maps {
                    maps.center(&mut root);
                }
            }
            (Active::Maps, _) => Shell::stage(&mut root),
            _ => Shell::empty(&mut root),
        }
        match active {
            Active::Nothing => self.shell.shortcuts(egui, "", &[]),
            Active::Interface => self.shell.shortcuts(egui, "Screens", workspace::KEYS),
            Active::Effects => self.shell.shortcuts(egui, "Effects", effects::KEYS),
            Active::Stories => self.shell.shortcuts(egui, "Stories", stories::KEYS),
            Active::Viewer => self.shell.shortcuts(egui, "Models", viewer::KEYS),
            Active::Maps => self.shell.shortcuts(egui, "Maps", maps::KEYS),
        }

        if let Some((path, variant)) = asked.open {
            self.open(&path, variant.as_deref());
        }
        if let Some(path) = asked.reveal {
            commands.push(Command::Reveal(Some(path)));
        }
        if asked.new_panel {
            commands.push(Command::NewPanel);
        }
        if let Some((path, what)) = asked.file {
            if self.is_story(&path) {
                // Its questions are asked where the stories are shown.
                self.active = Active::Stories;
                self.stories().ask_file(&path, what);
            } else {
                self.ask_file(&path, what);
            }
        }
        if let Some(parent) = asked.new_folder {
            self.shell.files = Some(files::Dialog::NewFolder {
                parent,
                name: String::new(),
            });
        }
        if let Some(mut dialog) = self.shell.files.take() {
            match dialog.show(egui) {
                files::Step::Open => self.shell.files = Some(dialog),
                files::Step::Cancelled => {}
                files::Step::Do(wanted) => {
                    let done = self.do_file(wanted);
                    self.say(done.unwrap_or_else(|problem| format!("Not done. {problem}")));
                }
            }
        }
        if asked.new_story || asked.new_piece {
            self.active = Active::Stories;
            self.stories().ask_new(asked.new_piece);
        }
        if asked.new_map {
            match &mut self.maps {
                Some(maps) => maps.ask_new(),
                None => self.read_maps().ask_new = true,
            }
            self.active = Active::Maps;
        }
        if let Some(note) = asked.note {
            self.say(note);
        }
        for command in commands {
            match command {
                Command::Activate(path) => self.open(&path, None),
                Command::Close(path) => {
                    if let Some(path) = path.or_else(|| self.current()) {
                        self.close(&path, false);
                    }
                }
                Command::CloseOthers(keep) => {
                    for path in self.shell.tabs.clone() {
                        // One with changes stays: one question at a time.
                        let changed = self.changed_paths().contains(&path);
                        if path != keep && !changed {
                            self.close(&path, true);
                        }
                    }
                    self.open(&keep, None);
                }
                Command::Reveal(path) => {
                    if let Some(path) = path.or_else(|| self.current()) {
                        self.say(shell::reveal(&path));
                    }
                }
                Command::NewPanel if active != Active::Interface => {
                    self.active = Active::Interface;
                    self.workspace.run(&Command::NewPanel);
                }
                Command::Play(map) => {
                    let started = self.play.start(&self.base, map.as_deref());
                    self.shell.play_failed = started.err();
                }
                Command::StopPlaying => self.play.stop(),
                Command::Quit => {
                    if self.changed_paths().is_empty() {
                        quit = true;
                    } else {
                        self.shell.ask = Some(Ask::Quit);
                    }
                }
                _ => {}
            }
        }

        let about: Vec<PathBuf> = match &self.shell.ask {
            Some(Ask::Close(path)) => vec![path.clone()],
            Some(Ask::Quit) => self.changed_paths(),
            None => Vec::new(),
        };
        let names: Vec<String> = about
            .iter()
            .map(|path| self.shell.project.short(path).replace('\\', "/"))
            .collect();
        match self.shell.question(egui, &names) {
            Some((Ask::Close(path), Answer::Save)) => {
                if self.save_path(&path) {
                    self.close(&path, true);
                }
            }
            Some((Ask::Close(path), Answer::Discard)) => self.close(&path, true),
            Some((Ask::Quit, Answer::Save)) => {
                self.save_all();
                quit = self.changed_paths().is_empty();
            }
            Some((Ask::Quit, Answer::Discard)) => quit = true,
            Some((_, Answer::Cancel)) | None => {}
        }
        quit
    }

    /// The open files and the layout, as the next run finds them.
    fn session(&self, pixels: (u32, u32)) -> session::Session {
        let named = |path: &Path| {
            let inside = path.strip_prefix(&self.base).ok()?;
            Some(inside.to_string_lossy().replace('\\', "/"))
        };
        session::Session {
            tabs: self
                .shell
                .tabs
                .iter()
                .filter_map(|tab| named(tab))
                .collect(),
            current: self.current().as_deref().and_then(named),
            show_project: self.shell.show_project,
            show_inspector: self.shell.show_inspector,
            split: self.shell.split,
            left: self.left,
            size: Some(pixels),
        }
    }

    /// Opens what the last run had open, and lays the window out as it was.
    fn restore(&mut self, session: &session::Session) {
        self.shell.show_project = session.show_project;
        self.shell.show_inspector = session.show_inspector;
        self.shell.split = session.split;
        self.left = session.left;
        let there = |name: &String| Some(self.base.join(name)).filter(|path| path.exists());
        let tabs: Vec<PathBuf> = session.tabs.iter().filter_map(there).collect();
        let current = session.current.as_ref().and_then(there);
        if tabs.is_empty() {
            return;
        }
        self.shell.tabs.clone_from(&tabs);
        if let Some(current) = current.or_else(|| tabs.last().cloned()) {
            self.open(&current, None);
        }
    }

    /// Writes the session when it is not as it was last written.
    fn remember(&mut self, pixels: (u32, u32)) {
        if self.session.is_none() {
            return;
        }
        let now = self.session(pixels);
        if let Some((file, written)) = &mut self.session {
            if *written != now {
                now.write(file);
                *written = now;
            }
        }
    }

    /// The name of the window: the open file first, as it is what differs.
    fn window_title(&self) -> String {
        let Some(path) = self.current() else {
            return "MMO editor".to_owned();
        };
        let changed = self.changed_paths().contains(&path);
        let mark = if changed { " *" } else { "" };
        let short = self.shell.project.short(&path).replace('\\', "/");
        format!("{short}{mark} - MMO editor")
    }
}

impl App for Editor {
    fn frame(&mut self, ctx: &mut Context) {
        let cpu = ctx.cpu_times();
        self.pace.next(&[
            ("[panels", cpu.ui),
            ("render", cpu.render),
            ("present]", cpu.present),
        ]);
        let egui = ctx.egui();
        fit(&egui);
        if !std::mem::replace(&mut self.styled, true) {
            shell::style(&egui);
        }
        self.frames += 1;
        let in_effects = self.active == Active::Effects;
        if in_effects {
            if let Some(time) = self.shots.time_to_show(self.effects.length()) {
                self.effects.stand_at(time);
            }
            self.effects.prepare(ctx);
        } else {
            self.effects.watch();
            if self.was_effects {
                self.effects.hush(ctx);
            }
        }
        self.was_effects = in_effects;
        let in_viewer = self.active == Active::Viewer;
        if in_viewer {
            self.viewer.prepare(ctx);
        }
        let in_maps = self.active == Active::Maps;
        if let Some(maps) = self.maps.as_mut().filter(|_| in_maps) {
            timed("prepare", || maps.prepare(ctx));
        }
        if !in_maps {
            if let Some(maps) = &mut self.maps {
                timed("prepare", || maps.load_on(ctx));
            }
        }
        if self.was_maps && !in_maps {
            Maps::leave(ctx);
        }
        self.was_maps = in_maps;
        let quit = timed("ui", || self.panels(&egui));
        // Now and then, so that a run that is killed is remembered too.
        if quit || self.frames.is_multiple_of(120) {
            let size = egui.content_rect().size() * egui.pixels_per_point();
            if size.x >= 360.0 && size.y >= 360.0 {
                self.remember((size.x.round() as u32, size.y.round() as u32));
            }
        }
        if quit {
            ctx.exit();
        }
        // The panels may have gone to another workspace.
        if in_effects && self.active == Active::Effects {
            self.effects.finish(ctx);
        }
        if in_viewer && self.active == Active::Viewer {
            self.viewer.finish(ctx);
        }
        if in_maps && self.active == Active::Maps {
            if let Some(maps) = &mut self.maps {
                timed("draw", || maps.finish(ctx));
            }
        }
        let title = self.window_title();
        if title != self.title {
            ctx.set_window_title(&title);
            self.title = title;
        }
        if let Some(path) = self.maps.as_mut().and_then(Maps::take_picture) {
            self.beside.push(path.clone());
            ctx.save_screenshot(path);
        }
        let ready = self.reading.is_none() && self.maps.as_ref().is_none_or(Maps::is_ready);
        if let Some(path) = self.shots.due(self.frames, ready) {
            ctx.save_screenshot(path);
        }
    }

    fn screenshot_saved(
        &mut self,
        ctx: &mut Context,
        path: &Path,
        result: Result<(), ScreenshotError>,
    ) {
        if let Some(at) = self.beside.iter().position(|beside| beside == path) {
            self.beside.remove(at);
            match result {
                Ok(()) => println!("picture written: {}", path.display()),
                Err(error) => eprintln!("{}: {error}", path.display()),
            }
            return;
        }
        if self.shots.saved(path, result) {
            ctx.exit();
        }
    }

    /// Changes that are not saved are asked about first.
    fn close_requested(&mut self, _ctx: &mut Context) -> bool {
        if self.changed_paths().is_empty() {
            return true;
        }
        self.shell.ask = Some(Ask::Quit);
        false
    }
}

/// The editor's own texts grow with the window, so that they can be read on
/// a big monitor: as on a window 1080 pixels high, never smaller.
fn fit(ctx: &egui::Context) {
    let pixels = ctx.content_rect().height() * ctx.pixels_per_point();
    if pixels < 1.0 {
        return;
    }
    let zoom = (pixels / 1080.0).clamp(1.0, 2.5) / ctx.native_pixels_per_point().unwrap_or(1.0);
    if (ctx.zoom_factor() - zoom).abs() > 0.002 {
        ctx.set_zoom_factor(zoom);
    }
}

/// Loads every model and every picture of an effect once, so that what is
/// imported of them is kept. Says how many there were.
fn import_all(ctx: &mut Context, assets: &Path) -> String {
    let started = std::time::Instant::now();
    let (mut models, mut pictures, mut failed) = (0, 0, Vec::new());
    let mut folders = vec![assets.join("models"), assets.join("vfx")];
    while let Some(folder) = folders.pop() {
        let mut inside: Vec<PathBuf> = std::fs::read_dir(&folder)
            .into_iter()
            .flatten()
            .flatten()
            .map(|entry| entry.path())
            .collect();
        inside.sort();
        for path in inside {
            let ending = path.extension().unwrap_or_default().to_string_lossy();
            let in_effects = path.starts_with(assets.join("vfx"));
            let result = match ending.to_ascii_lowercase().as_str() {
                _ if path.is_dir() => {
                    folders.push(path);
                    continue;
                }
                "gltf" | "glb" => {
                    models += 1;
                    ctx.load_model(&path).map(drop).map_err(|e| e.to_string())
                }
                "png" if in_effects => {
                    pictures += 1;
                    let loaded = ctx.load_effect_picture(&path);
                    loaded.map(drop).map_err(|e| e.to_string())
                }
                _ => continue,
            };
            if let Err(error) = result {
                failed.push(format!("{}: {error}", path.display()));
            }
        }
    }
    // What is still being compressed belongs to this run.
    engine::import::wait();
    let kept = engine::import::cache().map_or("nowhere".to_owned(), |c| c.display().to_string());
    let mut said = format!(
        "imported {models} models and {pictures} pictures of effects in {:.1} s; kept in {kept}",
        started.elapsed().as_secs_f32()
    );
    for line in failed {
        said.push('\n');
        said.push_str(&line);
    }
    said
}

fn run(options: Options) -> anyhow::Result<()> {
    let assets = file::locate("assets");
    let assets_folder = assets.clone();
    // What is imported is made once and kept beside the assets.
    if let Some(assets) = &assets {
        engine::import::set_cache(Some(engine::import::cache_beside(assets)));
    }
    let folder = match &options.folder {
        Some(folder) => folder.clone(),
        None => {
            let assets = assets
                .as_ref()
                .context("cannot find the assets directory; give the folder with --folder")?;
            assets.join("ui")
        }
    };
    let ui_folder = folder.clone();
    let mut workspace = Workspace::new(folder);
    if options.tidy {
        let changed = workspace.tidy().context("cannot tidy the screens")?;
        println!("{changed} screens written again");
        return Ok(());
    }
    anyhow::ensure!(
        workspace.open(&options.screen),
        "there is no screen \"{}\"",
        options.screen
    );
    if let Some(reference) = options.select.clone() {
        let doc = &mut workspace.editing().doc;
        anyhow::ensure!(
            doc.screen.find(&reference).is_some(),
            "the screen has no element \"{reference}\""
        );
        doc.selected = Some(reference);
    }
    if let Some(wanted) = options.style.clone() {
        let (sort, name) = wanted.split_once('/').unwrap_or((&wanted, ""));
        let sort = match sort {
            "frame" => Sort::Frame,
            "divider" => Sort::Divider,
            _ => anyhow::bail!("\"{sort}\" is not frame or divider"),
        };
        anyhow::ensure!(
            workspace.styling.choose(sort, name),
            "there is no style \"{wanted}\""
        );
        workspace.styles_open = true;
    }
    workspace.shared.outlines = options.outlines;

    let in_effects = options.effect.is_some();
    let effects_only = [
        (options.at.is_some(), "--at"),
        (!options.times.is_empty(), "--times"),
        (options.bare, "--bare"),
        (options.solo.is_some(), "--solo"),
        (!options.set.is_empty(), "--set"),
    ];
    for (given, name) in effects_only {
        anyhow::ensure!(!given || in_effects, "{name} needs --effect");
    }
    let shots = Shots::plan(
        options.picture.clone(),
        options.pictures.clone(),
        &options.times,
        options.effect.as_deref(),
        options.at.is_some(),
    )
    .map_err(anyhow::Error::msg)?;
    let effects_folder = match &options.effects_folder {
        Some(folder) => folder.clone(),
        None => assets
            .clone()
            .unwrap_or_else(|| PathBuf::from("assets"))
            .join("vfx"),
    };
    let data = options.stories.folder();
    let shown_data = data.is_dir().then(|| data.clone());
    // Over all kinds; within its own each workspace says it beside the file.
    if let (Some(data), Some(assets)) = (&shown_data, &assets) {
        if let Err(problem) = gamedata::assets::check(data, assets) {
            eprintln!("{problem}");
            workspace.shared.note = problem;
        }
    }
    let project = Project::new(
        assets.clone(),
        ui_folder,
        effects_folder.clone(),
        shown_data,
    );
    let in_stories = options.stories.wanted();
    anyhow::ensure!(
        !(in_effects && in_stories),
        "--effect cannot be used with --story"
    );
    let in_maps = options.maps.wanted();
    anyhow::ensure!(
        !(in_maps && (in_effects || in_stories)),
        "--map cannot be used with --effect or --story"
    );
    let maps = in_maps.then(|| -> Result<Maps, String> {
        let mut laps = assets::laps::Laps::of("maps");
        let mut maps = Maps::new(&data, assets.clone())?;
        laps.done("read");
        maps.start(&options.maps)?;
        Ok(maps)
    });
    let maps = maps.transpose().map_err(anyhow::Error::msg)?;
    let stories = in_stories.then(|| Stories::new(&options.stories));
    let stories = stories.transpose().map_err(anyhow::Error::msg)?;
    let start = Start {
        folder: effects_folder,
        assets,
        effect: options.effect.clone(),
        settings: settings_of(&options.set)?,
        at: options.at,
        bare: options.bare,
        day: options.day,
        shake: !options.no_shake,
        orbit: options.orbit().map_err(anyhow::Error::msg)?,
        solo: options.solo.clone(),
    };
    // What the command line asks for is tried before there is a window.
    let effects = Effects::new(start).map_err(anyhow::Error::msg)?;
    if in_effects {
        let (errors, warnings) = effects.problems();
        for message in errors.iter().chain(&warnings) {
            println!("{message}");
        }
    }

    let hidden = shots.wanted() || options.import_all;
    let config = AppConfig {
        title: "MMO editor".to_owned(),
        size: options.size,
        take_focus: !hidden,
        visible: !hidden,
        // The editor has nothing to play.
        sound: false,
        ..Default::default()
    };
    let active = if in_effects {
        Active::Effects
    } else if in_stories {
        Active::Stories
    } else if in_maps {
        Active::Maps
    } else {
        Active::Interface
    };
    let mut shell = Shell::new(project);
    // A run that names nothing goes on where the last one stopped.
    let plain = std::env::args().len() == 1;
    let session_file = assets_folder
        .as_deref()
        .and_then(session::file)
        .filter(|_| plain);
    let last = session_file.as_deref().and_then(session::Session::read);
    let base = assets_folder.as_deref().and_then(Path::parent);
    let base = base.map(Path::to_owned).unwrap_or_default();
    let config = AppConfig {
        size: last
            .as_ref()
            .and_then(|last| last.size)
            .unwrap_or(config.size),
        ..config
    };
    match options.stage.as_deref() {
        None => {}
        Some("question") => {
            workspace.editing().doc.screen.elements.pop();
            shell.ask = Some(Ask::Quit);
        }
        Some("new-panel") => workspace.run(&Command::NewPanel),
        Some("shortcuts") => shell.open_shortcuts(),
        Some("add-behaviour") => fields::OPEN_ADD.store(true, std::sync::atomic::Ordering::Relaxed),
        Some(other) => match other.strip_prefix("search=") {
            Some(text) => shell.project.search(text),
            None => {
                anyhow::bail!("--stage {other}: not question, new-panel, shortcuts, add-behaviour or search=TEXT")
            }
        },
    }
    let editor = engine::run(config, |ctx| {
        skin::fonts(&ctx.egui());
        let mut editor = Editor {
            workspace,
            effects,
            stories,
            maps,
            reading: None,
            viewer: viewer::Viewer::new(),
            play: play::Play::default(),
            data,
            session: None,
            base,
            left: 320.0,
            shell,
            active,
            note: String::new(),
            was_effects: false,
            was_maps: false,
            styled: false,
            shots,
            beside: Vec::new(),
            frames: 0,
            pace: assets::laps::Frames::default(),
            title: String::new(),
        };
        if options.import_all {
            println!("{}", import_all(ctx, &editor.base.join("assets")));
            ctx.exit();
            return Ok(editor);
        }
        if let Some(last) = &last {
            editor.restore(last);
        }
        editor.viewer.level = options.level;
        if !hidden {
            editor.viewer.check(&editor.base.join("assets"));
        }
        if let Some(file) = &options.open {
            let path = editor.base.join(file);
            editor.open(&path, None);
        }
        editor.session = session_file.map(|file| (file, last.unwrap_or_default()));
        Ok(editor)
    })?;
    editor.shots.result().map_err(anyhow::Error::msg)
}

fn main() -> ExitCode {
    match run(Options::parse()) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("FAILED: {error:#}");
            ExitCode::FAILURE
        }
    }
}

/// What `--set NAME=VALUE` asks for.
fn settings_of(given: &[String]) -> anyhow::Result<vfx::Settings> {
    let mut settings = vfx::Settings::new();
    for entry in given {
        let wrong = || anyhow::anyhow!("--set {entry}: expected NAME=NUMBER or NAME=R,G,B");
        let (name, value) = entry.split_once('=').ok_or_else(wrong)?;
        let numbers: Result<Vec<f32>, _> = value.split(',').map(|n| n.trim().parse()).collect();
        let setting = match numbers.map_err(|_| wrong())?[..] {
            [number] => vfx::Setting::Number(number),
            [r, g, b] => vfx::Setting::Color([r, g, b]),
            _ => return Err(wrong()),
        };
        settings.insert(name.to_owned(), setting);
    }
    Ok(settings)
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::{Pos2, Rect};

    /// The editor on the assets of the game, as it starts.
    fn editor() -> (Editor, PathBuf) {
        let assets = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../assets");
        let data = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../data");
        let (ui, vfx) = (assets.join("ui"), assets.join("vfx"));
        let mut workspace = Workspace::new(ui.clone());
        assert!(workspace.open("hud"));
        let start = Start {
            folder: vfx.clone(),
            assets: None,
            effect: None,
            settings: vfx::Settings::new(),
            at: None,
            bare: false,
            day: false,
            shake: true,
            orbit: Orbit::of(Preset::Near),
            solo: None,
        };
        let editor = Editor {
            workspace,
            effects: Effects::new(start).unwrap(),
            stories: None,
            maps: None,
            reading: None,
            viewer: viewer::Viewer::new(),
            play: play::Play::default(),
            data: data.clone(),
            session: None,
            base: assets.parent().unwrap().to_owned(),
            left: 320.0,
            shell: Shell::new(Project::new(Some(assets.clone()), ui, vfx, Some(data))),
            active: Active::Interface,
            note: String::new(),
            was_effects: false,
            was_maps: false,
            styled: false,
            shots: Shots::plan(None, None, &[], None, false).unwrap(),
            beside: Vec::new(),
            frames: 0,
            pace: assets::laps::Frames::default(),
            title: String::new(),
        };
        (editor, assets)
    }

    fn frames(editor: &mut Editor, ctx: &egui::Context, count: usize) {
        for _ in 0..count {
            events(editor, ctx, Vec::new());
        }
    }

    fn events(editor: &mut Editor, ctx: &egui::Context, events: Vec<egui::Event>) {
        editor.frames += 1;
        let input = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, egui::vec2(1920.0, 1080.0))),
            time: Some(f64::from(editor.frames) * 0.016),
            events,
            ..Default::default()
        };
        let mut output = ctx.run_ui(input, |ui| {
            assert!(!editor.panels(ui.ctx()));
        });
        output.textures_delta.clear();
    }

    fn button(at: Pos2, pressed: bool) -> egui::Event {
        egui::Event::PointerButton {
            pos: at,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        }
    }

    fn click(editor: &mut Editor, ctx: &egui::Context, at: Pos2) {
        events(editor, ctx, vec![egui::Event::PointerMoved(at)]);
        events(editor, ctx, vec![button(at, true)]);
        events(editor, ctx, vec![button(at, false)]);
        // Long enough ago that the next click is not a double click.
        editor.frames += 60;
        frames(editor, ctx, 2);
    }

    /// Where something that was drawn is in the window.
    fn place(ctx: &egui::Context, what: &str, name: &str) -> Rect {
        let id = egui::Id::unique((what, name));
        let rect = ctx.data(|data| data.get_temp(id));
        rect.unwrap_or_else(|| panic!("{what} {name} was not drawn"))
    }

    /// An editor on a copy of the screens, which a test can change.
    fn editor_on_a_copy(name: &str) -> (Editor, PathBuf) {
        fn copy(from: &Path, to: &Path) {
            std::fs::create_dir_all(to).unwrap();
            for entry in std::fs::read_dir(from).unwrap().flatten() {
                let to = to.join(entry.file_name());
                if entry.path().is_dir() {
                    copy(&entry.path(), &to);
                } else {
                    std::fs::copy(entry.path(), to).unwrap();
                }
            }
        }
        let (mut editor, assets) = editor();
        let folder = std::env::temp_dir().join(format!("mmo-editor-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&folder);
        let ui = folder.join("assets").join("ui");
        copy(&assets.join("ui"), &ui);
        std::fs::create_dir_all(folder.join("assets").join("vfx")).unwrap();
        editor.workspace = Workspace::new(ui.clone());
        assert!(editor.workspace.open("hud"));
        let project = Project::new(
            Some(folder.join("assets")),
            ui,
            folder.join("assets").join("vfx"),
            None,
        );
        editor.shell = Shell::new(project);
        (editor, folder)
    }

    #[test]
    fn a_renamed_component_is_still_the_one_that_every_screen_uses() {
        let (mut editor, folder) = editor_on_a_copy("rename");
        let ui = folder.join("assets").join("ui");
        let badge = ui.join("components").join("badge.component");
        let id = editor.workspace.component_at(&badge).unwrap();
        let users = editor.workspace.users_of(id);
        assert!(users.contains(&"hud".to_owned()), "{users:?}");

        // It is used, so it cannot be deleted.
        editor.ask_file(&badge, project::FileAsk::Delete);
        let asked = editor.shell.files.take();
        assert!(matches!(asked, Some(files::Dialog::Delete { users, .. }) if !users.is_empty()));

        let hud = std::fs::read_to_string(ui.join("hud.json")).unwrap();
        let medal = files::renamed(&badge, "medal");
        let wanted = files::Wanted::Rename {
            from: badge.clone(),
            to: medal.clone(),
        };
        editor.do_file(wanted).unwrap();
        assert!(!badge.exists() && medal.exists());
        let renamed = interface::component::load(&medal).unwrap();
        assert_eq!((renamed.name.as_str(), renamed.id), ("medal", id));
        assert_eq!(editor.workspace.component_at(&medal), Some(id));
        assert_eq!(editor.workspace.users_of(id), users);
        // No other file was written. The next one that is saved has the new name in it.
        let read = || std::fs::read_to_string(ui.join("hud.json")).unwrap();
        assert_eq!(read(), hud);
        assert!(editor.workspace.open("hud"));
        editor.workspace.save();
        let label = |name: &str| format!("\"component_name\": \"{name}\"");
        assert_eq!(read(), hud.replace(&label("badge"), &label("medal")));
        assert_ne!(read(), hud);

        // A copy is another component, and nothing uses it.
        let note = editor.duplicate(&medal).unwrap();
        let copy = ui.join("components").join("medal_copy.component");
        assert!(copy.exists(), "{note}");
        let copied = interface::component::load(&copy).unwrap();
        assert_eq!(copied.name, "medal_copy");
        assert_ne!(copied.id, id);
        assert!(editor.workspace.users_of(copied.id).is_empty());

        // Renamed and moved in Explorer, it is still the same, also in its tab.
        editor.open(&medal, None);
        let ctx = egui::Context::default();
        frames(&mut editor, &ctx, 1);
        assert!(editor.shell.tabs.contains(&medal));
        let elsewhere = ui
            .join("components")
            .join("small")
            .join("any name.component");
        std::fs::create_dir(elsewhere.parent().unwrap()).unwrap();
        std::fs::rename(&medal, &elsewhere).unwrap();
        frames(&mut editor, &ctx, 62);
        assert_eq!(editor.current(), Some(elsewhere.clone()));
        assert!(editor.shell.tabs.contains(&elsewhere) && !editor.shell.tabs.contains(&medal));
        assert_eq!(editor.workspace.users_of(id), users);

        // A copy made there has the same id, which is told.
        let twice = ui.join("components").join("twice.component");
        std::fs::copy(&elsewhere, &twice).unwrap();
        frames(&mut editor, &ctx, 62);
        editor.open(&twice, None);
        for part in ["small/any name.component and twice.component", "same id"] {
            assert!(editor.note.contains(part), "{}", editor.note);
        }
        std::fs::remove_file(&twice).unwrap();
        let medal = elsewhere;

        // With changes that are not saved, the files are left alone.
        editor.workspace.editing().doc.screen.elements.pop();
        editor.ask_file(&medal, project::FileAsk::Rename);
        assert!(editor.shell.files.is_none());
        assert!(
            editor.note.contains("Save the screens first"),
            "{}",
            editor.note
        );
        std::fs::remove_dir_all(&folder).unwrap();
    }

    #[test]
    fn an_effect_is_renamed_copied_and_kept_while_the_game_uses_it() {
        let (mut editor, folder) = editor_on_a_copy("effects");
        let vfx = folder.join("assets").join("vfx");
        let game = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../assets/vfx");
        for file in ["campfire.vfx", "campfire.variants", "sword_trail.vfx"] {
            std::fs::copy(game.join(file), vfx.join(file)).unwrap();
        }
        std::fs::create_dir(vfx.join("pictures")).unwrap();
        for picture in std::fs::read_dir(game.join("pictures")).unwrap().flatten() {
            std::fs::write(vfx.join("pictures").join(picture.file_name()), "").unwrap();
        }
        let start = Start {
            folder: vfx.clone(),
            assets: None,
            effect: Some("campfire:blue".to_owned()),
            settings: vfx::Settings::new(),
            at: None,
            bare: false,
            day: false,
            shake: true,
            orbit: Orbit::of(Preset::Near),
            solo: None,
        };
        editor.effects = Effects::new(start).unwrap();
        let (fire, blaze) = (vfx.join("campfire.vfx"), vfx.join("blaze.vfx"));
        let id = editor.effects.effect_at(&fire).unwrap();
        let before = std::fs::read_to_string(&fire).unwrap();
        let wanted = |to: &str| files::Wanted::Rename {
            from: fire.clone(),
            to: vfx.join(to),
        };
        let error = editor.do_file(wanted("Not a name.vfx")).unwrap_err();
        assert!(error.contains("small letters") && fire.exists(), "{error}");
        editor.do_file(wanted("blaze.vfx")).unwrap();
        assert!(!fire.exists() && editor.effects.effect_at(&blaze) == Some(id));
        // Only its name is another one in the file, also beside the id of its variants.
        let after = std::fs::read_to_string(&blaze).unwrap();
        let (old, new) = ("\"name\": \"campfire\"", "\"name\": \"blaze\"");
        assert_eq!(after, before.replacen(old, new, 1));
        let variants = vfx.join("blaze.variants");
        assert_eq!(editor.effects.variants_file(&blaze), Some(variants.clone()));
        assert!(std::fs::read_to_string(&variants).unwrap().contains(new));

        // A copy is another effect with variants of its own.
        editor.duplicate(&blaze).unwrap();
        let copy = vfx.join("blaze_copy.vfx");
        let other = editor.effects.effect_at(&copy).unwrap();
        assert_ne!(other, id);
        let of_copy = Some(vfx.join("blaze_copy.variants"));
        assert_eq!(editor.effects.variants_file(&copy), of_copy);
        assert_eq!(editor.effects.problems().0, Vec::<String>::new());

        // The code of the game plays the trail of a blade: it cannot be deleted.
        editor.base = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("..");
        let users = editor.users_of(&vfx.join("sword_trail.vfx")).unwrap();
        assert!(
            users.iter().any(|user| user.contains("client")),
            "{users:?}"
        );
        assert_eq!(editor.users_of(&copy), Some(Vec::new()));
        std::fs::remove_dir_all(&folder).unwrap();
    }

    #[test]
    fn a_picture_and_a_sound_open_to_be_looked_at() {
        let (mut editor, assets) = editor();
        let ctx = egui::Context::default();
        frames(&mut editor, &ctx, 2);
        let frame = assets.join("ui").join("images").join("gold_frame.png");
        editor.open(&frame, None);
        frames(&mut editor, &ctx, 3);
        assert!(editor.active == Active::Viewer);
        assert_eq!(editor.viewer.status(), vec!["48 x 48".to_owned()]);
        let birds = assets.join("sounds").join("ambient_birds.wav");
        editor.open(&birds, None);
        frames(&mut editor, &ctx, 3);
        assert_eq!(editor.current(), Some(birds.clone()));
        assert!(editor.viewer.status()[0].ends_with(" s"));
        assert_eq!(editor.shell.tabs.len(), 3);
        // Its tab closes, and the one before it is in front again.
        editor.close(&birds, false);
        assert_eq!(editor.current(), Some(frame));
        // What only goes with a model is not opened.
        editor.open(&assets.join("models").join("barrel.bin"), None);
        assert!(editor.note.contains("cannot be opened"), "{}", editor.note);
    }

    #[test]
    fn the_next_run_has_the_same_files_open() {
        let (mut editor, assets) = editor();
        let ctx = egui::Context::default();
        frames(&mut editor, &ctx, 2);
        let shop = assets.join("ui").join("panels").join("shop.json");
        let fire = assets.join("vfx").join("campfire.vfx");
        editor.open(&shop, None);
        frames(&mut editor, &ctx, 2);
        editor.open(&fire, None);
        frames(&mut editor, &ctx, 2);
        editor.shell.show_inspector = false;
        let session = editor.session((1920, 1080));
        assert_eq!(session.tabs.len(), 3);
        assert_eq!(session.current.as_deref(), Some("assets/vfx/campfire.vfx"));

        let (mut next, _) = self::editor();
        next.restore(&session);
        frames(&mut next, &ctx, 2);
        assert_eq!(next.shell.tabs, editor.shell.tabs);
        assert_eq!(next.current(), Some(fire));
        assert!(!next.shell.show_inspector);
    }

    #[test]
    fn a_story_opens_from_the_project_panel_and_is_asked_about_like_any_file() {
        let (mut editor, _) = editor();
        let ctx = egui::Context::default();
        editor.shell.project.search("merchant_shop");
        frames(&mut editor, &ctx, 3);
        click(
            &mut editor,
            &ctx,
            place(&ctx, "file", "merchant_shop.json").center(),
        );
        assert!(editor.active == Active::Stories);
        let story = editor.data.join("stories").join("merchant_shop.json");
        assert_eq!(editor.current(), Some(story.clone()));
        assert!(editor.shell.tabs.contains(&story));
        assert!(editor.changed_paths().is_empty());
        // The screen is still there behind its tab.
        click(&mut editor, &ctx, place(&ctx, "tab", "hud.json").center());
        assert!(editor.active == Active::Interface);
        // Its tab closes without a question, as nothing was changed.
        editor.close(&story, false);
        assert!(editor.shell.ask.is_none());
        assert!(!editor.shell.tabs.contains(&story));
    }

    #[test]
    fn a_map_is_opened_saved_and_closed_like_any_file() {
        fn copy(from: &Path, to: &Path) {
            std::fs::create_dir_all(to).unwrap();
            for entry in std::fs::read_dir(from).unwrap().flatten() {
                let to = to.join(entry.file_name());
                if entry.path().is_dir() {
                    copy(&entry.path(), &to);
                } else {
                    std::fs::copy(entry.path(), to).unwrap();
                }
            }
        }
        let (mut editor, _) = editor();
        let folder = std::env::temp_dir().join(format!("mmo-editor-map-{}", std::process::id()));
        copy(&editor.data, &folder);
        editor.data.clone_from(&folder);
        let ctx = egui::Context::default();
        frames(&mut editor, &ctx, 2);
        editor.stories();
        let meadow = folder.join("maps").join("meadow.map");
        editor.open(&meadow, None);
        frames(&mut editor, &ctx, 3);
        assert!(editor.active == Active::Maps);
        assert_eq!(editor.current(), Some(meadow.clone()));
        assert!(editor.shell.tabs.contains(&meadow));
        assert!(editor.changed_paths().is_empty());

        editor.maps().unwrap().rename_for_test("The wide meadow");
        frames(&mut editor, &ctx, 2);
        assert_eq!(editor.changed_paths(), std::slice::from_ref(&meadow));
        // Closing asks, and the question can be answered with saving.
        editor.close(&meadow, false);
        assert!(editor.shell.ask.is_some());
        editor.shell.ask = None;
        assert!(editor.save_path(&meadow));
        assert!(editor.changed_paths().is_empty());
        let text = std::fs::read_to_string(&meadow).unwrap();
        assert!(text.contains("The wide meadow"));
        // The stories have read the maps again after the next frame.
        frames(&mut editor, &ctx, 1);
        assert!(!editor.maps().unwrap().take_saved());
        editor.close(&meadow, false);
        assert!(!editor.shell.tabs.contains(&meadow));
        std::fs::remove_dir_all(&folder).unwrap();
    }

    #[test]
    fn the_editor_goes_on_while_the_maps_are_read() {
        let (mut editor, assets) = editor();
        let ctx = egui::Context::default();
        frames(&mut editor, &ctx, 2);
        let map = |name: &str| editor.data.join("maps").join(name);
        let (meadow, town) = (map("meadow.map"), map("town.map"));
        // The tab is there at once, before anything is read.
        editor.open(&meadow, None);
        assert!(editor.active == Active::Maps && editor.maps.is_none());
        assert_eq!(editor.current(), Some(meadow.clone()));
        frames(&mut editor, &ctx, 1);
        assert!(editor.shell.tabs.contains(&meadow));
        // Another file can be worked on meanwhile, and stays in front.
        let shop = assets.join("ui").join("panels").join("shop.json");
        editor.open(&shop, None);
        frames(&mut editor, &ctx, 2);
        editor.maps_read(true);
        assert!(editor.active == Active::Interface && editor.reading.is_none());
        frames(&mut editor, &ctx, 1);
        assert_eq!(editor.current(), Some(shop));
        editor.open(&meadow, None);
        frames(&mut editor, &ctx, 1);
        assert_eq!(editor.maps().unwrap().current_path(), Some(meadow.clone()));

        // A tab that is closed before it is there does not come back.
        editor.maps = None;
        editor.open(&town, None);
        frames(&mut editor, &ctx, 1);
        if editor.maps.is_none() {
            editor.close(&town, false);
            editor.maps_read(true);
            frames(&mut editor, &ctx, 1);
            assert!(!editor.shell.tabs.contains(&town));
        }
    }

    #[test]
    fn clicks_in_the_project_panel_and_on_tabs_open_and_close_files() {
        let (mut editor, assets) = editor();
        let ctx = egui::Context::default();
        frames(&mut editor, &ctx, 3);
        let shop = assets.join("ui").join("panels").join("shop.json");
        // The rows of the tree are far down: the search brings them up.
        editor.shell.project.search("shop");
        frames(&mut editor, &ctx, 3);
        click(&mut editor, &ctx, place(&ctx, "file", "shop.json").center());
        assert_eq!(editor.current(), Some(shop.clone()));

        editor.shell.project.search("holy_wave.vfx");
        frames(&mut editor, &ctx, 3);
        click(
            &mut editor,
            &ctx,
            place(&ctx, "file", "holy_wave.vfx").center(),
        );
        assert!(editor.active == Active::Effects);
        assert_eq!(editor.shell.tabs.len(), 3);

        // A file without a workspace says so and nothing else happens.
        editor.shell.project.search("townsfolk");
        frames(&mut editor, &ctx, 3);
        click(
            &mut editor,
            &ctx,
            place(&ctx, "file", "townsfolk.toml").center(),
        );
        assert!(editor.active == Active::Effects);
        assert!(editor.note.contains("no workspace"), "{}", editor.note);

        // A tab brings its file to the front, its cross closes it.
        click(&mut editor, &ctx, place(&ctx, "tab", "shop.json").center());
        assert_eq!(editor.current(), Some(shop.clone()));
        click(
            &mut editor,
            &ctx,
            place(&ctx, "tab cross", "shop.json").center(),
        );
        assert!(!editor.shell.tabs.contains(&shop));
        assert!(
            editor.active == Active::Effects,
            "the neighbour is in front"
        );
    }

    #[test]
    fn a_component_is_dragged_from_the_project_panel_onto_the_screen() {
        let (mut editor, _) = editor();
        let ctx = egui::Context::default();
        editor.shell.project.search("badge");
        frames(&mut editor, &ctx, 3);
        let instances = |editor: &mut Editor| {
            let screen = &editor.workspace.editing().doc.screen;
            let of_badge = |r: &String| {
                let kind = &screen.find(r).unwrap().kind;
                matches!(kind, interface::screen::Kind::Instance { component_name, .. } if component_name == "badge")
            };
            screen.references().iter().filter(|r| of_badge(r)).count()
        };
        let before = instances(&mut editor);
        let from = place(&ctx, "file", "badge.component").center();
        let to = Pos2::new(960.0, 560.0);
        events(&mut editor, &ctx, vec![egui::Event::PointerMoved(from)]);
        events(&mut editor, &ctx, vec![button(from, true)]);
        for part in [0.2, 0.6, 1.0] {
            let at = from + (to - from) * part;
            events(&mut editor, &ctx, vec![egui::Event::PointerMoved(at)]);
        }
        events(&mut editor, &ctx, vec![button(to, false)]);
        frames(&mut editor, &ctx, 2);
        assert_eq!(instances(&mut editor), before + 1);
        assert!(editor.workspace.can().undo);
    }

    #[test]
    fn a_file_opens_in_its_workspace_and_has_a_tab_that_closes() {
        let (mut editor, assets) = editor();
        let ctx = egui::Context::default();
        frames(&mut editor, &ctx, 2);
        let hud = assets.join("ui").join("hud.json");
        assert_eq!(editor.shell.tabs, vec![hud.clone()]);
        assert_eq!(editor.window_title(), "assets/ui/hud.json - MMO editor");

        // An effect, with one of its variants.
        let campfire = assets.join("vfx").join("campfire.vfx");
        editor.open(&campfire, Some("blue"));
        frames(&mut editor, &ctx, 2);
        assert!(editor.active == Active::Effects);
        assert_eq!(editor.effects.current_variant(), Some("blue"));
        assert_eq!(editor.shell.tabs, vec![hud.clone(), campfire.clone()]);

        // The styles and a panel are of the interface.
        let styles = assets.join("ui").join("styles.json");
        editor.open(&styles, None);
        frames(&mut editor, &ctx, 2);
        assert!(editor.active == Active::Interface && editor.workspace.styles_open);
        let shop = assets.join("ui").join("panels").join("shop.json");
        editor.open(&shop, None);
        frames(&mut editor, &ctx, 2);
        assert_eq!(editor.current(), Some(shop.clone()));
        assert_eq!(editor.shell.tabs.len(), 4);

        // What has no workspace stays where it is and says so.
        editor.open(&assets.join("townsfolk.toml"), None);
        assert_eq!(editor.current(), Some(shop.clone()));
        assert!(editor.note.contains("cannot be opened"), "{}", editor.note);

        // Closing the tab in front goes to its neighbour.
        editor.close(&shop, false);
        frames(&mut editor, &ctx, 2);
        assert_eq!(editor.current(), Some(styles.clone()));
        editor.close(&hud, false);
        assert_eq!(editor.shell.tabs, vec![campfire.clone(), styles.clone()]);
        editor.close(&styles, false);
        frames(&mut editor, &ctx, 2);
        assert!(editor.active == Active::Effects);
        editor.close(&campfire, false);
        frames(&mut editor, &ctx, 2);
        assert!(editor.active == Active::Nothing && editor.shell.tabs.is_empty());
        assert_eq!(editor.window_title(), "MMO editor");
    }

    #[test]
    fn a_file_with_changes_is_asked_about_before_its_tab_closes() {
        let (mut editor, assets) = editor();
        let ctx = egui::Context::default();
        frames(&mut editor, &ctx, 2);
        let hud = assets.join("ui").join("hud.json");
        let count = editor.workspace.editing().doc.screen.elements.len();
        editor.workspace.editing().doc.screen.elements.pop();
        frames(&mut editor, &ctx, 2);
        assert_eq!(editor.workspace.changed_paths(), vec![hud.clone()]);
        assert_eq!(editor.window_title(), "assets/ui/hud.json * - MMO editor");

        editor.close(&hud, false);
        assert_eq!(editor.shell.ask, Some(Ask::Close(hud.clone())));
        assert_eq!(editor.shell.tabs, vec![hud.clone()]);
        // The question stays until it is answered.
        frames(&mut editor, &ctx, 2);
        assert_eq!(editor.shell.ask, Some(Ask::Close(hud.clone())));

        // "Don't save": the tab closes and the file is as it was.
        editor.shell.ask = None;
        editor.close(&hud, true);
        assert!(editor.shell.tabs.is_empty());
        assert!(editor.workspace.changed_paths().is_empty());
        editor.open(&hud, None);
        frames(&mut editor, &ctx, 2);
        assert_eq!(editor.workspace.editing().doc.screen.elements.len(), count);
    }
}
