//! The main menu and its options page. The game goes on behind them: this is
//! an online game and cannot be paused.

use engine::egui::{self, vec2, Button, Color32, RichText, Slider, Ui, UiBuilder};

use super::{theme, Action};
use crate::game::Destination;
use crate::sound::Sounds;
use crate::view::camera::CameraOptions;

/// What of the menu is open.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Page {
    Main,
    Options(Section),
}

impl Page {
    /// Where Esc and the back button lead; `None` closes the menu.
    pub fn back(self) -> Option<Self> {
        match self {
            Self::Main => None,
            Self::Options(_) => Some(Self::Main),
        }
    }
}

/// A group of options, listed at the left of the page. To add one, add it here,
/// to [`Section::ALL`] and to its two matches.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Section {
    Sound,
    Display,
    Camera,
}

/// What the player can change here. Nothing of it is saved.
pub struct Settings<'a> {
    pub sounds: &'a mut Sounds,
    pub display: &'a mut Display,
    pub camera: &'a mut CameraOptions,
}

pub struct Display {
    pub show_fps: bool,
}

impl Default for Display {
    fn default() -> Self {
        Self { show_fps: true }
    }
}

impl Section {
    const ALL: [Self; 3] = [Self::Sound, Self::Display, Self::Camera];

    fn title(self) -> &'static str {
        match self {
            Self::Sound => "Sound",
            Self::Display => "Display",
            Self::Camera => "Camera",
        }
    }

    fn show(self, ui: &mut Ui, settings: &mut Settings) {
        match self {
            Self::Sound => sound(ui, settings.sounds),
            Self::Camera => camera(ui, settings.camera),
            Self::Display => {
                let fps = &mut settings.display.show_fps;
                ui.checkbox(fps, "Show the frame rate (fps)");
            }
        }
    }
}

const POINTS: [(&str, Action); 5] = [
    ("Continue", Action::Menu(None)),
    ("Options", Action::Menu(Some(Page::Options(Section::Sound)))),
    ("Logout", Action::Leave(Destination::Login)),
    ("Character select", Action::Leave(Destination::Characters)),
    ("Quit", Action::Leave(Destination::Desktop)),
];
const POINT: egui::Vec2 = vec2(240.0, 38.0);
const SECTIONS_WIDTH: f32 = 180.0;
const OPTIONS_WIDTH: f32 = 420.0;

pub fn show(ctx: &egui::Context, page: Page, settings: &mut Settings, actions: &mut Vec<Action>) {
    match page {
        Page::Main => main(ctx, actions),
        Page::Options(section) => options(ctx, section, settings, actions),
    }
}

fn main(ctx: &egui::Context, actions: &mut Vec<Action>) {
    theme::sheet(ctx, "main menu", theme::SHADE, |ui, window| {
        theme::centered(ui, window, POINT.x + 16.0, |ui| {
            ui.heading(RichText::new("Menu").color(theme::GOLD));
            for (name, action) in POINTS {
                if ui.add_sized(POINT, Button::new(name)).clicked() {
                    actions.push(action);
                }
            }
            ui.add_space(4.0);
        });
    });
}

fn options(ctx: &egui::Context, open: Section, settings: &mut Settings, actions: &mut Vec<Action>) {
    theme::sheet(ctx, "options", theme::PAGE, |ui, window| {
        let place = UiBuilder::new().max_rect(window.shrink2(vec2(48.0, 32.0)));
        ui.scope_builder(place, |ui| {
            ui.horizontal(|ui| {
                ui.label(RichText::new("Options").size(28.0).color(theme::GOLD));
                let back = theme::right(ui, |ui| theme::main_button(ui, "Back (Esc)", true));
                if back.clicked() {
                    actions.push(Action::Menu(Some(Page::Main)));
                }
            });
            ui.separator();
            ui.add_space(8.0);
            ui.horizontal_top(|ui| {
                ui.vertical(|ui| {
                    ui.set_width(SECTIONS_WIDTH);
                    for section in Section::ALL {
                        let button = Button::new(section.title()).selected(section == open);
                        if ui.add_sized([SECTIONS_WIDTH, 34.0], button).clicked() {
                            actions.push(Action::Menu(Some(Page::Options(section))));
                        }
                    }
                });
                ui.add_space(24.0);
                ui.vertical(|ui| {
                    ui.set_width(OPTIONS_WIDTH);
                    ui.heading(open.title());
                    // The rails of the sliders must stand out from the world.
                    ui.visuals_mut().widgets.inactive.bg_fill = Color32::from_gray(110);
                    open.show(ui, settings);
                });
            });
        });
    });
}

fn sound(ui: &mut Ui, sounds: &mut Sounds) {
    ui.checkbox(&mut sounds.muted, "Mute all sounds (M)");
    ui.add_enabled_ui(!sounds.muted, |ui| {
        ui.spacing_mut().slider_width = 300.0;
        volume(ui, "Music", &mut sounds.music);
        volume(ui, "Sound effects", &mut sounds.effects);
    });
}

fn camera(ui: &mut Ui, options: &mut CameraOptions) {
    ui.spacing_mut().slider_width = 300.0;
    ui.label(RichText::new("Look-at height above the feet").color(theme::MUTED));
    ui.add(
        Slider::new(&mut options.height, CameraOptions::HEIGHT)
            .step_by(0.1)
            .fixed_decimals(1)
            .suffix(" m"),
    );
    ui.label(RichText::new("Field of view").color(theme::MUTED));
    ui.add(
        Slider::new(&mut options.fov, CameraOptions::FOV)
            .step_by(1.0)
            .fixed_decimals(0)
            .suffix("\u{b0}"),
    );
    ui.add_space(6.0);
    if ui.button("Reset to defaults").clicked() {
        *options = CameraOptions::default();
    }
}

fn volume(ui: &mut Ui, name: &str, volume: &mut f32) {
    ui.label(RichText::new(name).color(theme::MUTED));
    let mut percent = (*volume * 100.0).round();
    ui.add(
        Slider::new(&mut percent, 0.0..=100.0)
            .fixed_decimals(0)
            .suffix(" %"),
    );
    *volume = percent / 100.0;
}
