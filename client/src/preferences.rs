//! What the player has chosen on the options page, kept in `settings.json`.
//!
//! The file has one object per section of the page. To store a new option, add
//! it to [`Preferences`], [`Preferences::read`] and [`Preferences::write`].
//! What this version does not know stays in the file.

use std::io::Write;
use std::ops::RangeInclusive;
use std::path::{Path, PathBuf};
use std::thread::JoinHandle;

use engine::{
    AmbientOcclusion, CloudQuality, Effects, GraphicsInterface, Lighting, RainQuality,
    SurfaceDetail, WaterQuality,
};
use scenery::clock::TimeOfDay;
use scenery::grass::GrassLevel;
use scenery::scene_options::{SceneOptions, ShadowLevel, TextureLevel, ViewDistance};
use scenery::weather::{Choice, Flashes, State, RAIN_DETAILS};
use serde_json::{Map, Value};

use crate::fps::FrameLimit;
use crate::ui::menu::{Display, Graphics};
use character::camera::{CameraOptions, Stage};

/// Saved this long after the last change, not in every frame of a drag.
const PAUSE: f64 = 0.5;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Preferences {
    pub muted: bool,
    /// Volumes, 0..=1.
    pub music: f32,
    pub effects: f32,
    pub display: Display,
    pub graphics: Graphics,
    pub camera: CameraOptions,
}

impl Default for Preferences {
    fn default() -> Self {
        Self {
            muted: false,
            music: 0.7,
            effects: 0.7,
            display: Display::default(),
            graphics: Graphics::default(),
            camera: CameraOptions::default(),
        }
    }
}

/// As a frame rate limit in the file, instead of a number.
const UNLIMITED: &str = "unlimited";
const FRAME_LIMIT: RangeInclusive<f32> = 30.0..=500.0;
const VOLUME: RangeInclusive<f32> = 0.0..=1.0;

/// In the file and in scripts.
const INTERFACES: [(&str, GraphicsInterface); 3] = [
    ("automatic", GraphicsInterface::Automatic),
    ("vulkan", GraphicsInterface::Vulkan),
    ("dx12", GraphicsInterface::Dx12),
];

/// In the file and in scripts.
const OCCLUSION: [(&str, AmbientOcclusion); 3] = [
    ("off", AmbientOcclusion::Off),
    ("low", AmbientOcclusion::Low),
    ("high", AmbientOcclusion::High),
];

pub fn occlusion_named(name: &str) -> Option<AmbientOcclusion> {
    let found = OCCLUSION.iter().find(|(key, _)| *key == name);
    found.map(|(_, quality)| *quality)
}

fn occlusion_key(quality: AmbientOcclusion) -> &'static str {
    let found = OCCLUSION.iter().find(|(_, q)| *q == quality);
    found.map_or("high", |(key, _)| key)
}

/// In the file and in scripts.
const DETAIL: [(&str, SurfaceDetail); 3] = [
    ("off", SurfaceDetail::Off),
    ("normal_maps", SurfaceDetail::NormalMaps),
    ("displacement", SurfaceDetail::Displacement),
];

pub fn detail_named(name: &str) -> Option<SurfaceDetail> {
    let found = DETAIL.iter().find(|(key, _)| *key == name);
    found.map(|(_, detail)| *detail)
}

fn detail_key(detail: SurfaceDetail) -> &'static str {
    let found = DETAIL.iter().find(|(_, d)| *d == detail);
    found.map_or("displacement", |(key, _)| key)
}

/// In the file and in scripts.
const GRASS: [(&str, GrassLevel); 4] = [
    ("off", GrassLevel::Off),
    ("low", GrassLevel::Low),
    ("medium", GrassLevel::Medium),
    ("high", GrassLevel::High),
];

pub fn grass_named(name: &str) -> Option<GrassLevel> {
    let found = GRASS.iter().find(|(key, _)| *key == name);
    found.map(|(_, level)| *level)
}

fn grass_key(level: GrassLevel) -> &'static str {
    let found = GRASS.iter().find(|(_, l)| *l == level);
    found.map_or("high", |(key, _)| key)
}

/// In the file and in scripts.
const VIEWS: [(&str, ViewDistance); 3] = [
    ("near", ViewDistance::Near),
    ("normal", ViewDistance::Normal),
    ("far", ViewDistance::Far),
];

pub fn view_named(name: &str) -> Option<ViewDistance> {
    let found = VIEWS.iter().find(|(key, _)| *key == name);
    found.map(|(_, view)| *view)
}

fn view_key(view: ViewDistance) -> &'static str {
    let found = VIEWS.iter().find(|(_, v)| *v == view);
    found.map_or("normal", |(key, _)| key)
}

const CLOSE_UPS: [(&str, Stage); 3] = [
    ("off", Stage::World),
    ("body", Stage::Body),
    ("face", Stage::Face),
];

fn close_up_key(closest: Stage) -> &'static str {
    let found = CLOSE_UPS.iter().find(|(_, s)| *s == closest);
    found.map_or("face", |(key, _)| key)
}

const WATERS: [(&str, WaterQuality); 4] = [
    ("off", WaterQuality::Off),
    ("low", WaterQuality::Low),
    ("medium", WaterQuality::Medium),
    ("high", WaterQuality::High),
];

pub fn water_named(name: &str) -> Option<WaterQuality> {
    let found = WATERS.iter().find(|(key, _)| *key == name);
    found.map(|(_, quality)| *quality)
}

fn water_key(quality: WaterQuality) -> &'static str {
    let found = WATERS.iter().find(|(_, q)| *q == quality);
    found.map_or("medium", |(key, _)| key)
}

const LIGHTINGS: [(&str, Lighting); 3] = [
    ("low", Lighting::Low),
    ("medium", Lighting::Medium),
    ("high", Lighting::High),
];

pub fn lighting_named(name: &str) -> Option<Lighting> {
    let found = LIGHTINGS.iter().find(|(key, _)| *key == name);
    found.map(|(_, lighting)| *lighting)
}

fn lighting_key(lighting: Lighting) -> &'static str {
    let found = LIGHTINGS.iter().find(|(_, l)| *l == lighting);
    found.map_or("medium", |(key, _)| key)
}

const CLOUDS: [(&str, CloudQuality); 4] = [
    ("off", CloudQuality::Off),
    ("low", CloudQuality::Low),
    ("medium", CloudQuality::Medium),
    ("high", CloudQuality::High),
];

pub fn clouds_named(name: &str) -> Option<CloudQuality> {
    let found = CLOUDS.iter().find(|(key, _)| *key == name);
    found.map(|(_, quality)| *quality)
}

fn clouds_key(quality: CloudQuality) -> &'static str {
    let found = CLOUDS.iter().find(|(_, q)| *q == quality);
    found.map_or("medium", |(key, _)| key)
}

const SHADOWS: [(&str, ShadowLevel); 5] = [
    ("baked", ShadowLevel::Baked),
    ("old", ShadowLevel::Old),
    ("low", ShadowLevel::Low),
    ("medium", ShadowLevel::Medium),
    ("high", ShadowLevel::High),
];

pub fn shadows_named(name: &str) -> Option<ShadowLevel> {
    let found = SHADOWS.iter().find(|(key, _)| *key == name);
    found.map(|(_, level)| *level)
}

fn shadows_key(level: ShadowLevel) -> &'static str {
    let found = SHADOWS.iter().find(|(_, l)| *l == level);
    found.map_or("medium", |(key, _)| key)
}

const TEXTURES: [(&str, TextureLevel); 3] = [
    ("full", TextureLevel::Full),
    ("half", TextureLevel::Half),
    ("quarter", TextureLevel::Quarter),
];

pub fn textures_named(name: &str) -> Option<TextureLevel> {
    let found = TEXTURES.iter().find(|(key, _)| *key == name);
    found.map(|(_, level)| *level)
}

fn textures_key(level: TextureLevel) -> &'static str {
    let found = TEXTURES.iter().find(|(_, l)| *l == level);
    found.map_or("full", |(key, _)| key)
}

/// In the file and in scripts.
const TIMES: [(&str, TimeOfDay); 6] = [
    ("world", TimeOfDay::World),
    ("noon", TimeOfDay::Noon),
    ("dusk", TimeOfDay::Dusk),
    ("night", TimeOfDay::Night),
    ("midnight", TimeOfDay::Midnight),
    ("cycle", TimeOfDay::Cycle),
];

pub fn time_named(name: &str) -> Option<TimeOfDay> {
    let found = TIMES.iter().find(|(key, _)| *key == name);
    found.map(|(_, time)| *time)
}

/// In the file: what wrote it knows the time of the world. In a file without it "noon"
/// only is what the default used to be.
const KNOWS_WORLD_TIME: &str = "knows_world_time";

/// In the file: what wrote it chooses the number of lanterns with shadows by the lighting.
/// In a file without it, one of the old defaults only is what nobody has changed.
const LAMPS_BY_LIGHTING: &str = "lamp_shadows_by_lighting";
const OLD_LIGHT_SHADOWS: [u32; 2] = [2, 8];

/// The hours of scripts are not options and become the default.
fn time_key(time: TimeOfDay) -> &'static str {
    let found = TIMES.iter().find(|(_, t)| *t == time);
    found.map_or("world", |(key, _)| key)
}

/// In the file and in scripts.
const WEATHERS: [(&str, Choice); 8] = [
    ("automatic", Choice::Automatic),
    ("clear", Choice::Always(State::Clear)),
    ("fair", Choice::Always(State::Fair)),
    ("overcast", Choice::Always(State::Overcast)),
    ("mist", Choice::Always(State::Mist)),
    ("rain", Choice::Always(State::Rain)),
    ("heavy_rain", Choice::Always(State::HeavyRain)),
    ("thunderstorm", Choice::Always(State::Thunderstorm)),
];

pub fn weather_named(name: &str) -> Option<Choice> {
    let found = WEATHERS.iter().find(|(key, _)| *key == name);
    found.map(|(_, weather)| *weather)
}

fn weather_key(weather: Choice) -> &'static str {
    let found = WEATHERS.iter().find(|(_, w)| *w == weather);
    found.map_or("automatic", |(key, _)| key)
}

/// In the file and in scripts.
const FLASHES: [(&str, Flashes); 3] = [
    ("full", Flashes::Full),
    ("soft", Flashes::Soft),
    ("off", Flashes::Off),
];

pub fn flashes_named(name: &str) -> Option<Flashes> {
    let found = FLASHES.iter().find(|(key, _)| *key == name);
    found.map(|(_, flashes)| *flashes)
}

fn flashes_key(flashes: Flashes) -> &'static str {
    let found = FLASHES.iter().find(|(_, f)| *f == flashes);
    found.map_or("full", |(key, _)| key)
}

pub fn rain_named(name: &str) -> Option<RainQuality> {
    let found = RAIN_DETAILS.iter().find(|(key, ..)| *key == name);
    found.map(|(.., quality)| *quality)
}

fn rain_key(quality: RainQuality) -> &'static str {
    let found = RAIN_DETAILS.iter().find(|(.., q)| *q == quality);
    found.map_or("medium", |(key, ..)| key)
}

/// `None` also for what does not exist on this system.
pub fn interface_named(name: &str) -> Option<GraphicsInterface> {
    let found = INTERFACES.iter().find(|(key, _)| *key == name);
    found
        .map(|(_, interface)| *interface)
        .filter(|interface| GraphicsInterface::OFFERED.contains(interface))
}

fn interface_key(interface: GraphicsInterface) -> &'static str {
    let found = INTERFACES.iter().find(|(_, i)| *i == interface);
    found.map_or("automatic", |(key, _)| key)
}

/// To the steps of the sliders. Otherwise merely opening the options page,
/// where the sliders round, would look like a change.
fn round(value: f32, steps: f32) -> f32 {
    (value * steps).round() / steps
}

impl Preferences {
    fn read(document: &Map<String, Value>, problems: &mut Vec<String>) -> Self {
        let default = Self::default();
        let mut reader = Reader { document, problems };
        let mut volume = |key, default| {
            let volume = reader.number("sound", key, VOLUME, default);
            round(volume, 100.0)
        };
        let (music, effects) = (
            volume("music", default.music),
            volume("effects", default.effects),
        );
        let camera = CameraOptions {
            height: round(
                reader.number(
                    "camera",
                    "look_at_height",
                    CameraOptions::HEIGHT,
                    default.camera.height,
                ),
                10.0,
            ),
            fov: round(
                reader.number(
                    "camera",
                    "field_of_view",
                    CameraOptions::FOV,
                    default.camera.fov,
                ),
                1.0,
            ),
            close_up: reader.close_up(default.camera.close_up),
            shake: reader.flag("camera", "shake", default.camera.shake),
        };
        let display = Display {
            show_fps: reader.flag("display", "show_fps", default.display.show_fps),
            quest_tracker: reader.flag("display", "quest_tracker", default.display.quest_tracker),
            performance: reader.flag("display", "performance_window", default.display.performance),
            fullscreen: reader.flag("display", "fullscreen", default.display.fullscreen),
            vsync: reader.flag("display", "vsync", default.display.vsync),
            frame_limit: reader.frame_limit(),
        };
        let on = default.graphics.effects;
        let scene = default.graphics.scene;
        let lighting = reader.lighting(scene.lighting);
        let graphics = Graphics {
            effects: Effects {
                sky_light: reader.flag("graphics", "sky_light", on.sky_light),
                ambient_occlusion: reader.occlusion(on.ambient_occlusion),
                tone_mapping: reader.flag("graphics", "tone_mapping", on.tone_mapping),
                fog: reader.flag("graphics", "fog", on.fog),
                surface_detail: reader.detail(on.surface_detail),
            },
            grass: reader.grass(default.graphics.grass),
            scene: SceneOptions {
                sky: reader.flag("graphics", "sky", scene.sky),
                shadows: reader.shadows(scene.shadows),
                textures: reader.named(
                    "textures",
                    textures_named,
                    scene.textures,
                    "full, half or quarter",
                ),
                glow: reader.flag("graphics", "glow", scene.glow),
                particles: reader.flag("graphics", "particles", scene.particles),
                smoke_lights: reader.flag("graphics", "smoke_lights", scene.smoke_lights),
                view: reader.view(scene.view),
                lighting,
                water: reader.water(scene.water),
                clouds: reader.clouds(scene.clouds),
                time: reader.time(scene.time),
                day_minutes: reader.day_minutes(scene.day_minutes),
                night_brightness: reader.night_brightness(scene.night_brightness),
                light_shadows: reader.light_shadows(SceneOptions::lamp_shadows(lighting)),
                baked_lanterns: reader.flag("graphics", "baked_lanterns", false),
                samples: reader.samples(scene.samples),
                render_scale: reader.whole(
                    "render_scale",
                    SceneOptions::RENDER_SCALE,
                    scene.render_scale,
                ),
                weather: reader.named(
                    "weather",
                    weather_named,
                    scene.weather,
                    "automatic or the name of a weather",
                ),
                lightning: reader.named(
                    "lightning_flashes",
                    flashes_named,
                    scene.lightning,
                    "full, soft or off",
                ),
                rain: reader.named(
                    "rain_detail",
                    rain_named,
                    scene.rain,
                    "off, low, medium or high",
                ),
            },
            interface: reader.interface(),
        };
        Self {
            muted: reader.flag("sound", "muted", default.muted),
            music,
            effects,
            display,
            graphics,
            camera,
        }
    }

    fn write(&self, document: &mut Map<String, Value>) {
        // Without the digits that only exist in the wider type.
        let number = |value: f32| Value::from((f64::from(value) * 100.0).round() / 100.0);
        let lighting = self.graphics.effects;
        let scene = self.graphics.scene;
        for (section, key, value) in [
            ("sound", "muted", self.muted.into()),
            ("sound", "music", number(self.music)),
            ("sound", "effects", number(self.effects)),
            ("display", "show_fps", self.display.show_fps.into()),
            (
                "display",
                "quest_tracker",
                self.display.quest_tracker.into(),
            ),
            (
                "display",
                "performance_window",
                self.display.performance.into(),
            ),
            ("display", "fullscreen", self.display.fullscreen.into()),
            ("display", "vsync", self.display.vsync.into()),
            (
                "display",
                "frame_limit",
                match self.display.frame_limit {
                    FrameLimit::Fps(fps) => fps.into(),
                    FrameLimit::Unlimited => UNLIMITED.into(),
                },
            ),
            ("graphics", "sky_light", lighting.sky_light.into()),
            (
                "graphics",
                "ambient_occlusion",
                occlusion_key(lighting.ambient_occlusion).into(),
            ),
            (
                "graphics",
                "surface_detail",
                detail_key(lighting.surface_detail).into(),
            ),
            ("graphics", "grass", grass_key(self.graphics.grass).into()),
            ("graphics", "sky", scene.sky.into()),
            ("graphics", "view_distance", view_key(scene.view).into()),
            ("graphics", "lighting", lighting_key(scene.lighting).into()),
            ("graphics", "water", water_key(scene.water).into()),
            ("graphics", "clouds", clouds_key(scene.clouds).into()),
            ("graphics", "shadows", shadows_key(scene.shadows).into()),
            ("graphics", "textures", textures_key(scene.textures).into()),
            ("graphics", "glow", scene.glow.into()),
            ("graphics", "particles", scene.particles.into()),
            ("graphics", "smoke_lights", scene.smoke_lights.into()),
            ("graphics", "time_of_day", time_key(scene.time).into()),
            ("graphics", KNOWS_WORLD_TIME, true.into()),
            ("graphics", "day_minutes", scene.day_minutes.into()),
            (
                "graphics",
                "night_brightness",
                scene.night_brightness.into(),
            ),
            ("graphics", "light_shadows", scene.light_shadows.into()),
            ("graphics", "baked_lanterns", scene.baked_lanterns.into()),
            ("graphics", "samples", scene.samples.into()),
            ("graphics", "render_scale", scene.render_scale.into()),
            ("graphics", LAMPS_BY_LIGHTING, true.into()),
            ("graphics", "weather", weather_key(scene.weather).into()),
            (
                "graphics",
                "lightning_flashes",
                flashes_key(scene.lightning).into(),
            ),
            ("graphics", "rain_detail", rain_key(scene.rain).into()),
            ("graphics", "tone_mapping", lighting.tone_mapping.into()),
            ("graphics", "fog", lighting.fog.into()),
            // Older than the section it is shown in.
            (
                "display",
                "graphics_interface",
                interface_key(self.graphics.interface).into(),
            ),
            ("camera", "look_at_height", number(self.camera.height)),
            ("camera", "field_of_view", number(self.camera.fov)),
            (
                "camera",
                "close_up",
                close_up_key(self.camera.close_up).into(),
            ),
            ("camera", "shake", self.camera.shake.into()),
        ] {
            let section = document.entry(section).or_insert(Value::Null);
            if !section.is_object() {
                *section = Value::Object(Map::new());
            }
            if let Value::Object(section) = section {
                section.insert(key.into(), value);
            }
        }
    }
}

/// Finds values; what cannot be used becomes the default and a problem.
struct Reader<'a> {
    document: &'a Map<String, Value>,
    problems: &'a mut Vec<String>,
}

impl Reader<'_> {
    fn find(&mut self, section: &str, key: &str) -> Option<&Value> {
        match self.document.get(section)? {
            Value::Object(section) => section.get(key),
            _ => {
                let problem = format!("\"{section}\" is not an object");
                if !self.problems.contains(&problem) {
                    self.problems.push(problem);
                }
                None
            }
        }
    }

    fn flag(&mut self, section: &str, key: &str, default: bool) -> bool {
        let Some(value) = self.find(section, key) else {
            return default;
        };
        if let Some(flag) = value.as_bool() {
            return flag;
        }
        self.problems
            .push(format!("{section}.{key} is not true or false"));
        default
    }

    fn occlusion(&mut self, default: AmbientOcclusion) -> AmbientOcclusion {
        let (section, key) = ("graphics", "ambient_occlusion");
        let Some(value) = self.find(section, key) else {
            return default;
        };
        if let Some(quality) = value.as_str().and_then(occlusion_named) {
            return quality;
        }
        self.problems
            .push(format!("{section}.{key} is not off, low or high"));
        default
    }

    fn detail(&mut self, default: SurfaceDetail) -> SurfaceDetail {
        let (section, key) = ("graphics", "surface_detail");
        let Some(value) = self.find(section, key) else {
            return default;
        };
        if let Some(detail) = value.as_str().and_then(detail_named) {
            return detail;
        }
        self.problems.push(format!(
            "{section}.{key} is not off, normal_maps or displacement"
        ));
        default
    }

    fn grass(&mut self, default: GrassLevel) -> GrassLevel {
        let (section, key) = ("graphics", "grass");
        let Some(value) = self.find(section, key) else {
            return default;
        };
        if let Some(level) = value.as_str().and_then(grass_named) {
            return level;
        }
        self.problems
            .push(format!("{section}.{key} is not off, low, medium or high"));
        default
    }

    fn view(&mut self, default: ViewDistance) -> ViewDistance {
        let (section, key) = ("graphics", "view_distance");
        let Some(value) = self.find(section, key) else {
            return default;
        };
        if let Some(view) = value.as_str().and_then(view_named) {
            return view;
        }
        self.problems
            .push(format!("{section}.{key} is not near, normal or far"));
        default
    }

    fn close_up(&mut self, default: Stage) -> Stage {
        let Some(value) = self.find("camera", "close_up") else {
            return default;
        };
        let found = CLOSE_UPS.iter().find(|(key, _)| value == key);
        if let Some((_, closest)) = found {
            return *closest;
        }
        self.problems
            .push("camera.close_up is not off, body or face".into());
        default
    }

    fn water(&mut self, default: WaterQuality) -> WaterQuality {
        let (section, key) = ("graphics", "water");
        let Some(value) = self.find(section, key) else {
            return default;
        };
        if let Some(quality) = value.as_str().and_then(water_named) {
            return quality;
        }
        self.problems
            .push(format!("{section}.{key} is not off, low, medium or high"));
        default
    }

    fn lighting(&mut self, default: Lighting) -> Lighting {
        let (section, key) = ("graphics", "lighting");
        let Some(value) = self.find(section, key) else {
            return default;
        };
        if let Some(lighting) = value.as_str().and_then(lighting_named) {
            return lighting;
        }
        self.problems
            .push(format!("{section}.{key} is not low, medium or high"));
        default
    }

    fn clouds(&mut self, default: CloudQuality) -> CloudQuality {
        let (section, key) = ("graphics", "clouds");
        let Some(value) = self.find(section, key) else {
            return default;
        };
        if let Some(quality) = value.as_str().and_then(clouds_named) {
            return quality;
        }
        self.problems
            .push(format!("{section}.{key} is not off, low, medium or high"));
        default
    }

    fn shadows(&mut self, default: ShadowLevel) -> ShadowLevel {
        let (section, key) = ("graphics", "shadows");
        let Some(value) = self.find(section, key) else {
            return default;
        };
        if let Some(level) = value.as_str().and_then(shadows_named) {
            return level;
        }
        self.problems.push(format!(
            "{section}.{key} is not baked, old, low, medium or high"
        ));
        default
    }

    fn time(&mut self, default: TimeOfDay) -> TimeOfDay {
        let (section, key) = ("graphics", "time_of_day");
        let Some(value) = self.find(section, key) else {
            return default;
        };
        if let Some(time) = value.as_str().and_then(time_named) {
            let old = !self.flag(section, KNOWS_WORLD_TIME, false);
            return if old && time == TimeOfDay::Noon {
                default
            } else {
                time
            };
        }
        self.problems.push(format!(
            "{section}.{key} is not world, noon, dusk, night, midnight or cycle"
        ));
        default
    }

    /// One of several names. `expected`: them, in words.
    fn named<T>(
        &mut self,
        key: &str,
        known: impl Fn(&str) -> Option<T>,
        default: T,
        expected: &str,
    ) -> T {
        let Some(value) = self.find("graphics", key) else {
            return default;
        };
        if let Some(found) = value.as_str().and_then(known) {
            return found;
        }
        self.problems
            .push(format!("graphics.{key} is not {expected}"));
        default
    }

    fn day_minutes(&mut self, default: u32) -> u32 {
        self.whole("day_minutes", SceneOptions::DAY, default)
    }

    fn night_brightness(&mut self, default: u32) -> u32 {
        self.whole("night_brightness", SceneOptions::NIGHT_BRIGHTNESS, default)
    }

    fn whole(&mut self, key: &str, range: RangeInclusive<u32>, default: u32) -> u32 {
        let range = *range.start() as f32..=*range.end() as f32;
        self.number("graphics", key, range, default as f32).round() as u32
    }

    /// The largest number on offer that is not larger.
    fn samples(&mut self, default: u32) -> u32 {
        let number = self.whole("samples", 1..=4, default);
        let fitting = SceneOptions::SAMPLES.into_iter().filter(|n| *n <= number);
        fitting.max().unwrap_or(default)
    }

    /// The largest number on offer that is not larger.
    fn light_shadows(&mut self, default: u32) -> u32 {
        let offered = SceneOptions::LIGHT_SHADOWS;
        let most = offered.iter().copied().max().unwrap_or(0) as f32;
        let number = self.number("graphics", "light_shadows", 0.0..=most, default as f32);
        let fitting = offered.into_iter().filter(|n| *n as f32 <= number);
        let stored = fitting.max().unwrap_or(default);
        if OLD_LIGHT_SHADOWS.contains(&stored) && !self.flag("graphics", LAMPS_BY_LIGHTING, false) {
            return default;
        }
        stored
    }

    fn interface(&mut self) -> GraphicsInterface {
        let (section, key) = ("display", "graphics_interface");
        let Some(value) = self.find(section, key) else {
            return GraphicsInterface::Automatic;
        };
        if let Some(interface) = value.as_str().and_then(interface_named) {
            return interface;
        }
        self.problems
            .push(format!("{section}.{key} is not available here"));
        GraphicsInterface::Automatic
    }

    fn frame_limit(&mut self) -> FrameLimit {
        let (section, key) = ("display", "frame_limit");
        let unlimited = Value::from(UNLIMITED);
        if self.find(section, key).is_some_and(|v| *v == unlimited) {
            return FrameLimit::Unlimited;
        }
        FrameLimit::nearest(self.number(section, key, FRAME_LIMIT, 500.0))
    }

    fn number(
        &mut self,
        section: &str,
        key: &str,
        range: RangeInclusive<f32>,
        default: f32,
    ) -> f32 {
        let Some(value) = self.find(section, key) else {
            return default;
        };
        let Some(number) = value.as_f64() else {
            self.problems.push(format!("{section}.{key} is no number"));
            return default;
        };
        let number = number as f32;
        if !range.contains(&number) {
            let (low, high) = (range.start(), range.end());
            self.problems
                .push(format!("{section}.{key} is not between {low} and {high}"));
        }
        number.clamp(*range.start(), *range.end())
    }
}

/// Where the preferences are kept, and whether they have to be saved.
pub struct PreferencesFile {
    /// `None`: nothing is read or written.
    path: Option<PathBuf>,
    /// The whole file, with what this version does not know.
    document: Map<String, Value>,
    /// As they were in the last frame.
    current: Preferences,
    changed_at: Option<f64>,
    /// The thread that writes the file: that waits for the disk.
    writing: Option<JoinHandle<()>>,
}

impl PreferencesFile {
    /// Never fails: what cannot be read gets its default, with one warning.
    /// The file stays as it is until the player changes something.
    pub fn open(path: Option<PathBuf>) -> Self {
        let mut problems = Vec::new();
        let document = path.as_deref().map(|path| {
            read_document(path).unwrap_or_else(|problem| {
                problems.push(problem);
                Map::new()
            })
        });
        let document = document.unwrap_or_default();
        let current = Preferences::read(&document, &mut problems);
        if let (Some(path), false) = (&path, problems.is_empty()) {
            let problems = problems.join("; ");
            tracing::warn!("settings in {}: {problems}", path.display());
        }
        Self {
            path,
            document,
            current,
            changed_at: None,
            writing: None,
        }
    }

    pub fn preferences(&self) -> Preferences {
        self.current
    }

    /// Call every frame with what is chosen now.
    pub fn update(&mut self, chosen: Preferences, now: f64) {
        if chosen != self.current {
            self.current = chosen;
            self.changed_at = Some(now);
        } else if self.changed_at.is_some_and(|at| now - at >= PAUSE) {
            // One after the other. Asked again in the next frame.
            if self.writing.as_ref().is_none_or(JoinHandle::is_finished) {
                self.write();
            }
        }
    }

    /// Saves a change that is still waiting. Call before the program ends.
    pub fn save(&mut self) {
        self.wait();
        self.write();
        self.wait();
    }

    fn wait(&mut self) {
        if let Some(thread) = self.writing.take() {
            let _ = thread.join();
        }
    }

    fn write(&mut self) {
        // Also after a failure: the next change tries again, not every frame.
        if self.changed_at.take().is_none() {
            return;
        }
        let Some(path) = self.path.clone() else {
            return;
        };
        self.current.write(&mut self.document);
        let document = self.document.clone();
        self.writing = Some(std::thread::spawn(move || {
            if let Err(error) = write_document(&path, &document) {
                tracing::warn!("cannot save the settings in {}: {error}", path.display());
            }
        }));
    }
}

impl Drop for PreferencesFile {
    fn drop(&mut self) {
        self.wait();
    }
}

/// A missing file is an empty one.
pub fn read_document(path: &Path) -> Result<Map<String, Value>, String> {
    let text = match std::fs::read_to_string(path) {
        Ok(text) => text,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Map::new()),
        Err(error) => return Err(format!("cannot be read: {error}")),
    };
    // Some Windows editors put a mark in front of the text.
    match serde_json::from_str(text.trim_start_matches('\u{feff}')) {
        Ok(Value::Object(document)) => Ok(document),
        Ok(_) => Err("the file is not a JSON object".into()),
        Err(error) => Err(format!("not valid JSON: {error}")),
    }
}

/// Through a second file, so that there is always a complete one.
pub fn write_document(path: &Path, document: &Map<String, Value>) -> std::io::Result<()> {
    let mut text = serde_json::to_string_pretty(document)?;
    text.push('\n');
    let mut name = path.file_name().unwrap_or_default().to_owned();
    // Two clients may save at the same time.
    name.push(format!(".{}.tmp", std::process::id()));
    let temporary = path.with_file_name(name);
    let written = std::fs::File::create(&temporary)
        .and_then(|mut file| {
            file.write_all(text.as_bytes())?;
            file.sync_all()
        })
        .and_then(|()| std::fs::rename(&temporary, path));
    if written.is_err() {
        // It may not even exist; the first error is the one that matters.
        let _ = std::fs::remove_file(&temporary);
    }
    written
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A folder of its own for each test, removed at the end.
    struct Folder(PathBuf);

    impl Folder {
        fn new(name: &str) -> Self {
            let name = format!("mmo-preferences-{name}-{}", std::process::id());
            let folder = std::env::temp_dir().join(name);
            std::fs::create_dir_all(&folder).unwrap();
            Self(folder)
        }

        fn file(&self) -> PathBuf {
            self.0.join("settings.json")
        }

        fn write(&self, text: &str) {
            std::fs::write(self.file(), text).unwrap();
        }

        fn text(&self) -> String {
            std::fs::read_to_string(self.file()).unwrap()
        }

        fn open(&self) -> PreferencesFile {
            PreferencesFile::open(Some(self.file()))
        }
    }

    impl Drop for Folder {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn changed() -> Preferences {
        Preferences {
            muted: true,
            music: 0.35,
            effects: 0.0,
            display: Display {
                show_fps: false,
                quest_tracker: false,
                performance: true,
                fullscreen: false,
                vsync: false,
                frame_limit: FrameLimit::Fps(144),
            },
            graphics: Graphics {
                effects: Effects {
                    sky_light: false,
                    ambient_occlusion: AmbientOcclusion::Low,
                    tone_mapping: false,
                    fog: false,
                    surface_detail: SurfaceDetail::NormalMaps,
                },
                grass: GrassLevel::Medium,
                scene: SceneOptions {
                    sky: false,
                    shadows: ShadowLevel::Old,
                    textures: TextureLevel::Quarter,
                    glow: false,
                    particles: false,
                    smoke_lights: true,
                    view: ViewDistance::Far,
                    lighting: Lighting::Low,
                    water: WaterQuality::High,
                    clouds: CloudQuality::Low,
                    time: TimeOfDay::Cycle,
                    day_minutes: 45,
                    night_brightness: 80,
                    light_shadows: 4,
                    baked_lanterns: true,
                    weather: Choice::Always(State::HeavyRain),
                    lightning: Flashes::Soft,
                    rain: RainQuality::High,
                    samples: 2,
                    render_scale: 70,
                },
                interface: GraphicsInterface::Vulkan,
            },
            camera: CameraOptions {
                height: 2.3,
                fov: 85.0,
                close_up: Stage::Body,
                shake: false,
            },
        }
    }

    #[test]
    fn everything_comes_back() {
        let folder = Folder::new("back");
        let mut file = folder.open();
        assert_eq!(file.preferences(), Preferences::default(), "no file yet");
        file.update(changed(), 0.0);
        file.save();
        assert_eq!(folder.open().preferences(), changed());
        let text = folder.text();
        assert!(text.contains("\"look_at_height\": 2.3"), "{text}");
        let files = std::fs::read_dir(&folder.0).unwrap().count();
        assert_eq!(files, 1, "no temporary file is left");
    }

    #[test]
    fn the_resolution_is_one_that_exists() {
        let folder = Folder::new("resolution");
        for (stored, expected) in [
            (r#""samples": 3, "render_scale": 65"#, (2, 65)),
            (r#""samples": 1, "render_scale": 50"#, (1, 50)),
            (r#""fog": true"#, (4, 100)),
        ] {
            let text = format!(r#"{{ "graphics": {{ {stored} }} }}"#);
            std::fs::write(folder.file(), text).unwrap();
            let scene = folder.open().preferences().graphics.scene;
            assert_eq!((scene.samples, scene.render_scale), expected, "{stored}");
        }
    }

    #[test]
    fn it_is_saved_once_after_a_pause() {
        let folder = Folder::new("pause");
        let mut file = folder.open();
        file.update(Preferences::default(), 0.0);
        file.update(Preferences::default(), 9.0);
        file.save();
        assert!(!folder.file().exists(), "nothing has changed");
        let mut chosen = Preferences::default();
        for i in 0..20 {
            chosen.music = i as f32 / 100.0;
            file.update(chosen, 10.0 + f64::from(i) * 0.1);
        }
        assert!(!folder.file().exists(), "still being dragged");
        file.update(chosen, 12.0);
        file.update(chosen, 12.5);
        file.wait();
        assert_eq!(folder.open().preferences(), chosen);
        std::fs::remove_file(folder.file()).unwrap();
        file.update(chosen, 20.0);
        file.wait();
        assert!(!folder.file().exists(), "saved already");
    }

    #[test]
    fn bad_values_are_replaced_one_by_one() {
        let text = r#"{
            "sound": {"muted": "yes", "music": 7, "effects": 0.254},
            "display": 3,
            "camera": {"look_at_height": -1, "field_of_view": 85, "close_up": 3, "roll": 1, "shake": "a little"}
        }"#;
        let document = serde_json::from_str(text).unwrap();
        let mut problems = Vec::new();
        let read = Preferences::read(&document, &mut problems);
        let expected = Preferences {
            music: 1.0,
            effects: 0.25,
            camera: CameraOptions {
                height: 0.0,
                fov: 85.0,
                close_up: Stage::Face,
                shake: true,
            },
            ..Preferences::default()
        };
        assert_eq!(read, expected);
        assert_eq!(problems.len(), 6, "{problems:?}");
    }

    #[test]
    fn a_frame_limit_is_a_number_on_offer_or_unlimited() {
        for (stored, expected, problems) in [
            ("60", FrameLimit::Fps(60), 0),
            ("100", FrameLimit::Fps(120), 0),
            ("\"unlimited\"", FrameLimit::Unlimited, 0),
            ("0", FrameLimit::Fps(30), 1),
            ("9999", FrameLimit::Fps(500), 1),
            ("\"fast\"", FrameLimit::Fps(500), 1),
        ] {
            let text = format!("{{\"display\": {{\"frame_limit\": {stored}}}}}");
            let mut document = serde_json::from_str(&text).unwrap();
            let mut found = Vec::new();
            let read = Preferences::read(&document, &mut found);
            assert_eq!(read.display.frame_limit, expected, "{stored}");
            assert_eq!(found.len(), problems, "{stored}: {found:?}");
            read.write(&mut document);
            assert_eq!(Preferences::read(&document, &mut Vec::new()), read);
        }
    }

    #[test]
    fn a_broken_file_stays_until_something_changes() {
        let folder = Folder::new("broken");
        for broken in ["", "{\"sound\": ", "[1]"] {
            folder.write(broken);
            let mut file = folder.open();
            assert_eq!(file.preferences(), Preferences::default());
            file.update(Preferences::default(), 9.0);
            file.save();
            assert_eq!(folder.text(), broken);
            file.update(changed(), 10.0);
            file.save();
            assert_eq!(folder.open().preferences(), changed());
        }
    }

    #[test]
    fn what_a_newer_client_has_written_is_kept() {
        let folder = Folder::new("newer");
        folder.write(r#"{"keys": {"jump": "Space"}, "sound": {"voice": 0.5}}"#);
        let mut file = folder.open();
        file.update(changed(), 0.0);
        file.save();
        let text = folder.text();
        assert!(text.contains("\"jump\": \"Space\"") && text.contains("\"voice\": 0.5"));
        assert_eq!(folder.open().preferences(), changed());
    }

    #[test]
    fn a_place_that_cannot_be_used_stops_nothing() {
        let folder = Folder::new("place");
        // The folder itself, a folder that does not exist, and no file at all.
        let missing = folder.0.join("missing").join("settings.json");
        for path in [Some(folder.0.clone()), Some(missing), None] {
            let mut file = PreferencesFile::open(path);
            assert_eq!(file.preferences(), Preferences::default());
            file.update(changed(), 0.0);
            file.save();
            assert_eq!(file.preferences(), changed());
        }
    }

    #[test]
    fn a_graphics_interface_is_one_that_exists_here() {
        let dx12 = if cfg!(windows) {
            (GraphicsInterface::Dx12, 0)
        } else {
            (GraphicsInterface::Automatic, 1)
        };
        for (stored, expected) in [
            ("{}", (GraphicsInterface::Automatic, 0)),
            (
                r#"{"graphics_interface": "automatic"}"#,
                (GraphicsInterface::Automatic, 0),
            ),
            (
                r#"{"graphics_interface": "vulkan"}"#,
                (GraphicsInterface::Vulkan, 0),
            ),
            (r#"{"graphics_interface": "dx12"}"#, dx12),
            (
                r#"{"graphics_interface": "glide"}"#,
                (GraphicsInterface::Automatic, 1),
            ),
            (
                r#"{"graphics_interface": 12}"#,
                (GraphicsInterface::Automatic, 1),
            ),
        ] {
            let document = serde_json::from_str(&format!(r#"{{"display": {stored}}}"#)).unwrap();
            let mut problems = Vec::new();
            let read = Preferences::read(&document, &mut problems)
                .graphics
                .interface;
            assert_eq!((read, problems.len()), expected, "{stored}: {problems:?}");
        }
        for interface in GraphicsInterface::OFFERED {
            assert_eq!(interface_named(interface_key(*interface)), Some(*interface));
        }
    }

    #[test]
    fn textures_are_full_half_or_quarter() {
        for (stored, expected, problems) in [
            ("{}", TextureLevel::Full, 0),
            (r#"{"textures": "full"}"#, TextureLevel::Full, 0),
            (r#"{"textures": "half"}"#, TextureLevel::Half, 0),
            (r#"{"textures": "quarter"}"#, TextureLevel::Quarter, 0),
            (r#"{"textures": "tiny"}"#, TextureLevel::Full, 1),
            (r#"{"textures": 2}"#, TextureLevel::Full, 1),
        ] {
            let document = serde_json::from_str(&format!(r#"{{"graphics": {stored}}}"#)).unwrap();
            let mut found = Vec::new();
            let read = Preferences::read(&document, &mut found);
            assert_eq!(read.graphics.scene.textures, expected, "{stored}");
            assert_eq!(found.len(), problems, "{stored}: {found:?}");
        }
        for (name, level) in TEXTURES {
            assert_eq!(textures_named(textures_key(level)), Some(level), "{name}");
        }
        let skipped = TEXTURES.map(|(_, level)| level.skip());
        assert_eq!(skipped, [0, 1, 2]);
        assert_eq!(textures_named("Full"), None);
    }

    #[test]
    fn lamps_with_shadows_follow_the_lighting() {
        let folder = Folder::new("lamps");
        let lamps = |file: &PreferencesFile| file.preferences().graphics.scene.light_shadows;
        let of = SceneOptions::lamp_shadows;
        for (stored, expected) in [
            (r#""lighting": "high""#, of(Lighting::High)),
            // What used to be the default.
            (
                r#""lighting": "medium", "light_shadows": 2"#,
                of(Lighting::Medium),
            ),
            (
                r#""lighting": "high", "light_shadows": 8"#,
                of(Lighting::High),
            ),
            // Somebody chose these.
            (r#""lighting": "high", "light_shadows": 0"#, 0),
            (r#""lighting": "high", "light_shadows": 4"#, 4),
        ] {
            folder.write(&format!(r#"{{"graphics": {{{stored}}}}}"#));
            assert_eq!(lamps(&folder.open()), expected, "{stored}");
        }
        // Whoever wants 8 from now on keeps it.
        let mut file = folder.open();
        let mut chosen = file.preferences();
        chosen.graphics.scene.light_shadows = 8;
        file.update(chosen, 0.0);
        file.save();
        assert_eq!(lamps(&folder.open()), 8);

        let mut scene = SceneOptions {
            light_shadows: 0,
            ..SceneOptions::default()
        };
        scene.follow_lighting(scene.lighting);
        assert_eq!(scene.light_shadows, 0, "nothing was chosen");
        scene.lighting = Lighting::Low;
        scene.follow_lighting(Lighting::Medium);
        assert_eq!(scene.light_shadows, of(Lighting::Low));
    }

    #[test]
    fn the_old_default_time_becomes_that_of_the_world() {
        let folder = Folder::new("time");
        let time = |file: &PreferencesFile| file.preferences().graphics.scene.time;
        for (stored, expected) in [
            ("noon", TimeOfDay::World),
            ("night", TimeOfDay::Night),
            ("cycle", TimeOfDay::Cycle),
        ] {
            folder.write(&format!(r#"{{"graphics": {{"time_of_day": "{stored}"}}}}"#));
            assert_eq!(time(&folder.open()), expected, "{stored}");
        }
        assert_eq!(Preferences::default().graphics.scene.time, TimeOfDay::World);
        // Whoever wants noon from now on keeps it.
        folder.write(r#"{"graphics": {"time_of_day": "noon"}}"#);
        let mut file = folder.open();
        let mut chosen = file.preferences();
        chosen.graphics.scene.time = TimeOfDay::Noon;
        file.update(chosen, 0.0);
        file.save();
        assert_eq!(time(&folder.open()), TimeOfDay::Noon);
    }

    #[test]
    fn effects_are_on_unless_the_file_says_otherwise() {
        let read = |graphics: &str| {
            let document = format!(r#"{{"graphics": {graphics}}}"#);
            let document = serde_json::from_str(&document).unwrap();
            let mut problems = Vec::new();
            let read = Preferences::read(&document, &mut problems);
            (read.graphics.effects, problems.len())
        };
        assert_eq!(read("{}"), (Effects::ALL, 0));
        let odd = r#"{"ambient_occlusion": "ultra", "fog": 1, "sky_light": null}"#;
        assert_eq!(read(odd), (Effects::ALL, 3));
        let none = r#"{"ambient_occlusion": "off", "fog": false, "sky_light": false,
            "tone_mapping": false, "surface_detail": "off"}"#;
        assert_eq!(read(none), (Effects::NONE, 0));
        for (key, quality) in OCCLUSION {
            assert_eq!(occlusion_named(occlusion_key(quality)), Some(quality));
            let expected = Effects {
                ambient_occlusion: quality,
                ..Effects::ALL
            };
            let stored = format!(r#"{{"ambient_occlusion": "{key}"}}"#);
            assert_eq!(read(&stored), (expected, 0));
        }
        assert_eq!(read(r#"{"surface_detail": "tiles"}"#), (Effects::ALL, 1));
        for (key, detail) in DETAIL {
            assert_eq!(detail_named(detail_key(detail)), Some(detail));
            let expected = Effects {
                surface_detail: detail,
                ..Effects::ALL
            };
            let stored = format!(r#"{{"surface_detail": "{key}"}}"#);
            assert_eq!(read(&stored), (expected, 0));
        }
    }
}
