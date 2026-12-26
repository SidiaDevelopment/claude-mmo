//! Checks all maps without starting a server, and finds the ways of the townsfolk again
//! where a map has changed:
//!
//!   cargo run -p maptool [-- [--check] [data folder]]        (or scripts\mmo.ps1 maps)
//!
//! Prints one line for each problem, `town.map: thing 17 (mill): reason`, and ends with
//! exit code 1 if there is an error among them. Warnings alone are fine. With `--check` it
//! writes nothing, and ways that are out of date are an error.

use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::Instant;

use anyhow::Context;
use gamedata::map::problem::Problem;
use gamedata::map::ways::fingerprint;
use gamedata::{GameData, MapSources};

#[derive(Default)]
struct Count {
    errors: usize,
    warnings: usize,
}

impl Count {
    fn error(&mut self, text: impl std::fmt::Display) {
        self.errors += 1;
        println!("{text}");
    }

    fn add(&mut self, problem: &Problem) {
        if problem.is_warning {
            self.warnings += 1;
            println!("{problem} (warning)");
        } else {
            self.error(problem);
        }
    }
}

fn main() -> anyhow::Result<ExitCode> {
    let (mut only_check, mut folder) = (false, None);
    for argument in std::env::args_os().skip(1) {
        if argument == "--check" {
            only_check = true;
        } else {
            folder = Some(PathBuf::from(argument));
        }
    }
    let folder = match folder {
        Some(folder) => folder,
        None => GameData::locate_dir().context("cannot find the data folder; name it")?,
    };
    // Whatever makes a map unplayable is told here, all of it at once.
    let sources = GameData::load_map_sources(&folder)?;
    let mut count = Count::default();
    let resolved = sources.data.check_maps(&sources.files, &sources.retired);
    resolved.problems.iter().for_each(|p| count.add(p));
    ways(&sources, &folder.join("maps"), only_check, &mut count)?;
    // What stories name must be there. The rest about them is up to `storycheck`.
    for problem in sources.stories.problems() {
        if problem.problem.is_error() {
            count.error(format!("stories/{problem}"));
        }
    }
    // The ids of the assets in the folder beside it, if that is there.
    let assets = folder.join("../assets");
    if let Err(error) = gamedata::assets::check(&folder, &assets) {
        count.error(error);
    }
    println!(
        "{} maps, {} components, {} errors, {} warnings",
        sources.files.drafts.len(),
        sources.files.components.len(),
        count.errors,
        count.warnings
    );
    Ok(ExitCode::from(u8::from(count.errors > 0)))
}

/// Compares the ways of each map with what they were found for, and finds them again if
/// they are out of date.
fn ways(
    sources: &MapSources,
    folder: &Path,
    only_check: bool,
    count: &mut Count,
) -> anyhow::Result<()> {
    for draft in &sources.files.drafts {
        let key = &draft.file.key;
        let data = &sources.data;
        let Some((map, people)) = data.maps.by_key(key).zip(data.people.by_key(key)) else {
            continue; // Nobody lives there.
        };
        let ways = draft.ways.as_ref();
        if ways.is_some_and(|ways| ways.fingerprint == fingerprint(map, people)) {
            continue;
        }
        if only_check {
            count.error(format!(
                "{key}.ways: out of date; `scripts\\mmo.ps1 maps` finds them again"
            ));
            continue;
        }
        let start = Instant::now();
        let (ways, problems) = collision::ways::find(map, people);
        problems.iter().for_each(|p| count.add(p));
        if problems.iter().any(|p| !p.is_warning) {
            println!("{key}.ways: not written, for some are missing");
            continue;
        }
        // The game must be able to read what is written.
        let mut walking = people.clone();
        if let Err(reason) = walking.walk(map, &ways) {
            count.error(format!("{key}.ways: {reason}"));
            continue;
        }
        let file = folder.join(format!("{key}.ways"));
        std::fs::write(&file, ways.to_text())
            .with_context(|| format!("cannot write {}", file.display()))?;
        println!(
            "{key}.ways: {} ways found in {} ms",
            ways.lines.len(),
            start.elapsed().as_millis()
        );
    }
    Ok(())
}
