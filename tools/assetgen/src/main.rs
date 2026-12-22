//! Generates the models and sounds: `cargo run -p assetgen [output directory]`
//! (default `assets`), into `models/` and `sounds/` in there.
//!
//! Conventions: metres, Y up, **facing +Z**, origin on the ground between the
//! feet. A character facing +Z has its left hand at +X. For weapons see
//! [`weapons`].
//!
//! The world props (houses, well, trees, rocks, town dressing) and all textures
//! are not made here but by the Blender scripts in `tools/blender`; this tool
//! does not write those files. Of the props only `loot` and `portal` are left.

mod gltf_out;
mod humanoid;
mod props;
mod quadruped;
mod rig;
mod shape;
mod sounds;
mod weapons;

use std::path::{Path, PathBuf};

use anyhow::Context;

fn main() -> anyhow::Result<()> {
    let dir = std::env::args_os()
        .nth(1)
        .map_or_else(|| PathBuf::from("assets"), PathBuf::from);

    let models = dir.join("models");
    for (name, figure) in [
        ("player", humanoid::player()),
        ("bandit", humanoid::bandit()),
        ("merchant", humanoid::merchant()),
        ("wolf", quadruped::wolf()),
        ("boar", quadruped::boar()),
    ] {
        let clips: Vec<_> = figure
            .clips
            .iter()
            .map(|c| match c.name {
                "walk" => format!("walk ({:.1} m/s)", figure.ground_speed(c)),
                name => name.to_owned(),
            })
            .collect();
        let detail = format!("{} triangles, {}", figure.triangles(), clips.join(" "));
        let file = gltf_out::animated_model(name, &figure)?;
        write(&models, &format!("{name}.gltf"), file.as_bytes(), &detail)?;
    }
    for (name, model) in [
        ("sword", weapons::sword()),
        ("saber", weapons::saber()),
        ("fang_blade", weapons::fang_blade()),
        ("loot", props::loot()),
        ("portal", props::portal()),
    ] {
        let detail = format!("{} triangles", model.triangles());
        let file = gltf_out::static_model(name, &model)?;
        write(&models, &format!("{name}.gltf"), file.as_bytes(), &detail)?;
    }

    let sounds = dir.join("sounds");
    for (name, track) in sounds::all() {
        let seconds = track.samples.len() as f32 / track.rate as f32;
        let detail = format!("{seconds:.2} s");
        write(&sounds, &format!("{name}.wav"), &track.to_wav(), &detail)?;
    }
    Ok(())
}

fn write(dir: &Path, name: &str, bytes: &[u8], detail: &str) -> anyhow::Result<()> {
    std::fs::create_dir_all(dir).with_context(|| format!("creating {}", dir.display()))?;
    let path = dir.join(name);
    std::fs::write(&path, bytes).with_context(|| format!("writing {}", path.display()))?;
    println!(
        "{} ({detail}, {} KB)",
        path.display(),
        bytes.len().div_ceil(1024)
    );
    Ok(())
}
