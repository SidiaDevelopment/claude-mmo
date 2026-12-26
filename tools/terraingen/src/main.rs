//! Generates the height file of the meadow:
//!
//! ```text
//! cargo run -p terraingen                        # data/maps/meadow.height.png
//! cargo run -p terraingen -- --picture FILE.png  # and a picture of it from above
//! ```
//!
//! The same program always writes the same file. The picture is drawn from the
//! files under `data/`, as server and client read them, and shows what else the
//! map file puts on the ground.

mod meadow;
mod picture;

use std::path::{Path, PathBuf};

use anyhow::Context;
use gamedata::GameData;

fn main() -> anyhow::Result<()> {
    let mut picture = None;
    let mut arguments = std::env::args_os().skip(1);
    while let Some(argument) = arguments.next() {
        if argument == "--picture" {
            let file = arguments.next().context("--picture needs a file name")?;
            picture = Some(PathBuf::from(file));
        } else {
            anyhow::bail!("unknown argument {argument:?}");
        }
    }

    let data = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../data");
    let file = data.join("maps/meadow.height.png");
    let png = meadow::height_file()?;
    std::fs::write(&file, &png).with_context(|| format!("cannot write {}", file.display()))?;
    println!("{} ({} bytes)", file.display(), png.len());

    if let Some(picture) = picture {
        let data = GameData::load(&data)?;
        let map = data.maps.by_key("meadow").context("there is no meadow")?;
        std::fs::write(&picture, picture::from_above(map)?)
            .with_context(|| format!("cannot write {}", picture.display()))?;
        println!("{}", picture.display());
    }
    Ok(())
}
