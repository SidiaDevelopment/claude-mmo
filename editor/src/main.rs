//! The editor of the game. It has three workspaces: the screens of
//! the interface, the effects, and the stories. `mmo-editor --help` lists the
//! options; `README.md` describes how to use it.

mod canvas;
mod edit;
mod editing;
mod effects;
mod fields;
mod icons;
mod preview;
mod shots;
mod stories;
mod styling;
mod switch;
mod tree;
mod workspace;

use std::path::{Path, PathBuf};
use std::process::ExitCode;

use anyhow::Context as _;
use clap::Parser;
use engine::{App, AppConfig, Context, ScreenshotError};
use interface::style::Sort;
use interface::{file, skin};

use effects::{Effects, Orbit, Preset, Start};
use shots::Shots;
use stories::Stories;
use switch::Shown;
use workspace::Workspace;

#[derive(Parser)]
#[command(about = "The editor of the game")]
struct Options {
    /// The folder of the screens [default: assets/ui, found in the working
    /// directory, next to the program or up to three folders above it]
    #[arg(long, value_name = "FOLDER")]
    folder: Option<PathBuf>,
    /// The screen to open: hud, or the name of a panel.
    #[arg(long, value_name = "NAME", default_value = "hud")]
    screen: String,
    /// Write all screens again as the editor saves them, and end.
    #[arg(long)]
    tidy: bool,
    /// Start with the outlines of all elements shown.
    #[arg(long)]
    outlines: bool,
    /// Window size, as WIDTHxHEIGHT.
    #[arg(long, default_value = "1920x1080", value_parser = parse_size)]
    size: (u32, u32),
    /// Choose this element at the start, by its reference without the name
    /// of the screen: own/health
    #[arg(long, value_name = "REFERENCE")]
    select: Option<String>,
    /// Start on the styles page with this style, as SORT/NAME: button/main,
    /// frame/panel, bar/default, divider/default
    #[arg(long, value_name = "SORT/NAME")]
    style: Option<String>,
    /// Save a picture of the editor to this file and end, without ever
    /// showing a window. For automated checks.
    #[arg(long, value_name = "FILE")]
    picture: Option<PathBuf>,
    /// Start in the effects workspace with this effect: the name of its
    /// file without .vfx
    #[arg(long, value_name = "NAME")]
    effect: Option<String>,
    /// Set a variable of the effect, as the panel would: size=1.5, or
    /// flame=0.2,0.5,1 for a colour. May be given several times.
    #[arg(long = "set", value_name = "NAME=VALUE")]
    set: Vec<String>,
    /// The folder of the effects [default: vfx in the assets]. Their
    /// pictures are in its folder "pictures".
    #[arg(long, value_name = "FOLDER")]
    effects_folder: Option<PathBuf>,
    /// Show the effect standing at this time, in seconds after its beginning
    /// [default with --picture: the middle of the effect]
    #[arg(long, value_name = "SECONDS", value_parser = shots::parse_time)]
    at: Option<f64>,
    /// Save one picture of the effect at each of these times into the folder
    /// of --pictures, as NAME_SECONDS.png, and end, without ever showing a
    /// window: 0.2,0.5,1.0
    #[arg(long, value_name = "SECONDS,...", value_delimiter = ',', value_parser = shots::parse_time)]
    times: Vec<f64>,
    /// The folder for the pictures of --times.
    #[arg(long, value_name = "FOLDER")]
    pictures: Option<PathBuf>,
    /// Effects: hide all panels, so that a picture is only the scene.
    #[arg(long)]
    bare: bool,
    /// Effects: daylight instead of dusk.
    #[arg(long)]
    day: bool,
    /// Effects: without the shake of the camera.
    #[arg(long)]
    no_shake: bool,
    /// Effects: show only the layer of this name.
    #[arg(long, value_name = "LAYER")]
    solo: Option<String>,
    /// Effects: near shows the caster, mid 8 m around it, far the caster,
    /// the target and 20 m around them.
    #[arg(long, value_name = "near|mid|far", default_value = "near", value_parser = Preset::parse)]
    view: Preset,
    /// Effects: metres from the camera to what it looks at [default: so far
    /// that the view fits]
    #[arg(long, value_name = "M")]
    distance: Option<f32>,
    /// Effects: degrees by which the camera is above the horizon.
    #[arg(long, value_name = "DEG", allow_negative_numbers = true)]
    pitch: Option<f32>,
    /// Effects: degrees around the caster; at 0 the camera is in front of it.
    #[arg(long, value_name = "DEG", allow_negative_numbers = true)]
    angle: Option<f32>,
    /// Effects: what the camera looks at, in metres. The caster stands at
    /// 0,0,0 and looks along +Z, the target is at 0,0,12.
    #[arg(long, value_name = "X,Y,Z", value_parser = shots::parse_place, allow_hyphen_values = true)]
    look_at: Option<[f32; 3]>,
    #[command(flatten)]
    stories: stories::StoryOptions,
}

impl Options {
    /// The camera of the effects workspace.
    fn orbit(&self) -> Result<Orbit, String> {
        let mut orbit = Orbit::of(self.view);
        if let Some(distance) = self.distance {
            let sound = distance.is_finite() && (0.2..=900.0).contains(&distance);
            if !sound {
                return Err(format!("--distance {distance} is not from 0.2 to 900"));
            }
            orbit.distance = Some(distance);
        }
        if let Some(pitch) = self.pitch {
            if !(-89.0..=89.0).contains(&pitch) {
                return Err(format!("--pitch {pitch} is not from -89 to 89"));
            }
            orbit.pitch = pitch;
        }
        if let Some(angle) = self.angle {
            if !angle.is_finite() {
                return Err("--angle is not a number".into());
            }
            orbit.angle = angle.rem_euclid(360.0);
        }
        if let Some(place) = self.look_at {
            orbit.look_at = place.into();
        }
        Ok(orbit)
    }
}

fn parse_size(text: &str) -> Result<(u32, u32), String> {
    let parts = text.split_once(['x', 'X']);
    let size = parts.and_then(|(w, h)| Some((w.parse().ok()?, h.parse().ok()?)));
    size.filter(|&(w, h)| w >= 640 && h >= 360)
        .ok_or_else(|| format!("\"{text}\" is not a size like 1920x1080 (at least 640x360)"))
}

struct Editor {
    workspace: Workspace,
    /// Made when it is first shown: only then is its folder read.
    effects: Option<Effects>,
    /// How to make it; taken when it is made.
    start: Option<Start>,
    /// Made when it is first shown: only then is the game data read.
    stories: Option<Stories>,
    shown: Shown,
    shots: Shots,
    frames: u32,
    title: String,
}

impl Editor {
    /// The effects workspace, made if it was not yet.
    fn effects(&mut self) -> Option<&mut Effects> {
        if let Some(start) = self.start.take() {
            match Effects::new(start) {
                Ok(effects) => self.effects = Some(effects),
                // Only what the command line asks for can fail, and that was
                // tried before the window was made.
                Err(error) => eprintln!("FAILED: {error}"),
            }
        }
        self.effects.as_mut()
    }
}

impl App for Editor {
    fn frame(&mut self, ctx: &mut Context) {
        let egui = ctx.egui();
        fit(&egui);
        self.frames += 1;
        let frames = self.frames;
        let mut title = None;
        match self.shown {
            Shown::Interface => {
                self.workspace.show(&egui);
                title = Some(self.workspace.title());
            }
            Shown::Effects => {
                let mut shots = std::mem::take(&mut self.shots);
                match self.effects() {
                    Some(effects) => {
                        if let Some(time) = shots.time_to_show(effects.length()) {
                            effects.stand_at(time);
                        }
                        effects.frame(ctx);
                        title = Some(effects.title());
                    }
                    None => self.shown = Shown::Interface,
                }
                self.shots = shots;
            }
            Shown::Stories => {
                let stories = self.stories.get_or_insert_with(Stories::default);
                stories.show(&egui);
                title = Some(stories.title());
                if stories.leave {
                    ctx.exit();
                }
            }
        }
        if let Some(shown) = switch::take(&egui) {
            self.shown = shown;
        }
        if let Some(title) = title.filter(|title| *title != self.title) {
            ctx.set_window_title(&title);
            self.title = title;
        }
        if let Some(path) = self.shots.due(frames) {
            ctx.save_screenshot(path);
        }
    }

    fn screenshot_saved(
        &mut self,
        ctx: &mut Context,
        path: &Path,
        result: Result<(), ScreenshotError>,
    ) {
        if self.shots.saved(path, result) {
            ctx.exit();
        }
    }

    /// Stories that are not saved are asked about first.
    fn close_requested(&mut self, _ctx: &mut Context) -> bool {
        let may = self.stories.as_mut().is_none_or(Stories::may_close);
        if !may {
            self.shown = Shown::Stories;
        }
        may
    }
}

/// The editor's own texts grow with the window, so that they can be read on
/// a big monitor: as on a window 1080 pixels high, never smaller.
fn fit(ctx: &engine::egui::Context) {
    let pixels = ctx.content_rect().height() * ctx.pixels_per_point();
    if pixels < 1.0 {
        return;
    }
    let zoom = (pixels / 1080.0).clamp(1.0, 2.5) / ctx.native_pixels_per_point().unwrap_or(1.0);
    if (ctx.zoom_factor() - zoom).abs() > 0.002 {
        ctx.set_zoom_factor(zoom);
    }
}

fn run(options: Options) -> anyhow::Result<()> {
    let assets = file::locate("assets");
    let folder = match &options.folder {
        Some(folder) => folder.clone(),
        None => {
            let assets = assets
                .as_ref()
                .context("cannot find the assets directory; give the folder with --folder")?;
            assets.join("ui")
        }
    };
    let mut workspace = Workspace::new(folder);
    if options.tidy {
        let changed = workspace.tidy().context("cannot tidy the screens")?;
        println!("{changed} screens written again");
        return Ok(());
    }
    anyhow::ensure!(
        workspace.open(&options.screen),
        "there is no screen \"{}\"",
        options.screen
    );
    if let Some(reference) = options.select.clone() {
        let doc = &mut workspace.editing().doc;
        anyhow::ensure!(
            doc.screen.find(&reference).is_some(),
            "the screen has no element \"{reference}\""
        );
        doc.selected = Some(reference);
    }
    if let Some(wanted) = options.style.clone() {
        let (sort, name) = wanted.split_once('/').unwrap_or((&wanted, ""));
        let sort = match sort {
            "frame" => Sort::Frame,
            "divider" => Sort::Divider,
            _ => anyhow::bail!("\"{sort}\" is not frame or divider"),
        };
        anyhow::ensure!(
            workspace.styling.choose(sort, name),
            "there is no style \"{wanted}\""
        );
        workspace.styles_open = true;
    }
    workspace.shared.outlines = options.outlines;

    let in_effects = options.effect.is_some();
    let effects_only = [
        (options.at.is_some(), "--at"),
        (!options.times.is_empty(), "--times"),
        (options.bare, "--bare"),
        (options.solo.is_some(), "--solo"),
        (!options.set.is_empty(), "--set"),
    ];
    for (given, name) in effects_only {
        anyhow::ensure!(!given || in_effects, "{name} needs --effect");
    }
    let in_stories = options.stories.wanted();
    anyhow::ensure!(
        !(in_effects && in_stories),
        "--effect cannot be used with --story"
    );
    let stories = in_stories.then(|| Stories::new(&options.stories));
    let stories = stories.transpose().map_err(anyhow::Error::msg)?;
    let shots = Shots::plan(
        options.picture.clone(),
        options.pictures.clone(),
        &options.times,
        options.effect.as_deref(),
        options.at.is_some(),
    )
    .map_err(anyhow::Error::msg)?;
    let effects_folder = match &options.effects_folder {
        Some(folder) => folder.clone(),
        None => assets
            .clone()
            .unwrap_or_else(|| PathBuf::from("assets"))
            .join("vfx"),
    };
    // NAME:VARIANT is the effect with the settings of one of its variants.
    let named = options
        .effect
        .as_deref()
        .map(|name| name.split_once(':').unwrap_or((name, "")));
    let effect_name = named.map(|(name, _)| name.to_owned());
    let variant = named
        .map(|(_, variant)| variant.to_owned())
        .filter(|v| !v.is_empty());
    let start = Start {
        folder: effects_folder,
        assets,
        effect: effect_name.clone(),
        variant,
        settings: settings_of(&options.set)?,
        at: options.at,
        bare: options.bare,
        day: options.day,
        shake: !options.no_shake,
        orbit: options.orbit().map_err(anyhow::Error::msg)?,
        solo: options.solo.clone(),
    };
    // What the command line asks for is tried before there is a window.
    let (effects, start) = if in_effects {
        let effects = Effects::new(start).map_err(anyhow::Error::msg)?;
        let (errors, warnings) = effects.problems();
        for message in errors.iter().chain(&warnings) {
            println!("{message}");
        }
        (Some(effects), None)
    } else {
        (None, Some(start))
    };

    let hidden = shots.wanted();
    let (shown, title) = match (&effects, &stories) {
        (Some(effects), _) => (Shown::Effects, effects.title()),
        (None, Some(stories)) => (Shown::Stories, stories.title()),
        (None, None) => (Shown::Interface, workspace.title()),
    };
    let config = AppConfig {
        title: title.clone(),
        size: options.size,
        take_focus: !hidden,
        visible: !hidden,
        // The editor has nothing to play.
        sound: false,
        ..Default::default()
    };
    let editor = engine::run(config, |ctx| {
        skin::fonts(&ctx.egui());
        Ok(Editor {
            title,
            workspace,
            effects,
            start,
            stories,
            shown,
            shots,
            frames: 0,
        })
    })?;
    editor.shots.result().map_err(anyhow::Error::msg)
}

fn main() -> ExitCode {
    match run(Options::parse()) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("FAILED: {error:#}");
            ExitCode::FAILURE
        }
    }
}

/// What `--set NAME=VALUE` asks for.
fn settings_of(given: &[String]) -> anyhow::Result<vfx::Settings> {
    let mut settings = vfx::Settings::new();
    for entry in given {
        let wrong = || anyhow::anyhow!("--set {entry}: expected NAME=NUMBER or NAME=R,G,B");
        let (name, value) = entry.split_once('=').ok_or_else(wrong)?;
        let numbers: Result<Vec<f32>, _> = value.split(',').map(|n| n.trim().parse()).collect();
        let setting = match numbers.map_err(|_| wrong())?[..] {
            [number] => vfx::Setting::Number(number),
            [r, g, b] => vfx::Setting::Color([r, g, b]),
            _ => return Err(wrong()),
        };
        settings.insert(name.to_owned(), setting);
    }
    Ok(settings)
}
