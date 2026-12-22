//! The main menu and its options page. The game goes on behind them: this is
//! an online game and cannot be paused.

use engine::egui::{self, vec2, Button, Color32, RichText, Slider, Ui, UiBuilder};
use engine::{AmbientOcclusion, DisplayInfo, Effects, GraphicsInterface, SurfaceDetail};

use super::{theme, Action};
use crate::fps::FrameLimit;
use crate::game::Destination;
use crate::sound::Sounds;
use crate::view::camera::CameraOptions;
use crate::view::grass::GrassLevel;
use crate::view::scene_options::SceneOptions;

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
/// to [`Section::ALL`] and to its two matches, and store its options in
/// `crate::preferences`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Section {
    Sound,
    Display,
    Graphics,
    Camera,
}

/// What the player can change here. `crate::preferences` saves it.
pub struct Settings<'a> {
    pub sounds: &'a mut Sounds,
    pub display: &'a mut Display,
    pub graphics: &'a mut Graphics,
    pub graphics_in_use: &'a GraphicsInUse,
    pub camera: &'a mut CameraOptions,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Display {
    pub show_fps: bool,
    pub performance: bool,
    pub vsync: bool,
    pub frame_limit: FrameLimit,
}

#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Graphics {
    pub effects: Effects,
    pub grass: GrassLevel,
    pub scene: SceneOptions,
    /// Used from the next start on.
    pub interface: GraphicsInterface,
}

/// How the graphics card is talked to since the client started. This cannot
/// change while it runs.
pub struct GraphicsInUse {
    /// What the player had chosen when the client started.
    chosen: GraphicsInterface,
    /// The engine's name for what it uses.
    backend: String,
    /// Set outside the game instead of the player's choice.
    overridden: Option<String>,
}

impl GraphicsInUse {
    pub fn new(chosen: GraphicsInterface, info: DisplayInfo) -> Self {
        Self {
            chosen,
            backend: info.backend,
            overridden: info.backend_override,
        }
    }

    fn notes(&self) -> Vec<String> {
        let name = match self.backend.as_str() {
            "Dx12" => interface_title(GraphicsInterface::Dx12),
            other => other,
        };
        let mut notes = vec![format!(
            "In use now: {name}. A change takes effect after restarting the game."
        )];
        let chosen = interface_title(self.chosen);
        if let Some(value) = &self.overridden {
            notes.push(format!(
                "The environment variable WGPU_BACKEND is set to \"{value}\" and is used \
                 instead of this choice."
            ));
        } else if self.chosen != GraphicsInterface::Automatic && chosen != name {
            notes.push(format!("{chosen} could not be used on this computer."));
        }
        notes
    }
}

fn interface_title(interface: GraphicsInterface) -> &'static str {
    match interface {
        GraphicsInterface::Automatic => "Automatic",
        GraphicsInterface::Vulkan => "Vulkan",
        GraphicsInterface::Dx12 => "DirectX 12",
    }
}

impl Default for Display {
    fn default() -> Self {
        Self {
            show_fps: true,
            performance: false,
            vsync: true,
            frame_limit: FrameLimit::default(),
        }
    }
}

impl Section {
    const ALL: [Self; 4] = [Self::Sound, Self::Display, Self::Graphics, Self::Camera];

    fn title(self) -> &'static str {
        match self {
            Self::Sound => "Sound",
            Self::Display => "Display",
            Self::Graphics => "Graphics",
            Self::Camera => "Camera",
        }
    }

    fn show(self, ui: &mut Ui, settings: &mut Settings) {
        match self {
            Self::Sound => sound(ui, settings.sounds),
            Self::Graphics => super::scene_options::scrolling(ui, |ui| {
                graphics(ui, settings.graphics, settings.graphics_in_use);
            }),
            Self::Camera => camera(ui, settings.camera),
            Self::Display => display(ui, settings.display),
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

fn display(ui: &mut Ui, options: &mut Display) {
    ui.checkbox(&mut options.show_fps, "Show the frame rate (fps)");
    ui.checkbox(&mut options.performance, "Performance window (F3)");
    ui.checkbox(&mut options.vsync, "Vertical sync");
    ui.label(RichText::new("Frame rate limit").color(theme::MUTED));
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().button_padding.x = 9.0;
        for limit in FrameLimit::ALL {
            let button = Button::new(limit.to_string()).selected(limit == options.frame_limit);
            if ui.add(button).clicked() {
                options.frame_limit = limit;
            }
        }
    });
    theme::note(
        ui,
        "With vertical sync the monitor limits the frame rate as well.",
    );
}

fn graphics(ui: &mut Ui, options: &mut Graphics, in_use: &GraphicsInUse) {
    super::scene_options::show(ui, &mut options.scene);
    ui.label(RichText::new("Grass").color(theme::MUTED));
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().button_padding.x = 9.0;
        for (name, level) in [
            ("Off", GrassLevel::Off),
            ("Low", GrassLevel::Low),
            ("Medium", GrassLevel::Medium),
            ("High", GrassLevel::High),
        ] {
            let button = Button::new(name).selected(level == options.grass);
            if ui.add(button).clicked() {
                options.grass = level;
            }
        }
    });
    theme::note(
        ui,
        "Blades that move in the wind: how many, and how far away they are still drawn.",
    );
    let effects = &mut options.effects;
    ui.label(RichText::new("Ambient occlusion").color(theme::MUTED));
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().button_padding.x = 9.0;
        for (name, quality) in [
            ("Off", AmbientOcclusion::Off),
            ("Low", AmbientOcclusion::Low),
            ("High", AmbientOcclusion::High),
        ] {
            let button = Button::new(name).selected(quality == effects.ambient_occlusion);
            if ui.add(button).clicked() {
                effects.ambient_occlusion = quality;
            }
        }
    });
    theme::note(
        ui,
        "Soft shadows in corners and under objects. The costliest of these effects.",
    );
    ui.label(RichText::new("Surface detail").color(theme::MUTED));
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().button_padding.x = 9.0;
        for (name, detail) in [
            ("Off", SurfaceDetail::Off),
            ("Normal maps", SurfaceDetail::NormalMaps),
            ("Normal maps + displacement", SurfaceDetail::Displacement),
        ] {
            let button = Button::new(name).selected(detail == effects.surface_detail);
            if ui.add(button).clicked() {
                effects.surface_detail = detail;
            }
        }
    });
    theme::note(
        ui,
        "Bumps and shine that react to the light; with displacement, stones near \
         the camera also stand out.",
    );
    for (on, name, note) in [
        (
            &mut effects.sky_light,
            "Sky light",
            "Blue light from above, and light from the ground below.",
        ),
        (
            &mut effects.tone_mapping,
            "Tone mapping",
            "Bright places keep their colour and detail.",
        ),
        (
            &mut effects.baked_light,
            "Baked light",
            "Soft indirect light computed in advance. No effect on maps without it.",
        ),
        (&mut effects.fog, "Fog", "The distance fades into the sky."),
    ] {
        ui.checkbox(on, name);
        theme::note(ui, note);
    }
    ui.label(RichText::new("Graphics interface").color(theme::MUTED));
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().button_padding.x = 9.0;
        for interface in GraphicsInterface::OFFERED {
            let button = Button::new(interface_title(*interface));
            let button = button.selected(*interface == options.interface);
            if ui.add(button).clicked() {
                options.interface = *interface;
            }
        }
    });
    for note in in_use.notes() {
        theme::note(ui, &note);
    }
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_says_which_interface_is_in_use_and_why() {
        let notes = |chosen, backend: &str, overridden: Option<&str>| {
            GraphicsInUse {
                chosen,
                backend: backend.into(),
                overridden: overridden.map(Into::into),
            }
            .notes()
        };
        use GraphicsInterface::{Automatic, Dx12, Vulkan};
        let fine = notes(Dx12, "Dx12", None);
        assert!(
            fine.len() == 1 && fine[0].contains("now: DirectX 12."),
            "{fine:?}"
        );
        assert_eq!(notes(Automatic, "Vulkan", None).len(), 1);
        let failed = notes(Dx12, "Vulkan", None);
        assert!(failed[1].starts_with("DirectX 12 could not"), "{failed:?}");
        let overridden = notes(Vulkan, "Dx12", Some("dx12"));
        assert!(overridden[1].contains("WGPU_BACKEND") && overridden.len() == 2);
    }
}
