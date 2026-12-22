//! The key bindings and what there is to do.

use engine::egui::{self, RichText};

use super::{theme, Action, Dock};

const KEYS: [(&str, &str); 15] = [
    ("W A S D", "Move"),
    ("Right mouse drag", "Turn the camera"),
    ("Mouse wheel", "Zoom"),
    ("Left click", "Select, talk, pick up"),
    ("Tab", "Select the next monster"),
    ("F", "Attack on / off"),
    ("1 2 3 4", "Skills (they cost mana)"),
    ("5 6", "Drink a potion"),
    ("E", "Pick up loot, open the shop"),
    ("I", "Inventory"),
    ("O", "Friends, party, guild"),
    ("Enter", "Chat"),
    ("M", "Sound on / off"),
    ("F3", "Performance numbers"),
    ("Esc", "Close, deselect, menu"),
];

const TIPS: [&str; 3] = [
    "Walk into a blue portal to reach the next place. Monsters live outside the town.",
    "Sell what they drop to the merchant in town and buy potions there.",
    "Click another player to trade, to form a party or to whisper.",
];

/// `logout`: seconds that leaving takes.
pub fn show(ctx: &egui::Context, logout: u8, actions: &mut Vec<Action>) {
    theme::dock(ctx, "help", |ui| {
        theme::dock_title(ui, "How to play", "Close (H)", Dock::Help, actions);
        egui::Grid::new("keys")
            .num_columns(2)
            .spacing([12.0, 3.0])
            .show(ui, |ui| {
                for (key, meaning) in KEYS {
                    ui.label(RichText::new(key).color(theme::GOLD).size(13.0));
                    ui.label(RichText::new(meaning).size(13.0));
                    ui.end_row();
                }
            });
        ui.separator();
        let leaving = format!(
            "The menu has the options and the ways out. Leaving takes {logout} seconds; until \
             then you can only cancel it."
        );
        let closing = format!(
            "Close the game at once, and your character stays in the world for {logout} seconds \
             and can be attacked."
        );
        for tip in TIPS.into_iter().chain([leaving.as_str(), &closing]) {
            ui.label(RichText::new(tip).size(13.0).color(theme::MUTED));
        }
    });
}
