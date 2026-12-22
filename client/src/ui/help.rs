//! The key bindings.

use engine::egui::{self, Align2, RichText};

use super::theme;

const KEYS: [(&str, &str); 11] = [
    ("W A S D", "Move"),
    ("Right mouse drag", "Turn the camera"),
    ("Mouse wheel", "Zoom"),
    ("Left click", "Select, or pick up loot"),
    ("Tab", "Select the next monster"),
    ("F", "Attack on / off"),
    ("1", "Use the skill"),
    ("E", "Pick up your loot"),
    ("I", "Inventory"),
    ("Esc", "Close panel, clear target"),
    ("H", "Show / hide this help"),
];

pub fn show(ctx: &egui::Context) {
    egui::Area::new(egui::Id::unique("help"))
        .anchor(Align2::LEFT_TOP, egui::vec2(12.0, 108.0))
        .interactable(false)
        .show(ctx, |ui| {
            theme::panel().show(ui, |ui| {
                egui::Grid::new("keys")
                    .num_columns(2)
                    .spacing([14.0, 3.0])
                    .show(ui, |ui| {
                        for (key, meaning) in KEYS {
                            ui.label(RichText::new(key).color(theme::GOLD).size(13.0));
                            ui.label(RichText::new(meaning).size(13.0));
                            ui.end_row();
                        }
                    });
            });
        });
}
