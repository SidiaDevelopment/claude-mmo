//! Checks all stories without starting a server:
//!
//!   cargo run -p storycheck [data folder]        (or scripts\mmo.ps1 stories)
//!
//! Prints one line for each problem, `file: node N: reason`, and ends with
//! exit code 1 if there is an error among them. Warnings alone are fine.
//!
//! Without errors it then plays each story in every way that it can find, and
//! prints dead ends and what nobody ever reaches, with the way there. Those are
//! warnings.

use std::path::PathBuf;
use std::process::ExitCode;
use std::time::Instant;

use anyhow::Context;
use gamedata::story::{walk, Bounds, Stories};
use gamedata::{GameData, StoryFiles};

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
    // The ids of the assets in the folder beside it, if that is there.
    let assets = dir.join("../assets");
    if let Err(error) = gamedata::assets::check(&dir, &assets) {
        errors += 1;
        println!("{error}");
    }
    if errors == 0 {
        warnings += play(&stories.compile()?, &stories);
    }
    println!(
        "{} stories, {} pieces, {errors} errors, {warnings} warnings",
        stories.files.len(),
        stories.pieces.len()
    );
    Ok(ExitCode::from(u8::from(errors > 0)))
}

/// Walks through all stories and says how many findings there are.
fn play(all: &Stories, files: &StoryFiles) -> usize {
    let mut findings = 0;
    for story in all.iter() {
        let begun = Instant::now();
        let Some(walked) = walk(all, &files.world, story.id, Bounds::default()) else {
            continue;
        };
        println!(
            "{}: played, {} states, {} tries, {} ms{}",
            story.key,
            walked.states,
            walked.tries,
            begun.elapsed().as_millis(),
            if walked.stopped {
                ", stopped at the limit"
            } else {
                ""
            }
        );
        for finding in &walked.findings {
            findings += 1;
            let node = match (&finding.node, &finding.inside) {
                (Some(node), Some(inside)) => format!("node {node} ({inside})"),
                (Some(node), None) => format!("node {node}"),
                (None, _) => "quest".into(),
            };
            let words = finding.words(&files.names, &files.titles);
            println!("{}: {node}: {words} (warning)", story.key);
            for step in finding.way.iter().flatten() {
                let words = step.words(all, &files.names, &files.titles);
                println!("    {words}");
            }
        }
    }
    findings
}
