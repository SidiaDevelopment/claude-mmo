//! The main menu and its options page. The game goes on behind them: this is
//! an online game and cannot be paused.

use engine::egui::{self, Button, Color32, Slider, Ui};
use engine::{AmbientOcclusion, DisplayInfo, Effects, GraphicsInterface, SurfaceDetail};
use interface::Values;
use scenery::grass::GrassLevel;
use scenery::scene_options::SceneOptions;

use super::{theme, window, Action};
use crate::fps::FrameLimit;
use crate::game::Destination;
use crate::sound::Sounds;
use character::camera::{CameraOptions, Stage};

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
    /// What the quests ask for now, at the right edge.
    pub quest_tracker: bool,
    pub performance: bool,
    /// Without a border over the whole monitor.
    pub fullscreen: bool,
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
            quest_tracker: true,
            performance: false,
            fullscreen: true,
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

    /// Its name in the panel.
    fn key(self) -> &'static str {
        match self {
            Self::Sound => "sound",
            Self::Display => "display",
            Self::Graphics => "graphics",
            Self::Camera => "camera",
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

pub fn show(ctx: &egui::Context, page: Page, settings: &mut Settings, actions: &mut Vec<Action>) {
    match page {
        Page::Main => main(ctx, actions),
        Page::Options(section) => options(ctx, section, settings, actions),
    }
}

/// The panel `menu`.
fn main(ctx: &egui::Context, actions: &mut Vec<Action>) {
    let sheet = window::sheet(ctx, "menu", theme::SHADE, &Values::new(), |_, _| {});
    let script: interface::script::Menu = window::script(ctx, "menu");
    let buttons = [
        (&script.resume, Action::Menu(None)),
        (
            &script.options,
            Action::Menu(Some(Page::Options(Section::Sound))),
        ),
        (&script.logout, Action::Leave(Destination::Login)),
        (&script.characters, Action::Leave(Destination::Characters)),
        (&script.quit, Action::Leave(Destination::Desktop)),
    ];
    for (button, action) in buttons {
        if button.clicked(&sheet.clicked) {
            actions.push(action);
        }
    }
}

/// The panel `options`.
fn options(ctx: &egui::Context, open: Section, settings: &mut Settings, actions: &mut Vec<Action>) {
    let mut values = Values::new().text("section.title", open.title());
    for section in Section::ALL {
        values = values.flag(&format!("section.{}", section.key()), section == open);
    }
    let sheet = window::sheet(ctx, "options", theme::PAGE, &values, |ui, part| {
        if part.part == "settings" {
            ui.visuals_mut().widgets.inactive.bg_fill = Color32::from_gray(110);
            open.show(ui, settings);
        }
    });
    let script: interface::script::Options = window::script(ctx, "options");
    if script.back.clicked(&sheet.clicked) {
        actions.push(Action::Menu(Some(Page::Main)));
    }
    let sections = [
        (&script.sound, Section::Sound),
        (&script.display, Section::Display),
        (&script.graphics, Section::Graphics),
        (&script.camera, Section::Camera),
    ];
    for (button, section) in sections {
        if button.clicked(&sheet.clicked) {
            actions.push(Action::Menu(Some(Page::Options(section))));
        }
    }
}

fn sound(ui: &mut Ui, sounds: &mut Sounds) {
    ui.checkbox(&mut sounds.muted, "Mute all sounds (M)");
    ui.add_enabled_ui(!sounds.muted, |ui| {
        ui.spacing_mut().slider_width = 440.0;
        volume(ui, "Music", &mut sounds.music);
        volume(ui, "Sound effects", &mut sounds.effects);
    });
}

fn display(ui: &mut Ui, options: &mut Display) {
    ui.checkbox(&mut options.show_fps, "Show the frame rate (fps)");
    ui.checkbox(&mut options.performance, "Performance window (F3)");
    ui.checkbox(
        &mut options.quest_tracker,
        "Show at the right what your quests ask for",
    );
    ui.checkbox(&mut options.fullscreen, "Borderless fullscreen");
    ui.checkbox(&mut options.vsync, "Vertical sync");
    theme::caption(ui, "Frame rate limit");
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().button_padding.x = 13.0;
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
    theme::caption(ui, "Grass");
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().button_padding.x = 13.0;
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
    theme::caption(ui, "Ambient occlusion");
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().button_padding.x = 13.0;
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
    theme::caption(ui, "Surface detail");
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().button_padding.x = 13.0;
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
        (&mut effects.fog, "Fog", "The distance fades into the sky."),
    ] {
        ui.checkbox(on, name);
        theme::note(ui, note);
    }
    theme::caption(ui, "Graphics interface");
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().button_padding.x = 13.0;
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
    ui.spacing_mut().slider_width = 440.0;
    theme::caption(ui, "Camera height (far)");
    ui.add(
        Slider::new(&mut options.height, CameraOptions::HEIGHT)
            .step_by(0.1)
            .fixed_decimals(1)
            .suffix(" m"),
    );
    theme::note(
        ui,
        "How high above your feet the camera looks, except in close-ups.",
    );
    theme::caption(ui, "Close-up zoom");
    ui.horizontal(|ui| {
        for (name, closest) in [
            ("Off", Stage::World),
            ("Upper body", Stage::Body),
            ("Upper body and face", Stage::Face),
        ] {
            let button = Button::new(name).selected(closest == options.close_up);
            if ui.add(button).clicked() {
                options.close_up = closest;
            }
        }
    });
    theme::note(
        ui,
        "Zoom in past the nearest distance and the camera moves to your upper body, then to your face.",
    );
    theme::caption(ui, "Field of view");
    ui.add(
        Slider::new(&mut options.fov, CameraOptions::FOV)
            .step_by(1.0)
            .fixed_decimals(0)
            .suffix("\u{b0}"),
    );
    ui.add_space(6.0);
    ui.checkbox(&mut options.shake, "Camera shake");
    theme::note(ui, "Explosions and heavy blows shake the view.");
    ui.add_space(6.0);
    if ui.button("Reset to defaults").clicked() {
        *options = CameraOptions::default();
    }
}

fn volume(ui: &mut Ui, name: &str, volume: &mut f32) {
    theme::caption(ui, name);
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
