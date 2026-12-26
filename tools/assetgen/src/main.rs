//! Generates the models and sounds: `cargo run -p assetgen [output directory]`
//! (default `assets`), into `models/` and `sounds/` in there.
//!
//! `cargo run -p assetgen -- --to-glb <file or folder>...` writes nothing of
//! its own: it turns models that came as `.gltf` into `.glb`, see [`glb`].
//!
//! Conventions: metres, Y up, **facing +Z**, origin on the ground between the
//! feet. A character facing +Z has its left hand at +X. For weapons see
//! [`weapons`].
//!
//! The world props (houses, well, trees, rocks, town dressing) and all textures
//! are not made here but by the Blender scripts in `tools/blender`; this tool
//! does not write those files. Of the props only `loot` and `portal` are left.
//!
//! The sounds of the sea and the weather (surf, rain, wind, thunder) are
//! recordings, see `assets/sounds/CREDITS.md`; this tool does not write them.
//!
//! The characters, animals and weapons also come from Blender now
//! (`tools/blender/humanoids`, `tools/blender/animals`). The old block figures
//! are only written with `--legacy-figures`, and then into `models/legacy/`,
//! so that they can never overwrite the Blender files.
//!
//! The pictures of the visual effects are only written with
//! `--vfx-pictures`, into `vfx/pictures/`, and then nothing else is: see
//! [`vfx`]. `--vfx-rune-sheet <folder>` writes coloured previews of the
//! layered magic circles into that folder instead, for looking at.

mod glb;
mod gltf_out;
mod humanoid;
mod props;
mod quadruped;
mod rig;
mod shape;
mod sounds;
mod vfx;
mod weapons;

use std::path::{Path, PathBuf};

use anyhow::Context;

fn main() -> anyhow::Result<()> {
    let mut legacy = false;
    let mut vfx_pictures = false;
    let mut dir = PathBuf::from("assets");
    let mut arguments = std::env::args_os().skip(1);
    while let Some(argument) = arguments.next() {
        if argument == "--vfx-rune-sheet" {
            let folder = arguments
                .next()
                .context("--vfx-rune-sheet needs a folder")?;
            return vfx::write_rune_sheet(Path::new(&folder));
        } else if argument == "--to-glb" {
            return glb::run(arguments);
        } else if argument == "--legacy-figures" {
            legacy = true;
        } else if argument == "--vfx-pictures" {
            vfx_pictures = true;
        } else {
            dir = PathBuf::from(argument);
        }
    }

    if vfx_pictures {
        let pictures = dir.join("vfx").join("pictures");
        for picture in vfx::all() {
            let detail = format!("{} x {}", picture.width, picture.height);
            let name = format!("{}.png", picture.name);
            write(&pictures, &name, &picture.png()?, &detail)?;
        }
        return Ok(());
    }

    let models = dir.join("models");
    if legacy {
        legacy_figures(&models.join("legacy"))?;
    }
    for (name, model) in [("loot", props::loot()), ("portal", props::portal())] {
        let detail = format!("{} triangles", model.triangles());
        let file = gltf_out::static_model(name, &model)?;
        write(&models, &format!("{name}.glb"), &file, &detail)?;
    }

    let sounds = dir.join("sounds");
    for (name, track) in sounds::all() {
        let seconds = track.samples.len() as f32 / track.rate as f32;
        let detail = format!("{seconds:.2} s");
        write(&sounds, &format!("{name}.wav"), &track.to_wav(), &detail)?;
    }
    Ok(())
}

/// The block figures and weapons from before the Blender models.
fn legacy_figures(models: &Path) -> anyhow::Result<()> {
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
        write(models, &format!("{name}.glb"), &file, &detail)?;
    }
    for (name, model) in [
        ("sword", weapons::sword()),
        ("saber", weapons::saber()),
        ("fang_blade", weapons::fang_blade()),
    ] {
        let detail = format!("{} triangles", model.triangles());
        let file = gltf_out::static_model(name, &model)?;
        write(models, &format!("{name}.glb"), &file, &detail)?;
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
