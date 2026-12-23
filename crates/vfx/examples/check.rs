//! Reads every `.vfx` file of a folder and says what is wrong with each,
//! without a window or a graphics card:
//!
//! `cargo run -p vfx --example check -- assets/vfx`
//!
//! The pictures are looked for in `<folder>/pictures`, or in a second folder
//! given after the first. Ends with 1 if any file has an error.

use std::process::ExitCode;

use vfx::Library;

fn main() -> ExitCode {
    let mut arguments = std::env::args().skip(1);
    let Some(folder) = arguments.next() else {
        eprintln!("usage: check <folder with .vfx files> [folder with the pictures]");
        return ExitCode::from(2);
    };
    let library = match arguments.next() {
        Some(pictures) => Library::open_with_pictures(&folder, pictures),
        None => Library::open(&folder),
    };
    let (mut files, mut wrong) = (0, 0);
    for report in library.reports() {
        files += 1;
        wrong += usize::from(!report.errors.is_empty());
        for warning in &report.warnings {
            println!("warning: {warning}");
        }
    }
    let errors = library.errors();
    for error in &errors {
        println!("error: {error}");
    }
    println!(
        "{files} files in {folder}, {wrong} with errors, {} pictures",
        library.picture_names().count()
    );
    if errors.is_empty() {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}
