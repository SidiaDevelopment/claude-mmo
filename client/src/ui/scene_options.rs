//! The part of the graphics options about the sky, shadows, glow and particles.

use engine::egui::scroll_area::ScrollBarVisibility;
use engine::egui::style::ScrollStyle;
use engine::egui::{Button, ScrollArea, Slider, Ui};
use engine::{CloudQuality, Lighting, WaterQuality};
use scenery::clock::TimeOfDay;
use scenery::scene_options::{SceneOptions, ShadowLevel, TextureLevel, ViewDistance};

use super::{theme, weather};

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
    theme::caption(ui, "Resolution of the scene");
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().button_padding.x = 13.0;
        // Buttons: each size needs other pictures, which a slider would make all the time.
        for percent in SceneOptions::RENDER_SCALE.step_by(10) {
            let button = Button::new(format!("{percent} %"));
            let button = button.selected(percent == options.render_scale);
            if ui.add(button).clicked() {
                options.render_scale = percent;
            }
        }
    });
    theme::note(
        ui,
        "Of the width and height of the window. Less is faster and softer; texts and windows stay sharp.",
    );
    theme::caption(ui, "Smooth edges");
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().button_padding.x = 13.0;
        for samples in SceneOptions::SAMPLES {
            let name = if samples == 1 {
                "Off".into()
            } else {
                format!("{samples}x")
            };
            let button = Button::new(name).selected(samples == options.samples);
            if ui.add(button).clicked() {
                options.samples = samples;
            }
        }
    });
    theme::note(
        ui,
        "Off is fastest, but edges have steps. A graphics card that cannot do 2x uses 4x. A change takes a moment.",
    );
    theme::caption(ui, "View distance");
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().button_padding.x = 13.0;
        for (name, view) in [
            ("Near", ViewDistance::Near),
            ("Normal", ViewDistance::Normal),
            ("Far", ViewDistance::Far),
        ] {
            let button = Button::new(name).selected(view == options.view);
            if ui.add(button).clicked() {
                options.view = view;
            }
        }
    });
    theme::note(ui, "How far fog, shadows, grass and names reach.");
    time(ui, options);
    theme::caption(ui, "Lighting");
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().button_padding.x = 13.0;
        for (name, lighting) in [
            ("Low", Lighting::Low),
            ("Medium", Lighting::Medium),
            ("High", Lighting::High),
        ] {
            let button = Button::new(name).selected(lighting == options.lighting);
            if ui.add(button).clicked() {
                options.lighting = lighting;
            }
        }
    });
    theme::note(
        ui,
        "Less light where the sky is hidden. From Medium on, sunlit ground and walls also light what is near them. Also sets how many lanterns throw shadows (Light shadows, below).",
    );
    weather::options(ui, options);
    theme::caption(ui, "Clouds");
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().button_padding.x = 13.0;
        for (name, quality) in [
            ("Off", CloudQuality::Off),
            ("Low", CloudQuality::Low),
            ("Medium", CloudQuality::Medium),
            ("High", CloudQuality::High),
        ] {
            let button = Button::new(name).selected(quality == options.clouds);
            if ui.add(button).clicked() {
                options.clouds = quality;
            }
        }
    });
    theme::note(
        ui,
        "Clouds with a thickness, which throw shadows on the ground. Off: a flat layer. Needs Sky.",
    );
    theme::caption(ui, "Water");
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().button_padding.x = 13.0;
        for (name, quality) in [
            ("Off", WaterQuality::Off),
            ("Low", WaterQuality::Low),
            ("Medium", WaterQuality::Medium),
            ("High", WaterQuality::High),
        ] {
            let button = Button::new(name).selected(quality == options.water);
            if ui.add(button).clicked() {
                options.water = quality;
            }
        }
    });
    theme::note(
        ui,
        "Waves, and from Medium on reflections of what is around. Off: a still, plain surface.",
    );
    theme::caption(ui, "Shadows");
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().button_padding.x = 13.0;
        for (name, level) in [
            ("Baked", ShadowLevel::Baked),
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
        "How sharp they are and how far they reach. Old: only around your character. Baked, a trial for slow graphics cards: worked out once for everything that stands still, with softer lantern light.",
    );
    theme::caption(ui, "Light shadows");
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().button_padding.x = 13.0;
        let baked = options.has_baked_lanterns();
        if ui.add(Button::new("Baked").selected(baked)).clicked() {
            options.baked_lanterns = true;
        }
        for count in SceneOptions::LIGHT_SHADOWS {
            let name = if count == 0 {
                "Off".into()
            } else {
                count.to_string()
            };
            let button = Button::new(name).selected(!baked && count == options.light_shadows);
            if ui.add(button).clicked() {
                options.light_shadows = count;
                options.baked_lanterns = false;
            }
        }
    });
    theme::note(
        ui,
        "How many of the nearest lanterns throw shadows at night. The light of the others passes through walls. Baked is much faster: lantern light is worked out once for a map, so it does not flicker, nothing shines in it and people throw no shadow in it. Shadows on Baked always do that.",
    );
    theme::caption(ui, "Textures");
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().button_padding.x = 13.0;
        for (name, level) in [
            ("Full", TextureLevel::Full),
            ("Half", TextureLevel::Half),
            ("Quarter", TextureLevel::Quarter),
        ] {
            let button = Button::new(name).selected(level == options.textures);
            if ui.add(button).clicked() {
                options.textures = level;
            }
        }
    });
    theme::note(
        ui,
        "How sharp surfaces are up close. Less saves video memory. Takes effect at the next start.",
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
        (
            &mut options.smoke_lights,
            "Lights in smoke",
            "Lanterns, fires and spells light the large clouds of smoke too. \
             Costs more while such a cloud is in view.",
        ),
    ] {
        ui.checkbox(on, name);
        theme::note(ui, note);
    }
}

pub fn time(ui: &mut Ui, options: &mut SceneOptions) {
    theme::caption(ui, "Time of day");
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().button_padding.x = 13.0;
        for (name, time) in [
            ("World", TimeOfDay::World),
            ("Noon", TimeOfDay::Noon),
            ("Dusk", TimeOfDay::Dusk),
            ("Night", TimeOfDay::Night),
            ("Midnight", TimeOfDay::Midnight),
            ("Day cycle", TimeOfDay::Cycle),
        ] {
            let button = Button::new(name).selected(time == options.time);
            if ui.add(button).clicked() {
                options.time = time;
            }
        }
    });
    if options.time == TimeOfDay::Cycle {
        ui.spacing_mut().slider_width = 440.0;
        let length = Slider::new(&mut options.day_minutes, SceneOptions::DAY);
        ui.add(length.suffix(" min for a day"));
    }
    theme::note(
        ui,
        "World is the time of the server, the same for everybody. The others are only on your screen. Needs Sky.",
    );
    theme::caption(ui, "Night brightness");
    ui.spacing_mut().slider_width = 440.0;
    let brightness = Slider::new(
        &mut options.night_brightness,
        SceneOptions::NIGHT_BRIGHTNESS,
    );
    ui.add(brightness.suffix(" %"));
    theme::note(
        ui,
        "Further left is darker. Lamps and spells stay as bright.",
    );
}
