//! The editor of the game. For now it has one workspace: the screens of the
//! interface. `mmo-editor --help` lists the options; `README.md` describes
//! how to use it.

mod edit;
mod workspace;

use std::path::{Path, PathBuf};
use std::process::ExitCode;

use anyhow::Context as _;
use clap::Parser;
use engine::{App, AppConfig, Context, ScreenshotError};
use interface::{file, hud, skin};

use workspace::Workspace;

/// Frames to wait before a picture: egui needs some to measure its panels.
const FRAMES_BEFORE_PICTURE: u32 = 8;

#[derive(Parser)]
#[command(about = "The editor of the game")]
struct Options {
    /// The screen to edit [default: assets/ui/hud.json, found in the working
    /// directory, next to the program or up to three folders above it]
    #[arg(long, value_name = "FILE")]
    screen: Option<PathBuf>,
    /// Window size, as WIDTHxHEIGHT.
    #[arg(long, default_value = "1920x1080", value_parser = parse_size)]
    size: (u32, u32),
    /// Choose this element at the start, by its reference without the name
    /// of the screen: own/health
    #[arg(long, value_name = "REFERENCE")]
    select: Option<String>,
    /// Save a picture of the editor to this file and end, without ever
    /// showing a window. For automated checks.
    #[arg(long, value_name = "FILE")]
    picture: Option<PathBuf>,
}

fn parse_size(text: &str) -> Result<(u32, u32), String> {
    let parts = text.split_once(['x', 'X']);
    let size = parts.and_then(|(w, h)| Some((w.parse().ok()?, h.parse().ok()?)));
    size.filter(|&(w, h)| w >= 640 && h >= 360)
        .ok_or_else(|| format!("\"{text}\" is not a size like 1920x1080 (at least 640x360)"))
}

struct Editor {
    workspace: Workspace,
    picture: Option<PathBuf>,
    frames: u32,
    picture_result: Option<Result<(), ScreenshotError>>,
    title: String,
}

impl App for Editor {
    fn frame(&mut self, ctx: &mut Context) {
        let egui = ctx.egui();
        fit(&egui);
        self.workspace.show(&egui);
        let title = self.workspace.title();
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
    // Where there is no file yet, it is made at the first save, beside the
    // other files of the game.
    let path = match options.screen {
        Some(path) => path,
        None => match file::locate(hud::FILE) {
            Some(path) => path,
            None => {
                let assets = file::locate("assets")
                    .context("cannot find the assets directory; give the file with --screen")?;
                assets.join("ui").join("hud.json")
            }
        },
    };
    let (screen, note) = if path.exists() {
        let screen = file::load(&path).map_err(anyhow::Error::msg)?;
        (screen, format!("Opened {}.", path.display()))
    } else {
        let note = format!("{} does not exist yet; saving makes it.", path.display());
        (hud::built_in(), note)
    };
    let mut workspace = Workspace::new(path, screen, note);
    if let Some(reference) = options.select {
        anyhow::ensure!(
            workspace.doc.screen.find(&reference).is_some(),
            "the screen has no element \"{reference}\""
        );
        workspace.doc.selected = Some(reference);
    }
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
