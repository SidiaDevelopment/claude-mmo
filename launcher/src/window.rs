//! The window of the launcher: a picture of the town, what is new, and one
//! large button.

use std::collections::VecDeque;
use std::process::Child;
use std::time::Duration;

use eframe::egui::{
    self, vec2, Align2, Color32, FontId, Rect, RichText, Sense, Stroke, StrokeKind, Ui,
};
use patch::{megabytes, Phase};

use crate::work::{State, Task, Worker};

/// Seconds. A game that ends sooner with an error has not started.
const WATCHED: f64 = 4.0;

const SIZE: egui::Vec2 = vec2(900.0, 520.0);
const FOOT: f32 = 104.0;

// The colours of the game: `assets/ui/styles.json`.
const DARK: Color32 = Color32::from_rgb(24, 20, 16);
const RIM: Color32 = Color32::from_rgb(84, 68, 44);
const GOLD: Color32 = Color32::from_rgb(214, 176, 104);
const TEXT: Color32 = Color32::from_rgb(232, 224, 208);
const FAINT: Color32 = Color32::from_rgb(178, 166, 144);
const GREEN: Color32 = Color32::from_rgb(50, 110, 52);
const BUTTON: Color32 = Color32::from_rgb(54, 46, 37);
const WRONG: Color32 = Color32::from_rgb(255, 170, 150);

pub fn open(worker: Worker, visible: bool) -> eframe::Result {
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size(SIZE)
            .with_visible(visible)
            .with_resizable(false)
            .with_maximize_button(false),
        centered: true,
        ..Default::default()
    };
    eframe::run_native(
        "MMO",
        options,
        Box::new(move |start| Ok(Box::new(Window::new(worker, &start.egui_ctx)))),
    )
}

pub struct Window {
    worker: Worker,
    town: egui::TextureHandle,
    /// Why the game did not start.
    not_started: String,
    /// When how many bytes were there, for the speed.
    lately: VecDeque<(f64, u64)>,
    /// The game, and until when it is watched.
    game: Option<(Child, f64)>,
}

impl Window {
    pub fn new(worker: Worker, ctx: &egui::Context) -> Self {
        let window = Self::showing(worker, ctx);
        window.start(Task::Check, ctx);
        window
    }

    fn showing(worker: Worker, ctx: &egui::Context) -> Self {
        ctx.set_theme(egui::Theme::Dark);
        let picture = image::load_from_memory(include_bytes!("town.jpg"));
        let picture = picture.map_or_else(
            |_| egui::ColorImage::filled([1, 1], DARK),
            |picture| {
                let picture = picture.to_rgb8();
                let size = [picture.width() as usize, picture.height() as usize];
                egui::ColorImage::from_rgb(size, &picture)
            },
        );
        Self {
            worker,
            town: ctx.load_texture("town", picture, egui::TextureOptions::LINEAR),
            not_started: String::new(),
            lately: VecDeque::new(),
            game: None,
        }
    }

    fn start(&self, task: Task, ctx: &egui::Context) {
        let ctx = ctx.clone();
        self.worker.start(task, move || ctx.request_repaint());
    }

    fn draw(&mut self, ui: &mut Ui, state: &State) {
        let all = ui.max_rect();
        let foot = Rect::from_min_max(egui::pos2(all.left(), all.bottom() - FOOT), all.max);
        self.background(ui, all, foot);
        self.news(ui, all, foot);
        self.foot(ui, foot, state);
    }

    fn background(&self, ui: &Ui, all: Rect, foot: Rect) {
        // The picture is wider than the window: its upper part is shown.
        let high = all.height() / (all.width() * 675.0 / 1200.0);
        let part = Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, high.min(1.0)));
        let painter = ui.painter();
        painter.image(self.town.id(), all, part, Color32::WHITE);
        painter.rect_filled(foot, 0.0, DARK);
        painter.hline(foot.x_range(), foot.top(), Stroke::new(1.0, RIM));
    }

    fn news(&self, ui: &mut Ui, all: Rect, foot: Rect) {
        let about = self.worker.about();
        let panel = Rect::from_min_max(
            all.min + vec2(24.0, 24.0),
            egui::pos2(all.left() + 344.0, foot.top() - 24.0),
        );
        let shade = Color32::from_rgba_unmultiplied(DARK.r(), DARK.g(), DARK.b(), 224);
        ui.painter()
            .rect(panel, 4.0, shade, Stroke::new(1.0, RIM), StrokeKind::Inside);
        let inside = egui::UiBuilder::new().max_rect(panel.shrink(18.0));
        ui.scope_builder(inside, |ui| {
            ui.label(RichText::new("MMO").size(34.0).color(GOLD).strong());
            let newest = match about.newest.is_empty() {
                true => &about.installed,
                false => &about.newest,
            };
            if !newest.is_empty() {
                ui.label(RichText::new(format!("Version {newest}")).color(FAINT));
            }
            ui.add_space(10.0);
            if !about.notes.is_empty() {
                ui.label(RichText::new("What is new").size(16.0).color(GOLD));
                ui.add_space(4.0);
                egui::ScrollArea::vertical()
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        ui.label(RichText::new(&about.notes).size(14.0).color(TEXT));
                    });
            }
        });
    }

    fn foot(&mut self, ui: &mut Ui, foot: Rect, state: &State) {
        let inside = foot.shrink2(vec2(24.0, 18.0));
        let main = Rect::from_min_max(egui::pos2(inside.right() - 190.0, inside.top()), inside.max);
        let left = Rect::from_min_max(inside.min, egui::pos2(main.left() - 24.0, inside.bottom()));
        self.main_button(ui, main, state);
        self.status(ui, left, state);
        self.small_buttons(ui, left, state);
    }

    fn main_button(&mut self, ui: &mut Ui, at: Rect, state: &State) {
        let (text, active) = match state {
            _ if self.game.is_some() => ("Starting", false),
            State::Ready { .. } | State::Failed { playable: true, .. } => ("Play", true),
            State::Offer { .. } => ("Install", true),
            State::Failed { .. } => ("Try again", true),
            State::Updating => ("Updating", false),
            State::Looking | State::Replaced => ("Play", false),
        };
        let (fill, color) = if active {
            (GREEN, Color32::WHITE)
        } else {
            (BUTTON, FAINT)
        };
        let button = egui::Button::new(RichText::new(text).size(24.0).color(color))
            .fill(fill)
            .stroke(Stroke::new(1.0, RIM))
            .corner_radius(3.0);
        let clicked = ui
            .add_enabled_ui(active, |ui| ui.put(at, button).clicked())
            .inner;
        if !clicked {
            return;
        }
        let ctx = ui.ctx().clone();
        match state {
            State::Ready { .. } | State::Failed { playable: true, .. } => {
                match self.worker.play() {
                    Ok(game) => {
                        self.not_started.clear();
                        self.game = Some((game, ctx.input(|i| i.time) + WATCHED));
                    }
                    Err(why) => self.not_started = why,
                }
            }
            State::Offer { .. } => self.start(Task::Update, &ctx),
            _ => self.start(Task::Check, &ctx),
        }
    }

    fn status(&mut self, ui: &mut Ui, at: Rect, state: &State) {
        let line = |ui: &mut Ui, text: &str, color: Color32| {
            let place = Rect::from_min_size(at.min, vec2(at.width(), 40.0));
            let text = RichText::new(text).size(15.0).color(color);
            ui.scope_builder(egui::UiBuilder::new().max_rect(place), |ui| {
                ui.add(egui::Label::new(text).wrap());
            });
        };
        if *state != State::Updating {
            self.lately.clear();
        }
        match state {
            State::Looking | State::Replaced => line(ui, "Looking for updates...", FAINT),
            State::Offer { bytes } => {
                let folder = self.worker.folder().display();
                line(ui, &format!("{} in {folder}", megabytes(*bytes)), TEXT);
            }
            State::Ready { .. } | State::Failed { .. } if !self.not_started.is_empty() => {
                line(ui, &self.not_started, WRONG);
            }
            State::Ready { hint } if hint.is_empty() => line(ui, "The game is up to date.", TEXT),
            State::Ready { hint } => line(ui, hint, GOLD),
            State::Failed { why, .. } => line(ui, why, WRONG),
            State::Updating => {
                let now = self.worker.progress().now();
                let text = self.how_far(ui.input(|i| i.time), now);
                line(ui, &text, TEXT);
                let (_, done, total) = now;
                bar(ui, at, done, total);
                ui.ctx().request_repaint_after(Duration::from_millis(100));
            }
        }
    }

    fn how_far(&mut self, time: f64, (phase, done, total): (Phase, u64, u64)) -> String {
        if phase != Phase::Downloading {
            self.lately.clear();
        }
        match phase {
            Phase::Checking => "Checking the files...".into(),
            Phase::Preparing => "Preparing the update...".into(),
            Phase::Finishing => "Putting the new files in place...".into(),
            Phase::Downloading => {
                self.lately.push_back((time, done));
                while self.lately.front().is_some_and(|(at, _)| time - at > 5.0) {
                    self.lately.pop_front();
                }
                let (since, had) = self.lately.front().copied().unwrap_or((time, done));
                let mut text = format!("Downloading: {} of {}", megabytes(done), megabytes(total));
                if time - since > 1.0 {
                    #[allow(clippy::cast_precision_loss)]
                    let speed = done.saturating_sub(had) as f64 / (time - since);
                    text += &format!(", {:.1} MB/s", speed / 1_048_576.0);
                }
                text
            }
        }
    }

    fn small_buttons(&mut self, ui: &mut Ui, at: Rect, state: &State) {
        let idle = matches!(state, State::Ready { .. } | State::Failed { .. });
        let idle = idle && self.game.is_none();
        // The large button plays then, and does not look for updates.
        let playable = match state {
            State::Ready { hint } => !hint.is_empty(),
            State::Failed { playable, .. } => *playable,
            _ => false,
        };
        let row = Rect::from_min_max(egui::pos2(at.left(), at.bottom() - 24.0), at.max);
        let mut task = None;
        ui.scope_builder(egui::UiBuilder::new().max_rect(row), |ui| {
            ui.horizontal(|ui| {
                let small = |text: &str| {
                    egui::Button::new(RichText::new(text).size(13.0).color(FAINT))
                        .fill(BUTTON)
                        .stroke(Stroke::new(1.0, RIM))
                };
                if idle {
                    if playable && ui.add(small("Look again")).clicked() {
                        task = Some(Task::Check);
                    }
                    let repair = ui.add(small("Repair"));
                    let repair =
                        repair.on_hover_text("Reads every file and fetches what is damaged");
                    if repair.clicked() {
                        task = Some(Task::Repair);
                    }
                } else if *state == State::Updating && ui.add(small("Stop")).clicked() {
                    self.worker.progress().stop();
                }
            });
        });
        if let Some(task) = task {
            self.not_started.clear();
            self.start(task, ui.ctx());
        }
    }

    /// Closes the window once the game runs, or says why it does not.
    fn watch_game(&mut self, ctx: &egui::Context) {
        let Some((game, until)) = &mut self.game else {
            return;
        };
        let good = match game.try_wait() {
            Ok(Some(ended)) => ended.success(),
            Ok(None) if ctx.input(|i| i.time) < *until => {
                ctx.request_repaint_after(Duration::from_millis(100));
                return;
            }
            Ok(None) | Err(_) => true,
        };
        self.game = None;
        if good {
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        } else {
            let why = self.worker.last_words();
            self.not_started = format!("The game did not start: {why}");
        }
    }
}

fn bar(ui: &Ui, at: Rect, done: u64, total: u64) {
    let at = Rect::from_min_size(at.min + vec2(0.0, 25.0), vec2(at.width(), 10.0));
    let painter = ui.painter();
    painter.rect(
        at,
        2.0,
        Color32::BLACK,
        Stroke::new(1.0, RIM),
        StrokeKind::Outside,
    );
    if total == 0 {
        return;
    }
    #[allow(clippy::cast_precision_loss)]
    let part = (done as f32 / total as f32).clamp(0.0, 1.0);
    let filled = Rect::from_min_size(at.min, vec2(at.width() * part, at.height()));
    painter.rect_filled(filled, 2.0, GOLD);
    let percent = format!("{:.0} %", (part * 100.0).floor());
    let place = egui::pos2(at.right(), at.top() - 5.0);
    painter.text(
        place,
        Align2::RIGHT_BOTTOM,
        percent,
        FontId::proportional(15.0),
        FAINT,
    );
}

impl eframe::App for Window {
    fn ui(&mut self, ui: &mut Ui, _frame: &mut eframe::Frame) {
        let state = self.worker.state();
        if state == State::Replaced {
            ui.ctx().send_viewport_cmd(egui::ViewportCommand::Close);
        }
        // What was fetched is kept: closing the window is no loss.
        if ui.ctx().input(|i| i.viewport().close_requested()) {
            self.worker.progress().stop();
        }
        self.watch_game(ui.ctx());
        ui.allocate_rect(ui.max_rect(), Sense::hover());
        self.draw(ui, &state);
    }
}

#[cfg(test)]
mod tests;
