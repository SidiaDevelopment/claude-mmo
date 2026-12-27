//! Which other files a model is made of, found out without loading it: for
//! whoever shows a model again when one of its files has changed.

use std::io::Read;
use std::path::{Path, PathBuf};

use serde::Deserialize;

#[derive(Deserialize)]
struct Document {
    #[serde(default)]
    images: Vec<Image>,
}

#[derive(Deserialize)]
struct Image {
    #[serde(default)]
    uri: Option<String>,
}

/// The description of a model: the first part of a `.glb`, all of a `.gltf`.
fn description(path: &Path) -> std::io::Result<Vec<u8>> {
    let mut file = std::fs::File::open(path)?;
    let mut start = [0; 20];
    let mut read = 0;
    while read < start.len() {
        match file.read(&mut start[read..])? {
            0 => break,
            more => read += more,
        }
    }
    let number =
        |at: usize| u32::from_le_bytes([start[at], start[at + 1], start[at + 2], start[at + 3]]);
    if read == start.len() && &start[..4] == b"glTF" && &start[16..] == b"JSON" {
        // Never more than the file says it has as a whole.
        let length = number(12).min(number(8));
        let mut json = Vec::new();
        file.take(u64::from(length)).read_to_end(&mut json)?;
        return Ok(json);
    }
    let mut all = start[..read].to_vec();
    file.read_to_end(&mut all)?;
    Ok(all)
}

/// A file name as it is written in a glTF file may have `%20` for a space.
fn decoded(uri: &str) -> String {
    let mut bytes = Vec::with_capacity(uri.len());
    let mut rest = uri.as_bytes();
    while let [first, tail @ ..] = rest {
        let hex = |b: u8| char::from(b).to_digit(16);
        match (first, tail) {
            (b'%', [high, low, after @ ..]) if hex(*high).is_some() && hex(*low).is_some() => {
                bytes.push((hex(*high).unwrap_or(0) * 16 + hex(*low).unwrap_or(0)) as u8);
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

/// The pictures that a glTF file (`.gltf` or `.glb`) names as files of their
/// own, used or not, as paths from the folder of the model. Only the
/// description of the model is read. A file that cannot be read has none.
pub fn model_pictures(path: impl AsRef<Path>) -> Vec<PathBuf> {
    let path = path.as_ref();
    let Ok(json) = description(path) else {
        return Vec::new();
    };
    let Ok(document) = serde_json::from_slice::<Document>(&json) else {
        return Vec::new();
    };
    let folder = path.parent().unwrap_or(Path::new(""));
    let named = document.images.into_iter().filter_map(|image| image.uri);
    let mut files: Vec<PathBuf> = Vec::new();
    for uri in named.filter(|uri| !uri.starts_with("data:")) {
        // The loader opens the name as it is written, and its decoded form.
        for name in [decoded(&uri), uri] {
            let file = folder.join(name);
            if !files.contains(&file) {
                files.push(file);
            }
        }
    }
    files
}

#[cfg(test)]
mod tests {
    use super::*;

    fn folder(name: &str) -> PathBuf {
        let folder = std::env::temp_dir().join(format!("mmo-model-files-{name}"));
        std::fs::create_dir_all(&folder).unwrap();
        folder
    }

    #[test]
    fn the_pictures_of_a_gltf_and_of_a_glb_are_named() {
        let folder = folder("named");
        let json = r#"{"asset":{"version":"2.0"},"images":[
            {"uri":"textures/wood.png"},{"uri":"my%20stone.png"},
            {"uri":"data:image/png;base64,AAAA"},{"bufferView":0}]}"#;
        let expected = [
            folder.join("textures/wood.png"),
            folder.join("my stone.png"),
            folder.join("my%20stone.png"),
        ];
        let gltf = folder.join("a.gltf");
        std::fs::write(&gltf, json).unwrap();
        assert_eq!(model_pictures(&gltf), expected);

        let mut glb = b"glTF".to_vec();
        glb.extend(2_u32.to_le_bytes());
        glb.extend((20 + json.len() as u32 + 8 + 4).to_le_bytes());
        glb.extend((json.len() as u32).to_le_bytes());
        glb.extend(b"JSON");
        glb.extend(json.as_bytes());
        glb.extend(4_u32.to_le_bytes());
        glb.extend(b"BIN\0");
        glb.extend([1, 2, 3, 4]);
        let file = folder.join("a.glb");
        std::fs::write(&file, glb).unwrap();
        assert_eq!(model_pictures(&file), expected);
    }

    #[test]
    fn a_file_that_is_no_model_has_no_pictures() {
        let folder = folder("broken");
        let file = folder.join("half.glb");
        std::fs::write(&file, b"glTF\x02\0\0\0").unwrap();
        assert!(model_pictures(&file).is_empty());
        assert!(model_pictures(folder.join("nothing.glb")).is_empty());
    }

    #[test]
    fn the_models_of_the_game_name_their_textures() {
        let barrel = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets/models/barrel.glb");
        let pictures = model_pictures(&barrel);
        assert!(!pictures.is_empty());
        assert!(
            pictures.iter().all(|picture| picture.is_file()),
            "{pictures:?}"
        );
    }
}
