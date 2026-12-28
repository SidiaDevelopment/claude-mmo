//! The program players start: it brings the game up to date and starts it.
//! What an update is, is in `crates/patch`; here are the window, the order
//! of things and how the launcher replaces itself. See `launcher/README.md`.

// No console window beside the launcher.
#![cfg_attr(not(test), windows_subsystem = "windows")]

mod itself;
mod window;
mod work;

use std::path::PathBuf;
use std::process::ExitCode;

use clap::Parser;

#[derive(Parser)]
#[command(about = "Keeps the game up to date and starts it")]
struct Options {
    /// Where the game is installed [default: MMO in the player's own programs]
    #[arg(long)]
    folder: Option<PathBuf>,
    /// The download server, instead of the one built in. Only releases signed
    /// with the key built in are taken from it.
    #[arg(long, value_name = "ADDRESS")]
    url: Option<String>,
    /// "next" is for trying a release before players get it.
    #[arg(long, default_value = "stable")]
    channel: String,
    /// Install or update without a window, print what happens, start nothing.
    #[arg(long)]
    no_window: bool,
    /// Keep the window hidden, to try whether it opens.
    #[arg(long, hide = true)]
    hidden: bool,
    /// The launcher has just replaced itself and does not do so again.
    #[arg(long, hide = true)]
    replaced: bool,
}

fn default_folder() -> PathBuf {
    let own = if cfg!(windows) {
        std::env::var_os("LOCALAPPDATA").map(PathBuf::from)
    } else {
        std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".local/share"))
    };
    own.unwrap_or_default().join("MMO")
}

fn main() -> ExitCode {
    let options = Options::parse();
    itself::clean_up();
    let settings = work::Settings {
        folder: options.folder.unwrap_or_else(default_folder),
        address: options
            .url
            .or_else(|| option_env!("MMO_DOWNLOAD_URL").map(str::to_owned)),
        key: option_env!("MMO_RELEASE_KEY").map(str::to_owned),
        channel: options.channel,
        replaced: options.replaced,
    };
    let worker = work::Worker::new(settings);
    if options.no_window {
        return without_window(&worker);
    }
    match window::open(worker, !options.hidden) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("{error}");
            ExitCode::FAILURE
        }
    }
}

fn without_window(worker: &work::Worker) -> ExitCode {
    use work::{State, Task};
    worker.run(Task::Check, || {});
    if matches!(worker.state(), State::Offer { .. }) {
        worker.run(Task::Update, || {});
    }
    match worker.state() {
        State::Ready { hint } => {
            println!("ready: {} {}", worker.about().installed, hint);
            ExitCode::SUCCESS
        }
        State::Replaced => {
            println!("the launcher was replaced");
            ExitCode::SUCCESS
        }
        State::Failed { why, .. } => {
            println!("failed: {why}");
            ExitCode::FAILURE
        }
        State::Looking | State::Offer { .. } | State::Updating => ExitCode::FAILURE,
    }
}
