//! Generates the placeholder models: `cargo run -p assetgen [output directory]`
//! (default `assets/models`).
//!
//! Conventions: metres, Y up, **facing +Z**, origin on the ground between the
//! feet. A character facing +Z has its left hand at +X.

mod gltf_out;
mod models;

use std::path::PathBuf;

use anyhow::Context;

fn main() -> anyhow::Result<()> {
    let dir = std::env::args_os()
        .nth(1)
        .map_or_else(|| PathBuf::from("assets/models"), PathBuf::from);
    std::fs::create_dir_all(&dir).with_context(|| format!("creating {}", dir.display()))?;
    for (name, model) in models::all() {
        let path = dir.join(format!("{name}.gltf"));
        std::fs::write(&path, gltf_out::to_gltf(name, &model)?)
            .with_context(|| format!("writing {}", path.display()))?;
        println!("{} ({} triangles)", path.display(), model.triangles());
    }
    Ok(())
}
