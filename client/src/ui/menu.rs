//! The main menu and its options page. The game goes on behind them: this is
//! an online game and cannot be paused.

use engine::egui::{self, vec2, Button, Rect, RichText, Slider, Ui, UiBuilder};

use super::{theme, Action};
use crate::game::Destination;
use crate::sound::Sounds;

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
}

impl Section {
    const ALL: [Self; 1] = [Self::Sound];

    fn title(self) -> &'static str {
        match self {
            Self::Sound => "Sound",
        }
    }

    fn show(self, ui: &mut Ui, sounds: &mut Sounds) {
        match self {
            Self::Sound => sound(ui, sounds),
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

pub fn show(ctx: &egui::Context, page: Page, sounds: &mut Sounds, actions: &mut Vec<Action>) {
    match page {
        Page::Main => main(ctx, actions),
        Page::Options(section) => options(ctx, section, sounds, actions),
    }
}

fn main(ctx: &egui::Context, actions: &mut Vec<Action>) {
    theme::sheet(ctx, "main menu", theme::SHADE, |ui, window| {
        // As high as it gets with the title, to be in the middle.
        let height = (POINT.y + 7.0) * POINTS.len() as f32 + 70.0;
        let place = Rect::from_center_size(window.center(), vec2(POINT.x + 60.0, height));
        ui.scope_builder(UiBuilder::new().max_rect(place), |ui| {
            theme::panel()
                .inner_margin(egui::Margin::same(18))
                .show(ui, |ui| {
                    ui.vertical_centered(|ui| {
                        ui.heading(RichText::new("Menu").color(theme::GOLD));
                        for (name, action) in POINTS {
                            if ui.add_sized(POINT, Button::new(name)).clicked() {
                                actions.push(action);
                            }
                        }
                    });
                });
        });
    });
}

fn options(ctx: &egui::Context, open: Section, sounds: &mut Sounds, actions: &mut Vec<Action>) {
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
                    open.show(ui, sounds);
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
