//! Volume and mute.

use engine::egui::{self, RichText, Slider};

use super::{theme, Action, Dock};
use crate::sound::Sounds;

pub fn show(ctx: &egui::Context, sounds: &mut Sounds, actions: &mut Vec<Action>) {
    theme::dock(ctx, "sound", |ui| {
        theme::dock_title(ui, "Sound", "Close", Dock::Sound, actions);
        ui.checkbox(&mut sounds.muted, "Mute all sounds (M)");
        ui.add_enabled_ui(!sounds.muted, |ui| {
            ui.label(RichText::new("Volume").color(theme::MUTED));
            let mut percent = (sounds.volume * 100.0).round();
            ui.spacing_mut().slider_width = 200.0;
            ui.add(Slider::new(&mut percent, 0.0..=100.0).suffix(" %"));
            sounds.volume = percent / 100.0;
        });
    });
}
