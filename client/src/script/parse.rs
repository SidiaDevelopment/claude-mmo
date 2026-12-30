//! Turns the text of a script into steps. Everything is checked here, so a
//! typing mistake is reported before anything runs.

use std::collections::HashMap;
use std::path::PathBuf;
use std::time::Duration;

use anyhow::{bail, ensure, Context, Result};
use engine::{
    AmbientOcclusion, CloudQuality, Effects, GraphicsInterface, KeyCode, Lighting, RainQuality,
    SurfaceDetail, WaterQuality,
};
use scenery::clock::TimeOfDay;
use scenery::grass::GrassLevel;
use scenery::scene_options::{SceneOptions, ShadowLevel, TextureLevel, ViewDistance};
use scenery::weather::schedule::Strike;
use scenery::weather::{Choice, Flashes, State};

use super::condition::{Condition, Number, QuestIs, TradeState};
use super::film::Pose;
use crate::game::Destination;
use crate::preferences::{
    clouds_named, detail_named, flashes_named, grass_named, interface_named, lighting_named,
    occlusion_named, rain_named, shadows_named, textures_named, time_named, view_named,
    water_named, weather_named,
};
use crate::ui::menu::{Graphics, Section};
use crate::ui::social::Tab;
use crate::ui::Dock;
use character::camera::{CameraOptions, Stage};
use protocol::{ChatChannel, SocialRequest};

const DEFAULT_STEP_TIMEOUT: Duration = Duration::from_secs(20);
const DEFAULT_OVERALL_TIMEOUT: Duration = Duration::from_secs(300);

/// A lighting effect of the options, and what it is set to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Effect {
    All(bool),
    SkyLight(bool),
    AmbientOcclusion(AmbientOcclusion),
    SurfaceDetail(SurfaceDetail),
    Grass(GrassLevel),
    Sky(bool),
    Shadows(ShadowLevel),
    /// Only kept: it counts from the next start.
    Textures(TextureLevel),
    Glow(bool),
    Particles(bool),
    SmokeLights(bool),
    LightShadows(u32),
    Clouds(CloudQuality),
    Lighting(Lighting),
    Water(WaterQuality),
    View(ViewDistance),
    NightBrightness(u32),
    ToneMapping(bool),
    Fog(bool),
    Lightning(Flashes),
    Rain(RainQuality),
    Samples(u32),
    RenderScale(u32),
}

impl Effect {
    pub fn apply(self, graphics: &mut Graphics) {
        let effects = &mut graphics.effects;
        match self {
            Self::All(true) => *effects = Effects::ALL,
            Self::All(false) => *effects = Effects::NONE,
            Self::SkyLight(on) => effects.sky_light = on,
            Self::AmbientOcclusion(quality) => effects.ambient_occlusion = quality,
            Self::SurfaceDetail(detail) => effects.surface_detail = detail,
            Self::Grass(level) => graphics.grass = level,
            Self::Sky(on) => graphics.scene.sky = on,
            Self::Shadows(level) => graphics.scene.shadows = level,
            Self::Textures(level) => graphics.scene.textures = level,
            Self::Glow(on) => graphics.scene.glow = on,
            Self::Particles(on) => graphics.scene.particles = on,
            Self::SmokeLights(on) => graphics.scene.smoke_lights = on,
            Self::NightBrightness(percent) => graphics.scene.night_brightness = percent,
            Self::View(view) => graphics.scene.view = view,
            Self::Lighting(lighting) => graphics.scene.lighting = lighting,
            Self::Water(quality) => graphics.scene.water = quality,
            Self::Clouds(quality) => graphics.scene.clouds = quality,
            Self::LightShadows(count) => graphics.scene.light_shadows = count,
            Self::ToneMapping(on) => effects.tone_mapping = on,
            Self::Fog(on) => effects.fog = on,
            Self::Lightning(flashes) => graphics.scene.lightning = flashes,
            Self::Rain(quality) => graphics.scene.rain = quality,
            Self::Samples(samples) => graphics.scene.samples = samples,
            Self::RenderScale(percent) => graphics.scene.render_scale = percent,
        }
    }
}

fn effect(name: &str, value: &str) -> Result<Effect> {
    if name == "ambient_occlusion" {
        let quality = occlusion_named(value);
        let quality =
            quality.with_context(|| format!("expected off, low or high, not {value:?}"))?;
        return Ok(Effect::AmbientOcclusion(quality));
    }
    if name == "surface_detail" {
        let detail = detail_named(value)
            .with_context(|| format!("expected off, normal_maps or displacement, not {value:?}"))?;
        return Ok(Effect::SurfaceDetail(detail));
    }
    if name == "grass" {
        let level = grass_named(value);
        let level = level.with_context(|| format!("{value:?} is not off, low, medium or high"))?;
        return Ok(Effect::Grass(level));
    }
    if name == "shadows" {
        let level = shadows_named(value);
        let level =
            level.with_context(|| format!("{value:?} is not baked, old, low, medium or high"))?;
        return Ok(Effect::Shadows(level));
    }
    if name == "textures" {
        let level = textures_named(value);
        let level = level.with_context(|| format!("{value:?} is not full, half or quarter"))?;
        return Ok(Effect::Textures(level));
    }
    if name == "view_distance" {
        let view = view_named(value);
        let view = view.with_context(|| format!("{value:?} is not near, normal or far"))?;
        return Ok(Effect::View(view));
    }
    if name == "lighting" {
        let lighting = lighting_named(value);
        let lighting = lighting.with_context(|| format!("{value:?} is not low, medium or high"))?;
        return Ok(Effect::Lighting(lighting));
    }
    if name == "water" {
        let quality = water_named(value);
        let quality =
            quality.with_context(|| format!("{value:?} is not off, low, medium or high"))?;
        return Ok(Effect::Water(quality));
    }
    if name == "clouds" {
        let quality = clouds_named(value);
        let quality =
            quality.with_context(|| format!("{value:?} is not off, low, medium or high"))?;
        return Ok(Effect::Clouds(quality));
    }
    if name == "lightning" {
        let flashes = flashes_named(value);
        let flashes = flashes.with_context(|| format!("{value:?} is not full, soft or off"))?;
        return Ok(Effect::Lightning(flashes));
    }
    if name == "rain" {
        let quality = rain_named(value);
        let quality =
            quality.with_context(|| format!("{value:?} is not off, low, medium or high"))?;
        return Ok(Effect::Rain(quality));
    }
    if name == "night_brightness" {
        let percent = value.parse().ok();
        let percent = percent.filter(|n| SceneOptions::NIGHT_BRIGHTNESS.contains(n));
        let percent = percent.with_context(|| format!("{value:?} is not from 0 to 100"))?;
        return Ok(Effect::NightBrightness(percent));
    }
    if name == "samples" {
        let samples = value.parse().ok();
        let samples = samples.filter(|n| SceneOptions::SAMPLES.contains(n));
        let samples = samples.with_context(|| format!("{value:?} is not 1, 2 or 4"))?;
        return Ok(Effect::Samples(samples));
    }
    if name == "render_scale" {
        let percent = value.parse().ok();
        let percent = percent.filter(|n| SceneOptions::RENDER_SCALE.contains(n));
        let percent = percent.with_context(|| format!("{value:?} is not from 50 to 100"))?;
        return Ok(Effect::RenderScale(percent));
    }
    if name == "light_shadows" {
        let count = value.parse().ok();
        let count = count.filter(|n| SceneOptions::LIGHT_SHADOWS.contains(n));
        let count = count.with_context(|| format!("{value:?} is not 0, 2, 4, 8, 16 or 32"))?;
        return Ok(Effect::LightShadows(count));
    }
    let on = match value {
        "on" => true,
        "off" => false,
        other => bail!("expected on or off, not {other:?}"),
    };
    Ok(match name {
        "all" => Effect::All(on),
        "sky_light" => Effect::SkyLight(on),
        "sky" => Effect::Sky(on),
        "glow" => Effect::Glow(on),
        "particles" => Effect::Particles(on),
        "smoke_lights" => Effect::SmokeLights(on),
        "tone_mapping" => Effect::ToneMapping(on),
        "fog" => Effect::Fog(on),
        other => bail!("there is no effect {other:?}"),
    })
}

#[derive(Debug, Clone, PartialEq)]
pub enum Who {
    NearestMonster(Option<String>),
    Player(String),
    Npc(Option<String>),
    /// An NPC or somebody of the town.
    Somebody(String),
}

#[derive(Debug, Clone, PartialEq)]
pub enum Step {
    /// Log in; create the account first if there is none.
    Login {
        username: String,
        password: String,
    },
    /// Log in and accept any outcome.
    TryLogin {
        username: String,
        password: String,
    },
    Logout,
    Character(String),
    Enter,
    Leave,
    /// Asks to leave, or takes it back, without waiting for the end.
    StartLeaving,
    StopLeaving,
    Menu(MenuStep),
    Wait(Duration),
    /// Prints how long each pass takes, under this name.
    Measure {
        name: String,
        time: Duration,
    },
    WaitUntil(Condition),
    Expect(Condition),
    /// Goes to the step after `end` if the condition holds.
    RepeatUntil {
        condition: Condition,
        end: usize,
    },
    /// Goes back to the `RepeatUntil`.
    End {
        start: usize,
    },
    WalkTo {
        x: f32,
        z: f32,
    },
    WalkToEntity {
        who: Who,
        stop: f32,
    },
    Hold {
        keys: Vec<KeyCode>,
        time: Duration,
    },
    Press(KeyCode),
    /// Degrees.
    Camera {
        yaw: f32,
        pitch: Option<f32>,
        distance: Option<f32>,
    },
    CameraBehind,
    /// Wind, clouds and sea are as at this time, in seconds. `None`: they go on.
    StandStillAt(Option<f64>),
    /// Names, bars and windows.
    Interface(bool),
    /// Frames for each second of the game's time, however long they take.
    FilmRate(Option<u32>),
    /// One of the poses that the camera flies through.
    Pose(Pose),
    /// Begins to fly, into this film if there is one, while the script goes on.
    Fly(Option<PathBuf>),
    /// Until so long after the flight began.
    At(Duration),
    FlyEnd,
    /// Gradually on to this hour.
    TimeTo(f32, Duration),
    /// The hour so many seconds after the flight began.
    HourAt(f32, f32),
    /// Gradually, everywhere at once and without a front.
    WeatherTo {
        state: State,
        time: Duration,
        wet: Option<f32>,
    },
    /// The front of `WeatherFront` goes on evenly, until so many seconds after it began.
    FrontTo {
        since: f64,
        time: Duration,
    },
    /// How many metres a second the clouds move, without shadows. `None`: as fast as the wind.
    CloudSpeed(Option<f32>),
    /// As in the options page.
    Weather(Choice),
    /// The schedule is as at this time of the server, in seconds. `None`: it goes on.
    WeatherTime(Option<f64>),
    /// Whether another weather comes at once.
    WeatherInstant(bool),
    WeatherWindow(bool),
    /// One weather on its way to another, so many seconds after that began. `None`: ends
    /// that.
    WeatherFront(Option<(State, State, f64)>),
    /// To the next front of the schedule.
    NextFront,
    /// How much faster it goes by while the weather window is open.
    WeatherSpeed(f64),
    /// Lightning; with an age in seconds it stays as it is then.
    Lightning {
        strike: Strike,
        age: Option<f64>,
    },
    NoLightning,
    /// As in the options page.
    CameraOptions(CameraOptions),
    CameraStage(Stage),
    /// From where to where, and the field of view in degrees. `None`: behind the
    /// character again.
    Eye(Option<([f32; 3], [f32; 3], f32)>),
    Drag {
        right: f32,
        down: f32,
    },
    Scroll(f32),
    Target(Who),
    TargetTab,
    ClearTarget,
    Click(Who),
    ClickLoot,
    ClickGround,
    Attack,
    StopAttack,
    /// By hotkey; 0 is the secret one.
    Skill(u8),
    Kill(Option<String>),
    PickUp,
    PickUpAll,
    /// Opens one of the panels at the right, or closes it.
    Panel(Option<Dock>),
    PerformanceWindow,
    /// Counts from the next start, as in the options.
    GraphicsInterface(GraphicsInterface),
    Effect(Effect),
    Time(TimeOfDay),
    SocialTab(Tab),
    Use(String),
    Shop(bool),
    /// Begins a conversation with somebody in reach.
    Talk(String),
    TalkOn,
    /// The option with this in it.
    Choose(String),
    LeaveTalk,
    /// To the first quest that somebody of the party offers.
    QuestOffer(bool),
    ShopTab {
        selling: bool,
    },
    Buy {
        template: String,
        quantity: u16,
    },
    Sell {
        template: String,
        quantity: u16,
    },
    TradeInvite(String),
    TradeAnswer(bool),
    /// Into the offer or out of it.
    TradeItem {
        template: String,
        offered: bool,
    },
    TradeGold(u64),
    TradeConfirm,
    TradeCancel,
    TradeClose,
    Say(ChatChannel, String),
    /// A line as typed, with its command.
    ChatLine(String),
    Social(SocialRequest),
    /// Accept or decline the first invitation.
    AnswerParty(bool),
    AnswerGuild(bool),
    EnterPortal,
    /// Something the showcase's pretend server does.
    Cue(String),
    /// An effect of `assets/vfx`.
    Vfx(VfxStep),
    Equip(String),
    /// Slot name; the weapon if there is none.
    Unequip(u16),
    MoveItem {
        template: String,
        slot: u16,
    },
    Destroy(String),
    Respawn,
    Screenshot(PathBuf),
    /// Writes one file of the assets over another, both by their paths
    /// under `assets`, and waits until the client shows the new one.
    CopyAsset(String, String),
    Exit,
}

impl Step {
    /// Its places on the map, which the script counts from its `origin`.
    fn move_by(&mut self, origin: [f32; 2]) {
        let [x, z] = origin;
        match self {
            Self::WalkTo { x: to_x, z: to_z } => {
                *to_x += x;
                *to_z += z;
            }
            Self::Pose(pose) => {
                for place in [&mut pose.from, &mut pose.to] {
                    place.x += x;
                    place.z += z;
                }
            }
            Self::Eye(Some((from, to, _))) => {
                for place in [from, to] {
                    place[0] += x;
                    place[2] += z;
                }
            }
            Self::Vfx(VfxStep::Play { at, target, .. }) => {
                for place in [at, target].into_iter().flatten() {
                    place[0] += x;
                    place[1] += z;
                }
            }
            Self::RepeatUntil { condition, .. }
            | Self::WaitUntil(condition)
            | Self::Expect(condition) => condition.move_by(origin),
            _ => {}
        }
    }
}

/// What to do with the effects of `assets/vfx`.
#[derive(Debug, Clone, PartialEq)]
pub enum VfxStep {
    /// Plays the effect of this name. `at`: where its origin is on the map
    /// (x, z), the player's feet if left out; `target`: its point `target`.
    /// `carried`: the player carries it, and it follows hands, head and blade.
    Play {
        name: String,
        at: Option<[f32; 2]>,
        target: Option<[f32; 2]>,
        carried: bool,
    },
    /// Everything that plays goes out.
    Stop,
}

/// What to choose in the main menu.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MenuStep {
    Open,
    Continue,
    Options(Section),
    Leave(Destination),
    /// In the countdown of quitting.
    QuitNow,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ScriptStep {
    pub step: Step,
    pub line: usize,
    pub text: String,
    pub timeout: Duration,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Script {
    pub steps: Vec<ScriptStep>,
    pub overall_timeout: Duration,
}

impl Script {
    pub fn logs_in(&self) -> bool {
        let login = |s: &ScriptStep| matches!(s.step, Step::Login { .. } | Step::TryLogin { .. });
        self.steps.iter().any(login)
    }
}

/// `variables` given on the command line win over `set` lines.
pub fn parse(text: &str, variables: &HashMap<String, String>) -> Result<Script> {
    let mut variables = variables.clone();
    let mut script = Script {
        steps: Vec::new(),
        overall_timeout: DEFAULT_OVERALL_TIMEOUT,
    };
    let mut timeout = DEFAULT_STEP_TIMEOUT;
    let mut origin = [0.0; 2];
    let mut open_loops = Vec::new();
    for (index, raw) in text.lines().enumerate() {
        let line = index + 1;
        let at = || format!("script line {line}: {}", raw.trim());
        let words = raw.split('#').next().unwrap_or_default();
        let words = substitute(words, &variables).with_context(at)?;
        let words: Vec<&str> = words.split_whitespace().collect();
        let Some((name, rest)) = words.split_first() else {
            continue;
        };
        let mut args = Args { rest };
        match *name {
            "set" => {
                let key = args.word("a variable name").with_context(at)?.to_owned();
                let value = args.remaining("a value").with_context(at)?;
                variables.entry(key).or_insert(value);
            }
            "timeout" => timeout = args.seconds().with_context(at)?,
            "overall_timeout" => {
                script.overall_timeout = args.seconds().with_context(at)?;
            }
            "origin" => {
                origin = [
                    args.number("x").with_context(at)?,
                    args.number("z").with_context(at)?,
                ];
            }
            _ => {
                let here = script.steps.len();
                let mut step = match *name {
                    "repeat_until" => {
                        open_loops.push((here, line));
                        let condition = condition(&mut args).with_context(at)?;
                        Step::RepeatUntil { condition, end: 0 }
                    }
                    "end" => {
                        let (start, _) = open_loops
                            .pop()
                            .context("`end` without `repeat_until`")
                            .with_context(at)?;
                        if let Step::RepeatUntil { end, .. } = &mut script.steps[start].step {
                            *end = here;
                        }
                        Step::End { start }
                    }
                    name => step(name, &mut args).with_context(at)?,
                };
                step.move_by(origin);
                script.steps.push(ScriptStep {
                    step,
                    line,
                    text: words.join(" "),
                    timeout,
                });
            }
        }
        args.finish().with_context(at)?;
    }
    if let Some((_, line)) = open_loops.pop() {
        bail!("script line {line}: `repeat_until` without `end`");
    }
    ensure!(!script.steps.is_empty(), "the script has no steps");
    Ok(script)
}

fn step(name: &str, args: &mut Args) -> Result<Step> {
    Ok(match name {
        "login" | "try_login" => {
            let username = args.word("a user name")?.to_owned();
            let password = args.word("a password")?.to_owned();
            if name == "login" {
                Step::Login { username, password }
            } else {
                Step::TryLogin { username, password }
            }
        }
        "logout" => Step::Logout,
        "character" => {
            let name = args.word("a character name")?;
            ensure!(
                protocol::is_valid_name(name),
                "{name:?} is not allowed as a character name"
            );
            Step::Character(name.to_owned())
        }
        "enter" => Step::Enter,
        "leave" => match args.next() {
            None => Step::Leave,
            Some("start") => Step::StartLeaving,
            Some("cancel") => Step::StopLeaving,
            Some(other) => bail!("expected start, cancel or nothing, not {other:?}"),
        },
        "menu" => Step::Menu(match args.word("a menu point")? {
            "open" => MenuStep::Open,
            "continue" => MenuStep::Continue,
            "options" => MenuStep::Options(match args.next() {
                None | Some("sound") => Section::Sound,
                Some("display") => Section::Display,
                Some("graphics") => Section::Graphics,
                Some("camera") => Section::Camera,
                Some(other) => bail!("there are no options {other:?}"),
            }),
            "logout" => MenuStep::Leave(Destination::Login),
            "characters" => MenuStep::Leave(Destination::Characters),
            "quit" => MenuStep::Leave(Destination::Desktop),
            "quit_now" => MenuStep::QuitNow,
            other => bail!("the menu has no {other:?}"),
        }),
        "wait" => Step::Wait(args.seconds()?),
        "measure" => Step::Measure {
            name: args.word("a name")?.to_owned(),
            time: args.seconds()?,
        },
        "wait_until" => Step::WaitUntil(condition(args)?),
        "expect" => Step::Expect(condition(args)?),
        "walk_to" => Step::WalkTo {
            x: args.number("x")?,
            z: args.number("z")?,
        },
        "walk_to_monster" => {
            // The key is optional, and so is the distance after it.
            let key = args.optional_word();
            Step::WalkToEntity {
                who: Who::NearestMonster(key),
                stop: args.optional_number("a distance")?.unwrap_or(1.8),
            }
        }
        "walk_to_player" => Step::WalkToEntity {
            who: Who::Player(args.word("a player name")?.to_owned()),
            stop: args.optional_number("a distance")?.unwrap_or(2.0),
        },
        "hold" => {
            let keys = args.word("keys such as w or w,d")?;
            Step::Hold {
                keys: keys.split(',').map(key).collect::<Result<_>>()?,
                time: args.seconds()?,
            }
        }
        "press" => Step::Press(key(args.word("a key")?)?),
        "camera" => Step::Camera {
            yaw: args.number("yaw in degrees")?,
            pitch: args.optional_number("pitch in degrees")?,
            distance: args.optional_number("a distance")?,
        },
        "camera_behind" => Step::CameraBehind,
        "stand_still_at" => Step::StandStillAt(match args.optional_word().as_deref() {
            Some("off") => None,
            Some(other) => bail!("expected a number of seconds or off, not {other:?}"),
            None => Some(args.number("seconds")?.into()),
        }),
        "interface" => match args.word("on or off")? {
            "on" => Step::Interface(true),
            "off" => Step::Interface(false),
            other => bail!("expected on or off, not {other:?}"),
        },
        "film_rate" => match args.word("frames per second or off")? {
            "off" => Step::FilmRate(None),
            word => {
                let rate = word.parse().ok().filter(|rate| (1..=240).contains(rate));
                let rate = rate.with_context(|| format!("{word:?} is not off or 1 to 240"))?;
                Step::FilmRate(Some(rate))
            }
        },
        "pose" => {
            let at = args.number("seconds since the flight began")?;
            let (from, to, fov) = view(args)?;
            Step::Pose(Pose {
                at,
                from: from.into(),
                to: to.into(),
                fov,
            })
        }
        "fly" => Step::Fly(None),
        "film" => Step::Fly(Some(args.remaining("a file name")?.into())),
        "at" => Step::At(args.seconds()?),
        "fly_end" | "film_end" => Step::FlyEnd,
        "time_to" => {
            let hour = args.number("an hour")?;
            ensure!((0.0..=24.0).contains(&hour), "the hour is from 0 to 24");
            Step::TimeTo(hour, args.seconds()?)
        }
        "hour_at" => {
            let at = args.number("seconds since the flight began")?;
            let hour = args.number("an hour")?;
            ensure!((0.0..=24.0).contains(&hour), "the hour is from 0 to 24");
            Step::HourAt(at, hour)
        }
        "weather_to" => {
            let name = args.word("a weather")?;
            let Some(Choice::Always(state)) = weather_named(name) else {
                bail!("{name:?} is not a weather such as fair or thunderstorm");
            };
            let time = args.seconds()?;
            let wet = args.optional_number("how wet the ground gets")?;
            ensure!(
                wet.is_none_or(|wet| (0.0..=1.0).contains(&wet)),
                "the ground is from 0 to 1 wet"
            );
            Step::WeatherTo { state, time, wet }
        }
        "front_to" => {
            let since = args.number("seconds since the front began")?;
            Step::FrontTo {
                since: since.into(),
                time: args.seconds()?,
            }
        }
        "cloud_speed" => match args.word("metres per second or off")? {
            "off" => Step::CloudSpeed(None),
            word => {
                let speed = word.parse().ok().filter(|s| (0.0..=1500.0).contains(s));
                let speed = speed.with_context(|| format!("{word:?} is not off or 0 to 1500"))?;
                Step::CloudSpeed(Some(speed))
            }
        },
        "weather" => {
            let name = args.word("a weather")?;
            let choice = weather_named(name);
            Step::Weather(choice.with_context(|| {
                format!("{name:?} is not automatic, clear, fair, overcast, mist, rain, heavy_rain or thunderstorm")
            })?)
        }
        "weather_time" => match args.word("seconds or running")? {
            "running" => Step::WeatherTime(None),
            word => {
                let time = word.parse().ok().filter(|t: &f64| t.is_finite());
                let time = time.with_context(|| format!("{word:?} is not a number or running"))?;
                Step::WeatherTime(Some(time))
            }
        },
        "weather_change" => match args.word("instant or slow")? {
            "instant" => Step::WeatherInstant(true),
            "slow" => Step::WeatherInstant(false),
            other => bail!("{other:?} is not instant or slow"),
        },
        "weather_window" => match args.word("on or off")? {
            "on" => Step::WeatherWindow(true),
            "off" => Step::WeatherWindow(false),
            other => bail!("expected on or off, not {other:?}"),
        },
        "weather_front" => {
            let word = args.word("a weather, next or off")?;
            let state = |name: &str| match weather_named(name) {
                Some(Choice::Always(state)) => Ok(state),
                _ => bail!("{name:?} is not next, off, or a weather such as fair or thunderstorm"),
            };
            match word {
                "off" => Step::WeatherFront(None),
                "next" => Step::NextFront,
                from => {
                    let from = state(from)?;
                    let to = state(args.word("the weather that comes")?)?;
                    let since = args.number("seconds since it began")?;
                    Step::WeatherFront(Some((from, to, since.into())))
                }
            }
        }
        "weather_speed" => {
            let speed = args.number("how much faster")?;
            ensure!((1.0..=60.0).contains(&speed), "expected 1 to 60");
            Step::WeatherSpeed(speed.into())
        }
        "lightning" => {
            let distance = args.number("metres from the middle of the map")?;
            let degrees = args.number("a direction in degrees")?;
            let age = args.optional_number("seconds since it struck")?;
            ensure!((0.0..=20_000.0).contains(&distance), "no strike is there");
            Step::Lightning {
                // Always the same shape.
                strike: Strike::at(0.0, distance, degrees, 0x9a71_5c3e),
                age: age.map(f64::from),
            }
        }
        "no_lightning" => Step::NoLightning,
        "camera_options" => {
            let height = args.number("a look-at height")?;
            let fov = args.optional_number("a field of view in degrees")?;
            let fov = fov.unwrap_or(CameraOptions::default().fov);
            ensure!(
                CameraOptions::HEIGHT.contains(&height) && CameraOptions::FOV.contains(&fov),
                "the height is {:?} m, the field of view {:?} degrees",
                CameraOptions::HEIGHT,
                CameraOptions::FOV
            );
            Step::CameraOptions(CameraOptions {
                height,
                fov,
                ..CameraOptions::default()
            })
        }
        "eye" => match args.optional_word().as_deref() {
            Some("off") => Step::Eye(None),
            Some(other) => bail!("expected a place or off, not {other:?}"),
            None => Step::Eye(Some(view(args)?)),
        },
        "camera_stage" => Step::CameraStage(match args.word("world, body or face")? {
            "world" => Stage::World,
            "body" => Stage::Body,
            "face" => Stage::Face,
            other => bail!("the camera has no stage {other:?}: world, body or face"),
        }),
        "effect" => {
            let name = args.word("an effect or all")?;
            Step::Effect(effect(name, args.word("on, off, low or high")?)?)
        }
        "time" => match args.word("world, noon, dusk, night, midnight, cycle or hour")? {
            "hour" => {
                let hour = args.number("an hour")?;
                let moon = args.optional_number("the age of the moon, 0.5 is full")?;
                let moon = moon.unwrap_or(0.5);
                ensure!(
                    (0.0..=24.0).contains(&hour) && (0.0..=1.0).contains(&moon),
                    "the hour is from 0 to 24, the age of the moon from 0 to 1"
                );
                Step::Time(TimeOfDay::At {
                    second: (hour * 3600.0).round() as u32,
                    moon: (moon * 100.0).round() as u8,
                })
            }
            name => Step::Time(time_named(name).with_context(|| {
                format!("{name:?} is not world, noon, dusk, night, midnight, cycle or hour")
            })?),
        },
        "graphics_interface" => {
            let name = args.word("automatic, vulkan or dx12")?;
            match interface_named(name) {
                Some(interface) => Step::GraphicsInterface(interface),
                None => bail!("there is no graphics interface {name:?} here"),
            }
        }
        "drag" => Step::Drag {
            right: args.number("movement to the right")?,
            down: args.number("movement down")?,
        },
        "scroll" => Step::Scroll(args.number("wheel steps")?),
        "target" | "click" => {
            let what = args.word("nearest, npc, tab, clear, loot, ground or player NAME")?;
            match (name, what) {
                ("target", "tab") => Step::TargetTab,
                ("target", "clear") => Step::ClearTarget,
                ("click", "loot") => Step::ClickLoot,
                ("click", "ground") => Step::ClickGround,
                (_, "nearest" | "npc" | "player") => {
                    let who = match what {
                        "nearest" => Who::NearestMonster(args.optional_word()),
                        "npc" => Who::Npc(args.optional_word()),
                        _ => Who::Player(args.word("a player name")?.to_owned()),
                    };
                    if name == "target" {
                        Step::Target(who)
                    } else {
                        Step::Click(who)
                    }
                }
                _ => bail!("cannot {name} {what:?}"),
            }
        }
        "attack" => Step::Attack,
        "stop_attack" => Step::StopAttack,
        "skill" => Step::Skill(args.optional_small("a skill key")?.unwrap_or(1)),
        "kill" => Step::Kill(args.optional_word()),
        "pickup" => Step::PickUp,
        "pickup_all" => Step::PickUpAll,
        "inventory" | "help" => {
            let open = match args.word("open or close")? {
                "open" => true,
                "close" => false,
                other => bail!("expected open or close, not {other:?}"),
            };
            let dock = if name == "inventory" {
                Dock::Inventory
            } else {
                Dock::Help
            };
            Step::Panel(open.then_some(dock))
        }
        "equip" => Step::Equip(args.word("an item template")?.to_owned()),
        "unequip" => Step::Unequip(match args.next() {
            None | Some("weapon") => protocol::EQUIP_SLOT_WEAPON,
            Some("head") => protocol::EQUIP_SLOT_HEAD,
            Some("chest") => protocol::EQUIP_SLOT_CHEST,
            Some("ring") => protocol::EQUIP_SLOT_RING,
            Some(other) => bail!("expected weapon, head, chest or ring, not {other:?}"),
        }),
        "walk_to_npc" => Step::WalkToEntity {
            who: Who::Npc(args.optional_word()),
            stop: args.optional_number("a distance")?.unwrap_or(2.5),
        },
        "walk_to_person" => Step::WalkToEntity {
            who: Who::Somebody(args.word("a person or NPC")?.to_owned()),
            stop: args.optional_number("a distance")?.unwrap_or(2.5),
        },
        "talk" => Step::Talk(args.word("a person or NPC")?.to_owned()),
        "continue" => Step::TalkOn,
        "choose" => Step::Choose(args.remaining("a part of an option")?),
        "leave_talk" => Step::LeaveTalk,
        "quest_offer" => match args.word("accept or decline")? {
            "accept" => Step::QuestOffer(true),
            "decline" => Step::QuestOffer(false),
            other => bail!("expected accept or decline, not {other:?}"),
        },
        "enter_portal" => Step::EnterPortal,
        "panel" => match args.word("a panel")? {
            "help" => Step::Panel(Some(Dock::Help)),
            "inventory" => Step::Panel(Some(Dock::Inventory)),
            "social" => Step::Panel(Some(Dock::Social)),
            "quests" => Step::Panel(Some(Dock::Quests)),
            "map" => Step::Panel(Some(Dock::Map)),
            "performance" => Step::PerformanceWindow,
            "none" => Step::Panel(None),
            other => bail!("there is no panel {other:?}"),
        },
        "social" => Step::SocialTab(match args.word("friends, party or guild")? {
            "friends" => Tab::Friends,
            "party" => Tab::Party,
            "guild" => Tab::Guild,
            other => bail!("expected friends, party or guild, not {other:?}"),
        }),
        "use" => Step::Use(args.word("an item template")?.to_owned()),
        "shop" => match args.word("open, close, buy or sell")? {
            "open" => Step::Shop(true),
            "close" => Step::Shop(false),
            "buy" => Step::ShopTab { selling: false },
            "sell" => Step::ShopTab { selling: true },
            other => bail!("expected open, close, buy or sell, not {other:?}"),
        },
        "buy" | "sell" => {
            let template = args.word("an item template")?.to_owned();
            let quantity = args.optional_small("a number")?.unwrap_or(1).into();
            if name == "buy" {
                Step::Buy { template, quantity }
            } else {
                Step::Sell { template, quantity }
            }
        }
        "trade" => trade_step(args)?,
        "say" => {
            let channel = match args.word("a channel")? {
                "global" => ChatChannel::Global,
                "map" => ChatChannel::Map,
                "party" => ChatChannel::Party,
                "guild" => ChatChannel::Guild,
                other => bail!("there is no channel {other:?}"),
            };
            Step::Say(channel, args.remaining("a message")?)
        }
        "whisper" => {
            let to = args.word("a player name")?.to_owned();
            Step::Say(ChatChannel::Whisper { to }, args.remaining("a message")?)
        }
        "chat" => Step::ChatLine(args.remaining("a line")?),
        "friend" | "ignore" | "party" | "guild" => social_step(name, args)?,
        "cue" => Step::Cue(args.remaining("a cue")?),
        "vfx" => Step::Vfx(vfx(args)?),
        "move_item" => Step::MoveItem {
            template: args.word("an item template")?.to_owned(),
            slot: args.whole("a bag slot")?.try_into().context("bag slot")?,
        },
        "destroy" => Step::Destroy(args.word("an item template")?.to_owned()),
        "respawn" => Step::Respawn,
        "screenshot" => Step::Screenshot(args.remaining("a file name")?.into()),
        "copy_asset" => {
            let mut asset = || -> Result<String> {
                let path = args.word("two files of the assets: from and to")?;
                let parts = || path.split(['/', '\\']);
                ensure!(
                    !path.contains(':') && !parts().any(|part| part.is_empty() || part == ".."),
                    "{path:?} is not a path under assets"
                );
                Ok(parts().collect::<Vec<_>>().join("/"))
            };
            Step::CopyAsset(asset()?, asset()?)
        }
        "exit" => Step::Exit,
        _ => bail!("unknown step {name:?}"),
    })
}

/// From where to where one looks, and the field of view in degrees.
fn view(args: &mut Args) -> Result<([f32; 3], [f32; 3], f32)> {
    let mut next = || args.number("where the camera is and where it looks");
    let from = [next()?, next()?, next()?];
    let to = [next()?, next()?, next()?];
    ensure!(from != to, "the camera cannot look at itself");
    let fov = args.optional_number("a field of view in degrees")?;
    let fov = fov.unwrap_or(CameraOptions::default().fov);
    ensure!(
        (10.0..=120.0).contains(&fov),
        "the field of view is 10 to 120 degrees"
    );
    Ok((from, to, fov))
}

fn trade_step(args: &mut Args) -> Result<Step> {
    Ok(match args.word("what to do")? {
        "invite" => Step::TradeInvite(args.word("a player name")?.to_owned()),
        "accept" => Step::TradeAnswer(true),
        "decline" => Step::TradeAnswer(false),
        verb @ ("offer" | "take_back") => Step::TradeItem {
            template: args.word("an item template")?.to_owned(),
            offered: verb == "offer",
        },
        "gold" => Step::TradeGold(args.whole("gold")?.into()),
        "confirm" => Step::TradeConfirm,
        "cancel" => Step::TradeCancel,
        "close" => Step::TradeClose,
        other => bail!("cannot trade {other:?}"),
    })
}

/// The name in these requests may contain spaces only for a guild.
fn social_step(list: &str, args: &mut Args) -> Result<Step> {
    let verb = args.word("what to do")?;
    if matches!((list, verb), ("party" | "guild", "accept" | "decline")) {
        let accept = verb == "accept";
        return Ok(if list == "party" {
            Step::AnswerParty(accept)
        } else {
            Step::AnswerGuild(accept)
        });
    }
    let request = match (list, verb) {
        ("party", "leave") => SocialRequest::PartyLeave,
        ("guild", "leave") => SocialRequest::GuildLeave,
        ("guild", "create") => SocialRequest::GuildCreate {
            name: args.remaining("a name for the guild")?,
        },
        _ => {
            let name = args.word("a player name")?.to_owned();
            match (list, verb) {
                ("friend", "add") => SocialRequest::FriendAdd { name },
                ("friend", "remove") => SocialRequest::FriendRemove { name },
                ("ignore", "add") => SocialRequest::IgnoreAdd { name },
                ("ignore", "remove") => SocialRequest::IgnoreRemove { name },
                ("party", "invite") => SocialRequest::PartyInvite { name },
                ("party", "kick") => SocialRequest::PartyKick { name },
                ("guild", "invite") => SocialRequest::GuildInvite { name },
                ("guild", "kick") => SocialRequest::GuildKick { name },
                _ => bail!("cannot {list} {verb:?}"),
            }
        }
    };
    Ok(Step::Social(request))
}

fn condition(args: &mut Args) -> Result<Condition> {
    let name = args.word("a condition")?;
    Ok(match name {
        "not" => Condition::Not(Box::new(condition(args)?)),
        "at_login" => Condition::AtLogin,
        "at_characters" => Condition::AtCharacters,
        "in_world" => Condition::InWorld,
        "player" => Condition::Player(
            args.word("a player name")?.to_owned(),
            args.optional_number("a distance")?,
        ),
        "monster" => Condition::Monster(args.optional_word()),
        "loot" => Condition::Loot,
        "has_target" => Condition::HasTarget,
        "target_dead" => Condition::TargetDead,
        "attacking" => Condition::Attacking,
        "leaving" => Condition::Leaving,
        "dead" => Condition::Dead,
        "item" => Condition::Item(args.word("an item template")?.to_owned()),
        "equipped" => Condition::Equipped(args.word("an item template")?.to_owned()),
        "count" => Condition::Count(
            args.word("an item template")?.to_owned(),
            args.whole("a number")?,
        ),
        "level" => Condition::Level(args.small("a level")?),
        "skill_ready" => Condition::SkillReady(args.small("a skill key")?),
        "map" => Condition::Map(args.word("a map")?.to_owned()),
        "npc" => Condition::Npc(args.optional_word()),
        "portal" => Condition::Portal,
        "shop_open" => Condition::ShopOpen,
        "talking" => Condition::Talking,
        "usable" => Condition::Usable,
        "quest_offer" => Condition::QuestOffer,
        "option" => Condition::Option(args.remaining("a part of an option").ok()),
        "quest" => {
            let key = args.word("the key of a story")?.to_owned();
            let state = match args.word("none, active, stage, done or failed")? {
                "none" => QuestIs::None,
                "active" => QuestIs::Active,
                "stage" => {
                    let stage = args.whole("the number of a stage")?;
                    QuestIs::Stage(stage.try_into().context("no stage has this number")?)
                }
                "done" => QuestIs::Done,
                "failed" => QuestIs::Failed,
                other => bail!("a quest is never {other:?}"),
            };
            Condition::Quest(key, state)
        }
        "their_item" => Condition::TheirItem(args.word("an item template")?.to_owned()),
        "their_gold" => Condition::TheirGold(args.whole("gold")?.into()),
        "chat" => Condition::Chat(args.remaining("a part of a line")?),
        "log" => Condition::Log(args.remaining("a part of a message")?),
        "refused" => Condition::Refused(args.remaining("a part of the reason")?),
        "friend" => Condition::Friend(args.word("a player name")?.to_owned()),
        "friend_online" => Condition::FriendOnline(args.word("a player name")?.to_owned()),
        "ignored" => Condition::Ignored(args.word("a player name")?.to_owned()),
        "party" => Condition::Party(args.optional_word()),
        "guild" => Condition::Guild(args.remaining("a name").ok()),
        "party_invite" => Condition::PartyInvite,
        "guild_invite" => Condition::GuildInvite,
        "trade" => Condition::Trade(match args.word("a state of the trade")? {
            "invited" => TradeState::Invited,
            "open" => TradeState::Open,
            "i_confirmed" => TradeState::IConfirmed,
            "they_confirmed" => TradeState::TheyConfirmed,
            "cleared" => TradeState::Cleared,
            "completed" => TradeState::Completed,
            "cancelled" => TradeState::Cancelled,
            other => bail!("a trade is never {other:?}"),
        }),
        "near" => Condition::Near {
            x: args.number("x")?,
            z: args.number("z")?,
            radius: args.optional_number("a radius")?.unwrap_or(0.5),
        },
        _ => {
            let (what, above) = if let Some(what) = name.strip_suffix("_above") {
                (what, true)
            } else if let Some(what) = name.strip_suffix("_below") {
                (what, false)
            } else {
                bail!("unknown condition {name:?}")
            };
            let what = match what {
                "hp" => Number::Health,
                "mana" => Number::Mana,
                "attack" => Number::Attack,
                "defense" => Number::Defense,
                "gold" => Number::Gold,
                "xp" => Number::Xp,
                _ => bail!("unknown condition {name:?}"),
            };
            let limit = args.whole("a number")?.into();
            Condition::Number { what, above, limit }
        }
    })
}

fn key(name: &str) -> Result<KeyCode> {
    Ok(match name.to_ascii_lowercase().as_str() {
        "w" => KeyCode::KeyW,
        "a" => KeyCode::KeyA,
        "s" => KeyCode::KeyS,
        "d" => KeyCode::KeyD,
        "f" => KeyCode::KeyF,
        "e" => KeyCode::KeyE,
        "i" => KeyCode::KeyI,
        "h" => KeyCode::KeyH,
        "r" => KeyCode::KeyR,
        "o" => KeyCode::KeyO,
        "l" => KeyCode::KeyL,
        "space" => KeyCode::Space,
        "m" => KeyCode::KeyM,
        "n" => KeyCode::KeyN,
        "1" => KeyCode::Digit1,
        "2" => KeyCode::Digit2,
        "3" => KeyCode::Digit3,
        "4" => KeyCode::Digit4,
        "5" => KeyCode::Digit5,
        "6" => KeyCode::Digit6,
        "7" => KeyCode::Digit7,
        "8" => KeyCode::Digit8,
        "9" => KeyCode::Digit9,
        "enter" => KeyCode::Enter,
        "g" => KeyCode::KeyG,
        "ctrl" => KeyCode::ControlLeft,
        "tab" => KeyCode::Tab,
        "esc" => KeyCode::Escape,
        "f3" => KeyCode::F3,
        "f4" => KeyCode::F4,
        "f6" => KeyCode::F6,
        other => bail!("unknown key {other:?}"),
    })
}

/// Replaces `${name}`.
fn substitute(text: &str, variables: &HashMap<String, String>) -> Result<String> {
    let mut out = String::new();
    let mut rest = text;
    while let Some((before, after)) = rest.split_once("${") {
        let (name, after) = after.split_once('}').context("`${` without `}`")?;
        out += before;
        out += variables
            .get(name)
            .with_context(|| format!("variable {name:?} is not set; use --var {name}=VALUE"))?;
        rest = after;
    }
    Ok(out + rest)
}

/// `stop`, or `NAME [carried] [at X Z] [target X Z]`.
fn vfx(args: &mut Args) -> Result<VfxStep> {
    let name = args.word("the name of an effect, or stop")?;
    if name == "stop" {
        return Ok(VfxStep::Stop);
    }
    // Its name as its file says, or its id. After a colon comes one of its variants.
    let plain = |c: char| c.is_alphanumeric() || c == '_' || c == '-';
    let (effect, variant) = name.split_once(':').unwrap_or((name, "x"));
    ensure!(
        !effect.is_empty() && !variant.is_empty() && effect.chars().chain(variant.chars()).all(plain),
        "{name:?} is not the name of an effect: what a file in assets/vfx has as its \"name\", and :VARIANT for one of its variants"
    );
    let (mut at, mut target, mut carried) = (None, None, false);
    while let Some(word) = args.next() {
        if word == "carried" {
            ensure!(!carried, "`carried` is there twice");
            carried = true;
            continue;
        }
        let place = match word {
            "at" => &mut at,
            "target" => &mut target,
            other => bail!("expected carried, at X Z or target X Z, not {other:?}"),
        };
        ensure!(place.is_none(), "`{word}` is there twice");
        *place = Some([args.number("x")?, args.number("z")?]);
    }
    ensure!(
        !(carried && at.is_some()),
        "an effect that the player carries is where the player is: leave out `at`"
    );
    Ok(VfxStep::Play {
        name: name.to_owned(),
        at,
        target,
        carried,
    })
}

struct Args<'a> {
    rest: &'a [&'a str],
}

impl<'a> Args<'a> {
    fn next(&mut self) -> Option<&'a str> {
        let (first, rest) = self.rest.split_first()?;
        self.rest = rest;
        Some(first)
    }

    fn word(&mut self, what: &str) -> Result<&'a str> {
        self.next().with_context(|| format!("expected {what}"))
    }

    /// The next word unless it is a number.
    fn optional_word(&mut self) -> Option<String> {
        let next = self.rest.first()?;
        if next.parse::<f32>().is_ok() {
            return None;
        }
        self.next().map(str::to_owned)
    }

    fn remaining(&mut self, what: &str) -> Result<String> {
        ensure!(!self.rest.is_empty(), "expected {what}");
        Ok(std::mem::take(&mut self.rest).join(" "))
    }

    fn number(&mut self, what: &str) -> Result<f32> {
        let word = self.word(what)?;
        let number: f32 = word
            .parse()
            .with_context(|| format!("{word:?} is not a number ({what})"))?;
        ensure!(number.is_finite(), "{word:?} is not a number ({what})");
        Ok(number)
    }

    fn optional_number(&mut self, what: &str) -> Result<Option<f32>> {
        if self.rest.is_empty() {
            return Ok(None);
        }
        self.number(what).map(Some)
    }

    fn whole(&mut self, what: &str) -> Result<u32> {
        let word = self.word(what)?;
        word.parse()
            .with_context(|| format!("{word:?} is not a whole number ({what})"))
    }

    fn small(&mut self, what: &str) -> Result<u8> {
        let number = self.whole(what)?;
        number
            .try_into()
            .with_context(|| format!("{number} is too large ({what})"))
    }

    fn optional_small(&mut self, what: &str) -> Result<Option<u8>> {
        if self.rest.is_empty() {
            return Ok(None);
        }
        self.small(what).map(Some)
    }

    fn seconds(&mut self) -> Result<Duration> {
        let seconds = self.number("seconds")?;
        Duration::try_from_secs_f32(seconds).context("seconds must not be negative")
    }

    fn finish(self) -> Result<()> {
        ensure!(self.rest.is_empty(), "too much: {:?}", self.rest.join(" "));
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn steps(text: &str) -> Vec<Step> {
        let script = parse(text, &HashMap::new()).unwrap();
        script.steps.into_iter().map(|s| s.step).collect()
    }

    #[test]
    fn effects_are_played_by_name() {
        let play = |name: &str, at, target| {
            Step::Vfx(VfxStep::Play {
                name: name.into(),
                at,
                target,
                carried: false,
            })
        };
        assert_eq!(
            steps(
                "vfx holy_wave\nvfx explosion at 1 -2.5 target 9 4\n\
                 vfx explosion target 9 4\nvfx sword-trail2 target 1 2 at 3 4 # both\nvfx stop"
            ),
            vec![
                play("holy_wave", None, None),
                play("explosion", Some([1.0, -2.5]), Some([9.0, 4.0])),
                play("explosion", None, Some([9.0, 4.0])),
                play("sword-trail2", Some([3.0, 4.0]), Some([1.0, 2.0])),
                Step::Vfx(VfxStep::Stop),
            ]
        );
        assert_eq!(
            steps("vfx charge carried target 9 4"),
            vec![Step::Vfx(VfxStep::Play {
                name: "charge".into(),
                at: None,
                target: Some([9.0, 4.0]),
                carried: true,
            })]
        );
        assert!(parse("vfx charge carried at 1 2", &HashMap::new()).is_err());
    }

    fn error(text: &str) -> String {
        format!("{:#}", parse(text, &HashMap::new()).unwrap_err())
    }

    #[test]
    fn reads_steps_comments_and_timeouts() {
        let text = "# a comment\n\nlogin Alice secret123\ntimeout 5\n  wait 1.5 # rest\n\
                    overall_timeout 60\nscreenshot shots/a b.png\n";
        let script = parse(text, &HashMap::new()).unwrap();
        assert_eq!(script.overall_timeout, Duration::from_secs(60));
        assert_eq!(script.steps.len(), 3);
        assert_eq!(script.steps[0].timeout, DEFAULT_STEP_TIMEOUT);
        assert_eq!(script.steps[1].timeout, Duration::from_secs(5));
        assert_eq!(script.steps[1].line, 5);
        assert_eq!(
            script.steps[1].step,
            Step::Wait(Duration::from_millis(1500))
        );
        let path = PathBuf::from("shots/a b.png");
        assert_eq!(script.steps[2].step, Step::Screenshot(path));
    }

    #[test]
    fn copy_asset_takes_two_paths_under_the_assets() {
        assert_eq!(
            steps("copy_asset models/textures/a.png models\\textures\\b.png"),
            [Step::CopyAsset(
                "models/textures/a.png".into(),
                "models/textures/b.png".into()
            )]
        );
        for wrong in [
            "copy_asset a.png",
            "copy_asset a.png ../b.png",
            "copy_asset C:/a.png b.png",
            "copy_asset /a.png b.png",
            "copy_asset a.png b.png c.png",
        ] {
            assert!(parse(wrong, &HashMap::new()).is_err(), "{wrong}");
        }
    }

    #[test]
    fn optional_arguments() {
        let monster = |key: Option<&str>, stop| Step::WalkToEntity {
            who: Who::NearestMonster(key.map(str::to_owned)),
            stop,
        };
        assert_eq!(
            steps("walk_to_monster\nwalk_to_monster 3\nwalk_to_monster wolf 4"),
            [
                monster(None, 1.8),
                monster(None, 3.0),
                monster(Some("wolf"), 4.0)
            ]
        );
        assert_eq!(
            steps("wait_until not player Bob 3"),
            [Step::WaitUntil(Condition::Not(Box::new(
                Condition::Player("Bob".into(), Some(3.0))
            )))]
        );
    }

    #[test]
    fn places_are_counted_from_the_origin() {
        let moved = "walk_to 1 2\norigin 140 1464\nwalk_to 1 2\neye 1 5 2 3 6 4\n\
                     wait_until near 1 2 3\norigin 0 0\nwalk_to 1 2";
        let plain = "walk_to 1 2\nwalk_to 141 1466\neye 141 5 1466 143 6 1468\n\
                     wait_until near 141 1466 3\nwalk_to 1 2";
        assert_eq!(steps(moved), steps(plain));
        assert!(parse("origin 140", &HashMap::new()).is_err());
    }

    #[test]
    fn steps_about_other_players() {
        let bob = || "Bob".to_owned();
        assert_eq!(
            steps(
                "trade offer wolf_pelt\ntrade gold 12\nwhisper Bob see you\n\
                 guild create Red Lanterns\nparty invite Bob\nskill 3\nparty accept"
            ),
            [
                Step::TradeItem {
                    template: "wolf_pelt".into(),
                    offered: true
                },
                Step::TradeGold(12),
                Step::Say(ChatChannel::Whisper { to: bob() }, "see you".into()),
                Step::Social(SocialRequest::GuildCreate {
                    name: "Red Lanterns".into()
                }),
                Step::Social(SocialRequest::PartyInvite { name: bob() }),
                Step::Skill(3),
                Step::AnswerParty(true),
            ]
        );
        assert_eq!(
            steps("wait_until gold_above 5\nexpect not chat Bob: hi there"),
            [
                Step::WaitUntil(Condition::Number {
                    what: Number::Gold,
                    above: true,
                    limit: 5
                }),
                Step::Expect(Condition::Not(Box::new(Condition::Chat(
                    "Bob: hi there".into()
                )))),
            ]
        );
    }

    #[test]
    fn steps_of_a_conversation() {
        let option = "What is in it for me?".to_owned();
        assert_eq!(
            steps(
                "walk_to_person baker\ntalk baker\ncontinue\nchoose What is in it for me?\n\
                 leave_talk\nexpect option What is in it for me?\nexpect quest wolves stage 10\n\
                 expect not quest wolves done"
            ),
            [
                Step::WalkToEntity {
                    who: Who::Somebody("baker".into()),
                    stop: 2.5
                },
                Step::Talk("baker".into()),
                Step::TalkOn,
                Step::Choose(option.clone()),
                Step::LeaveTalk,
                Step::Expect(Condition::Option(Some(option))),
                Step::Expect(Condition::Quest("wolves".into(), QuestIs::Stage(10))),
                Step::Expect(Condition::Not(Box::new(Condition::Quest(
                    "wolves".into(),
                    QuestIs::Done
                )))),
            ]
        );
        assert!(error("expect quest wolves stage 70000").contains("no stage"));
        assert!(error("expect quest wolves half").contains("never"));
    }

    #[test]
    fn steps_of_a_film() {
        let s = steps(
            "film_rate 60\ninterface off\nstand_still_at off\npose 0 1 2 3 4 5 6\n\
             pose 2.5 1 2 4 4 5 6 40\nfilm a b.mkv\nat 1.5\ntime_to 12 1\nhour_at 3 5.5\n\
             weather_to rain 2\nweather_to fair 1 0.5\n\
             front_to 190 8\ncloud_speed 870\ncloud_speed off\nfilm_end\nfly\nfly_end",
        );
        let pose = |at, z, fov| {
            Step::Pose(Pose {
                at,
                from: [1.0, 2.0, z].into(),
                to: [4.0, 5.0, 6.0].into(),
                fov,
            })
        };
        let weather = |state, seconds, wet| Step::WeatherTo {
            state,
            time: Duration::from_secs(seconds),
            wet,
        };
        assert_eq!(
            s,
            [
                Step::FilmRate(Some(60)),
                Step::Interface(false),
                Step::StandStillAt(None),
                pose(0.0, 3.0, 60.0),
                pose(2.5, 4.0, 40.0),
                Step::Fly(Some("a b.mkv".into())),
                Step::At(Duration::from_millis(1500)),
                Step::TimeTo(12.0, Duration::from_secs(1)),
                Step::HourAt(3.0, 5.5),
                weather(State::Rain, 2, None),
                weather(State::Fair, 1, Some(0.5)),
                Step::FrontTo {
                    since: 190.0,
                    time: Duration::from_secs(8),
                },
                Step::CloudSpeed(Some(870.0)),
                Step::CloudSpeed(None),
                Step::FlyEnd,
                Step::Fly(None),
                Step::FlyEnd,
            ]
        );
    }

    #[test]
    fn loops_know_both_ends() {
        let s = steps("repeat_until item x\nrepeat_until dead\nwait 1\nend\nkill\nend\nexit");
        assert!(matches!(s[0], Step::RepeatUntil { end: 5, .. }));
        assert!(matches!(s[1], Step::RepeatUntil { end: 3, .. }));
        assert_eq!(s[3], Step::End { start: 1 });
        assert_eq!(s[5], Step::End { start: 0 });
        assert!(error("repeat_until dead\nwait 1").contains("without `end`"));
        assert!(error("end").contains("without `repeat_until`"));
    }

    #[test]
    fn it_is_known_whether_a_script_logs_in() {
        let logs_in = |text| parse(text, &HashMap::new()).unwrap().logs_in();
        assert!(logs_in("wait 1\nlogin a b") && logs_in("try_login a b"));
        assert!(!logs_in("wait_until in_world"));
    }

    #[test]
    fn variables() {
        let text = "set name Alice\nlogin ${name} pw${name}1\n";
        let login = |name: &str| Step::Login {
            username: name.into(),
            password: format!("pw{name}1"),
        };
        assert_eq!(steps(text), [login("Alice")]);
        let given = HashMap::from([("name".to_owned(), "Bob".to_owned())]);
        assert_eq!(parse(text, &given).unwrap().steps[0].step, login("Bob"));
        assert!(error("login ${who} x").contains("--var who=VALUE"));
    }

    #[test]
    fn mistakes_name_the_line() {
        for (text, expected) in [
            ("wait 1\ndance", "script line 2: dance"),
            ("walk_to 1", "expected z"),
            ("walk_to 1 north", "not a number"),
            ("wait NaN", "not a number"),
            ("wait -1", "negative"),
            ("exit now", "too much"),
            ("wait_until rain", "unknown condition"),
            ("hold q 1", "unknown key"),
            ("trade eat", "cannot trade"),
            ("camera_options 9", "the height is"),
            ("camera_stage feet", "no stage"),
            ("eye up", "a place or off"),
            ("eye 1 2 3 4 5", "where it looks"),
            ("eye 1 2 3 1 2 3", "look at itself"),
            ("camera_options 1 20", "the field of view"),
            ("menu save", "the menu has no"),
            ("panel sound", "no panel"),
            ("graphics_interface glide", "no graphics interface"),
            ("effect bloom on", "no effect"),
            ("effect fog high", "on or off"),
            ("effect ambient_occlusion on", "off, low or high"),
            ("effect surface_detail on", "off, normal_maps or"),
            ("effect grass on", "off, low, medium or"),
            ("time teatime", "not world, noon, dusk"),
            ("time hour 25", "from 0 to 24"),
            ("effect night_brightness 101", "from 0 to 100"),
            ("effect view_distance 80", "near, normal or far"),
            ("effect samples 3", "1, 2 or 4"),
            ("effect render_scale 40", "from 50 to 100"),
            ("effect lighting off", "low, medium or high"),
            ("effect water deep", "off, low, medium or high"),
            ("stand_still_at noon", "number"),
            ("vfx", "the name of an effect"),
            ("vfx ../secret", "not the name of an effect"),
            ("vfx explosion.vfx", "not the name of an effect"),
            ("vfx explosion 3 4", "at X Z or target X Z"),
            ("vfx explosion at 3", "expected z"),
            ("vfx explosion target here 4", "not a number"),
            ("vfx explosion at 1 2 at 3 4", "`at` is there twice"),
            ("vfx stop now", "too much"),
            ("film_rate fast", "off or 1 to 240"),
            ("film", "a file name"),
            ("interface gone", "on or off"),
            ("pose 1 2 3", "where it looks"),
            ("time_to 25 1", "from 0 to 24"),
            ("hour_at 3 25", "from 0 to 24"),
            ("time_to 12", "expected seconds"),
            ("weather_to automatic 1", "not a weather"),
            ("front_to 190", "expected seconds"),
            ("cloud_speed 1501", "not off or 0 to 1500"),
            ("weather_to rain 1 2", "from 0 to 1 wet"),
            ("effect clouds flat", "off, low, medium or high"),
            ("effect rain on", "off, low, medium or high"),
            ("effect lightning on", "full, soft or off"),
            ("weather snow", "not automatic, clear"),
            ("weather_front fair snow 3", "not next, off"),
            ("weather_front fair rain", "seconds since it began"),
            ("weather_speed 900", "expected 1 to 60"),
            ("weather_time noon", "number or running"),
            ("weather_change now", "instant or slow"),
            ("lightning -5 0", "no strike"),
            ("lightning 500", "expected a direction"),
            ("effect light_shadows 3", "0, 2, 4, 8, 16 or 32"),
            ("effect shadows off", "old, low, medium or"),
            ("effect textures low", "full, half or quarter"),
            ("friend eat Bob", "cannot friend"),
            ("skill 999", "too large"),
            ("wait_until trade lost", "never"),
            ("say loud hello", "no channel"),
            ("character 1x", "not allowed"),
            ("# nothing", "no steps"),
        ] {
            let error = error(text);
            assert!(error.contains(expected), "{text}: {error}");
        }
    }

    #[test]
    fn effects_are_switched_one_by_one_or_all_at_once() {
        let mut graphics = Graphics::default();
        for (name, value) in [
            ("sky_light", "off"),
            ("ambient_occlusion", "off"),
            ("surface_detail", "off"),
            ("tone_mapping", "off"),
            ("fog", "off"),
        ] {
            assert_ne!(graphics.effects, Effects::NONE);
            effect(name, value).unwrap().apply(&mut graphics);
        }
        assert_eq!(graphics.effects, Effects::NONE);
        effect("all", "on").unwrap().apply(&mut graphics);
        assert_eq!(graphics, Graphics::default());
        let low = effect("ambient_occlusion", "low").unwrap();
        low.apply(&mut graphics);
        assert_eq!(graphics.effects.ambient_occlusion, AmbientOcclusion::Low);
        let flat = effect("surface_detail", "normal_maps").unwrap();
        flat.apply(&mut graphics);
        assert_eq!(graphics.effects.surface_detail, SurfaceDetail::NormalMaps);
        effect("grass", "low").unwrap().apply(&mut graphics);
        assert_eq!(graphics.grass, GrassLevel::Low);
        for (name, value) in [
            ("sky", "off"),
            ("shadows", "old"),
            ("textures", "half"),
            ("glow", "off"),
            ("particles", "off"),
            ("smoke_lights", "on"),
            ("samples", "1"),
            ("render_scale", "75"),
        ] {
            effect(name, value).unwrap().apply(&mut graphics);
        }
        let old = SceneOptions {
            sky: false,
            shadows: ShadowLevel::Old,
            textures: TextureLevel::Half,
            glow: false,
            particles: false,
            smoke_lights: true,
            samples: 1,
            render_scale: 75,
            ..SceneOptions::default()
        };
        assert_eq!(graphics.scene, old);
    }
}
