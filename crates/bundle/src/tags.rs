//! Which bundle a file goes into: its content tag. The tags there are is a list
//! in the `import.json` at the top, each with what it is for and, if wanted,
//! the files that belong to it by name. Besides, a file says its tag in its
//! `.meta` and a folder in a line of the `import.json` above it, as for how
//! files are imported (`crates/engine/IMPORT.md`). The `.meta` wins, then the
//! names in the list, then the folder. A tag that is not in the list is refused.

use std::collections::BTreeMap;
use std::io;
use std::path::{Path, PathBuf};

use serde::Deserialize;

use crate::bad;

/// A tag of the list: its name, and what belongs in it.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct Tag {
    pub name: String,
    #[serde(default)]
    pub about: String,
    /// Paths from the top with `/` that belong to it; `*` is any text.
    #[serde(default)]
    pub files: Vec<String>,
}

/// Whether a path fits a pattern in which `*` stands for any text.
fn fits(pattern: &str, path: &str) -> bool {
    let mut parts = pattern.split('*');
    let Some(rest) = path.strip_prefix(parts.next().unwrap_or("")) else {
        return false;
    };
    let mut rest = rest;
    let mut last = None;
    for part in parts {
        last = Some(part);
        match rest.find(part) {
            Some(at) => rest = &rest[at + part.len()..],
            None => return false,
        }
    }
    // Without a `*` all of it has to fit; else the end does.
    match last {
        None => rest.is_empty(),
        Some(last) => rest.is_empty() || path.ends_with(last),
    }
}

#[derive(Debug, Default, Deserialize)]
struct Folders {
    #[serde(default)]
    bundles: Vec<Tag>,
    #[serde(default)]
    folders: Vec<Folder>,
}

#[derive(Debug, Deserialize)]
struct Folder {
    folder: String,
    #[serde(default)]
    bundle: Option<String>,
}

#[derive(Debug, Default, Deserialize)]
struct Meta {
    #[serde(default)]
    bundle: Option<String>,
}

fn parsed<T: Default + for<'a> Deserialize<'a>>(file: &Path) -> io::Result<Option<T>> {
    match std::fs::read_to_string(file) {
        Ok(text) => {
            let read = serde_json::from_str(&text);
            read.map(Some)
                .map_err(|e| bad(format!("{}: {e}", file.display())))
        }
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error),
    }
}

/// The tags the `import.json` of a folder lists.
pub fn listed(root: &Path) -> io::Result<Vec<Tag>> {
    let folders: Option<Folders> = parsed(&root.join("import.json"))?;
    Ok(folders.unwrap_or_default().bundles)
}

/// The tag of each of these files that has one, by its path. `files`: paths
/// with `/` and where each file is, all below `root`. A `.meta` goes where the
/// file it is about goes. Err: a tag that the list at the top does not have.
pub fn of(root: &Path, files: &BTreeMap<String, PathBuf>) -> io::Result<BTreeMap<String, String>> {
    let known = listed(root)?;
    let mut tables: BTreeMap<PathBuf, Option<Folders>> = BTreeMap::new();
    let mut tags = BTreeMap::new();
    for (path, file) in files {
        // What a `.meta` is about decides for it too.
        let about = match file.extension() {
            Some(ending) if ending == "meta" => file.with_extension(""),
            _ => file.clone(),
        };
        let mut tag = None;
        // The nearest `import.json` above the file, as the engine reads it.
        for above in about.ancestors().skip(1) {
            if !tables.contains_key(above) {
                tables.insert(above.to_owned(), parsed(&above.join("import.json"))?);
            }
            if let Some(Some(table)) = tables.get(above) {
                let inside = about.strip_prefix(above).unwrap_or(&about);
                let inside = inside.to_string_lossy().replace('\\', "/");
                let fits = |line: &&Folder| {
                    let folder = line.folder.trim_matches('/');
                    let rest = inside.strip_prefix(folder);
                    folder.is_empty() || rest.is_some_and(|rest| rest.starts_with('/'))
                };
                // The line of the narrowest folder that says one.
                let lines = table.folders.iter().filter(fits);
                let lines = lines.filter(|line| line.bundle.is_some());
                let narrowest = lines.max_by_key(|line| line.folder.trim_matches('/').len());
                tag = narrowest.and_then(|line| line.bundle.clone());
                break;
            }
            if above == root {
                break;
            }
        }
        let mut meta = about.file_name().unwrap_or_default().to_owned();
        meta.push(".meta");
        let meta: Option<Meta> = parsed(&about.with_file_name(meta))?;
        let from_top = about.strip_prefix(root).unwrap_or(&about);
        let from_top = from_top.to_string_lossy().replace('\\', "/");
        let named = |tag: &&Tag| tag.files.iter().any(|pattern| fits(pattern, &from_top));
        let named = known.iter().find(named).map(|tag| tag.name.clone());
        let tag = meta.and_then(|meta| meta.bundle).or(named).or(tag);
        if let Some(tag) = tag {
            if !known.iter().any(|known| known.name == tag) {
                let names: Vec<&str> = known.iter().map(|tag| tag.name.as_str()).collect();
                let names = names.join(", ");
                return Err(bad(format!(
                    "{path}: there is no bundle \"{tag}\"; the import.json at the top lists: {names}"
                )));
            }
            tags.insert(path.clone(), tag);
        }
    }
    Ok(tags)
}

/// The file in a folder of the import that lists the files in it that are in
/// use, and where each came from (`engine::import::SOURCES`). It names files
/// of whoever built the game, so it is never packed.
pub const SOURCES: &str = "sources.txt";

/// For the files of a folder of the import that are in use: the asset each
/// was made from, if it is of one, by its path in that folder. `text` is its
/// [`SOURCES`], and `assets` says which paths are assets. A source is found by
/// the end of its path, since it was written with the path of some checkout.
/// A file that is not in the result is in nobody's use.
pub fn made_from(
    text: &str,
    assets: &BTreeMap<String, PathBuf>,
) -> BTreeMap<String, Option<String>> {
    let mut made = BTreeMap::new();
    for (name, source) in text.lines().filter_map(|line| line.split_once('\t')) {
        let source = source.replace('\\', "/");
        // The longest end that is an asset.
        let ends = source.match_indices('/').map(|(at, _)| &source[at + 1..]);
        let mut asset = std::iter::once(source.as_str()).chain(ends);
        let asset = asset.find(|end| assets.contains_key(*end));
        // The last line about a file counts.
        made.insert(name.to_owned(), asset.map(str::to_owned));
    }
    made
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::files_under;

    #[test]
    fn a_file_goes_where_its_meta_or_its_folder_says() {
        let root = std::env::temp_dir().join(format!("mmo-bundle-tags-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let put = |path: &str, text: &str| {
            let file = root.join(path);
            std::fs::create_dir_all(file.parent().unwrap()).unwrap();
            std::fs::write(file, text).unwrap();
        };
        put(
            "import.json",
            r#"{ "bundles": [{ "name": "town", "about": "houses" }, { "name": "beasts" }, { "name": "deep" },
                             { "name": "folk", "files": ["models/folk_*", "models/textures/char_*.png"] }],
                "folders": [{ "folder": "", "texture": { "max_size": 8 } },
                            { "folder": "models", "bundle": "town" },
                            { "folder": "models/deep", "bundle": "deep" }] }"#,
        );
        put("models/house.glb", "");
        put("models/wolf.glb", "");
        put("models/wolf.glb.meta", r#"{ "bundle": "beasts" }"#);
        put("models/deep/cave.glb", "");
        put(
            "models/deep/cave.glb.meta",
            r#"{ "texture": { "sharp": true } }"#,
        );
        put("sounds/coin.wav", "");
        put("models/folk_smith.glb", "");
        put("models/textures/char_player_n.png", "");
        put("models/textures/char_player_n.txt", "");
        let files = files_under(&root).unwrap();
        let tags = of(&root, &files).unwrap();
        let tag = |path: &str| tags.get(path).map(String::as_str);
        assert_eq!(tag("models/house.glb"), Some("town"));
        assert_eq!(tag("models/wolf.glb"), Some("beasts"));
        assert_eq!(tag("models/wolf.glb.meta"), Some("beasts"));
        assert_eq!(tag("models/deep/cave.glb"), Some("deep"));
        assert_eq!(tag("models/deep/cave.glb.meta"), Some("deep"));
        assert_eq!(tag("sounds/coin.wav"), None);
        assert_eq!(tag("models/folk_smith.glb"), Some("folk"));
        assert_eq!(tag("models/textures/char_player_n.png"), Some("folk"));
        assert_eq!(tag("models/textures/char_player_n.txt"), Some("town"));
        assert!(fits("a/*", "a/b/c") && fits("a/b", "a/b") && !fits("a/b", "a/bc"));
        assert!(fits("*.png", "x/y.png") && !fits("*.png", "x/y.png.meta") && !fits("b*", "ab"));
        assert_eq!(tag("import.json"), None);

        put("sounds/coin.wav.meta", r#"{ "bundle": "coins" }"#);
        let refused = of(&root, &files_under(&root).unwrap()).unwrap_err();
        assert!(
            refused.to_string().contains("town, beasts, deep, folk"),
            "{refused}"
        );
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn what_was_imported_is_traced_to_its_asset() {
        let assets = ["models/wolf.glb", "wolf.glb", "models/textures/a.png"];
        let assets = assets.map(|path| (path.to_owned(), PathBuf::new())).into();
        let text = "textures/01.tex\tD:/game/assets/models/textures/a.png\n\
                    meshes/02.mesh\tD:\\other\\assets\\models\\wolf.glb\n\
                    meshes/03.mesh\tD:/game/assets/models/gone.glb\n\
                    meshes/04.mesh\t-\n";
        let made = made_from(text, &assets);
        let of = |name: &str| made.get(name).map(|asset| asset.as_deref());
        assert_eq!(of("textures/01.tex"), Some(Some("models/textures/a.png")));
        assert_eq!(of("meshes/02.mesh"), Some(Some("models/wolf.glb")));
        // In use, of no asset that is there.
        assert_eq!(
            (of("meshes/03.mesh"), of("meshes/04.mesh")),
            (Some(None), Some(None))
        );
        assert_eq!(of("meshes/05.mesh"), None);
    }
}
