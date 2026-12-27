//! Looking at the files the editor does not change: pictures, models and
//! sounds. A picture is shown as it is, a model stands in a scene that the
//! mouse turns, a sound is drawn as its wave. What is shown is read again
//! when its file changes on disk, or one of those it is made of: what says
//! how it is imported, and the pictures of a model.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Instant, SystemTime};

use engine::egui::{
    self, pos2, vec2, Color32, PointerButton, Rect, RichText, Sense, Stroke, TextureHandle, Ui,
};
use engine::{Camera, Color, Context, Mat4, Mesh, MeshData, Vec3};

use crate::effects::{distance_to_fit, Orbit, Preset, Room, Scene};
use crate::project::{Mark, INTERVAL};
use crate::shell::{self, Keys, BAD, DOUBT, STAGE};

pub const KEYS: Keys = &[
    ("Drag", "Turn the model"),
    ("Right drag, middle drag", "Move the view"),
    ("Scroll", "Zoom"),
    ("F", "Show all of it again"),
];

/// How many columns the wave of a sound is drawn with at most.
const COLUMNS: usize = 2000;

/// A sound as it is drawn.
#[derive(Debug, PartialEq)]
pub struct Wave {
    pub rate: u32,
    pub channels: u16,
    pub bits: u16,
    /// How many samples each channel has.
    pub frames: usize,
    /// The lowest and the highest sample of each column, -1 to 1.
    pub columns: Vec<(f32, f32)>,
}

impl Wave {
    pub fn seconds(&self) -> f32 {
        self.frames as f32 / self.rate.max(1) as f32
    }

    /// Reads a `.wav` file with whole or floating numbers.
    pub fn read(bytes: &[u8]) -> Result<Self, String> {
        let number = |at: usize, size: usize| -> Option<u32> {
            let part = bytes.get(at..at + size)?;
            Some(part.iter().rev().fold(0, |sum, b| sum << 8 | u32::from(*b)))
        };
        if bytes.get(0..4) != Some(b"RIFF") || bytes.get(8..12) != Some(b"WAVE") {
            return Err("it is not a .wav file".to_owned());
        }
        let (mut format, mut data) = (None, None);
        let mut at = 12;
        while let (Some(name), Some(size)) = (bytes.get(at..at + 4), number(at + 4, 4)) {
            let size = size as usize;
            match name {
                b"fmt " => format = Some(at + 8),
                b"data" => data = Some((at + 8, size.min(bytes.len().saturating_sub(at + 8)))),
                _ => {}
            }
            at += 8 + size + size % 2;
        }
        let format = format.ok_or("it does not say how it is stored")?;
        let (start, size) = data.ok_or("it has no samples")?;
        let read = |at, size| number(format + at, size).ok_or("it is cut off");
        let (kind, channels) = (read(0, 2)?, read(2, 2)? as u16);
        let (rate, bits) = (read(4, 4)?, read(14, 2)? as u16);
        let floating = kind == 3;
        // 0xFFFE: the same numbers, described at more length.
        if !matches!(kind, 1 | 3 | 0xFFFE) || channels == 0 || !matches!(bits, 8 | 16 | 24 | 32) {
            return Err(format!("{bits} bits of kind {kind} cannot be drawn"));
        }
        let bytes_each = usize::from(bits / 8);
        let step = bytes_each * usize::from(channels);
        let frames = size / step;
        let sample = |at: usize| -> f32 {
            let part = &bytes[at..at + bytes_each];
            match (bits, floating) {
                (8, _) => (f32::from(part[0]) - 128.0) / 128.0,
                (16, _) => f32::from(i16::from_le_bytes([part[0], part[1]])) / 32768.0,
                (24, _) => {
                    let whole = i32::from_le_bytes([0, part[0], part[1], part[2]]) >> 8;
                    whole as f32 / 8_388_608.0
                }
                (_, true) => f32::from_le_bytes([part[0], part[1], part[2], part[3]]),
                _ => {
                    i32::from_le_bytes([part[0], part[1], part[2], part[3]]) as f32
                        / 2_147_483_648.0
                }
            }
        };
        let many = COLUMNS.min(frames.max(1));
        let mut columns = vec![(0.0_f32, 0.0_f32); many];
        for frame in 0..frames {
            let column = &mut columns[frame * many / frames];
            for channel in 0..usize::from(channels) {
                let value = sample(start + frame * step + channel * bytes_each);
                *column = (column.0.min(value), column.1.max(value));
            }
        }
        Ok(Self {
            rate,
            channels,
            bits,
            frames,
            columns,
        })
    }
}

struct Model {
    /// Until it is with the graphics device.
    data: Option<MeshData>,
    mesh: Option<Mesh>,
    low: Vec3,
    high: Vec3,
    vertices: usize,
    triangles: usize,
    /// What the import makes of it.
    stats: engine::ImportStats,
    /// What is wrong or unusual about the file.
    findings: Vec<String>,
}

/// What is measured of a sound as the game plays it.
struct Heard {
    loudness: f32,
    peak: f32,
    silence: (f32, f32),
    seconds: f32,
}

enum Shown {
    /// Not read yet.
    Waiting,
    /// With the size of the file and the size it is imported with.
    Picture(TextureHandle, [usize; 2], [usize; 2]),
    /// With how loud it is as it is imported, if that could be measured.
    Sound(Wave, Option<Heard>),
    Model(Box<Model>),
    Broken(String),
}

/// What a file was like when it was read: it has changed when this differs.
type Stamp = (Option<SystemTime>, u64);

fn stamp(path: &Path) -> Stamp {
    match std::fs::metadata(path) {
        Ok(data) => (data.modified().ok(), data.len()),
        Err(_) => (None, 0),
    }
}

/// The files that what is shown of a file is made of: itself, what says how
/// it is imported (its `.meta` and every `import.json` above it), and for a
/// model the pictures it names, with what says how those are imported.
fn sources(path: &Path) -> Vec<PathBuf> {
    let mut files = vec![path.to_owned()];
    if matches!(ending(path).as_str(), "gltf" | "glb") {
        files.extend(engine::model_pictures(path));
    }
    let mut all = Vec::new();
    for file in files {
        let tables = file.ancestors().skip(1);
        let tables = tables.map(|above| above.join(engine::import::FOLDERS));
        let about = [file.clone(), engine::import::meta_path(&file)];
        for source in about.into_iter().chain(tables) {
            if !all.contains(&source) {
                all.push(source);
            }
        }
    }
    all
}

struct Open {
    path: PathBuf,
    bytes: u64,
    shown: Shown,
    /// What it was read from, and what those files were like then.
    read_from: Vec<(Stamp, PathBuf)>,
    /// When the files were last looked at.
    looked: Instant,
}

impl Open {
    fn new(path: &Path) -> Self {
        Self {
            path: path.to_owned(),
            bytes: 0,
            shown: Shown::Waiting,
            read_from: Vec::new(),
            looked: Instant::now(),
        }
    }

    /// Whether one of the files it was read from is another one now.
    fn changed_on_disk(&self) -> bool {
        let mut files = self.read_from.iter();
        files.any(|(before, file)| stamp(file) != *before)
    }

    /// If its files have changed, it is to be read again. They are looked at
    /// as often as the Project panel looks at the folders.
    fn look(&mut self) {
        if self.looked.elapsed() < INTERVAL {
            return;
        }
        self.looked = Instant::now();
        if self.changed_on_disk() {
            self.shown = Shown::Waiting;
        }
    }

    /// Remembers what the files are like, before they are read.
    fn note(&mut self) {
        self.bytes = stamp(&self.path).1;
        let files = sources(&self.path).into_iter();
        self.read_from = files.map(|file| (stamp(&file), file)).collect();
        self.looked = Instant::now();
    }
}

/// What was found out about the files that are only looked at, by a thread
/// of its own, so that the window does not wait for it.
#[derive(Default)]
struct Checked {
    /// What is wrong or unusual about each model that has something.
    findings: HashMap<PathBuf, Vec<String>>,
    /// The files that say themselves how they are imported.
    own: HashSet<PathBuf>,
}

pub struct Viewer {
    checked: Arc<Mutex<Checked>>,
    open: Option<Open>,
    orbit: Orbit,
    room: Room,
    /// The camera is to be put so that all of the model is seen.
    fit: bool,
    ground: Option<Mesh>,
    pub day: bool,
    /// The level of detail every model is shown at; `None`: as the game
    /// would choose for its size in the picture.
    pub level: Option<u32>,
    /// How much a picture is enlarged; None: so that it fits.
    zoom: Option<f32>,
}

fn lock(checked: &Mutex<Checked>) -> std::sync::MutexGuard<'_, Checked> {
    checked
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

fn ending(path: &Path) -> String {
    let ending = path.extension().unwrap_or_default();
    ending.to_string_lossy().to_ascii_lowercase()
}

impl Viewer {
    pub fn new() -> Self {
        Self {
            checked: Arc::default(),
            open: None,
            orbit: Orbit::of(Preset::Near),
            room: Room::whole(1920.0, 1080.0),
            fit: true,
            ground: None,
            day: true,
            level: None,
            zoom: None,
        }
    }

    /// Looks through the assets, beside everything else: which files have
    /// settings of their own, and what is wrong with the models. The Project
    /// panel shows both as they are found.
    pub fn check(&self, assets: &Path) {
        let (checked, assets) = (self.checked.clone(), assets.to_owned());
        let look = move || {
            let mut models = Vec::new();
            let mut folders = vec![assets];
            while let Some(folder) = folders.pop() {
                for entry in std::fs::read_dir(folder).into_iter().flatten().flatten() {
                    let path = entry.path();
                    if path.is_dir() {
                        folders.push(path);
                    } else if ending(&path) == "meta" {
                        let of = path.with_extension("");
                        lock(&checked).own.insert(of);
                    } else if matches!(ending(&path).as_str(), "gltf" | "glb") {
                        models.push(path);
                    }
                }
            }
            let pictures = engine::Pictures::default();
            for model in models {
                let report = engine::inspect_model_sharing(&model, &pictures);
                if !report.findings.is_empty() {
                    let findings = report.findings.into_iter().map(|f| f.text).collect();
                    lock(&checked).findings.insert(model, findings);
                }
            }
        };
        // Without the thread nothing is marked, and that is all.
        let _ = std::thread::Builder::new().name("check".into()).spawn(look);
    }

    /// What the Project panel shows beside the files.
    pub fn marks(&self, marks: &mut HashMap<PathBuf, Mark>) {
        let checked = lock(&self.checked);
        for (model, findings) in &checked.findings {
            marks.entry(model.clone()).or_default().warnings = findings.clone();
        }
        for file in &checked.own {
            let mark = marks.entry(file.clone()).or_default();
            if mark.about.is_empty() {
                "Imported with settings of its own".clone_into(&mut mark.about);
            }
        }
    }

    /// The file can be looked at here.
    pub fn handles(path: &Path) -> bool {
        matches!(ending(path).as_str(), "png" | "wav" | "gltf" | "glb")
    }

    pub fn current_path(&self) -> Option<PathBuf> {
        self.open.as_ref().map(|open| open.path.clone())
    }

    pub fn open_path(&mut self, path: &Path) -> bool {
        if !Self::handles(path) || !path.is_file() {
            return false;
        }
        if self.current_path().as_deref() != Some(path) {
            self.open = Some(Open::new(path));
            self.fit = true;
            self.zoom = None;
        }
        true
    }

    /// A model is shown: the engine draws behind the panels.
    pub fn is_model(&self) -> bool {
        matches!(&self.open, Some(open) if matches!(open.shown, Shown::Model(_)))
    }

    /// Reads the file that was opened, and again when it has changed on disk.
    /// Call it before the panels.
    pub fn read(&mut self, ctx: &egui::Context) {
        let Some(open) = &mut self.open else {
            return;
        };
        open.look();
        if !matches!(open.shown, Shown::Waiting) {
            return;
        }
        open.note();
        let path = &open.path;
        let read = || -> Result<Shown, String> {
            match ending(path).as_str() {
                "png" => {
                    let (width, height, rgba) = interface::picture::read(path)?;
                    let file = [width, height];
                    // As it is imported: smaller if it is too large, and with
                    // sharp or soft points. Compression is not shown.
                    let how = engine::import::texture(path);
                    let size = (width as u32, height as u32);
                    let ((width, height), rgba) = engine::import::shrink(size, &rgba, how.max_size);
                    let (width, height) = (width as usize, height as usize);
                    let image = egui::ColorImage::from_rgba_unmultiplied([width, height], &rgba);
                    let name = format!("viewed {}", path.display());
                    let options = egui::TextureOptions {
                        wrap_mode: egui::TextureWrapMode::ClampToEdge,
                        mipmap_mode: None,
                        ..interface::picture::options(&how)
                    };
                    Ok(Shown::Picture(
                        ctx.load_texture(name, image, options),
                        file,
                        [width, height],
                    ))
                }
                "wav" => {
                    let bytes = std::fs::read(path).map_err(|e| e.to_string())?;
                    // The game's own reading of it, with what the import does.
                    let heard = engine::Sound::load(path).ok().map(|sound| Heard {
                        loudness: sound.loudness(),
                        peak: sound.peak(),
                        silence: sound.silence(),
                        seconds: sound.duration(),
                    });
                    Ok(Shown::Sound(Wave::read(&bytes)?, heard))
                }
                _ => {
                    let data = engine::load_gltf(path).map_err(|e| e.to_string())?;
                    let (low, high) = data.bounds().ok_or("it has no shape")?;
                    let report = engine::inspect_model(path);
                    Ok(Shown::Model(Box::new(Model {
                        stats: engine::ImportStats::of(&data),
                        findings: report.findings.into_iter().map(|f| f.text).collect(),
                        vertices: data.vertices.len(),
                        triangles: data.indices.len() / 3,
                        data: Some(data),
                        mesh: None,
                        low,
                        high,
                    })))
                }
            }
        };
        open.shown = read().unwrap_or_else(Shown::Broken);
    }

    /// Gives a model to the graphics device. Call it before the panels.
    pub fn prepare(&mut self, ctx: &mut Context) {
        let Some(Shown::Model(model)) = self.open.as_mut().map(|open| &mut open.shown) else {
            return;
        };
        if self.ground.is_none() {
            let ground = MeshData::plane(400.0).colored(Color::hex(0x4f564b));
            self.ground = ctx.create_mesh(&ground).ok();
        }
        if let Some(data) = model.data.take() {
            match ctx.create_mesh(&data) {
                Ok(mesh) => model.mesh = Some(mesh),
                Err(error) => {
                    let problem = error.to_string();
                    if let Some(open) = &mut self.open {
                        open.shown = Shown::Broken(problem);
                    }
                }
            }
        }
    }

    /// Draws the model behind the panels. Call it after them.
    pub fn finish(&mut self, ctx: &mut Context) {
        let Some(Shown::Model(model)) = self.open.as_ref().map(|open| &open.shown) else {
            return;
        };
        ctx.set_camera(self.orbit.camera(&self.room));
        ctx.force_level_of_detail(self.level);
        Scene::light(ctx, self.day);
        // It stands on the ground, in the middle.
        let middle = (model.low + model.high) * 0.5;
        let place = Mat4::from_translation(Vec3::new(-middle.x, -model.low.y, -middle.z));
        if let Some(ground) = &self.ground {
            ctx.draw(
                ground,
                Mat4::from_translation(Vec3::Y * -0.002),
                Color::WHITE,
            );
        }
        if let Some(mesh) = &model.mesh {
            ctx.draw(mesh, place, Color::WHITE);
        }
    }

    pub fn status(&self) -> Vec<String> {
        match self.open.as_ref().map(|open| &open.shown) {
            Some(Shown::Picture(_, [width, height], _)) => vec![format!("{width} x {height}")],
            Some(Shown::Sound(wave, _)) => vec![format!("{:.2} s", wave.seconds())],
            Some(Shown::Model(model)) => vec![format!("{} triangles", model.triangles)],
            _ => Vec::new(),
        }
    }

    pub fn view_menu(&mut self, ui: &mut Ui) {
        if !self.is_model() {
            return;
        }
        ui.separator();
        let day = egui::Button::new("Daylight").selected(self.day);
        if ui.add(day).clicked() {
            self.day = !self.day;
        }
        ui.menu_button("Level of detail", |ui| {
            let mut pick = |ui: &mut Ui, level: Option<u32>, name: &str| {
                if ui
                    .add(egui::Button::new(name).selected(self.level == level))
                    .clicked()
                {
                    self.level = level;
                    ui.close();
                }
            };
            pick(ui, None, "As in the game");
            pick(ui, Some(0), "Full");
            pick(ui, Some(1), "First coarser");
            pick(ui, Some(2), "Second coarser");
            pick(ui, Some(3), "Coarsest");
        });
        if ui
            .add(egui::Button::new("Show all of it").shortcut_text("F"))
            .clicked()
        {
            self.fit = true;
            ui.close();
        }
    }

    /// What is known about the file, at the right.
    pub fn sides(&mut self, root: &mut Ui, inspector: bool) {
        let Some(open) = self.open.as_mut().filter(|_| inspector) else {
            return;
        };
        let mut again = false;
        egui::Panel::right("viewer side")
            .resizable(true)
            .default_size(360.0)
            .size_range(280.0..=640.0)
            .show(root, |ui| {
                shell::header(ui, "Inspector", |_| {});
                ui.add_space(8.0);
                let name = open.path.file_name().unwrap_or_default().to_string_lossy();
                ui.label(RichText::new(name).size(18.0));
                ui.add_space(6.0);
                let mut rows = vec![("Size of the file", size_of(open.bytes))];
                match &open.shown {
                    Shown::Picture(_, [width, height], _) => {
                        rows.insert(0, ("Picture", format!("{width} x {height} points")));
                    }
                    Shown::Sound(wave, _) => {
                        rows.insert(0, ("Sound", format!("{:.2} seconds", wave.seconds())));
                        let channels = match wave.channels {
                            1 => "one (mono)".to_owned(),
                            2 => "two (stereo)".to_owned(),
                            many => many.to_string(),
                        };
                        rows.push(("Channels", channels));
                        rows.push(("Samples a second", wave.rate.to_string()));
                        rows.push(("Bits a sample", wave.bits.to_string()));
                    }
                    Shown::Model(model) => {
                        let size = model.high - model.low;
                        rows.insert(
                            0,
                            (
                                "Model",
                                format!("{:.2} x {:.2} x {:.2} m", size.x, size.y, size.z),
                            ),
                        );
                        rows.push(("Triangles", model.triangles.to_string()));
                        rows.push(("Points", model.vertices.to_string()));
                        rows.push(("Points, imported", model.stats.vertices_after.to_string()));
                        let levels = model.stats.level_triangles.iter();
                        let levels: Vec<String> = levels.map(usize::to_string).collect();
                        let levels = if levels.is_empty() {
                            "none".to_owned()
                        } else {
                            format!("{} triangles", levels.join(", "))
                        };
                        rows.push(("Levels of detail", levels));
                    }
                    Shown::Waiting | Shown::Broken(_) => {}
                }
                egui::Grid::new("viewer facts")
                    .num_columns(2)
                    .spacing([16.0, 7.0])
                    .show(ui, |ui| {
                        for (name, value) in rows {
                            ui.weak(name);
                            ui.label(value);
                            ui.end_row();
                        }
                    });
                if matches!(open.shown, Shown::Model(_)) {
                    ui.add_space(8.0);
                    ui.weak("Width, height and depth, as the file has them.");
                }
                if let Shown::Model(model) = &open.shown {
                    part(ui, "Checked");
                    if model.findings.is_empty() {
                        ui.weak("Nothing is wrong with it.");
                    }
                    for finding in &model.findings {
                        ui.add(egui::Label::new(RichText::new(finding).color(DOUBT)).wrap());
                    }
                }
                match &open.shown {
                    Shown::Picture(_, _, imported) => {
                        again = import_picture(ui, &open.path, *imported);
                    }
                    Shown::Sound(_, heard) => {
                        again = import_sound(ui, &open.path, heard.as_ref());
                    }
                    _ => {}
                }
            });
        // What was changed is read again, to show it as it is now.
        if again {
            open.shown = Shown::Waiting;
            let mut checked = lock(&self.checked);
            if engine::import::meta_path(&open.path).is_file() {
                checked.own.insert(open.path.clone());
            } else {
                checked.own.remove(&open.path);
            }
        }
    }

    /// The middle of the window.
    pub fn center(&mut self, root: &mut Ui) {
        let content = root.ctx().content_rect();
        let model = self.is_model();
        // Nothing is painted over a model: the engine has drawn it behind.
        let frame = if model {
            egui::Frame::new()
        } else {
            egui::Frame::new().fill(STAGE)
        };
        egui::CentralPanel::default().frame(frame).show(root, |ui| {
            if model {
                self.turn(ui, content);
                return;
            }
            let space = ui.available_rect_before_wrap();
            let response = ui.allocate_rect(space, Sense::click_and_drag());
            let scroll = ui.input(|input| input.smooth_scroll_delta.y);
            match self.open.as_ref().map(|open| &open.shown) {
                Some(Shown::Picture(texture, _, [width, height])) => {
                    let size = vec2(*width as f32, *height as f32);
                    let room = space.shrink(24.0).size();
                    let fits = (room.x / size.x).min(room.y / size.y).min(8.0);
                    let zoom = self.zoom.unwrap_or(fits);
                    if response.hovered() && scroll.abs() > 0.01 {
                        self.zoom = Some((zoom * (scroll * 0.0025).exp()).clamp(0.05, 32.0));
                    }
                    if response.double_clicked() {
                        self.zoom = None;
                    }
                    let rect = Rect::from_center_size(space.center(), size * zoom);
                    let painter = ui.painter().with_clip_rect(space);
                    checks(&painter, rect.intersect(space));
                    let whole = Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0));
                    painter.image(texture.id(), rect, whole, Color32::WHITE);
                }
                Some(Shown::Sound(wave, _)) => draw_wave(ui, space.shrink(24.0), wave),
                Some(Shown::Broken(problem)) => {
                    let text = format!("It cannot be shown: {problem}.");
                    let font = egui::FontId::proportional(16.0);
                    let at = space.center();
                    ui.painter()
                        .text(at, egui::Align2::CENTER_CENTER, text, font, BAD);
                }
                _ => {}
            }
        });
    }

    /// The free middle: the mouse moves the camera around the model.
    fn turn(&mut self, ui: &mut Ui, content: Rect) {
        let space = ui.available_rect_before_wrap();
        let response = ui.allocate_rect(space, Sense::click_and_drag());
        let free = space.translate(-content.min.to_vec2());
        self.room = Room {
            window: [content.width(), content.height()],
            free: [free.left(), free.top(), free.right(), free.bottom()],
        };
        let fov_y = Camera::default().fov_y;
        let pressed = ui.input(|input| input.key_pressed(egui::Key::F));
        if pressed && !ui.ctx().egui_wants_keyboard_input() {
            self.fit = true;
        }
        if let (true, Some(Shown::Model(model))) = (self.fit, self.open.as_ref().map(|o| &o.shown))
        {
            let size = model.high - model.low;
            let radius = (size * 0.5).length().max(0.05);
            self.orbit = Orbit::of(Preset::Near);
            self.orbit.look_at = Vec3::Y * size.y * 0.5;
            self.orbit.distance = Some(distance_to_fit(radius, fov_y, &self.room));
            self.fit = false;
        }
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
        let scroll = ui.input(|input| input.smooth_scroll_delta.y);
        if response.hovered() && scroll.abs() > 0.01 {
            self.orbit.zoom(scroll, distance);
        }
    }
}

/// A title over a part of the Inspector.
fn part(ui: &mut Ui, title: &str) {
    ui.add_space(14.0);
    ui.separator();
    ui.add_space(4.0);
    ui.label(RichText::new(title).strong());
    ui.add_space(4.0);
}

/// "As its folder says", if the file says something else. Clicked: true.
fn as_its_folder(ui: &mut Ui, differs: bool) -> bool {
    ui.add_space(8.0);
    if !differs {
        ui.weak("As its folder says.");
        return false;
    }
    ui.button("As its folder says")
        .on_hover_text("Takes away what this file says about itself")
        .clicked()
}

/// How a picture is imported, to be changed. True: something was.
fn import_picture(ui: &mut Ui, path: &Path, imported: [usize; 2]) -> bool {
    use engine::import::{self, Wrap};
    let was = import::texture(path);
    let usual = import::usual_texture(path);
    let mut how = was;
    part(ui, "Import");
    egui::Grid::new("picture import")
        .num_columns(2)
        .spacing([16.0, 7.0])
        .show(ui, |ui| {
            ui.weak("Largest side");
            let named = |size: u32| match size {
                0 => "any".to_owned(),
                size => format!("{size} points"),
            };
            egui::ComboBox::from_id_salt("largest side")
                .selected_text(named(how.max_size))
                .show_ui(ui, |ui| {
                    for size in [0, 4096, 2048, 1024, 512, 256, 128, 64] {
                        ui.selectable_value(&mut how.max_size, size, named(size));
                    }
                });
            ui.end_row();
            ui.weak("Outside of it");
            egui::ComboBox::from_id_salt("wrap")
                .selected_text(match how.wrap {
                    Wrap::Repeat => "it begins again",
                    Wrap::Clamp => "its edge goes on",
                })
                .show_ui(ui, |ui| {
                    ui.selectable_value(&mut how.wrap, Wrap::Repeat, "it begins again");
                    ui.selectable_value(&mut how.wrap, Wrap::Clamp, "its edge goes on");
                });
            ui.end_row();
            ui.weak("");
            ui.checkbox(&mut how.compress, "Compressed")
                .on_hover_text("A quarter of the video memory, and not quite the same colours");
            ui.end_row();
            ui.weak("");
            ui.checkbox(&mut how.mipmaps, "Smaller versions")
                .on_hover_text("For what is far away: a third more memory, and no flicker");
            ui.end_row();
            ui.weak("");
            ui.checkbox(&mut how.sharp, "Sharp pixels")
                .on_hover_text("Enlarged, its points stay squares and are not blurred");
            ui.end_row();
            ui.weak("Video memory");
            ui.label(size_of(video_memory(imported, &how)));
            ui.end_row();
        });
    if as_its_folder(ui, was != usual) {
        how = usual;
    }
    if how == was {
        return false;
    }
    if let Err(error) = import::set_texture(path, &how) {
        ui.colored_label(BAD, error.to_string());
    }
    true
}

/// The bytes a picture of this size takes on the graphics device.
fn video_memory([width, height]: [usize; 2], how: &engine::import::TextureImport) -> u64 {
    let whole = width % 4 == 0 && height % 4 == 0;
    let each = if how.compress && whole { 1.0 } else { 4.0 };
    let versions = if how.mipmaps { 4.0 / 3.0 } else { 1.0 };
    (width as f64 * height as f64 * each * versions) as u64
}

/// How a sound is imported, to be changed. True: something was.
fn import_sound(ui: &mut Ui, path: &Path, heard: Option<&Heard>) -> bool {
    use engine::import;
    let was = import::sound(path);
    let usual = import::usual_sound(path);
    let mut how = was;
    part(ui, "Import");
    ui.checkbox(&mut how.normalize, "As loud as the others")
        .on_hover_text("Every sound with this is made equally loud");
    ui.checkbox(&mut how.trim, "Without silence at its ends");
    if let Some(heard) = heard {
        ui.add_space(6.0);
        egui::Grid::new("heard")
            .num_columns(2)
            .spacing([16.0, 7.0])
            .show(ui, |ui| {
                ui.weak("In the game");
                ui.label(format!("{:.2} seconds", heard.seconds));
                ui.end_row();
                ui.weak("Loudness");
                ui.label(format!("{:.1} dB", heard.loudness));
                ui.end_row();
                ui.weak("Loudest point");
                ui.label(format!("{:.1} dB", heard.peak));
                ui.end_row();
                ui.weak("Silence");
                let (before, after) = heard.silence;
                ui.label(format!("{before:.2} s before, {after:.2} s after"));
                ui.end_row();
            });
    }
    if as_its_folder(ui, was != usual) {
        how = usual;
    }
    if how == was {
        return false;
    }
    if let Err(error) = import::set_sound(path, &how) {
        ui.colored_label(BAD, error.to_string());
    }
    true
}

fn size_of(bytes: u64) -> String {
    if bytes >= 1_048_576 {
        format!("{:.1} MB", bytes as f64 / 1_048_576.0)
    } else if bytes >= 1024 {
        format!("{:.1} kB", bytes as f64 / 1024.0)
    } else {
        format!("{bytes} bytes")
    }
}

/// Squares behind a picture, so that what it leaves free is seen.
fn checks(painter: &egui::Painter, rect: Rect) {
    const SIDE: f32 = 12.0;
    painter.rect_filled(rect, 0.0, Color32::from_gray(52));
    let painter = painter.with_clip_rect(rect.intersect(painter.clip_rect()));
    let (columns, rows) = (
        (rect.width() / SIDE) as usize + 1,
        (rect.height() / SIDE) as usize + 1,
    );
    for row in 0..rows.min(400) {
        for column in (row % 2..columns.min(400)).step_by(2) {
            let corner = rect.min + vec2(column as f32 * SIDE, row as f32 * SIDE);
            let square = Rect::from_min_size(corner, vec2(SIDE, SIDE));
            painter.rect_filled(square, 0.0, Color32::from_gray(64));
        }
    }
}

fn draw_wave(ui: &Ui, space: Rect, wave: &Wave) {
    let painter = ui.painter().with_clip_rect(space);
    painter.rect_filled(space, 4.0, Color32::from_rgb(26, 27, 31));
    let middle = space.center().y;
    let half = space.height() * 0.46;
    let quiet = Stroke::new(1.0, Color32::from_gray(60));
    painter.line_segment(
        [pos2(space.left(), middle), pos2(space.right(), middle)],
        quiet,
    );
    let many = wave.columns.len().max(1);
    let wide = (space.width() / many as f32).max(1.0);
    let stroke = Stroke::new(wide, Color32::from_rgb(110, 190, 150));
    for (index, (low, high)) in wave.columns.iter().enumerate() {
        let x = space.left() + (index as f32 + 0.5) / many as f32 * space.width();
        let top = middle - high.clamp(-1.0, 1.0) * half;
        let bottom = middle - low.clamp(-1.0, 1.0) * half;
        painter.line_segment([pos2(x, top - 0.5), pos2(x, bottom + 0.5)], stroke);
    }
    // A mark at every second, or at every ten if it is long.
    let seconds = wave.seconds();
    let step = if seconds > 30.0 { 10.0 } else { 1.0 };
    let font = egui::FontId::monospace(11.0);
    let mut at = 0.0;
    while at <= seconds && seconds > 0.0 {
        let x = space.left() + at / seconds * space.width();
        painter.line_segment(
            [pos2(x, space.bottom() - 8.0), pos2(x, space.bottom())],
            quiet,
        );
        let label = format!("{at:.0} s");
        let place = pos2(x + 3.0, space.bottom() - 2.0);
        painter.text(
            place,
            egui::Align2::LEFT_BOTTOM,
            label,
            font.clone(),
            Color32::from_gray(120),
        );
        at += step;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn wav(channels: u16, bits: u16, samples: &[i16]) -> Vec<u8> {
        let mut data = Vec::new();
        for sample in samples {
            match bits {
                8 => data.push((sample / 256 + 128) as u8),
                _ => data.extend(sample.to_le_bytes()),
            }
        }
        let mut bytes = b"RIFF\0\0\0\0WAVEfmt ".to_vec();
        bytes.extend(16_u32.to_le_bytes());
        bytes.extend(1_u16.to_le_bytes());
        bytes.extend(channels.to_le_bytes());
        bytes.extend(8000_u32.to_le_bytes());
        bytes.extend(0_u32.to_le_bytes());
        bytes.extend(0_u16.to_le_bytes());
        bytes.extend(bits.to_le_bytes());
        // A part that says something else comes before the samples.
        bytes.extend(b"LIST");
        bytes.extend(3_u32.to_le_bytes());
        bytes.extend(b"abc\0");
        bytes.extend(b"data");
        bytes.extend((data.len() as u32).to_le_bytes());
        bytes.extend(data);
        bytes
    }

    #[test]
    fn a_wave_is_read_with_its_length_and_its_loudest_places() {
        let samples = [0, 16384, -32768, 0, 8192, 0, 0, 0];
        let wave = Wave::read(&wav(1, 16, &samples)).unwrap();
        assert_eq!(
            (wave.rate, wave.channels, wave.bits, wave.frames),
            (8000, 1, 16, 8)
        );
        assert!((wave.seconds() - 0.001).abs() < 1e-6);
        assert_eq!(wave.columns.len(), 8);
        assert_eq!(wave.columns[1], (0.0, 0.5));
        assert_eq!(wave.columns[2], (-1.0, 0.0));

        // Two channels are drawn as one: the widest of both.
        let wave = Wave::read(&wav(2, 16, &samples)).unwrap();
        assert_eq!(wave.frames, 4);
        assert_eq!(wave.columns[0], (0.0, 0.5));
        assert_eq!(wave.columns[1], (-1.0, 0.0));

        assert!(Wave::read(b"not a sound").is_err());
        assert!(Wave::read(&wav(1, 16, &samples)[..30]).is_err());
    }

    #[test]
    fn files_with_settings_of_their_own_and_models_with_findings_are_marked() {
        let assets = std::env::temp_dir().join(format!("mmo-viewer-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&assets);
        std::fs::create_dir_all(assets.join("models")).unwrap();
        std::fs::write(assets.join("stone.png"), b"").unwrap();
        std::fs::write(assets.join("stone.png.meta"), b"{}").unwrap();
        // Not a model at all: that is a finding.
        std::fs::write(assets.join("models/broken.gltf"), b"no").unwrap();
        let viewer = Viewer::new();
        viewer.check(&assets);
        let mut marks = HashMap::new();
        for _ in 0..200 {
            marks.clear();
            viewer.marks(&mut marks);
            if marks.len() == 2 {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        assert!(marks[&assets.join("stone.png")].about.contains("its own"));
        assert_eq!(marks[&assets.join("models/broken.gltf")].warnings.len(), 1);
        std::fs::remove_dir_all(assets).unwrap();
    }

    #[test]
    fn what_is_shown_is_read_again_when_one_of_its_files_changes() {
        let folder = std::env::temp_dir().join(format!("mmo-viewer-again-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&folder);
        std::fs::create_dir_all(folder.join("sounds")).unwrap();
        let file = folder.join("sounds/step.wav");
        std::fs::write(&file, wav(1, 16, &[0, 8192, 0, 0])).unwrap();
        let egui = egui::Context::default();
        let mut viewer = Viewer::new();
        assert!(viewer.open_path(&file));
        viewer.read(&egui);
        let frames = |viewer: &Viewer| match &viewer.open.as_ref().unwrap().shown {
            Shown::Sound(wave, _) => Some(wave.frames),
            Shown::Waiting => None,
            _ => panic!("the sound cannot be shown"),
        };
        // As if the files had last been looked at long ago.
        let look = |viewer: &mut Viewer| {
            let open = viewer.open.as_mut().unwrap();
            open.looked = Instant::now().checked_sub(INTERVAL * 2).unwrap();
            open.look();
        };
        assert_eq!(frames(&viewer), Some(4));
        look(&mut viewer);
        assert_eq!(frames(&viewer), Some(4), "nothing has changed");

        // The file itself.
        std::fs::write(&file, wav(1, 16, &[0; 8])).unwrap();
        viewer.read(&egui);
        assert_eq!(frames(&viewer), Some(4), "not looked at so soon again");
        look(&mut viewer);
        assert_eq!(frames(&viewer), None);
        viewer.read(&egui);
        assert_eq!(frames(&viewer), Some(8));
        assert_eq!(viewer.open.as_ref().unwrap().bytes, stamp(&file).1);

        // What it says about itself, and what a folder above it says.
        for (settings, text) in [
            (
                engine::import::meta_path(&file),
                r#"{"sound":{"trim":true}}"#,
            ),
            (folder.join("import.json"), r#"{"folders":[]}"#),
        ] {
            std::fs::write(&settings, text).unwrap();
            look(&mut viewer);
            assert_eq!(frames(&viewer), None, "{}", settings.display());
            viewer.read(&egui);
            look(&mut viewer);
            assert_eq!(frames(&viewer), Some(8));
        }
        // And when one of them is gone again.
        std::fs::remove_file(engine::import::meta_path(&file)).unwrap();
        look(&mut viewer);
        assert_eq!(frames(&viewer), None);

        // A file that is cut off says so, and is shown again when it is whole.
        std::fs::write(&file, &wav(1, 16, &[0; 8])[..30]).unwrap();
        viewer.read(&egui);
        look(&mut viewer);
        viewer.read(&egui);
        let open = viewer.open.as_ref().unwrap();
        assert!(matches!(open.shown, Shown::Broken(_)));
        std::fs::write(&file, wav(1, 16, &[0; 16])).unwrap();
        look(&mut viewer);
        viewer.read(&egui);
        assert_eq!(frames(&viewer), Some(16));
        std::fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn a_model_is_made_of_its_pictures_and_of_what_says_how_they_are_imported() {
        let folder = std::env::temp_dir().join(format!("mmo-viewer-model-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&folder);
        std::fs::create_dir_all(folder.join("models")).unwrap();
        let model = folder.join("models/crate.gltf");
        let json = r#"{"asset":{"version":"2.0"},"images":[{"uri":"textures/wood.png"}]}"#;
        std::fs::write(&model, json).unwrap();
        let all = sources(&model);
        let picture = folder.join("models").join("textures/wood.png");
        for file in [
            model.clone(),
            engine::import::meta_path(&model),
            picture.clone(),
            engine::import::meta_path(&picture),
            folder.join("models/textures/import.json"),
            folder.join("models/import.json"),
            folder.join("import.json"),
        ] {
            assert!(all.contains(&file), "{}", file.display());
        }
        let mut unique = all.clone();
        unique.dedup();
        unique.sort();
        unique.dedup();
        assert_eq!(unique.len(), all.len(), "each file once");

        // A picture that appears is a change of the model.
        let mut open = Open::new(&model);
        open.note();
        assert!(!open.changed_on_disk());
        std::fs::create_dir_all(picture.parent().unwrap()).unwrap();
        std::fs::write(&picture, b"a picture").unwrap();
        assert!(open.changed_on_disk());
        open.note();
        assert!(!open.changed_on_disk());
        std::fs::write(engine::import::meta_path(&picture), b"{}").unwrap();
        assert!(open.changed_on_disk());
        std::fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn the_sounds_of_the_game_can_be_drawn() {
        let folder = Path::new(env!("CARGO_MANIFEST_DIR")).join("../assets/sounds");
        let mut seen = 0;
        let mut folders = vec![folder];
        while let Some(folder) = folders.pop() {
            for entry in std::fs::read_dir(folder).unwrap().flatten() {
                let path = entry.path();
                if path.is_dir() {
                    folders.push(path);
                } else if ending(&path) == "wav" {
                    let wave = Wave::read(&std::fs::read(&path).unwrap());
                    let wave = wave.unwrap_or_else(|e| panic!("{}: {e}", path.display()));
                    assert!(
                        wave.frames > 0 && wave.seconds() > 0.0,
                        "{}",
                        path.display()
                    );
                    seen += 1;
                }
            }
        }
        assert!(seen > 10, "{seen} sounds");
    }
}
