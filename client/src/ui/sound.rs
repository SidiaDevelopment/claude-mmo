//! Volumes and mute.

use engine::egui::{self, RichText, Slider, Ui};

use super::{theme, Action, Dock};
use crate::sound::Sounds;

pub fn show(ctx: &egui::Context, sounds: &mut Sounds, actions: &mut Vec<Action>) {
    theme::dock(ctx, "sound", |ui| {
        theme::dock_title(ui, "Sound", "Close", Dock::Sound, actions);
        ui.checkbox(&mut sounds.muted, "Mute all sounds (M)");
        ui.add_enabled_ui(!sounds.muted, |ui| {
            ui.spacing_mut().slider_width = 200.0;
            slider(ui, "Music", &mut sounds.music);
            slider(ui, "Sound effects", &mut sounds.effects);
        });
    });
}

fn slider(ui: &mut Ui, name: &str, volume: &mut f32) {
    ui.label(RichText::new(name).color(theme::MUTED));
    let mut percent = (*volume * 100.0).round();
    ui.add(
        Slider::new(&mut percent, 0.0..=100.0)
            .fixed_decimals(0)
            .suffix(" %"),
    );
    *volume = percent / 100.0;
}
