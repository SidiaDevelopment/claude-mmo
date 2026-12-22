//! The part of the graphics options about the sky, shadows, glow and particles.

use engine::egui::scroll_area::ScrollBarVisibility;
use engine::egui::style::ScrollStyle;
use engine::egui::{Button, RichText, ScrollArea, Ui};

use super::theme;
use crate::view::scene_options::{SceneOptions, ShadowLevel};

/// For a page that can be higher than the window.
pub fn scrolling(ui: &mut Ui, contents: impl FnOnce(&mut Ui)) {
    ui.spacing_mut().scroll = ScrollStyle::solid();
    // Always visible, or nobody would know that there is more.
    let area = ScrollArea::vertical().scroll_bar_visibility(ScrollBarVisibility::AlwaysVisible);
    area.show(ui, |ui| {
        // The bar must not lie on the texts.
        ui.set_width(ui.available_width() - 14.0);
        contents(ui);
    });
}

pub fn show(ui: &mut Ui, options: &mut SceneOptions) {
    ui.label(RichText::new("Shadows").color(theme::MUTED));
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().button_padding.x = 9.0;
        for (name, level) in [
            ("Old", ShadowLevel::Old),
            ("Low", ShadowLevel::Low),
            ("Medium", ShadowLevel::Medium),
            ("High", ShadowLevel::High),
        ] {
            let button = Button::new(name).selected(level == options.shadows);
            if ui.add(button).clicked() {
                options.shadows = level;
            }
        }
    });
    theme::note(
        ui,
        "How sharp they are and how far they reach. Old: only around your character.",
    );
    for (on, name, note) in [
        (
            &mut options.sky,
            "Sky",
            "Sun, clouds and the light that comes from them. Off: plain colours. \
             Needs tone mapping; without it the plain sky is shown.",
        ),
        (
            &mut options.glow,
            "Glow",
            "Lamps, portals and magic shine into their surroundings.",
        ),
        (
            &mut options.particles,
            "Particles",
            "Smoke, dust, sparks and the traces of magic.",
        ),
    ] {
        ui.checkbox(on, name);
        theme::note(ui, note);
    }
}
