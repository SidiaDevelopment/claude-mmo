//! Makes, signs and publishes what the launcher fetches. Usually called by
//! `scripts\mmo.ps1 release` and `publish`. See `launcher/README.md`.

use std::path::PathBuf;

use anyhow::{Context, Result};
use clap::{Parser, Subcommand};
use patch::megabytes;
use release::make::{make, Details, NEXT};
use release::serve::{Answer, Server};
use release::{keys, publish};

#[derive(Parser)]
struct Options {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Prints the public half of the signing key, for `MMO_RELEASE_KEY`.
    Key {
        file: PathBuf,
        /// Make the key if there is none.
        #[arg(long)]
        create: bool,
    },
    /// Makes the next release of a folder with the game, on the channel "next".
    Make {
        folder: PathBuf,
        /// Where the releases are kept: what the download server hands out.
        store: PathBuf,
        #[arg(long)]
        key: PathBuf,
        /// What players call it, "0.3".
        #[arg(long)]
        name: String,
        /// A text file with what is new.
        #[arg(long)]
        notes: Option<PathBuf>,
        #[arg(long, default_value = "mmo-client.exe")]
        run: String,
        #[arg(long)]
        launcher: Option<PathBuf>,
    },
    /// Gives the release on "next" to the players.
    Publish {
        store: PathBuf,
        #[arg(long)]
        key: PathBuf,
        /// Copy what is new to this folder of a web server.
        #[arg(long)]
        to: Option<PathBuf>,
    },
    /// Prints the packs the players' release needs, one name on each line.
    Packs {
        store: PathBuf,
        #[arg(long)]
        key: PathBuf,
    },
    /// Hands out a store on this PC, for trying.
    Serve {
        store: PathBuf,
        #[arg(long, default_value_t = 8090)]
        port: u16,
    },
}

fn main() -> Result<()> {
    match Options::parse().command {
        Command::Key { file, create } => {
            let key = if create && !file.exists() {
                keys::new(&file)?
            } else {
                keys::read(&file)?
            };
            println!("{}", keys::public(&key));
        }
        Command::Make {
            folder,
            store,
            key,
            name,
            notes,
            run,
            launcher,
        } => {
            let notes = match notes {
                Some(file) => std::fs::read_to_string(&file)
                    .with_context(|| format!("cannot read {}", file.display()))?,
                None => String::new(),
            };
            let details = Details {
                name: &name,
                notes: notes.trim(),
                run: &run,
                launcher: launcher.as_deref(),
            };
            let made = make(&folder, &store, &details, &keys::read(&key)?)?;
            println!(
                "Release {} (number {}) is on \"{NEXT}\": {} in {} files, {} of it new.",
                made.release.name,
                made.release.number,
                megabytes(made.release.size()),
                made.release.files.len(),
                megabytes(made.new_bytes),
            );
        }
        Command::Publish { store, key, to } => {
            let key = keys::read(&key)?;
            let release = publish::publish(&store, &key)?;
            println!(
                "Release {} (number {}) is now the one for players in {}.",
                release.name,
                release.number,
                store.display()
            );
            if let Some(to) = to {
                let copied = publish::copy(&store, &to, &key)?;
                println!("Copied {} to {}.", megabytes(copied), to.display());
            }
        }
        Command::Packs { store, key } => {
            let release = publish::read(&store, publish::STABLE, &keys::read(&key)?)?;
            for pack in release.context("nothing was published yet")?.packs {
                println!("{pack}");
            }
        }
        Command::Serve { store, port } => {
            let server = Server::start(&store, port, |path| {
                println!("{path}");
                Answer::AsItIs
            })?;
            println!("{} at {}", store.display(), server.url());
            loop {
                std::thread::park();
            }
        }
    }
    Ok(())
}
