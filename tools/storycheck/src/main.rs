//! Checks all stories without starting a server:
//!
//!   cargo run -p storycheck [data folder]        (or scripts\mmo.ps1 stories)
//!
//! Prints one line for each problem, `file: node N: reason`, and ends with
//! exit code 1 if there is an error among them. Warnings alone are fine.

use std::path::PathBuf;
use std::process::ExitCode;

use anyhow::Context;
use gamedata::GameData;

fn main() -> anyhow::Result<ExitCode> {
    let dir = match std::env::args_os().nth(1) {
        Some(dir) => PathBuf::from(dir),
        None => GameData::locate_dir().context("cannot find the data folder; name it")?,
    };
    let (_, stories) = GameData::load_with_story_files(&dir)?;
    let (mut errors, mut warnings) = (0, 0);
    for problem in stories.problems() {
        if problem.problem.is_error() {
            errors += 1;
            println!("{problem}");
        } else {
            warnings += 1;
            println!("{problem} (warning)");
        }
    }
    println!(
        "{} stories, {errors} errors, {warnings} warnings",
        stories.files.len()
    );
    Ok(ExitCode::from(u8::from(errors > 0)))
}
