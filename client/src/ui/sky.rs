//! The sky window (F4): sliders to try out how the sky looks, over the running
//! game. What is set here is not saved.

use engine::egui::{self, Align2, Button, Slider};

use super::theme;
use crate::view::atmosphere::SkyTuning;

/// `own`: how much of the sky the clouds of the map cover by themselves, from 0
/// to 1. `weather`: whether the weather window is open.
pub fn show(
    ctx: &egui::Context,
    open: &mut bool,
    tuning: &mut SkyTuning,
    own: f32,
    weather: &mut bool,
) {
    egui::Window::new("Sky")
        .open(open)
        .resizable(false)
        .collapsible(false)
        .anchor(Align2::LEFT_TOP, [24.0, 220.0])
        .show(ctx, |ui| {
            ui.spacing_mut().slider_width = 440.0;
            theme::caption(ui, "Cloud amount");
            let before = (tuning.clouds.unwrap_or(own) * 100.0).round();
            let mut percent = before;
            ui.add(
                Slider::new(&mut percent, 0.0..=100.0)
                    .fixed_decimals(0)
                    .suffix(" %"),
            );
            // Until it is moved, the map decides.
            if percent != before {
                tuning.clouds = Some(percent / 100.0);
            }
            theme::note(
                ui,
                &format!(
                    "From a clear sky to a closed one. This map has {:.0} % by itself. Needs Sky.",
                    own * 100.0
                ),
            );
            ui.add_space(6.0);
            if ui.button("Reset to defaults").clicked() {
                *tuning = SkyTuning::default();
            }
            ui.add_space(6.0);
            let button = Button::new("Weather window").selected(*weather);
            if ui.add(button).clicked() {
                *weather = !*weather;
            }
            theme::note(ui, "Watch the weather, choose it, let lightning strike.");
        });
}
