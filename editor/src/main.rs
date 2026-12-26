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

use anyhow::Context as _;
use clap::Parser;
use engine::{egui, App, AppConfig, Context, ScreenshotError};
use interface::style::Sort;
use interface::{file, skin};

use effects::{Effects, Orbit, Preset, Start};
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
    /// Start in the effects workspace with this effect: the name of its
    /// file without .vfx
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
    /// The folder of the game data, with the stories.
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
    styled: bool,
    shots: Shots,
    frames: u32,
    title: String,
}

impl Editor {
    /// The file that is worked on.
    fn current(&self) -> Option<PathBuf> {
        match self.active {
            Active::Nothing => None,
            Active::Interface => Some(self.workspace.current_path()),
            Active::Effects => self.effects.current_path(),
            Active::Stories => self.stories.as_ref().and_then(Stories::current_path),
            Active::Viewer => self.viewer.current_path(),
        }
    }

    /// The file is a story or a piece.
    fn is_story(&self, path: &Path) -> bool {
        path.starts_with(self.data.join("stories")) && path.extension().is_some_and(|e| e == "json")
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
        changed
    }

    fn save_path(&mut self, path: &Path) -> bool {
        if self.is_story(path) {
            return self.stories().save_path(path);
        }
        self.workspace.save_path(path)
    }

    fn save_all(&mut self) {
        self.workspace.save_all();
        self.note.clone_from(&self.workspace.shared.note);
        if let Some(stories) = &mut self.stories {
            stories.run(&Command::SaveAll);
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
            self.say(format!("{short} cannot be opened here."));
        }
    }

    /// The folder of the screens: what is in it is read by the interface
    /// workspace, which has to read it again when its files change.
    fn in_ui(&self, path: &Path) -> bool {
        path.starts_with(&self.shell.project.places.ui)
    }

    /// The effect that goes with a file of variants, and the other way.
    fn variants_of(path: &Path) -> Option<PathBuf> {
        let is_effect = path.extension().is_some_and(|e| e == "vfx");
        let variants = path.with_extension("variants");
        (is_effect && variants.exists()).then_some(variants)
    }

    /// What the menu of a file in the Project panel asks for.
    fn ask_file(&mut self, path: &Path, what: project::FileAsk) {
        let sort = self.shell.project.places.sort(path);
        let name = files::stem(path);
        if self.in_ui(path) && !self.workspace.changed_paths().is_empty() {
            self.say("Save the screens first: their files are read again after this.".to_owned());
            return;
        }
        let is_component = sort == icons::File::Component;
        match what {
            project::FileAsk::Rename => {
                let note = match sort {
                    icons::File::Component => {
                        let users = self.workspace.users_of(&name).len();
                        format!("The {users} screens and components that use it follow.")
                    }
                    icons::File::Screen => {
                        "The game opens a panel by its name: code that names it has to follow."
                            .to_owned()
                    }
                    icons::File::Effect => {
                        "Its variants go with it. What plays it by its name has to follow."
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
                let users = if is_component {
                    self.workspace.users_of(&name)
                } else {
                    Vec::new()
                };
                let mut notes = Vec::new();
                if Self::variants_of(path).is_some() {
                    notes.push("Its variants go with it.".to_owned());
                }
                if !is_component {
                    notes.push("Whether something still names it is not checked.".to_owned());
                }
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
        if self.shell.project.places.sort(path) == icons::File::Component {
            // A component says its name in its file.
            let mut component = interface::component::load(path)?;
            component.name = files::stem(&copy);
            std::fs::write(&copy, component.to_text()).map_err(failed)?;
        } else {
            std::fs::copy(path, &copy).map_err(failed)?;
        }
        if let Some(variants) = Self::variants_of(path) {
            std::fs::copy(variants, copy.with_extension("variants")).map_err(failed)?;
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
                let variants = Self::variants_of(&from);
                let mut note = format!("Renamed to {}.", self.shell.project.short(&to));
                if self.shell.project.places.sort(&from) == icons::File::Component {
                    let (old, new) = (files::stem(&from), files::stem(&to));
                    let users = self.workspace.rename_component(&old, &new)?;
                    note = format!("{note} {users} files that use it were written again.");
                } else {
                    std::fs::rename(&from, &to).map_err(|e| failed(&from, e))?;
                    // How it is imported goes with it.
                    let meta = engine::import::meta_path(&from);
                    if meta.is_file() {
                        std::fs::rename(&meta, engine::import::meta_path(&to))
                            .map_err(|e| failed(&meta, e))?;
                    }
                    if let Some(variants) = variants {
                        std::fs::rename(&variants, to.with_extension("variants"))
                            .map_err(|e| failed(&variants, e))?;
                    }
                    if self.in_ui(&from) {
                        let open = was_current.then(|| files::stem(&to));
                        self.workspace.reload(open.as_deref());
                    }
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
                Ok(note)
            }
            files::Wanted::Delete(path) => {
                let variants = Self::variants_of(&path);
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
        // A story that was renamed or deleted has no tab any more.
        if let Some(stories) = &self.stories {
            let folder = self.data.join("stories");
            self.shell
                .tabs
                .retain(|tab| !tab.starts_with(&folder) || stories.knows(tab));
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
        }
        let (note, right) = match (active, &self.stories) {
            (Active::Interface, _) => {
                (self.workspace.shared.note.as_str(), self.workspace.status())
            }
            (Active::Effects, _) => (self.note.as_str(), self.effects.status()),
            (Active::Stories, Some(stories)) => (stories.note(), stories.status()),
            (Active::Viewer, _) => (self.note.as_str(), self.viewer.status()),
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
        let has_lower = matches!(active, Active::Interface | Active::Stories);
        let wide = active == Active::Stories && self.stories.as_ref().is_some_and(Stories::wide);
        if (self.shell.show_project || has_lower) && !wide {
            let (shell, workspace) = (&mut self.shell, &mut self.workspace);
            let stories = &mut self.stories;
            let mut lower = |ui: &mut egui::Ui| match (active, stories.as_mut()) {
                (Active::Stories, Some(stories)) => stories.lower(ui),
                (Active::Interface, _) => workspace.hierarchy(ui),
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
        }
        commands.extend(self.shell.tab_strip(&mut root, current.as_deref(), &marks));
        // What the menus ask of the open file, before its frame ends.
        for command in &commands {
            match (active, command, &mut self.stories) {
                (_, Command::SaveAll, _) => self.save_all(),
                (Active::Interface, _, _) => self.workspace.run(command),
                (Active::Stories, _, Some(stories)) => stories.run(command),
                _ => {}
            }
        }
        match (active, &mut self.stories) {
            (Active::Interface, _) => self.workspace.center(&mut root),
            (Active::Effects, _) => self.effects.center(&mut root),
            (Active::Stories, Some(stories)) => stories.center(&mut root),
            (Active::Viewer, _) => self.viewer.center(&mut root),
            _ => Shell::empty(&mut root),
        }
        match active {
            Active::Nothing => self.shell.shortcuts(egui, "", &[]),
            Active::Interface => self.shell.shortcuts(egui, "Screens", workspace::KEYS),
            Active::Effects => self.shell.shortcuts(egui, "Effects", effects::KEYS),
            Active::Stories => self.shell.shortcuts(egui, "Stories", stories::KEYS),
            Active::Viewer => self.shell.shortcuts(egui, "Models", viewer::KEYS),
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
        let quit = self.panels(&egui);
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
        let title = self.window_title();
        if title != self.title {
            ctx.set_window_title(&title);
            self.title = title;
        }
        if let Some(path) = self.shots.due(self.frames) {
            ctx.save_screenshot(path);
        }
    }

    fn screenshot_saved(
        &mut self,
        ctx: &mut Context,
        path: &Path,
        result: Result<(), ScreenshotError>,
    ) {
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
    // NAME:VARIANT is the effect with the settings of one of its variants.
    let named = options
        .effect
        .as_deref()
        .map(|name| name.split_once(':').unwrap_or((name, "")));
    let effect_name = named.map(|(name, _)| name.to_owned());
    let variant = named
        .map(|(_, variant)| variant.to_owned())
        .filter(|v| !v.is_empty());
    let data = options.stories.folder();
    let shown_data = data.is_dir().then(|| data.clone());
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
    let stories = in_stories.then(|| Stories::new(&options.stories));
    let stories = stories.transpose().map_err(anyhow::Error::msg)?;
    let start = Start {
        folder: effects_folder,
        assets,
        effect: effect_name.clone(),
        variant,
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
            styled: false,
            shots,
            frames: 0,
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
            variant: None,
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
            styled: false,
            shots: Shots::plan(None, None, &[], None, false).unwrap(),
            frames: 0,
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
    fn a_renamed_component_is_followed_by_every_screen_that_uses_it() {
        let (mut editor, folder) = editor_on_a_copy("rename");
        let ui = folder.join("assets").join("ui");
        let badge = ui.join("components").join("badge.component");
        let users = editor.workspace.users_of("badge");
        assert!(users.contains(&"hud".to_owned()), "{users:?}");

        // It is used, so it cannot be deleted.
        editor.ask_file(&badge, project::FileAsk::Delete);
        let asked = editor.shell.files.take();
        assert!(matches!(asked, Some(files::Dialog::Delete { users, .. }) if !users.is_empty()));

        let medal = files::renamed(&badge, "medal");
        let wanted = files::Wanted::Rename {
            from: badge.clone(),
            to: medal.clone(),
        };
        let note = editor.do_file(wanted).unwrap();
        assert!(note.contains("files that use it"), "{note}");
        assert!(!badge.exists() && medal.exists());
        assert_eq!(interface::component::load(&medal).unwrap().name, "medal");
        assert!(editor.workspace.users_of("badge").is_empty());
        assert_eq!(editor.workspace.users_of("medal"), users);
        let hud = std::fs::read_to_string(ui.join("hud.json")).unwrap();
        assert!(hud.contains("\"medal\"") && !hud.contains("\"badge\""));

        // A copy has its own name in its file, and nothing uses it.
        let note = editor.duplicate(&medal).unwrap();
        let copy = ui.join("components").join("medal_copy.component");
        assert!(copy.exists(), "{note}");
        assert_eq!(
            interface::component::load(&copy).unwrap().name,
            "medal_copy"
        );
        assert!(editor.workspace.users_of("medal_copy").is_empty());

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
                matches!(kind, interface::screen::Kind::Instance { component, .. } if component == "badge")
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
