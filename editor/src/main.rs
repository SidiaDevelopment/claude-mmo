//! The editor of the game. It has two workspaces: the screens of the
//! interface, and the stories. `mmo-editor --help` lists the options; `README.md` describes
//! how to use it.

mod canvas;
mod edit;
mod editing;
mod fields;
mod icons;
mod preview;
mod stories;
mod styling;
mod tree;
mod workspace;

use std::path::{Path, PathBuf};
use std::process::ExitCode;

use anyhow::Context as _;
use clap::Parser;
use engine::{App, AppConfig, Context, ScreenshotError};
use interface::style::Sort;
use interface::{file, skin};

use stories::Stories;
use workspace::Workspace;

/// Frames to wait before a picture: egui needs some to measure its panels.
const FRAMES_BEFORE_PICTURE: u32 = 8;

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
    #[command(flatten)]
    stories: stories::StoryOptions,
}

fn parse_size(text: &str) -> Result<(u32, u32), String> {
    let parts = text.split_once(['x', 'X']);
    let size = parts.and_then(|(w, h)| Some((w.parse().ok()?, h.parse().ok()?)));
    size.filter(|&(w, h)| w >= 640 && h >= 360)
        .ok_or_else(|| format!("\"{text}\" is not a size like 1920x1080 (at least 640x360)"))
}

struct Editor {
    workspace: Workspace,
    /// Made when it is first shown: only then is the game data read.
    stories: Option<Stories>,
    in_stories: bool,
    picture: Option<PathBuf>,
    frames: u32,
    picture_result: Option<Result<(), ScreenshotError>>,
    title: String,
}

impl App for Editor {
    fn frame(&mut self, ctx: &mut Context) {
        let egui = ctx.egui();
        fit(&egui);
        let title = match &mut self.stories {
            Some(stories) if self.in_stories => {
                stories.show(&egui);
                if stories.leave {
                    ctx.exit();
                }
                stories.title()
            }
            _ => {
                self.workspace.show(&egui);
                self.workspace.title()
            }
        };
        if let Some(to_stories) = stories::take_switch(&egui) {
            self.in_stories = to_stories;
            self.stories.get_or_insert_with(Stories::default);
        }
        if title != self.title {
            ctx.set_window_title(&title);
            self.title = title;
        }
        self.frames += 1;
        if self.frames == FRAMES_BEFORE_PICTURE {
            if let Some(path) = &self.picture {
                ctx.save_screenshot(path);
            }
        }
    }

    fn screenshot_saved(
        &mut self,
        ctx: &mut Context,
        _path: &Path,
        result: Result<(), ScreenshotError>,
    ) {
        self.picture_result = Some(result);
        ctx.exit();
    }

    /// Stories that are not saved are asked about first.
    fn close_requested(&mut self, _ctx: &mut Context) -> bool {
        let may = self.stories.as_mut().is_none_or(Stories::may_close);
        self.in_stories |= !may;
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
    let folder = match options.folder {
        Some(folder) => folder,
        None => {
            let assets = file::locate("assets")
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
    if let Some(reference) = options.select {
        let doc = &mut workspace.editing().doc;
        anyhow::ensure!(
            doc.screen.find(&reference).is_some(),
            "the screen has no element \"{reference}\""
        );
        doc.selected = Some(reference);
    }
    if let Some(wanted) = options.style {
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
    let stories = options
        .stories
        .wanted()
        .then(|| Stories::new(&options.stories));
    let stories = stories.transpose().map_err(anyhow::Error::msg)?;
    let hidden = options.picture.is_some();
    let config = AppConfig {
        title: workspace.title(),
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
            title: workspace.title(),
            workspace,
            in_stories: stories.is_some(),
            stories,
            picture: options.picture,
            frames: 0,
            picture_result: None,
        })
    })?;
    match editor.picture_result {
        Some(Err(error)) => anyhow::bail!("the picture could not be saved: {error}"),
        None if editor.picture.is_some() => {
            anyhow::bail!("the window was closed before the picture was taken")
        }
        _ => Ok(()),
    }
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
