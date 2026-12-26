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

use engine::egui::{
    self, vec2, Align, Color32, Id, Key, LayerId, Layout, Modifiers, PointerButton, RichText,
    Sense, Ui, UiBuilder,
};
use engine::{Camera, Context};
use vfx::Library;

use orbit::Room;
pub use orbit::{Orbit, Preset};
use playback::{Playback, PREVIEW, SPEEDS};
use scene::Scene;

const BAD: Color32 = Color32::from_rgb(240, 110, 100);
const DOUBT: Color32 = Color32::from_rgb(232, 190, 90);

/// How the workspace starts.
pub struct Start {
    /// The folder of the `.vfx` files; their pictures are in its `pictures`.
    pub folder: PathBuf,
    /// The assets of the game, for the figure of the caster.
    pub assets: Option<PathBuf>,
    pub effect: Option<String>,
    /// A variant of it to show.
    pub variant: Option<String>,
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
    /// The user asked for the interface.
    pub leave: bool,
}

/// The two workspaces to choose from, at the right end of the bar at the top
/// in both of them: call it in a layout that goes from the right to the left.
/// `true` if the other one was clicked.
pub fn switch(ui: &mut Ui, in_effects: bool) -> bool {
    let effects = ui
        .selectable_label(in_effects, "Effects")
        .on_hover_text("The effects of spells and blows, to look at");
    let interface = ui
        .selectable_label(!in_effects, "Interface")
        .on_hover_text("The screens of the interface");
    if in_effects {
        interface.clicked()
    } else {
        effects.clicked()
    }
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
        if let Some(name) = &start.effect {
            if library.get(name).is_none() {
                let mut message = format!(
                    "there is no effect \"{name}\" without errors in {}",
                    start.folder.display()
                );
                let known: Vec<&str> = library.names().collect();
                if !known.is_empty() {
                    message += &format!(" (there are: {})", known.join(", "));
                }
                for error in library.errors() {
                    message += &format!("\n  {error}");
                }
                return Err(message);
            }
            playback.choose(name);
        }
        if let Some(layer) = &start.solo {
            let effect = start.effect.as_deref().and_then(|name| library.get(name));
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
            variant: start.variant,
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
            leave: false,
        })
    }

    pub fn title(&self) -> String {
        format!("MMO editor - {}", self.library.folder().display())
    }

    /// The length of the chosen effect, if it has one that can be played.
    pub fn length(&self) -> Option<f64> {
        let name = self.playback.chosen()?;
        Some(self.library.get(name)?.length)
    }

    /// Stands at this time from the next frame on.
    pub fn stand_at(&mut self, time: f64) {
        self.playback.playing = false;
        self.playback.seek(time);
    }

    /// What the files and the player have to say about the chosen effect:
    /// errors, then warnings.
    pub fn problems(&self) -> (Vec<String>, Vec<String>) {
        let name = self.playback.chosen();
        let report = self
            .library
            .reports()
            .find(|r| Some(r.name.as_str()) == name);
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

    /// One frame: the panels, the effect and the scene behind them.
    pub fn frame(&mut self, ctx: &mut Context) {
        let read_again = self.library.refresh();
        let chosen = self.playback.chosen().map(str::to_owned);
        let other = self.tuning.follow(&mut self.library, chosen.as_deref());
        if other {
            if let (Some(name), Some(variant)) = (&chosen, self.variant.take()) {
                let variants = self.library.variants(name).cloned().unwrap_or_default();
                self.tuning.take(&variants, Some(&variant));
            }
            self.tuning.set(&std::mem::take(&mut self.settings));
        }
        if other || read_again {
            self.tuning.apply(&mut self.library);
        }
        // With nothing new this costs next to nothing.
        self.library.load_pictures(ctx);
        if self.scene.is_none() && self.scene_problem.is_none() {
            match Scene::new(ctx, self.assets.as_deref()) {
                Ok(scene) => self.scene = Some(scene),
                Err(error) => self.scene_problem = Some(format!("No scene: {error}")),
            }
        }
        let egui = ctx.egui();
        self.show(&egui);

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

    /// The panels, and what the mouse and the keys do. It needs no graphics
    /// card.
    pub fn show(&mut self, ctx: &egui::Context) {
        if self.playback.chosen().is_none() {
            let first = self.library.names().find(|name| *name != PREVIEW);
            if let Some(first) = first.map(str::to_owned) {
                self.playback.choose(&first);
            }
        }
        self.keys(ctx);
        let content = ctx.content_rect();
        let builder = UiBuilder::new()
            .layer_id(LayerId::background())
            .max_rect(content);
        let mut root = Ui::new(ctx.clone(), Id::unique("effects workspace"), builder);
        root.spacing_mut().item_spacing = vec2(8.0, 6.0);
        if !self.bare {
            egui::Panel::top("effects bar").show(&mut root, |ui| self.bar(ui));
            let layers = self.playback.effect().map_or(0, |e| e.layers.len());
            let rows = timeline::height(layers).min(timeline::RULER + timeline::ROW * 9.5);
            egui::Panel::bottom("effects time")
                .exact_size(rows + 62.0)
                .show(&mut root, |ui| self.transport(ui));
            egui::Panel::left("effects list")
                .exact_size(320.0)
                .show(&mut root, |ui| self.list(ui));
            egui::Panel::right("effects facts")
                .exact_size(400.0)
                .show(&mut root, |ui| self.facts(ui));
        }
        // Nothing is painted here: the engine has drawn the scene behind.
        egui::CentralPanel::default()
            .frame(egui::Frame::new())
            .show(&mut root, |ui| self.view(ui, content));
    }

    fn keys(&mut self, ctx: &egui::Context) {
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
        ui.horizontal_wrapped(|ui| {
            ui.label("Light");
            ui.selectable_value(&mut self.day, false, "Dusk")
                .on_hover_text("Dark enough for light to glow: effects read best");
            ui.selectable_value(&mut self.day, true, "Day");
            ui.separator();
            ui.label("View");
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
            ui.separator();
            ui.weak("Drag turns, right drag moves, the wheel zooms. Tab hides the panels.");
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if switch(ui, true) {
                    self.leave = true;
                }
            });
        });
        ui.add_space(3.0);
    }

    fn list(&mut self, ui: &mut Ui) {
        ui.add_space(4.0);
        ui.strong("Effects");
        ui.weak(self.library.folder().display().to_string());
        ui.separator();
        struct Row {
            name: String,
            errors: Vec<String>,
            warnings: Vec<String>,
            playable: bool,
            variants: usize,
        }
        let reports = self.library.reports().filter(|r| r.name != PREVIEW);
        let rows: Vec<Row> = reports
            .map(|report| Row {
                name: report.name.clone(),
                errors: report.errors.clone(),
                warnings: report.warnings.clone(),
                playable: self.library.get(&report.name).is_some(),
                variants: self.library.variants(&report.name).map_or(0, |v| v.len()),
            })
            .collect();
        egui::ScrollArea::vertical().show(ui, |ui| {
            if rows.is_empty() {
                ui.label("There are no effects in this folder yet.");
                ui.weak("A .vfx file that is put there appears here by itself.");
            }
            for row in rows {
                ui.horizontal(|ui| {
                    let chosen = self.playback.chosen() == Some(row.name.as_str());
                    let label = ui.selectable_label(chosen, &row.name);
                    let said: Vec<&str> = row
                        .errors
                        .iter()
                        .chain(&row.warnings)
                        .map(|m| facts::plain(m, &format!("{}.vfx", row.name)))
                        .collect();
                    let label = if said.is_empty() {
                        label
                    } else {
                        label.on_hover_text(said.join("\n"))
                    };
                    if label.clicked() {
                        self.playback.choose(&row.name);
                    }
                    let mark = match (row.errors.len(), row.warnings.len(), row.playable) {
                        (0, 0, _) => None,
                        (0, 1, _) => Some((DOUBT, "1 warning".to_owned())),
                        (0, many, _) => Some((DOUBT, format!("{many} warnings"))),
                        (_, _, true) => Some((BAD, "errors: an older version is shown".to_owned())),
                        (_, _, false) => Some((BAD, "errors: not shown".to_owned())),
                    };
                    if let Some((color, mark)) = mark {
                        ui.label(RichText::new(mark).color(color).small())
                            .on_hover_text(said.join("\n"));
                    }
                    if !chosen && row.variants > 0 {
                        let many = if row.variants == 1 {
                            "variant"
                        } else {
                            "variants"
                        };
                        ui.weak(RichText::new(format!("{} {many}", row.variants)).small());
                    }
                });
                // The variants of the chosen one, to go from one to the next.
                if self.playback.chosen() == Some(row.name.as_str()) && row.variants > 0 {
                    let variants = self
                        .library
                        .variants(&row.name)
                        .cloned()
                        .unwrap_or_default();
                    for variant in variants.keys() {
                        ui.horizontal(|ui| {
                            ui.add_space(18.0);
                            let now = self.tuning.variant() == Some(variant.as_str());
                            let mut text = RichText::new(variant).small();
                            if now && self.tuning.unsaved(&variants) {
                                text = RichText::new(format!("{variant} (changed)")).small();
                            }
                            if ui.selectable_label(now, text).clicked() && !now {
                                self.tuning.take(&variants, Some(variant));
                                self.tuning.apply(&mut self.library);
                                self.playback.keep_time();
                            }
                        });
                    }
                }
            }
            let others = self.other_errors();
            if !others.is_empty() {
                ui.separator();
                for error in others {
                    ui.label(RichText::new(error).color(BAD));
                }
            }
            if let Some(problem) = self
                .scene_problem
                .as_ref()
                .or(self.scene.as_ref().and_then(|s| s.problem.as_ref()))
            {
                ui.separator();
                ui.label(RichText::new(problem).color(DOUBT));
            }
        });
    }

    fn transport(&mut self, ui: &mut Ui) {
        ui.add_space(4.0);
        let Some(effect) = self.playback.effect().cloned() else {
            ui.weak("Choose an effect at the left.");
            return;
        };
        ui.horizontal(|ui| {
            let label = if self.playback.playing {
                "Pause"
            } else {
                "Play"
            };
            let play = ui.add_sized([64.0, 22.0], egui::Button::new(label));
            if play.on_hover_text("Space").clicked() {
                self.toggle_playing();
            }
            if ui.button("Restart").on_hover_text("Home").clicked() {
                self.playback.restart();
            }
            ui.checkbox(&mut self.playback.looping, "Loop")
                .on_hover_text("Begins again once its last particles are gone");
            ui.separator();
            ui.label("Speed");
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
        ui.add_space(4.0);
        let Some(name) = self.playback.chosen().map(str::to_owned) else {
            ui.weak("No effect is chosen.");
            return;
        };
        let file = format!("{name}.vfx");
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
            let text = match self.playback.chosen() {
                Some(name) => format!("\"{name}\" has errors and cannot be shown."),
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
            variant: None,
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
        assert_eq!(run.effects.playback.chosen(), Some("aura"));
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
        let text = r#"{"description": "new", "length": 1,
            "layers": [{"name": "lamp", "kind": "light"}]}"#;
        std::fs::write(folder.join("spark.vfx"), text).unwrap();
        std::fs::write(folder.join("broken.vfx"), "{").unwrap();
        run.effects.library.refresh_now();
        run.frame(Vec::new());
        let names: Vec<&str> = run.effects.library.names().collect();
        assert!(names.contains(&"spark"), "{names:?}");
        // The broken one is listed with what is wrong, and nothing else stops.
        run.effects.playback.choose("broken");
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
