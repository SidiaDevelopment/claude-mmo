//! The workspace for effects: the `.vfx` files of a folder, played in a small
//! scene of their own. Effects are written as files, by an AI, and looked at
//! here. All that can be changed is what an effect declares as its variables:
//! such settings are saved as variants beside the file, which stays as it is.

mod facts;
mod orbit;
mod playback;
mod scene;
mod swing;
mod timeline;
mod tuning;

use std::path::PathBuf;

use std::collections::HashMap;
use std::path::Path;

use engine::egui::{self, vec2, Align, Key, Layout, Modifiers, PointerButton, RichText, Sense, Ui};
use engine::{Camera, Context};
use ids::asset::{file_in, AssetId};
use vfx::Library;

pub use orbit::{distance_to_fit, Orbit, Preset, Room};
use playback::{Playback, PREVIEW, SPEEDS};
pub use scene::Scene;

use crate::icons::{self, Sign};
use crate::project::Mark;
use crate::shell::{self, Can, Keys, BAD, DOUBT};

/// The keys of this workspace, for the list of shortcuts.
pub const KEYS: Keys = &[
    ("Drag", "Turn the view"),
    ("Right drag, middle drag", "Move the view"),
    ("Scroll", "Zoom"),
    ("F", "The view as it was chosen"),
    ("1, 2, 3", "Near, mid, far"),
    ("Space", "Play, pause"),
    ("Home", "From the beginning"),
    ("Left, Right", "A thirtieth of a second back, on"),
    ("Tab", "Hide and show everything but the scene"),
    ("Click a bar of the timeline", "Only that layer; again: all"),
];

/// Why an effect cannot be called as was asked.
const NO_NAME: &str =
    "An effect is called something in small letters, digits and _, and its file has to be sound.";

/// How the workspace starts.
pub struct Start {
    /// The folder of the `.vfx` files; their pictures are in its `pictures`.
    pub folder: PathBuf,
    /// The assets of the game, for the figure of the caster.
    pub assets: Option<PathBuf>,
    /// What it is called: NAME, or NAME:VARIANT for one of its variants.
    pub effect: Option<String>,
    /// Variables of it to set besides.
    pub settings: vfx::Settings,
    /// Stand at this time instead of playing.
    pub at: Option<f64>,
    /// Without panels.
    pub bare: bool,
    pub day: bool,
    pub shake: bool,
    pub orbit: Orbit,
    /// The name of the only layer to show.
    pub solo: Option<String>,
}

pub struct Effects {
    library: Library,
    assets: Option<PathBuf>,
    playback: Playback,
    tuning: tuning::Tuning,
    /// The variant and the settings to begin with.
    variant: Option<String>,
    settings: vfx::Settings,
    /// The sounds of the effect in this frame, and the files of those that
    /// were heard so far; `None` for one that could not be read.
    heard: Vec<vfx::EffectSound>,
    sounds: std::collections::HashMap<String, Option<engine::Sound>>,
    /// Made with the first frame, which has the graphics card.
    scene: Option<Scene>,
    scene_problem: Option<String>,
    orbit: Orbit,
    day: bool,
    bare: bool,
    shake: bool,
    /// The window and the part of it that the panels left free, as of the
    /// last frame.
    room: Room,
    /// Where the file of each effect was in the last frame, and those that are somewhere
    /// else since: from and to.
    places: HashMap<AssetId, PathBuf>,
    moved: Vec<(PathBuf, PathBuf)>,
}

impl Effects {
    /// Lets the sounds of this frame be heard, as loud as they are for
    /// somebody where the camera is.
    fn play_sounds(&mut self, ctx: &mut Context, ears: engine::Vec3) {
        let folder = self.assets.as_ref().map(|assets| assets.join("sounds"));
        for heard in &self.heard {
            let known = self.sounds.entry(heard.name.clone());
            known.or_insert_with(|| {
                let path = folder.as_ref()?.join(format!("{}.wav", heard.name));
                ctx.load_sound(path).ok()
            });
        }
        let mut loops = Vec::new();
        for heard in &self.heard {
            let (Some(Some(sound)), volume) = (self.sounds.get(&heard.name), heard.heard_at(ears))
            else {
                continue;
            };
            if heard.goes_on {
                loops.push((heard.name.as_str(), sound, volume));
            } else if volume > 0.0 {
                ctx.audio().play(sound, volume);
            }
        }
        // A sound goes on only once: the loudest of it counts.
        loops.sort_by(|a, b| a.0.cmp(b.0).then(b.2.total_cmp(&a.2)));
        loops.dedup_by(|later, first| later.0 == first.0);
        let loops: Vec<engine::Loop> = loops
            .into_iter()
            .map(|(_, sound, volume)| engine::Loop {
                sound,
                volume,
                from: None,
            })
            .collect();
        ctx.audio().set_loops(&loops, 0.3);
    }

    /// Reads the folder. An effect or a layer that was asked for and is not
    /// there is an error.
    pub fn new(start: Start) -> Result<Self, String> {
        let library = Library::open(&start.folder);
        let mut playback = Playback::default();
        let mut found = None;
        if let Some(name) = &start.effect {
            let effect = library.find(name).map_err(|error| {
                let mut message = format!("{error} (in {})", start.folder.display());
                for error in library.errors() {
                    message += &format!("\n  {error}");
                }
                message
            })?;
            playback.choose(effect.id);
            found = Some(effect);
        }
        if let Some(layer) = &start.solo {
            let effect = found
                .as_ref()
                .and_then(|found| library.get(&found.id.into()));
            let effect = effect.ok_or("--solo needs --effect")?;
            let found = effect.layers.iter().position(|known| &known.name == layer);
            playback.solo = Some(found.ok_or_else(|| {
                let names: Vec<&str> = effect.layers.iter().map(|l| l.name.as_str()).collect();
                format!(
                    "the effect has no layer \"{layer}\" (it has: {})",
                    names.join(", ")
                )
            })?);
        }
        if let Some(at) = start.at {
            playback.playing = false;
            playback.seek(at);
        }
        Ok(Self {
            library,
            assets: start.assets,
            playback,
            tuning: tuning::Tuning::default(),
            variant: found.and_then(|found| found.variant),
            settings: start.settings,
            heard: Vec::new(),
            sounds: std::collections::HashMap::new(),
            scene: None,
            scene_problem: None,
            orbit: start.orbit,
            day: start.day,
            bare: start.bare,
            shake: start.shake,
            room: Room::whole(1920.0, 1080.0),
            places: HashMap::new(),
            moved: Vec::new(),
        })
    }

    /// The length of the chosen effect, if it has one that can be played.
    pub fn length(&self) -> Option<f64> {
        let id = self.playback.chosen()?;
        Some(self.library.get(&id.into())?.length)
    }

    /// Stands at this time from the next frame on.
    pub fn stand_at(&mut self, time: f64) {
        self.playback.playing = false;
        self.playback.seek(time);
    }

    /// What the files and the player have to say about the chosen effect:
    /// errors, then warnings.
    pub fn problems(&self) -> (Vec<String>, Vec<String>) {
        let chosen = self.playback.chosen();
        let report = chosen.and_then(|id| self.library.report(id));
        let mut errors = report.map(|r| r.errors.clone()).unwrap_or_default();
        errors.extend(self.other_errors());
        let mut warnings = report.map(|r| r.warnings.clone()).unwrap_or_default();
        warnings.extend(self.playback.warnings.iter().cloned());
        (errors, warnings)
    }

    /// Errors that belong to no file: the folder, and pictures.
    fn other_errors(&self) -> Vec<String> {
        let of_files: Vec<&String> = self.library.reports().flat_map(|r| &r.errors).collect();
        let all = self.library.errors();
        let others = all.into_iter().filter(|error| !of_files.contains(&error));
        others.collect()
    }

    /// Looks for files that changed while another workspace is shown: the
    /// Project panel lists them.
    pub fn watch(&mut self) {
        if self.library.refresh() {
            self.look_for_moved();
        }
    }

    /// One that somebody renamed or moved is still the same.
    fn look_for_moved(&mut self) {
        let reports = self.library.reports();
        let now = reports.filter_map(|r| Some((r.id?, r.file.clone())));
        let now: HashMap<AssetId, PathBuf> = now.filter(|(id, _)| *id != PREVIEW).collect();
        for (id, from) in std::mem::take(&mut self.places) {
            if let Some(to) = now.get(&id).filter(|to| **to != from) {
                self.moved.push((from, to.clone()));
            }
        }
        self.places = now;
    }

    /// The files of effects that were renamed or moved since this was last asked: from and
    /// to.
    pub fn take_moved(&mut self) -> Vec<(PathBuf, PathBuf)> {
        std::mem::take(&mut self.moved)
    }

    fn report_of(&self, path: &Path) -> Option<&vfx::Report> {
        self.library.reports().find(|report| report.file == path)
    }

    /// The effect in this file, if it has an id that is its own.
    pub fn effect_at(&self, path: &Path) -> Option<AssetId> {
        self.report_of(path)?.id
    }

    /// Why the effect in this file cannot be opened, if so.
    pub fn refusal(&self, path: &Path) -> Option<&str> {
        self.report_of(path)?.errors.first().map(String::as_str)
    }

    /// The file with the variants of the effect in this file, if it has one.
    pub fn variants_file(&self, path: &Path) -> Option<PathBuf> {
        let file = self.library.variants_file(self.effect_at(path)?)?;
        Some(file.to_owned())
    }

    /// Gives the effect the name of its new file. Whatever plays it goes on doing so.
    pub fn rename(&mut self, from: &Path, to: &Path) -> Result<(), String> {
        let failed = |path: &Path, e: std::io::Error| format!("{}: {e}", path.display());
        let name = crate::files::stem(to);
        let renamed = match self.effect_at(from) {
            None => None,
            Some(id) => {
                let text = std::fs::read_to_string(from).map_err(|e| failed(from, e))?;
                Some((id, vfx::with_head(&text, id, &name).ok_or(NO_NAME)?))
            }
        };
        let variants = self.variants_file(from);
        std::fs::rename(from, to).map_err(|e| failed(from, e))?;
        if let Some((_, text)) = &renamed {
            std::fs::write(to, text).map_err(|e| failed(to, e))?;
        }
        // The one that the editor made beside it goes along; another stays where it is.
        let beside = from.with_extension("variants");
        if variants.is_some_and(|variants| variants == beside) {
            let to = to.with_extension("variants");
            std::fs::rename(&beside, to).map_err(|e| failed(&beside, e))?;
        }
        self.library.refresh_now();
        if let Some((id, _)) = renamed {
            // Written again with the new name beside the id.
            let variants = self.library.variants(id).cloned().unwrap_or_default();
            if !variants.is_empty() {
                let saved = self.library.save_variants(id, &variants);
                saved.map_err(|e| failed(to, e))?;
            }
        }
        self.look_for_moved();
        Ok(())
    }

    /// Makes a copy with an id of its own, and with copies of the variants.
    pub fn duplicate(&mut self, path: &Path, copy: &Path) -> Result<(), String> {
        let failed = |path: &Path, e: std::io::Error| format!("{}: {e}", path.display());
        let known = self.report_of(path).filter(|report| report.id.is_some());
        let known = known.ok_or("The effect has no id of its own: see what is wrong with it.")?;
        let taken = |name: &String| self.library.reports().any(|r| &r.name == name);
        let first = format!("{}_copy", known.name);
        let others = (2..).map(|n| format!("{first}{n}"));
        let mut names = std::iter::once(first.clone()).chain(others);
        let name = names.find(|name| !taken(name)).unwrap_or(first);
        let variants = known.id.and_then(|id| self.library.variants(id)).cloned();
        let text = std::fs::read_to_string(path).map_err(|e| failed(path, e))?;
        let new = AssetId::new_random();
        let text = vfx::with_head(&text, new, &name).ok_or(NO_NAME)?;
        std::fs::write(copy, text).map_err(|e| failed(copy, e))?;
        self.library.refresh_now();
        if let Some(variants) = variants.filter(|variants| !variants.is_empty()) {
            let saved = self.library.save_variants(new, &variants);
            saved.map_err(|e| failed(copy, e))?;
        }
        Ok(())
    }

    /// Nothing of the effect goes on sounding once it is not shown.
    pub fn hush(&mut self, ctx: &mut Context) {
        self.heard.clear();
        ctx.audio().set_loops(&[], 0.3);
    }

    /// Whether everything but the scene is hidden.
    pub fn bare(&self) -> bool {
        self.bare
    }

    /// The start of a frame, before the panels: the files as they are now,
    /// and the scene.
    pub fn prepare(&mut self, ctx: &mut Context) {
        let read_again = self.library.refresh();
        if read_again {
            self.look_for_moved();
        }
        self.settle(read_again);
        // With nothing new this costs next to nothing.
        self.library.load_pictures(ctx);
        if self.scene.is_none() && self.scene_problem.is_none() {
            match Scene::new(ctx, self.assets.as_deref()) {
                Ok(scene) => self.scene = Some(scene),
                Err(error) => self.scene_problem = Some(format!("No scene: {error}")),
            }
        }
    }

    /// The settings of the chosen effect follow what is chosen.
    fn settle(&mut self, read_again: bool) {
        if self.playback.chosen().is_none() {
            let first = self.library.playable().find(|(id, _)| *id != PREVIEW);
            if let Some((first, _)) = first {
                self.playback.choose(first);
            }
        }
        let chosen = self.playback.chosen();
        let other = self.tuning.follow(&mut self.library, chosen);
        if other {
            if let (Some(id), Some(variant)) = (chosen, self.variant.take()) {
                let variants = self.library.variants(id).cloned().unwrap_or_default();
                self.tuning.take(&variants, Some(&variant));
            }
            self.tuning.set(&std::mem::take(&mut self.settings));
        }
        if other || read_again {
            self.tuning.apply(&mut self.library);
        }
    }

    /// The end of a frame, after the panels: the effect and the scene
    /// behind them.
    pub fn finish(&mut self, ctx: &mut Context) {
        let camera = self.orbit.camera(&self.room);
        let seconds = f64::from(ctx.frame_dt());
        self.heard.clear();
        let mut stage = vfx::Listening {
            stage: ctx,
            particles: true,
            heard: &mut self.heard,
        };
        let shake = self
            .playback
            .step(&mut stage, &mut self.library, seconds, camera.position);
        self.play_sounds(ctx, camera.position);
        // Pictures that an effect names since this frame.
        self.library.load_pictures(ctx);
        let shaken = if self.shake {
            shake.apply(camera)
        } else {
            camera
        };
        ctx.set_camera(shaken);
        Scene::light(ctx, self.day);
        if let Some(scene) = &mut self.scene {
            let time = self.playback.time();
            let effect = self.playback.effect().filter(|e| swing::has_blade(e));
            let blade = effect.map(|effect| swing::Swing::of(effect).blade(time).0);
            scene.draw(ctx, time, blade);
        }
    }

    /// The file of the chosen effect.
    pub fn current_path(&self) -> Option<PathBuf> {
        let report = self.library.report(self.playback.chosen()?);
        report.map(|report| report.file.clone())
    }

    /// The variant of it that is shown.
    pub fn current_variant(&self) -> Option<&str> {
        self.tuning.variant()
    }

    /// Chooses the effect of this file, and a variant of it. False if the
    /// file is no effect of the folder.
    pub fn open_path(&mut self, path: &Path, variant: Option<&str>) -> bool {
        let Some(id) = self.effect_at(path) else {
            return false;
        };
        if self.playback.chosen() != Some(id) {
            self.playback.choose(id);
            self.variant = variant.map(str::to_owned);
            self.settle(false);
        } else if let Some(variant) = variant {
            if self.tuning.variant() != Some(variant) {
                let variants = self.library.variants(id).cloned().unwrap_or_default();
                self.tuning.take(&variants, Some(variant));
                self.tuning.apply(&mut self.library);
                self.playback.keep_time();
            }
        }
        true
    }

    /// What the Project panel shows beside the files of this workspace.
    pub fn marks(&self, marks: &mut HashMap<PathBuf, Mark>) {
        let chosen = self.playback.chosen();
        for report in self.library.reports().filter(|r| r.id != Some(PREVIEW)) {
            let file = file_in(self.library.folder(), &report.file);
            let plain = |said: &Vec<String>| -> Vec<String> {
                said.iter()
                    .map(|m| facts::plain(m, &file).to_owned())
                    .collect()
            };
            let variants = report.id.and_then(|id| self.library.variants(id));
            let is_chosen = chosen.is_some() && chosen == report.id;
            let unsaved = |name: &String| {
                is_chosen
                    && self.tuning.variant() == Some(name.as_str())
                    && variants.is_some_and(|v| self.tuning.unsaved(v))
            };
            let effect = report.id.and_then(|id| self.library.get(&id.into()));
            let mark = Mark {
                about: effect.map(|e| e.description.clone()).unwrap_or_default(),
                errors: plain(&report.errors),
                warnings: plain(&report.warnings),
                variants: variants
                    .map(|v| v.keys().map(|name| (name.clone(), unsaved(name))).collect())
                    .unwrap_or_default(),
                ..Mark::default()
            };
            marks.insert(report.file.clone(), mark);
        }
    }

    /// What the menus can do here: effects are files that are not changed.
    pub fn can(&self) -> Can {
        Can {
            file: self.playback.chosen().is_some(),
            ..Can::default()
        }
    }

    /// What the workspace adds to the View menu.
    pub fn view_menu(&mut self, ui: &mut Ui) {
        ui.separator();
        for (preset, keys) in [(Preset::Near, "1"), (Preset::Mid, "2"), (Preset::Far, "3")] {
            let chosen = self.orbit == Orbit::of(preset);
            let button = egui::Button::new(format!("View: {}", preset.label().to_lowercase()))
                .shortcut_text(keys)
                .selected(chosen);
            if ui.add(button).clicked() {
                self.orbit = Orbit::of(preset);
            }
        }
        if ui
            .add(egui::Button::new("Reset the view").shortcut_text("F"))
            .clicked()
        {
            self.orbit = Orbit::of(self.orbit.preset);
            ui.close();
        }
        ui.separator();
        if ui
            .add(egui::Button::new("Daylight").selected(self.day))
            .clicked()
        {
            self.day = !self.day;
        }
        if ui
            .add(egui::Button::new("Camera shake").selected(self.shake))
            .clicked()
        {
            self.shake = !self.shake;
        }
        if ui
            .add(egui::Button::new("Only the scene").shortcut_text("Tab"))
            .clicked()
        {
            self.bare = true;
            ui.close();
        }
    }

    /// For the right end of the line at the bottom.
    pub fn status(&self) -> Vec<String> {
        let mut said = Vec::new();
        if let Some(effect) = self.playback.effect() {
            said.push(format!("{} layers", effect.layers.len()));
            said.push(format!(
                "{:.2} / {:.2} s",
                self.playback.shown_time(),
                effect.length
            ));
        }
        said
    }

    /// The tools of the scene, below the menus.
    pub fn toolbar(&mut self, root: &mut Ui) {
        egui::Panel::top("effects bar").show(root, |ui| self.bar(ui));
    }

    /// The timeline at the bottom and the facts at the right.
    pub fn sides(&mut self, root: &mut Ui, inspector: bool) {
        let layers = self.playback.effect().map_or(0, |e| e.layers.len());
        let rows = timeline::height(layers).min(timeline::RULER + timeline::ROW * 9.5);
        egui::Panel::bottom("effects time")
            .exact_size(rows + 66.0)
            .show(root, |ui| self.transport(ui));
        if inspector {
            egui::Panel::right("effects facts")
                .resizable(true)
                .default_size(400.0)
                .size_range(340.0..=720.0)
                .show(root, |ui| self.facts(ui));
        }
    }

    /// The free middle, behind which the engine draws the scene.
    pub fn center(&mut self, root: &mut Ui) {
        let content = root.ctx().content_rect();
        // Nothing is painted here: the engine has drawn the scene behind.
        egui::CentralPanel::default()
            .frame(egui::Frame::new())
            .show(root, |ui| self.view(ui, content));
    }

    /// Everything of the workspace in a window of its own, for the tests.
    #[cfg(test)]
    pub fn show(&mut self, ctx: &egui::Context) {
        self.settle(false);
        self.keys(ctx);
        let mut root = shell::root(ctx);
        if !self.bare {
            self.toolbar(&mut root);
            egui::Panel::left("left")
                .exact_size(320.0)
                .show(&mut root, |_| {});
            self.sides(&mut root, true);
        }
        self.center(&mut root);
    }

    /// What the keys do. Call it before the panels.
    pub fn keys(&mut self, ctx: &egui::Context) {
        if ctx.egui_wants_keyboard_input() {
            return;
        }
        let pressed = |key| ctx.input_mut(|input| input.consume_key(Modifiers::NONE, key));
        if pressed(Key::Space) {
            self.toggle_playing();
        }
        if pressed(Key::Home) {
            self.playback.restart();
        }
        if pressed(Key::F) {
            self.orbit = Orbit::of(self.orbit.preset);
        }
        if pressed(Key::Num1) {
            self.orbit = Orbit::of(Preset::Near);
        }
        if pressed(Key::Num2) {
            self.orbit = Orbit::of(Preset::Mid);
        }
        if pressed(Key::Num3) {
            self.orbit = Orbit::of(Preset::Far);
        }
        if pressed(Key::Tab) {
            self.bare = !self.bare;
        }
        // A step of a thirtieth of a second, to look at a moment closely.
        for (key, step) in [(Key::ArrowLeft, -1.0 / 30.0), (Key::ArrowRight, 1.0 / 30.0)] {
            if pressed(key) {
                self.playback.playing = false;
                let length = self.playback.effect().map_or(0.0, |e| e.length);
                let to = (self.playback.shown_time() + step).clamp(0.0, length);
                self.playback.seek(to);
            }
        }
    }

    fn toggle_playing(&mut self) {
        let playback = &mut self.playback;
        let over = playback.effect().is_some_and(|effect| {
            !effect.looping && playback.time() >= effect.length + playback::tail(effect)
        });
        if !playback.playing && over {
            playback.restart();
        } else {
            playback.playing = !playback.playing;
        }
    }

    fn bar(&mut self, ui: &mut Ui) {
        ui.add_space(3.0);
        ui.horizontal(|ui| {
            ui.weak("Light");
            ui.selectable_value(&mut self.day, false, "Dusk")
                .on_hover_text("Dark enough for light to glow: effects read best");
            ui.selectable_value(&mut self.day, true, "Day");
            ui.separator();
            ui.weak("View");
            for (preset, hint) in [
                (Preset::Near, "The caster: a sword trail, an aura (1)"),
                (Preset::Mid, "8 m around the caster: a circle, a wave (2)"),
                (
                    Preset::Far,
                    "The caster, the target and 20 m around: an explosion (3)",
                ),
            ] {
                let chosen = self.orbit == Orbit::of(preset);
                let button = ui.selectable_label(chosen, preset.label());
                if button.on_hover_text(hint).clicked() {
                    self.orbit = Orbit::of(preset);
                }
            }
            let reset = ui.button("Reset");
            if reset
                .on_hover_text("The view as it was chosen (F)")
                .clicked()
            {
                self.orbit = Orbit::of(self.orbit.preset);
            }
            ui.separator();
            ui.checkbox(&mut self.shake, "Camera shake")
                .on_hover_text("Lets the effect shake the camera, as in the game");
        });
        ui.add_space(3.0);
    }

    fn transport(&mut self, ui: &mut Ui) {
        shell::header(ui, "Timeline", |_| {});
        ui.add_space(2.0);
        let Some(effect) = self.playback.effect().cloned() else {
            ui.weak("This effect cannot be played.");
            return;
        };
        ui.horizontal(|ui| {
            let restart = icons::sign(ui, Sign::Restart);
            if restart.on_hover_text("From the beginning (Home)").clicked() {
                self.playback.restart();
            }
            let (sign, hint) = if self.playback.playing {
                (Sign::Pause, "Pause (Space)")
            } else {
                (Sign::Play, "Play (Space)")
            };
            if icons::sign(ui, sign).on_hover_text(hint).clicked() {
                self.toggle_playing();
            }
            ui.checkbox(&mut self.playback.looping, "Loop")
                .on_hover_text("Begins again once its last particles are gone");
            ui.separator();
            ui.weak("Speed");
            for speed in SPEEDS {
                let chosen = self.playback.speed == speed;
                if ui.selectable_label(chosen, facts::number(speed)).clicked() {
                    self.playback.speed = speed;
                }
            }
            ui.separator();
            if self.playback.solo.is_some() {
                let all = ui.button("All layers");
                if all.on_hover_text("Shows every layer again").clicked() {
                    self.playback.solo = None;
                }
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let shown = self.playback.shown_time();
                ui.monospace(format!("{shown:6.2} / {:.2} s", effect.length));
                // The slider takes what is left of the row.
                ui.spacing_mut().slider_width = (ui.available_width() - 16.0).max(80.0);
                let mut time = shown;
                let slider = egui::Slider::new(&mut time, 0.0..=effect.length).show_value(false);
                if ui.add(slider).changed() {
                    self.playback.seek(time);
                }
            });
        });
        ui.add_space(2.0);
        egui::ScrollArea::vertical().show(ui, |ui| {
            let shown = self.playback.shown_time();
            let asked = timeline::show(ui, &effect, shown, self.playback.solo);
            if let Some(time) = asked.seek {
                self.playback.seek(time);
            }
            if let Some(layer) = asked.solo {
                self.playback.toggle_solo(layer);
            }
        });
    }

    fn facts(&mut self, ui: &mut Ui) {
        shell::header(ui, "Inspector", |_| {});
        ui.add_space(4.0);
        let report = self
            .playback
            .chosen()
            .and_then(|id| self.library.report(id));
        let Some((name, file)) = report.map(|r| (r.name.clone(), r.file.clone())) else {
            ui.weak("No effect is chosen.");
            return;
        };
        let file = file_in(self.library.folder(), &file);
        egui::ScrollArea::vertical().show(ui, |ui| {
            ui.heading(&name);
            let (errors, warnings) = self.problems();
            let Some(effect) = self.playback.effect().cloned() else {
                ui.label(RichText::new("This file has errors and cannot be shown.").color(BAD));
                for error in &errors {
                    ui.label(RichText::new(facts::plain(error, &file)).color(BAD));
                }
                return;
            };
            ui.label(&effect.description);
            ui.add_space(4.0);
            egui::Grid::new("effect facts")
                .num_columns(2)
                .show(ui, |ui| {
                    let mut row = |name: &str, value: String| {
                        ui.weak(name);
                        ui.label(value);
                        ui.end_row();
                    };
                    let tail = playback::tail(&effect);
                    let mut length = format!("{} s", facts::number(effect.length));
                    if tail > 0.0 {
                        length += &format!(
                            ", then up to {} s for what still flies",
                            facts::number(tail)
                        );
                    }
                    row("Length", length);
                    let loops = if effect.looping {
                        "yes: it begins again until the game stops it"
                    } else {
                        "no: it plays once"
                    };
                    row("Loops", loops.to_owned());
                    row(
                        "Goes out in",
                        format!(
                            "{} s when the game stops it",
                            facts::number(effect.fade_out)
                        ),
                    );
                    row("Layers", effect.layers.len().to_string());
                });
            if self.tuning.show(ui, &effect, &mut self.library).changed {
                self.tuning.apply(&mut self.library);
                self.playback.keep_time();
            }
            ui.add_space(6.0);
            ui.strong("Points");
            ui.label("origin: the feet of the caster");
            for point in &effect.points {
                let place = match point.as_str() {
                    "target" => "the post 12 m in front of the caster",
                    "blade_base" => "the base of a blade that swings by itself",
                    "blade_tip" => "the tip of that blade, 1 m from its base",
                    _ => "at the origin here; the game puts it elsewhere",
                };
                ui.label(format!("{point}: {place}"));
            }
            let mut warnings = warnings;
            let scene = self.scene.as_ref().and_then(|s| s.problem.clone());
            warnings.extend(self.scene_problem.clone().or(scene));
            if !errors.is_empty() || !warnings.is_empty() {
                ui.add_space(6.0);
                ui.strong("Problems");
                if !errors.is_empty() {
                    ui.label(
                        RichText::new(
                            "The file has errors. What is shown is the last version without them.",
                        )
                        .color(BAD),
                    );
                }
                for error in &errors {
                    ui.label(RichText::new(facts::plain(error, &file)).color(BAD));
                }
                for warning in &warnings {
                    ui.label(RichText::new(facts::plain(warning, &file)).color(DOUBT));
                }
            }
            ui.add_space(6.0);
            ui.strong("Layers");
            for (number, layer) in effect.layers.iter().enumerate() {
                let title = format!("{}  ({})", layer.name, layer.kind.name());
                let title = RichText::new(title).color(timeline::color(&layer.kind));
                egui::CollapsingHeader::new(title)
                    .id_salt(("layer", number))
                    .default_open(effect.layers.len() <= 6)
                    .show(ui, |ui| {
                        egui::Grid::new(("layer facts", number))
                            .num_columns(2)
                            .show(ui, |ui| {
                                for (name, value) in facts::layer(&effect, layer) {
                                    ui.weak(name);
                                    ui.add(egui::Label::new(value).wrap());
                                    ui.end_row();
                                }
                            });
                    });
            }
        });
    }

    /// The free middle: the scene is behind it, and the mouse moves the camera.
    fn view(&mut self, ui: &mut Ui, content: egui::Rect) {
        let space = ui.available_rect_before_wrap();
        let response = ui.allocate_rect(space, Sense::click_and_drag());
        let free = space.translate(-content.min.to_vec2());
        self.room = Room {
            window: [content.width(), content.height()],
            free: [free.left(), free.top(), free.right(), free.bottom()],
        };
        let fov_y = Camera::default().fov_y;
        let distance = self.orbit.distance(fov_y, &self.room);
        if response.dragged_by(PointerButton::Primary) {
            let by = response.drag_delta();
            self.orbit.turn(by.x, by.y);
        }
        if response.dragged_by(PointerButton::Secondary)
            || response.dragged_by(PointerButton::Middle)
        {
            let by = response.drag_delta();
            self.orbit
                .pan(by.x, by.y, content.height(), fov_y, distance);
        }
        if response.hovered() {
            let scroll = ui.input(|input| input.smooth_scroll_delta.y);
            if scroll.abs() > 0.01 {
                self.orbit.zoom(scroll, distance);
            }
        }
        if self.playback.effect().is_none() && !self.bare {
            let text = match self
                .playback
                .chosen()
                .and_then(|id| self.library.report(id))
            {
                Some(report) => format!("\"{}\" has errors and cannot be shown.", report.name),
                None => "No effect is chosen.".to_owned(),
            };
            ui.painter().text(
                space.center_top() + vec2(0.0, 24.0),
                egui::Align2::CENTER_TOP,
                text,
                egui::FontId::proportional(16.0),
                DOUBT,
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use engine::egui::{Pos2, Rect};
    use vfx::Effect;

    const WINDOW: egui::Vec2 = vec2(1920.0, 1080.0);

    fn start(folder: PathBuf) -> Start {
        Start {
            folder,
            assets: None,
            effect: None,
            settings: vfx::Settings::new(),
            at: None,
            bare: false,
            day: false,
            shake: true,
            orbit: Orbit::of(Preset::Near),
            solo: None,
        }
    }

    /// A folder of its own with the effects that the vfx crate is tested with.
    fn folder(name: &str) -> PathBuf {
        let folder = std::env::temp_dir().join(format!("mmo-editor-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&folder);
        std::fs::create_dir_all(folder.join("pictures")).unwrap();
        let source = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../crates/vfx/tests/effects");
        for file in ["aura", "trail"] {
            let from = source.join(format!("{file}.vfx"));
            std::fs::copy(from, folder.join(format!("{file}.vfx"))).unwrap();
        }
        for picture in ["holy_circle", "slash"] {
            std::fs::write(folder.join(format!("pictures/{picture}.png")), b"").unwrap();
        }
        folder
    }

    struct Run {
        ctx: egui::Context,
        effects: Effects,
        time: f64,
    }

    impl Run {
        fn new(effects: Effects) -> Self {
            let mut run = Self {
                ctx: egui::Context::default(),
                effects,
                time: 0.0,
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
            let effects = &mut self.effects;
            let mut output = self.ctx.run_ui(input, |ui| effects.show(ui.ctx()));
            output.textures_delta.clear();
            let mut stage = vfx::Recording::new();
            let playback = &mut self.effects.playback;
            playback.step(
                &mut stage,
                &mut self.effects.library,
                0.016,
                engine::Vec3::ZERO,
            );
        }

        fn button(at: Pos2, pressed: bool) -> egui::Event {
            egui::Event::PointerButton {
                pos: at,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: Modifiers::NONE,
            }
        }

        fn drag(&mut self, from: Pos2, to: Pos2) {
            self.frame(vec![egui::Event::PointerMoved(from)]);
            self.frame(vec![Self::button(from, true)]);
            for part in [0.3, 0.7, 1.0] {
                self.frame(vec![egui::Event::PointerMoved(from + (to - from) * part)]);
            }
            self.frame(vec![Self::button(to, false)]);
            self.frame(Vec::new());
        }

        fn key(&mut self, key: Key) {
            let event = |pressed| egui::Event::Key {
                key,
                physical_key: None,
                pressed,
                repeat: false,
                modifiers: Modifiers::NONE,
            };
            self.frame(vec![event(true)]);
            self.frame(vec![event(false)]);
        }
    }

    #[test]
    fn the_middle_is_left_free_and_the_first_effect_plays() {
        let folder = folder("free");
        let run = Run::new(Effects::new(start(folder.clone())).unwrap());
        assert_eq!(run.effects.current_path(), Some(folder.join("aura.vfx")));
        assert!(run.effects.playback.time() > 0.0);
        let [left, top, right, bottom] = run.effects.room.free;
        assert!(
            (left - 320.0).abs() < 2.0 && (right - 1520.0).abs() < 2.0,
            "{left} {right}"
        );
        assert!(top > 20.0 && top < 60.0, "{top}");
        // At least 700 of 1080 points are left for the scene.
        assert!(bottom - top > 700.0, "{top} {bottom}");
        std::fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn without_panels_the_whole_window_is_free() {
        let folder = folder("bare");
        let mut start = start(folder.clone());
        start.bare = true;
        let run = Run::new(Effects::new(start).unwrap());
        assert_eq!(run.effects.room, Room::whole(1920.0, 1080.0));
        std::fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn the_mouse_turns_the_view_and_keys_pause_and_reset() {
        let folder = folder("mouse");
        let mut run = Run::new(Effects::new(start(folder.clone())).unwrap());
        let before = run.effects.orbit;
        run.drag(Pos2::new(900.0, 400.0), Pos2::new(1000.0, 440.0));
        let after = run.effects.orbit;
        assert!(
            (after.angle - (before.angle - 30.0).rem_euclid(360.0)).abs() < 1.0,
            "{after:?}"
        );
        assert!(after.pitch > before.pitch + 5.0);
        run.key(Key::F);
        assert_eq!(run.effects.orbit, before);
        run.key(Key::Num3);
        assert_eq!(run.effects.orbit, Orbit::of(Preset::Far));
        assert!(run.effects.playback.playing);
        run.key(Key::Space);
        assert!(!run.effects.playback.playing);
        let stood = run.effects.playback.time();
        run.frame(Vec::new());
        assert_eq!(run.effects.playback.time(), stood);
        std::fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn a_file_that_is_written_while_the_editor_is_open_appears() {
        let folder = folder("new");
        let mut run = Run::new(Effects::new(start(folder.clone())).unwrap());
        let text = r#"{"id": "59a2c000-0000-4000-8000-000000000001", "name": "spark", "description": "new", "length": 1,
            "layers": [{"name": "lamp", "kind": "light"}]}"#;
        std::fs::write(folder.join("spark.vfx"), text).unwrap();
        let broken = r#"{"id": "b20ce000-0000-4000-8000-000000000002", "name": "broken"}"#;
        std::fs::write(folder.join("broken.vfx"), broken).unwrap();
        run.effects.library.refresh_now();
        run.frame(Vec::new());
        let names: Vec<&str> = run.effects.library.names().collect();
        assert!(names.contains(&"spark"), "{names:?}");
        // The broken one is listed with what is wrong, and nothing else stops.
        assert!(run.effects.open_path(&folder.join("broken.vfx"), None));
        run.frame(Vec::new());
        let (errors, _) = run.effects.problems();
        assert!(!errors.is_empty());
        assert!(run.effects.playback.effect().is_none());
        std::fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn an_effect_or_a_layer_that_is_not_there_is_an_error() {
        let folder = folder("missing");
        let mut wanted = start(folder.clone());
        wanted.effect = Some("nothing".into());
        let error = Effects::new(wanted).err().expect("no such effect");
        assert!(
            error.contains("nothing") && error.contains("aura"),
            "{error}"
        );

        let mut wanted = start(folder.clone());
        wanted.effect = Some("aura".into());
        wanted.solo = Some("glow".into());
        let error = Effects::new(wanted).err().expect("no such layer");
        assert!(error.contains("circle, pulse, light"), "{error}");

        let mut wanted = start(folder.clone());
        wanted.effect = Some("aura".into());
        wanted.solo = Some("pulse".into());
        wanted.at = Some(1.25);
        let run = Run::new(Effects::new(wanted).unwrap());
        assert_eq!(run.effects.playback.solo, Some(1));
        assert!(!run.effects.playback.playing);
        assert_eq!(run.effects.playback.time(), 1.25);
        assert_eq!(run.effects.length(), Some(2.0));
        let _: Option<&std::sync::Arc<Effect>> = run.effects.playback.effect();
        std::fs::remove_dir_all(folder).unwrap();
    }
}
