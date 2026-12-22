//! The key bindings and what there is to do.

use engine::egui::{self, RichText};

use super::{theme, Action, Dock};

const KEYS: [(&str, &str); 14] = [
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
    ("Esc", "Stop leaving, close, deselect"),
];

const TIPS: [&str; 5] = [
    "Walk into a blue portal to reach the next place. Monsters live outside the town.",
    "Sell what they drop to the merchant in town and buy potions there.",
    "Click another player to trade, to form a party or to whisper.",
    "Leave world takes 10 seconds. Until then you can only cancel it.",
    "Close the game, and your character stays in the world for 10 seconds and can be attacked.",
];

pub fn show(ctx: &egui::Context, actions: &mut Vec<Action>) {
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
        for tip in TIPS {
            ui.label(RichText::new(tip).size(13.0).color(theme::MUTED));
        }
    });
}
