//! Models as one binary glTF file (`.glb`): the description and all numbers
//! in it, the pictures still files of their own beside it.
//!
//! `cargo run -p assetgen -- --to-glb [--replace] [--remove-sources] <file or folder>...`
//! turns each `.gltf` (a folder: every one directly in it) into a `.glb` next
//! to it and checks that the engine reads the same model from both.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use anyhow::{bail, ensure, Context};
use base64::Engine as _;
use engine::{load_animated_gltf, load_gltf_marks, load_gltf_sharing, Pictures};
use serde_json::{json, Value};

const MAGIC: &[u8; 4] = b"glTF";
const JSON: &[u8; 4] = b"JSON";
const BIN: &[u8; 4] = b"BIN\0";

/// The bytes of a `.glb`. `document` must describe `bin` as its first buffer,
/// without a URI; an empty `bin` is left out.
pub fn pack(document: &Value, bin: &[u8]) -> anyhow::Result<Vec<u8>> {
    let mut text = serde_json::to_vec(document)?;
    // Both parts end at a multiple of four: text is filled with spaces,
    // numbers with zeros.
    text.resize(text.len().next_multiple_of(4), b' ');
    let mut numbers = bin.to_vec();
    numbers.resize(numbers.len().next_multiple_of(4), 0);

    let chunks: &[(&[u8; 4], &[u8])] = if numbers.is_empty() {
        &[(JSON, &text)]
    } else {
        &[(JSON, &text), (BIN, &numbers)]
    };
    let length = 12 + chunks.iter().map(|(_, c)| 8 + c.len()).sum::<usize>();
    let mut out = Vec::with_capacity(length);
    out.extend(MAGIC);
    out.extend(2u32.to_le_bytes());
    out.extend(size(length)?.to_le_bytes());
    for (kind, chunk) in chunks {
        out.extend(size(chunk.len())?.to_le_bytes());
        out.extend(*kind);
        out.extend(*chunk);
    }
    Ok(out)
}

fn size(bytes: usize) -> anyhow::Result<u32> {
    u32::try_from(bytes).context("a .glb cannot be larger than 4 GB")
}

/// The description and the numbers of a `.glb`.
pub fn unpack(bytes: &[u8]) -> anyhow::Result<(Value, Vec<u8>)> {
    let number = |at: usize| -> anyhow::Result<usize> {
        let four = bytes.get(at..at + 4).context("the file ends too early")?;
        Ok(u32::from_le_bytes([four[0], four[1], four[2], four[3]]) as usize)
    };
    ensure!(bytes.get(..4) == Some(MAGIC), "not a .glb file");
    ensure!(number(4)? == 2, "not version 2");
    ensure!(number(8)? == bytes.len(), "the length in the file is wrong");
    let (mut document, mut bin) = (None, Vec::new());
    let mut at = 12;
    while at < bytes.len() {
        let length = number(at)?;
        let kind = bytes.get(at + 4..at + 8);
        let chunk = bytes
            .get(at + 8..at + 8 + length)
            .context("a part is longer than the file")?;
        if kind == Some(JSON) && document.is_none() {
            document = Some(serde_json::from_slice(chunk)?);
        } else if kind == Some(BIN) {
            bin = chunk.to_vec();
        }
        at += 8 + length;
    }
    Ok((document.context("no description in the file")?, bin))
}

/// A `.gltf` file as the bytes of a `.glb`, and the files its numbers were in.
///
/// The description stays as it is, except that all buffers become one
/// without a URI (several are put one after the other, and the views are
/// moved along). Pictures keep their URIs.
pub fn from_gltf(source: &Path) -> anyhow::Result<(Vec<u8>, Vec<PathBuf>)> {
    let text = std::fs::read(source)?;
    ensure!(!text.starts_with(MAGIC), "is a .glb already");
    let mut document: Value = serde_json::from_slice(&text)?;
    let folder = source.parent().unwrap_or(Path::new(""));

    let buffers = match document.get("buffers") {
        Some(buffers) => buffers.as_array().context("`buffers` is no list")?.clone(),
        None => Vec::new(),
    };
    // An extension may name buffers in places this does not know of.
    let extended = document.get("extensionsUsed").is_some();
    ensure!(
        buffers.len() <= 1 || !extended,
        "has several buffers and extensions"
    );

    let (mut bin, mut starts, mut files) = (Vec::new(), Vec::new(), Vec::new());
    for buffer in &buffers {
        let uri = buffer["uri"].as_str().context("a buffer has no URI")?;
        let mut bytes = match uri.strip_prefix("data:") {
            Some(data) => {
                let (kind, data) = data.split_once(',').context("a broken data URI")?;
                ensure!(kind.ends_with(";base64"), "a data URI that is not base64");
                base64::engine::general_purpose::STANDARD.decode(data)?
            }
            None => {
                let file = folder.join(percent_decoded(uri));
                let bytes =
                    std::fs::read(&file).with_context(|| format!("reading {}", file.display()))?;
                files.push(file);
                bytes
            }
        };
        let length = buffer["byteLength"].as_u64().context("no byteLength")? as usize;
        ensure!(
            bytes.len() >= length,
            "{uri} is shorter than its byteLength"
        );
        bytes.truncate(length);
        bin.resize(bin.len().next_multiple_of(4), 0);
        starts.push(bin.len());
        bin.extend(bytes);
    }

    if let Some(views) = document.get_mut("bufferViews") {
        for view in views.as_array_mut().context("`bufferViews` is no list")? {
            let buffer = view["buffer"].as_u64().context("a view without buffer")? as usize;
            let start = *starts.get(buffer).context("a view of a missing buffer")?;
            let offset = view.get("byteOffset").and_then(Value::as_u64).unwrap_or(0) as usize;
            view["buffer"] = 0.into();
            if start + offset > 0 {
                view["byteOffset"] = (start + offset).into();
            }
        }
    }
    if let Some(first) = buffers.first() {
        let mut one = if buffers.len() == 1 {
            first.clone()
        } else {
            json!({})
        };
        if let Some(one) = one.as_object_mut() {
            one.remove("uri");
        }
        one["byteLength"] = bin.len().into();
        document["buffers"] = json!([one]);
    }

    let out = pack(&document, &bin)?;
    // Written and read again, every number must be the one it was.
    let (read, numbers) = unpack(&out)?;
    ensure!(read == document, "the description changes when written");
    ensure!(numbers.starts_with(&bin), "the numbers change when written");
    Ok((out, files))
}

/// `%20` and the like, as the engine reads URIs.
fn percent_decoded(uri: &str) -> String {
    let mut bytes = Vec::with_capacity(uri.len());
    let mut rest = uri.as_bytes();
    while let [first, tail @ ..] = rest {
        let hex = |b: &u8| char::from(*b).to_digit(16);
        match (first, tail) {
            (b'%', [a, b, after @ ..]) if hex(a).is_some() && hex(b).is_some() => {
                bytes.push((hex(a).unwrap_or(0) * 16 + hex(b).unwrap_or(0)) as u8);
                rest = after;
            }
            _ => {
                bytes.push(*first);
                rest = tail;
            }
        }
    }
    String::from_utf8_lossy(&bytes).into_owned()
}

/// Fails unless the engine reads the same model from both files: mesh and
/// materials, the named empty nodes, and skeleton and clips.
pub fn same_model(a: &Path, b: &Path, pictures: &Pictures) -> anyhow::Result<()> {
    let (first, second) = (
        load_gltf_sharing(a, pictures)?,
        load_gltf_sharing(b, pictures)?,
    );
    ensure!(first == second, "the mesh or its materials differ");
    ensure!(
        load_gltf_marks(a)? == load_gltf_marks(b)?,
        "the empty nodes differ"
    );
    // A file without skeleton loads as a model without clips; that is
    // compared just the same.
    ensure!(
        load_animated_gltf(a)? == load_animated_gltf(b)?,
        "the skeleton, the weights or the clips differ"
    );
    Ok(())
}

/// Writes `<name>.glb` next to `source` and returns it with the files of
/// the numbers of `source`. Nothing is left behind if the result is not the
/// same model.
pub fn convert(
    source: &Path,
    replace: bool,
    pictures: &Pictures,
) -> anyhow::Result<(PathBuf, Vec<PathBuf>)> {
    let target = source.with_extension("glb");
    ensure!(
        replace || !target.exists(),
        "{} is there already (--replace writes it anew)",
        target.display()
    );
    let (bytes, files) = from_gltf(source)?;
    // Under another name first, in the same folder so that it finds its
    // pictures: a file that is not the same model never gets the name.
    let draft = source.with_extension("glb.part");
    std::fs::write(&draft, &bytes).with_context(|| format!("writing {}", draft.display()))?;
    let checked = same_model(source, &draft, pictures);
    if checked.is_err() {
        let _ = std::fs::remove_file(&draft);
    }
    checked?;
    std::fs::rename(&draft, &target).with_context(|| format!("naming {}", target.display()))?;
    Ok((target, files))
}

/// The `--to-glb` command.
pub fn run(arguments: impl Iterator<Item = std::ffi::OsString>) -> anyhow::Result<()> {
    let (mut replace, mut remove) = (false, false);
    let mut sources = Vec::new();
    for argument in arguments {
        if argument == "--replace" {
            replace = true;
        } else if argument == "--remove-sources" {
            remove = true;
        } else {
            let path = PathBuf::from(argument);
            if path.is_dir() {
                sources.extend(gltf_files(&path)?);
            } else {
                sources.push(path);
            }
        }
    }
    ensure!(!sources.is_empty(), "--to-glb needs .gltf files or folders");
    sources.sort();

    let pictures = Pictures::default();
    let (mut before, mut after) = (0, 0);
    let mut buffers = BTreeSet::new();
    for source in &sources {
        let (target, files) =
            convert(source, replace, &pictures).with_context(|| source.display().to_string())?;
        before += length(source);
        after += length(&target);
        buffers.extend(files);
        println!("{} (the same model)", target.display());
    }
    // A buffer that several models share counts once.
    before += buffers.iter().map(|f| length(f)).sum::<u64>();
    println!(
        "{} models: {} KB as .gltf with their buffers, {} KB as .glb",
        sources.len(),
        before.div_ceil(1024),
        after.div_ceil(1024)
    );

    if remove {
        for source in &sources {
            std::fs::remove_file(source)?;
        }
        for buffer in &buffers {
            // One that a model which was not converted still needs stays.
            let folder = buffer.parent().unwrap_or(Path::new(""));
            let mut needed = false;
            for other in gltf_files(folder)? {
                needed |= buffers_of(&other).is_ok_and(|files| files.contains(buffer));
            }
            if needed {
                println!("{} stays: another .gltf names it", buffer.display());
            } else {
                std::fs::remove_file(buffer)?;
            }
        }
    }
    Ok(())
}

fn length(file: &Path) -> u64 {
    std::fs::metadata(file).map_or(0, |m| m.len())
}

fn gltf_files(folder: &Path) -> anyhow::Result<Vec<PathBuf>> {
    let mut files = Vec::new();
    for entry in std::fs::read_dir(folder).with_context(|| folder.display().to_string())? {
        let path = entry?.path();
        if path.extension().is_some_and(|e| e == "gltf") {
            files.push(path);
        }
    }
    Ok(files)
}

/// The files a `.gltf` keeps its numbers in.
fn buffers_of(gltf: &Path) -> anyhow::Result<Vec<PathBuf>> {
    let document: Value = serde_json::from_slice(&std::fs::read(gltf)?)?;
    let folder = gltf.parent().unwrap_or(Path::new(""));
    let Some(buffers) = document.get("buffers").and_then(Value::as_array) else {
        bail!("no buffers");
    };
    Ok(buffers
        .iter()
        .filter_map(|b| b["uri"].as_str())
        .filter(|uri| !uri.starts_with("data:"))
        .map(|uri| folder.join(percent_decoded(uri)))
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A folder of its own, emptied first.
    fn folder(name: &str) -> PathBuf {
        let folder =
            std::env::temp_dir().join(format!("assetgen-glb-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&folder);
        std::fs::create_dir_all(&folder).unwrap();
        folder
    }

    fn floats(values: &[f32]) -> Vec<u8> {
        values.iter().flat_map(|f| f.to_le_bytes()).collect()
    }

    /// A triangle with a picture, a named empty node, and one joint that
    /// moves in a clip. The positions and indices are in `model.bin`, the
    /// rest in `clips.bin`; with `odd`, `model.bin` ends in a byte too many.
    fn write_model(folder: &Path, odd: bool) -> PathBuf {
        let mut own = floats(&[0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.25]);
        own.extend(floats(&[0.0, 0.0, 1.0, 0.0, 0.0, 1.0]));
        own.extend([0u16, 1, 2].iter().flat_map(|i| i.to_le_bytes()));
        let own_length = own.len();
        if odd {
            own.push(7);
        }
        let mut shared = floats(&[0.0, 1.5]);
        shared.extend(floats(&[0.0, 0.0, 0.0, 0.0, 2.0, 0.125]));
        // Joints 0 for every corner, then full weight on the first.
        shared.extend([0u8; 12]);
        shared.extend(floats(&[1.0, 0.0, 0.0, 0.0].repeat(3)));
        std::fs::write(folder.join("model.bin"), &own).unwrap();
        std::fs::write(folder.join("clips.bin"), &shared).unwrap();

        let mut picture = Vec::new();
        let mut encoder = png::Encoder::new(&mut picture, 2, 1);
        encoder.set_color(png::ColorType::Rgba);
        let mut writer = encoder.write_header().unwrap();
        writer
            .write_image_data(&[255, 0, 0, 255, 0, 0, 255, 255])
            .unwrap();
        writer.finish().unwrap();
        std::fs::create_dir_all(folder.join("textures")).unwrap();
        std::fs::write(folder.join("textures/two colours.png"), picture).unwrap();

        let document = json!({
            "asset": { "version": "2.0" },
            "scene": 0,
            "scenes": [{ "nodes": [0, 1, 2] }],
            "nodes": [
                { "name": "bone", "translation": [0.0, 0.1, 0.0] },
                { "name": "shape", "mesh": 0, "skin": 0 },
                { "name": "lamp", "translation": [1.0, 2.0, 3.3] },
            ],
            "skins": [{ "joints": [0] }],
            "meshes": [{ "primitives": [{
                "attributes": { "POSITION": 0, "TEXCOORD_0": 1, "JOINTS_0": 5, "WEIGHTS_0": 6 },
                "indices": 2, "material": 0,
            }] }],
            "materials": [{ "pbrMetallicRoughness": {
                "baseColorTexture": { "index": 0 }, "baseColorFactor": [0.1, 0.7, 1.0, 1.0],
            } }],
            "textures": [{ "source": 0 }],
            "images": [{ "uri": "textures/two%20colours.png" }],
            "animations": [{ "name": "rise",
                "samplers": [{ "input": 3, "output": 4, "interpolation": "LINEAR" }],
                "channels": [{ "sampler": 0, "target": { "node": 0, "path": "translation" } }],
            }],
            "buffers": [
                { "uri": "model.bin", "byteLength": own_length },
                { "uri": "clips.bin", "byteLength": shared.len() },
            ],
            "bufferViews": [
                { "buffer": 0, "byteLength": 36 },
                { "buffer": 0, "byteOffset": 36, "byteLength": 24 },
                { "buffer": 0, "byteOffset": 60, "byteLength": 6 },
                { "buffer": 1, "byteLength": 8 },
                { "buffer": 1, "byteOffset": 8, "byteLength": 24 },
                { "buffer": 1, "byteOffset": 32, "byteLength": 12 },
                { "buffer": 1, "byteOffset": 44, "byteLength": 48 },
            ],
            "accessors": [
                { "bufferView": 0, "componentType": 5126, "count": 3, "type": "VEC3",
                  "min": [0.0, 0.0, 0.0], "max": [1.0, 1.0, 0.25] },
                { "bufferView": 1, "componentType": 5126, "count": 3, "type": "VEC2" },
                { "bufferView": 2, "componentType": 5123, "count": 3, "type": "SCALAR" },
                { "bufferView": 3, "componentType": 5126, "count": 2, "type": "SCALAR",
                  "min": [0.0], "max": [1.5] },
                { "bufferView": 4, "componentType": 5126, "count": 2, "type": "VEC3" },
                { "bufferView": 5, "componentType": 5121, "count": 3, "type": "VEC4" },
                { "bufferView": 6, "componentType": 5126, "count": 3, "type": "VEC4" },
            ],
        });
        let path = folder.join("model.gltf");
        std::fs::write(&path, serde_json::to_vec_pretty(&document).unwrap()).unwrap();
        path
    }

    #[test]
    fn a_glb_is_the_same_model_in_one_file() {
        let folder = folder("same");
        let source = write_model(&folder, false);
        let pictures = Pictures::default();
        let (target, files) = convert(&source, false, &pictures).unwrap();
        assert_eq!(target, folder.join("model.glb"));
        assert_eq!(files, [folder.join("model.bin"), folder.join("clips.bin")]);
        assert!(!folder.join("model.glb.part").exists());

        // The test model is what it is meant to be, so the comparison in
        // `convert` had something to compare.
        let model = load_animated_gltf(&target).unwrap();
        assert_eq!(model.mesh.vertices.len(), 3);
        assert_eq!(model.mesh.indices, [0, 1, 2]);
        assert_eq!(model.mesh.textured.len(), 1);
        assert_eq!(model.rig.clip_names().collect::<Vec<_>>(), ["rise"]);
        assert_eq!(model.rig.clip_duration("rise"), Some(1.5));
        assert_eq!(load_gltf_marks(&target).unwrap().len(), 2);

        // It needs the picture and nothing else.
        std::fs::remove_file(&source).unwrap();
        std::fs::remove_file(folder.join("model.bin")).unwrap();
        std::fs::remove_file(folder.join("clips.bin")).unwrap();
        assert_eq!(load_animated_gltf(&target).unwrap(), model);

        let bytes = std::fs::read(&target).unwrap();
        assert_eq!(bytes.len() % 4, 0);
        let (document, bin) = unpack(&bytes).unwrap();
        // 66 bytes of the first buffer, filled up to 68, and 92 of the second.
        assert_eq!(document["buffers"], json!([{ "byteLength": 160 }]));
        assert_eq!(bin.len(), 160);
        assert_eq!(
            document["bufferViews"][4],
            json!({ "buffer": 0, "byteOffset": 76, "byteLength": 24 })
        );
        assert_eq!(
            document["bufferViews"][0],
            json!({ "buffer": 0, "byteLength": 36 })
        );
        assert_eq!(document["images"][0]["uri"], "textures/two%20colours.png");
    }

    #[test]
    fn an_existing_glb_is_not_overwritten_unless_asked() {
        let folder = folder("overwrite");
        let source = write_model(&folder, true);
        let pictures = Pictures::default();
        let target = folder.join("model.glb");
        std::fs::write(&target, b"mine").unwrap();
        let refused = convert(&source, false, &pictures).unwrap_err();
        assert!(format!("{refused:#}").contains("is there already"));
        assert_eq!(std::fs::read(&target).unwrap(), b"mine");

        convert(&source, true, &pictures).unwrap();
        let (document, bin) = unpack(&std::fs::read(&target).unwrap()).unwrap();
        // The byte after the end of the first buffer is not taken along.
        assert_eq!(document["buffers"][0]["byteLength"], 160);
        assert_eq!(bin[66..68], [0, 0]);
    }

    #[test]
    fn a_model_that_reads_differently_leaves_nothing_behind() {
        let folder = folder("differs");
        let source = write_model(&folder, false);
        let other = folder.join("other.gltf");
        let text = std::fs::read_to_string(&source).unwrap();
        std::fs::write(&other, text.replace("3.3", "3.4")).unwrap();
        let pictures = Pictures::default();
        assert!(same_model(&source, &source, &pictures).is_ok());
        let differs = same_model(&source, &other, &pictures).unwrap_err();
        assert!(format!("{differs:#}").contains("empty nodes"));

        // A buffer that is too short is found before anything is written.
        std::fs::write(folder.join("clips.bin"), [0u8; 10]).unwrap();
        let short = convert(&source, false, &pictures).unwrap_err();
        assert!(format!("{short:#}").contains("shorter"));
        assert!(!folder.join("model.glb").exists());
        assert!(!folder.join("model.glb.part").exists());
    }

    #[test]
    fn embedded_numbers_and_no_numbers_at_all() {
        let data = base64::engine::general_purpose::STANDARD.encode([1u8, 2, 3, 4, 5]);
        let folder = folder("embedded");
        let source = folder.join("embedded.gltf");
        let document = json!({
            "asset": { "version": "2.0" },
            "buffers": [{
                "byteLength": 5, "name": "all",
                "uri": format!("data:application/octet-stream;base64,{data}"),
            }],
        });
        std::fs::write(&source, document.to_string()).unwrap();
        let (bytes, files) = from_gltf(&source).unwrap();
        assert!(files.is_empty());
        let (read, bin) = unpack(&bytes).unwrap();
        assert_eq!(read["buffers"], json!([{ "byteLength": 5, "name": "all" }]));
        assert_eq!(bin, [1, 2, 3, 4, 5, 0, 0, 0]);

        let empty = json!({ "asset": { "version": "2.0" } });
        let bytes = pack(&empty, &[]).unwrap();
        assert_eq!(unpack(&bytes).unwrap(), (empty, Vec::new()));
        // Twelve bytes of header, eight of the one part, and the text.
        assert_eq!(bytes.len(), 20 + 28);

        assert!(unpack(b"glTF").is_err());
        assert!(unpack(&bytes[..bytes.len() - 4]).is_err());
        std::fs::write(&source, &bytes).unwrap();
        assert!(from_gltf(&source).is_err());
    }
}
