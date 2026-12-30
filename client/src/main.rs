//! The game client. `mmo-client --help` lists the options; `README.md`
//! describes controls and scripts.

mod account;
mod ambience;
mod client;
mod controls;
mod fps;
mod game;
mod hearing;
mod net;
mod performance;
mod preferences;
mod script;
mod sea_sound;
mod showcase;
mod social;
mod sound;
mod stay;
mod text;
mod ui;
mod view;
mod weather_sound;

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::Arc;

use anyhow::Context as _;
use clap::Parser;
use engine::{App, AppConfig, Context, ScreenshotError};
use gamedata::GameData;
use netclient::TrustedCa;

use account::SavedAccount;
use client::Client;
use net::{Network, Servers};
use preferences::PreferencesFile;
use scenery::clock::TimeOfDay;
use scenery::weather::{Choice, State};
use script::{Runner, Script};
use stay::StayFile;

#[derive(Parser)]
#[command(about = "The game client")]
struct Options {
    /// Login server. The default is what `MMO_LOGIN_URL` was when the program
    /// was built, for a release; else the one on this computer.
    #[arg(long, default_value = option_env!("MMO_LOGIN_URL").unwrap_or("https://localhost:8443"))]
    login_url: String,
    /// Certificate authority to trust [default: certs/ca.pem, found like the
    /// data directory]
    #[arg(long)]
    ca: Option<PathBuf>,
    /// Connect to this gateway (host:port) instead of the one the login
    /// server names, for example to go through a network simulator.
    #[arg(long)]
    gateway: Option<String>,
    /// Game data directory [default: `data` in the working directory, next
    /// to the program or up to three folders above it]
    #[arg(long)]
    data: Option<PathBuf>,
    /// Models directory [default: `assets`, found like the data directory]
    #[arg(long)]
    assets: Option<PathBuf>,
    /// Take what is not in the models directory from the bundles in this
    /// folder [default: `bundles` beside the models directory, if there]
    #[arg(long, value_name = "FOLDER")]
    bundles: Option<PathBuf>,
    /// Log in at once with the user and password in this JSON file. If a script
    /// logs in itself, the file is not used.
    #[arg(long, value_name = "FILE")]
    account: Option<PathBuf>,
    /// File for who stays logged in on this computer [default: `mmo/login.json` in
    /// the user's own application data; with --script or --account none]
    #[arg(long, value_name = "FILE")]
    login_file: Option<PathBuf>,
    /// File for what is chosen on the options page [default: `settings.json`
    /// next to the data directory; with --script none]
    #[arg(long, value_name = "FILE")]
    settings: Option<PathBuf>,
    /// Start in a window of this size in pixels, also if fullscreen is chosen in the options
    /// [default: 1280x720]
    #[arg(long, value_name = "WIDTHxHEIGHT", value_parser = parse_size)]
    size: Option<(u32, u32)>,
    /// Start in a window at this position on the desktop in pixels, as for --size.
    #[arg(long, value_name = "X,Y", value_parser = parse_position, allow_hyphen_values = true)]
    position: Option<(i32, i32)>,
    #[arg(long, default_value = "MMO")]
    title: String,
    /// Play this script instead of a person, in a hidden window. The exit code
    /// is 0 only if every step worked.
    #[arg(long)]
    script: Option<PathBuf>,
    /// Show the window of a script, to watch it. It does not take the focus.
    #[arg(long, requires = "script")]
    show: bool,
    /// Show the game without any server: a pretend one inside the program
    /// answers. For looking at the client; nothing is saved.
    #[arg(long)]
    showcase: bool,
    /// Straight into the world without any server, as --showcase: on this
    /// map and at this place, or where the game begins. The editor's Play.
    #[arg(long, value_name = "MAP[@X,Z]", num_args = 0..=1, default_missing_value = "", conflicts_with_all = ["script", "account"])]
    play: Option<String>,
    /// Sets a script variable.
    #[arg(long = "var", value_name = "NAME=VALUE", value_parser = parse_variable)]
    variables: Vec<(String, String)>,
    /// Load a file of the assets again when it changes on disk, for whoever
    /// makes them. `MMO_WATCH=1` does the same.
    #[arg(long)]
    watch: bool,
}

impl Options {
    /// A script works in the background unless somebody wants to watch.
    fn window_visible(&self) -> bool {
        self.script.is_none() || self.show
    }

    /// Whether to do as the player has chosen and not start in a window anyway: for scripts,
    /// the editor's Play, and whoever says where the window is to be.
    fn may_be_fullscreen(&self) -> bool {
        let placed = self.size.is_some() || self.position.is_some();
        !placed && self.script.is_none() && self.play.is_none()
    }

    /// Where it is kept who stays logged in. Who names an account does not want
    /// to touch that, and a script must work the same for everybody.
    fn login_file(&self) -> Option<PathBuf> {
        let offline = self.showcase || self.play.is_some();
        if offline || self.account.is_some() {
            return None;
        }
        let usual = || StayFile::usual_path().filter(|_| self.script.is_none());
        self.login_file.clone().or_else(usual)
    }

    /// Where the options page is stored. A script must work the same for
    /// everybody and leave the player's file alone, unless it is given one.
    fn settings_file(&self, data: &Path) -> Option<PathBuf> {
        if self.settings.is_some() || self.script.is_some() {
            return self.settings.clone();
        }
        // Absolute, because `data` alone has no parent to speak of.
        let data = std::path::absolute(data).unwrap_or_else(|_| data.to_owned());
        Some(data.with_file_name("settings.json"))
    }
}

fn parse_size(text: &str) -> Result<(u32, u32), String> {
    let (w, h) = text.split_once('x').ok_or("expected WIDTHxHEIGHT")?;
    let side = |s: &str| match s.parse() {
        Ok(n @ 200..=16_384) => Ok(n),
        _ => Err("width and height must be 200 to 16384".to_owned()),
    };
    Ok((side(w)?, side(h)?))
}

fn parse_position(text: &str) -> Result<(i32, i32), String> {
    let (x, y) = text.split_once(',').ok_or("expected X,Y")?;
    let number = |s: &str| s.trim().parse().map_err(|_| format!("bad number {s:?}"));
    Ok((number(x)?, number(y)?))
}

fn parse_variable(text: &str) -> Result<(String, String), String> {
    let (name, value) = text.split_once('=').ok_or("expected NAME=VALUE")?;
    Ok((name.to_owned(), value.to_owned()))
}

/// Finds a file or folder of the installation: in the working directory, next
/// to the program, or up to three folders above it.
fn locate(relative: &str) -> Option<PathBuf> {
    let mut candidates = vec![PathBuf::from(relative)];
    if let Ok(exe) = std::env::current_exe() {
        candidates.extend(exe.ancestors().skip(1).take(4).map(|d| d.join(relative)));
    }
    candidates.into_iter().find(|c| c.exists())
}

struct Game {
    client: Client,
    runner: Option<Runner>,
    laps: assets::laps::Laps,
    /// Lists those that take long, with `MMO_FRAMES`.
    slow_frames: assets::laps::Frames,
    /// Frames that were drawn.
    frames: u32,
}

impl App for Game {
    fn fixed_update(&mut self, ctx: &mut Context) {
        self.client.fixed_update(ctx);
    }

    fn frame(&mut self, ctx: &mut Context) {
        // The first one is on the screen when the second begins.
        if self.frames == 1 {
            self.laps.since_start("first frame");
        }
        self.frames = self.frames.saturating_add(1);
        let cpu = ctx.cpu_times();
        let rest = [
            ("ui shapes", cpu.ui),
            ("render", cpu.render),
            ("present", cpu.present),
        ];
        self.slow_frames.next(&rest);
        for reached in self.client.reached.drain(..) {
            self.laps.since_start(reached);
        }
        if let Some(runner) = &mut self.runner {
            runner.frame(&mut self.client, ctx);
        }
        self.client.frame(ctx);
        if let Some(runner) = &self.runner {
            runner.after_client(&self.client, ctx);
        }
        if let Some(runner) = self.runner.as_mut().filter(|_| self.client.quitting) {
            runner.client_quit();
        }
    }

    fn screenshot_saved(
        &mut self,
        _: &mut Context,
        path: &Path,
        result: Result<(), ScreenshotError>,
    ) {
        // The picture that the client takes for its next start is none of a script.
        let own = self.client.own_picture(path);
        match (self.runner.as_mut().filter(|_| !own), result) {
            (Some(runner), result) => {
                runner.screenshot_saved(path, result.map_err(|e| e.to_string()));
            }
            (None, Ok(())) => {}
            (None, Err(error)) => tracing::warn!("{}: {error}", path.display()),
        }
    }
}

fn main() -> ExitCode {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| "warn,mmo_client=info".into()),
        )
        .with_writer(std::io::stderr)
        .init();
    match run(Options::parse()) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("FAILED: {error:#}");
            ExitCode::FAILURE
        }
    }
}

fn load_script(options: &Options) -> anyhow::Result<Option<Script>> {
    let Some(path) = &options.script else {
        return Ok(None);
    };
    let text = std::fs::read_to_string(path)
        .with_context(|| format!("cannot read the script {}", path.display()))?;
    let variables: HashMap<_, _> = options.variables.iter().cloned().collect();
    script::parse(&text, &variables).map(Some)
}

/// `town` or `town@12,-7.5`.
fn parse_start(text: &str) -> anyhow::Result<(String, Option<[f32; 2]>)> {
    let Some((map, at)) = text.split_once('@') else {
        return Ok((text.to_owned(), None));
    };
    let place = at
        .split_once(',')
        .and_then(|(x, z)| Some([x.parse().ok()?, z.parse().ok()?]));
    let place = place.with_context(|| format!("--play {text}: the place is X,Z"))?;
    Ok((map.to_owned(), Some(place)))
}

fn run(options: Options) -> anyhow::Result<()> {
    let mut laps = assets::laps::Laps::of("start");
    let script = load_script(&options)?;
    let visible = options.window_visible();
    let script_logs_in = script.as_ref().is_some_and(Script::logs_in);
    let account = options.account.as_ref().filter(|_| !script_logs_in);
    let mut account = account.map(|path| SavedAccount::load(path));
    let login_file = options.login_file();
    let mut options = options;
    let at_once = options.play.is_some();
    let may_be_fullscreen = options.may_be_fullscreen();
    if let Some(start) = options.play.take() {
        options.showcase = true;
        if !start.is_empty() {
            let _ = showcase::START.set(parse_start(&start)?);
        }
        // The pretend server takes anybody.
        account = Some(Ok(SavedAccount {
            user: "play".to_owned(),
            password: "play1234".to_owned(),
            character: Some(showcase::HERO.to_owned()),
        }));
    }
    // A game that was packed has `bundles` and neither `assets` nor `data`.
    let packed = || locate("bundles").filter(|folder| folder.join("bundles.json").is_file());
    let bundles = options.bundles.clone().or_else(packed);
    let assets = options.assets.clone().or_else(|| locate("assets"));
    let beside = |bundles: &PathBuf| bundles.with_file_name("assets");
    let assets = assets.or_else(|| bundles.as_ref().map(beside));
    let assets = assets.context("cannot find the assets directory; use --assets")?;
    // What is imported is made once and kept beside the assets. To measure
    // what that is worth: `MMO_IMPORT=off` uses every picture as it is.
    let as_they_are = std::env::var_os("MMO_IMPORT").is_some_and(|v| v == "off");
    if !as_they_are {
        engine::import::set_cache(Some(engine::import::cache_beside(&assets)));
    }
    if let Some(folder) = &bundles {
        assets::Files::use_bundles(folder)?;
    }
    // The interface, the effects and the game data read their folders by
    // themselves: where there is none, the bundles stand in its place. Nothing
    // of a packed game is written out as files.
    let stands_at = |name: &str, at: &Path| match &bundles {
        Some(bundles) => assets::mount(bundles, name, at),
        None => Ok(false),
    };
    let data = options.data.clone().or_else(GameData::locate_dir);
    let data = match data {
        Some(data) => Some(data),
        None => {
            let at = assets.with_file_name("data");
            stands_at("data", &at)?.then_some(at)
        }
    };
    let data = data.context("cannot find the data directory; use --data")?;
    for name in ["ui", "vfx"] {
        let at = assets.join(name);
        if !at.is_dir() {
            stands_at(name, &at)?;
        }
    }
    if vfs::is_dir(assets.join("ui")) {
        interface::file::stand_for("assets/ui", assets.join("ui"));
    }
    if bundles.is_some() && !assets.is_dir() {
        // What was imported was packed: nothing is kept beside the game.
        engine::import::set_writes(false);
    }
    let preferences = PreferencesFile::open(options.settings_file(&data));
    let graphics_interface = preferences.preferences().graphics.interface;
    let data_dir = data;
    let data = Arc::new(GameData::load(&data_dir)?);
    // Of effects and of what the panels are made of the game says itself what is wrong.
    gamedata::assets::check(&data_dir, &assets).map_err(anyhow::Error::msg)?;
    let stay = StayFile::open(login_file, &options.login_url);
    let network = if options.showcase {
        Network::showcase(data.clone())
    } else {
        let ca = options.ca.or_else(|| locate("certs/ca.pem"));
        let ca = ca.context("cannot find certs/ca.pem; use --ca")?;
        let servers = Servers {
            login_url: options.login_url,
            gateway: options.gateway,
        };
        Network::new(TrustedCa::from_file(ca)?, servers)?
    };
    // A pretend game must never be taken for a real one.
    let title = if options.showcase {
        format!("{} - offline showcase", options.title)
    } else {
        options.title
    };

    let config = AppConfig {
        title,
        position: options.position,
        size: options.size.unwrap_or((1280, 720)),
        fullscreen: may_be_fullscreen && preferences.preferences().display.fullscreen,
        take_focus: script.is_none(),
        visible,
        // Not even muted: a script must never be heard, also with --show.
        sound: script.is_none(),
        graphics_interface,
        fixed_hz: f64::from(protocol::TICK_HZ),
        ..Default::default()
    };
    laps.done("data, options");
    let mut game = engine::run(config, |ctx| {
        laps.done("window, card");
        // To measure what they are worth: `MMO_LEVELS=off` draws everything in full.
        if std::env::var_os("MMO_LEVELS").is_some_and(|v| v == "off") {
            ctx.set_levels_of_detail(false);
        }
        // Before anything is loaded, and only here: what is loaded keeps its size.
        let scene = preferences.preferences().graphics.scene;
        ctx.set_texture_skip(scene.textures.skip());
        scene.apply_resolution(ctx);
        let assets = assets::Assets::new(&assets);
        if options.watch {
            assets.watch();
        }
        let scripted = script.is_some();
        let mut client = Client::new(
            ctx,
            (data, data_dir),
            assets,
            network,
            preferences,
            scripted,
        )?;
        if at_once {
            client.without_intro();
        }
        laps.done("client");
        if let Some(account) = account {
            client.use_account(account);
        }
        client.use_stay(stay, !script_logs_in);
        // Any time will do, if it is always the same.
        client.wind_time = script.is_some().then_some(10.0);
        if script.is_some() {
            // And the hour and weather the maps were made in, until the script says more.
            let time = &mut client.graphics.scene.time;
            if *time == TimeOfDay::World {
                *time = TimeOfDay::Noon;
            }
            client.graphics.scene.weather = Choice::Always(State::Fair);
            client.weather.frozen.time = Some(10.0);
            client.weather.instant = true;
        }
        Ok(Game {
            client,
            runner: script.map(Runner::new),
            laps,
            slow_frames: assets::laps::Frames::default(),
            frames: 0,
        })
    })?;
    game.client.save_preferences();
    match game.runner.as_ref().map(Runner::result) {
        None | Some(Some(Ok(()))) => Ok(()),
        Some(Some(Err(error))) => anyhow::bail!("{error}"),
        Some(None) => anyhow::bail!("the window was closed before the script was over"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn options() {
        assert_eq!(parse_size("800x600"), Ok((800, 600)));
        assert!(parse_size("0x600").is_err() && parse_size("800").is_err());
        assert_eq!(parse_position("-1900,40"), Ok((-1900, 40)));
        assert!(parse_position("left").is_err());
        let variable = parse_variable("name=a=b").unwrap();
        assert_eq!(variable, ("name".into(), "a=b".into()));
        use clap::CommandFactory;
        Options::command().debug_assert();
    }

    #[test]
    fn who_places_the_window_gets_one() {
        let may_be_fullscreen = |arguments: &[&str]| {
            let all = ["mmo-client"].iter().chain(arguments);
            Options::try_parse_from(all).unwrap().may_be_fullscreen()
        };
        assert!(may_be_fullscreen(&[]) && may_be_fullscreen(&["--showcase"]));
        for window in [
            &["--size", "800x600"][..],
            &["--position", "0,0"],
            &["--play"],
            &["--script", "a.mmo", "--show"],
        ] {
            assert!(!may_be_fullscreen(window), "{window:?}");
        }
    }

    #[test]
    fn only_scripts_hide_the_window() {
        let visible = |arguments: &[&str]| {
            let all = ["mmo-client"].iter().chain(arguments);
            Options::try_parse_from(all).unwrap().window_visible()
        };
        assert!(visible(&[]) && visible(&["--showcase"]));
        assert!(!visible(&["--script", "a.mmo"]));
        assert!(!visible(&["--showcase", "--script", "a.mmo"]));
        assert!(visible(&["--script", "a.mmo", "--show"]));
    }

    #[test]
    fn scripts_leave_the_settings_of_the_player_alone() {
        let folder = std::env::current_dir().unwrap();
        let file = |arguments: &[&str], data: &str| {
            let all = ["mmo-client"].iter().chain(arguments);
            Options::try_parse_from(all)
                .unwrap()
                .settings_file(Path::new(data))
        };
        let beside = Some(folder.join("settings.json"));
        assert_eq!(file(&[], "data"), beside);
        assert_eq!(file(&["--showcase"], "./data/"), beside);
        assert_eq!(file(&["--script", "a.mmo"], "data"), None);
        let given = Some(PathBuf::from("b.json"));
        let arguments = ["--script", "a.mmo", "--settings", "b.json"];
        assert_eq!(file(&arguments, "data"), given);
        assert_eq!(file(&["--settings", "b.json"], "data"), given);
    }
}
