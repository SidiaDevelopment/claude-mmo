//! Packs the files of the game into bundles, and says what changed between
//! two sets. See `crates/bundle/BUNDLES.md`.

use std::path::{Path, PathBuf};
use std::process::ExitCode;

use anyhow::{bail, Context};
use bundle::{Bundles, Manifest};

const USAGE: &str = "\
mmo-bundle pack ASSETS OUT [--with NAME=FOLDER]...   pack a folder into bundles
mmo-bundle changes OLD NEW                           what somebody with OLD has to fetch
mmo-bundle check FOLDER                              are the bundles what the manifest says
mmo-bundle list FOLDER                               the files in a set";

fn megabytes(bytes: u64) -> String {
    format!("{:.1} MB", bytes as f64 / 1_048_576.0)
}

fn run(arguments: &[String]) -> anyhow::Result<()> {
    let folder = |at: usize| -> anyhow::Result<&Path> {
        let given = arguments.get(at).context(USAGE)?;
        Ok(Path::new(given))
    };
    match arguments.first().map(String::as_str) {
        Some("pack") => {
            let (assets, out) = (folder(1)?, folder(2)?);
            let mut files = bundle::files_under(assets)
                .with_context(|| format!("cannot read {}", assets.display()))?;
            // Which bundle each goes into, where it or its folder says so.
            let mut tags = bundle::tags::of(assets, &files)?;
            let asset_files = files.clone();
            // More folders, each under a name of its own.
            let mut rest = arguments[3..].iter();
            while let Some(flag) = rest.next() {
                let more = rest.next().filter(|_| flag == "--with").context(USAGE)?;
                let (name, from) = more.split_once('=').context(USAGE)?;
                let from = PathBuf::from(from);
                let mut inside = bundle::files_under(&from)
                    .with_context(|| format!("cannot read {}", from.display()))?;
                // What was imported goes with the asset it was made from, and
                // what nobody uses any more is left out.
                let made = match inside.remove(bundle::tags::SOURCES) {
                    Some(sources) => {
                        let text = std::fs::read_to_string(&sources)
                            .with_context(|| format!("cannot read {}", sources.display()))?;
                        Some(bundle::tags::made_from(&text, &asset_files))
                    }
                    None => None,
                };
                let (mut with_asset, mut without, mut left_out) = (0, 0, (0, 0));
                for (path, file) in inside {
                    match made.as_ref().map(|made| made.get(&path)) {
                        Some(None) => {
                            let bytes = std::fs::metadata(&file).map_or(0, |data| data.len());
                            left_out = (left_out.0 + 1, left_out.1 + bytes);
                            continue;
                        }
                        Some(Some(Some(asset))) => {
                            let tag = tags.get(asset).cloned();
                            let tag = tag.unwrap_or_else(|| bundle::group(asset, 1, 1));
                            tags.insert(format!("{name}/{path}"), tag);
                            with_asset += 1;
                        }
                        Some(Some(None)) => without += 1,
                        None => {}
                    }
                    files.insert(format!("{name}/{path}"), file);
                }
                if made.is_some() {
                    println!(
                        "{name}: {with_asset} files go with their asset, {without} are of none, \
                         {} that nobody uses are left out ({})",
                        left_out.0,
                        megabytes(left_out.1)
                    );
                }
            }
            let manifest = bundle::pack(&files, &tags, out)?;
            for listed in &manifest.bundles {
                println!(
                    "{:>10}  {:>5} files  {}",
                    megabytes(listed.size),
                    listed.files,
                    listed.file
                );
            }
            let all: u64 = manifest.bundles.iter().map(|b| b.size).sum();
            println!("{} in {} bundles", megabytes(all), manifest.bundles.len());
        }
        Some("changes") => {
            let (old, new) = (Manifest::read(folder(1)?)?, Manifest::read(folder(2)?)?);
            let (fetch, gone) = new.changes_from(&old);
            for listed in &fetch {
                println!("fetch   {:>10}  {}", megabytes(listed.size), listed.file);
            }
            for file in &gone {
                println!("remove              {file}");
            }
            let bytes: u64 = fetch.iter().map(|b| b.size).sum();
            let all: u64 = new.bundles.iter().map(|b| b.size).sum();
            println!("{} of {} to fetch", megabytes(bytes), megabytes(all));
        }
        Some("check") => {
            let damaged = Bundles::damaged(folder(1)?)?;
            if !damaged.is_empty() {
                bail!("missing or damaged: {}", damaged.join(", "));
            }
            println!("every bundle is what the manifest says");
        }
        Some("list") => {
            for path in Bundles::open(folder(1)?)?.paths() {
                println!("{path}");
            }
        }
        _ => bail!(USAGE),
    }
    Ok(())
}

fn main() -> ExitCode {
    let arguments: Vec<String> = std::env::args().skip(1).collect();
    match run(&arguments) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("{error:#}");
            ExitCode::FAILURE
        }
    }
}
