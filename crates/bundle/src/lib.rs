//! The files of the game packed for players: several bundles, each a file
//! with many files in it, and one manifest that names them. A player who
//! has an older set fetches only the bundles that changed.
//!
//! Development needs none of this: the game reads `assets` as it is. See
//! `crates/bundle/BUNDLES.md`.

use std::collections::BTreeMap;
use std::fs::File;
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

const MAGIC: &[u8; 4] = b"MMOB";
/// Changes with the layout of a bundle.
pub const VERSION: u32 = 1;
/// The name of the file that lists the bundles of a set.
pub const MANIFEST: &str = "bundles.json";
/// Bytes: a group of files that is larger is split into several bundles.
pub const MOST: u64 = 32 * 1024 * 1024;

/// 32 bytes that say what a file holds, as text.
pub fn hash(bytes: &[u8]) -> String {
    blake3::hash(bytes).to_hex().to_string()
}

fn bad(reason: impl Into<String>) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, reason.into())
}

/// Where a file is in a bundle.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    /// From the start of the bundle.
    pub offset: u64,
    pub size: u64,
    /// Of its contents.
    pub hash: [u8; 32],
}

/// Writes a bundle: the files in the order of their paths, so that the same
/// files always make the same bytes. Paths are with `/`.
pub fn write(mut to: impl Write, files: &BTreeMap<String, Vec<u8>>) -> io::Result<()> {
    let mut index = Vec::new();
    for path in files.keys() {
        let length = u16::try_from(path.len()).map_err(|_| bad(format!("{path}: too long")))?;
        index.extend(length.to_le_bytes());
        index.extend(path.as_bytes());
        // Offset, size and hash are filled in below.
        index.extend([0; 48]);
    }
    let count = u32::try_from(files.len()).map_err(|_| bad("too many files"))?;
    let index_len = u32::try_from(index.len()).map_err(|_| bad("the index is too long"))?;
    let mut offset = 16 + u64::from(index_len);
    let mut at = 0;
    for (path, bytes) in files {
        at += 2 + path.len();
        index[at..at + 8].copy_from_slice(&offset.to_le_bytes());
        index[at + 8..at + 16].copy_from_slice(&(bytes.len() as u64).to_le_bytes());
        index[at + 16..at + 48].copy_from_slice(blake3::hash(bytes).as_bytes());
        at += 48;
        offset += bytes.len() as u64;
    }
    to.write_all(MAGIC)?;
    to.write_all(&VERSION.to_le_bytes())?;
    to.write_all(&count.to_le_bytes())?;
    to.write_all(&index_len.to_le_bytes())?;
    to.write_all(&index)?;
    for bytes in files.values() {
        to.write_all(bytes)?;
    }
    Ok(())
}

/// Reads the list of files at the front of a bundle.
pub fn index(mut from: impl Read) -> io::Result<BTreeMap<String, Entry>> {
    let mut head = [0; 16];
    from.read_exact(&mut head)?;
    let number =
        |at: usize| u32::from_le_bytes([head[at], head[at + 1], head[at + 2], head[at + 3]]);
    if &head[..4] != MAGIC {
        return Err(bad("not a bundle"));
    }
    if number(4) != VERSION {
        return Err(bad(format!("a bundle of version {}", number(4))));
    }
    let mut bytes = vec![0; number(12) as usize];
    from.read_exact(&mut bytes)?;
    let mut entries = BTreeMap::new();
    let mut at = 0;
    let cut = || bad("the index is cut off");
    for _ in 0..number(8) {
        let length = bytes.get(at..at + 2).ok_or_else(cut)?;
        let length = usize::from(u16::from_le_bytes([length[0], length[1]]));
        let path = bytes.get(at + 2..at + 2 + length).ok_or_else(cut)?;
        let path = std::str::from_utf8(path).map_err(|_| bad("a path is not text"))?;
        at += 2 + length;
        let rest = bytes.get(at..at + 48).ok_or_else(cut)?;
        let whole = |part: &[u8]| u64::from_le_bytes(part.try_into().unwrap_or([0; 8]));
        let mut hash = [0; 32];
        hash.copy_from_slice(&rest[16..48]);
        let entry = Entry {
            offset: whole(&rest[..8]),
            size: whole(&rest[8..16]),
            hash,
        };
        entries.insert(path.to_owned(), entry);
        at += 48;
    }
    Ok(entries)
}

/// One bundle of a set, as the manifest names it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Listed {
    /// The name of its file.
    pub file: String,
    pub size: u64,
    /// Of the whole file.
    pub hash: String,
    /// How many files are in it.
    pub files: u32,
}

/// The bundles of a set.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct Manifest {
    pub version: u32,
    pub bundles: Vec<Listed>,
}

impl Manifest {
    pub fn read(folder: &Path) -> io::Result<Self> {
        let text = std::fs::read_to_string(folder.join(MANIFEST))?;
        serde_json::from_str(&text).map_err(|e| bad(e.to_string()))
    }

    /// The bundles of this set that somebody with the `old` one has to fetch,
    /// and the files of the old one that are of no use any more.
    pub fn changes_from(&self, old: &Self) -> (Vec<&Listed>, Vec<String>) {
        let had = |listed: &&Listed| !old.bundles.contains(listed);
        let fetch = self.bundles.iter().filter(had).collect();
        let kept = |file: &String| self.bundles.iter().any(|b| b.file == *file);
        let gone = old.bundles.iter().map(|b| b.file.clone());
        (fetch, gone.filter(|file| !kept(file)).collect())
    }
}

/// The name of the bundle a file goes into: the folder it is in, down to
/// `depth` folders, and, if `parts` is more than one, a part that follows
/// from its path alone, so that a new file changes one bundle and not all.
pub fn group(path: &str, depth: usize, parts: u32) -> String {
    let folders: Vec<&str> = path.split('/').collect();
    let folders = &folders[..folders.len().saturating_sub(1)];
    let mut name = folders[..folders.len().min(depth)].join("-");
    if name.is_empty() {
        "root".clone_into(&mut name);
    }
    if parts > 1 {
        let hash = blake3::hash(path.as_bytes());
        let first = u32::from_le_bytes(hash.as_bytes()[..4].try_into().unwrap_or([0; 4]));
        name = format!("{name}-{:02}", first % parts);
    }
    name
}

/// Into how many parts a group of this many bytes is split: a power of two,
/// so that it changes rarely.
pub fn parts(bytes: u64) -> u32 {
    let mut parts = 1;
    while bytes / u64::from(parts) > MOST && parts < 64 {
        parts *= 2;
    }
    parts
}

/// Packs files into bundles in `out` and writes the manifest. `files` are
/// paths with `/` and where each is read from. Returns the manifest.
pub fn pack(files: &BTreeMap<String, PathBuf>, out: &Path) -> io::Result<Manifest> {
    std::fs::create_dir_all(out)?;
    // First by top folder; what is too large for one bundle, in parts.
    let mut sizes: BTreeMap<String, u64> = BTreeMap::new();
    for (path, from) in files {
        *sizes.entry(group(path, 1, 1)).or_default() += std::fs::metadata(from)?.len();
    }
    let mut groups: BTreeMap<String, BTreeMap<String, Vec<u8>>> = BTreeMap::new();
    for (path, from) in files {
        let parts = parts(sizes[&group(path, 1, 1)]);
        let bytes = std::fs::read(from)?;
        groups
            .entry(group(path, 1, parts))
            .or_default()
            .insert(path.clone(), bytes);
    }
    let mut manifest = Manifest {
        version: VERSION,
        bundles: Vec::new(),
    };
    for (name, files) in &groups {
        let mut bytes = Vec::new();
        write(&mut bytes, files)?;
        let file = format!("{name}.bundle");
        std::fs::write(out.join(&file), &bytes)?;
        manifest.bundles.push(Listed {
            file,
            size: bytes.len() as u64,
            hash: hash(&bytes),
            files: files.len() as u32,
        });
    }
    let text = serde_json::to_string_pretty(&manifest).map_err(|e| bad(e.to_string()))?;
    std::fs::write(out.join(MANIFEST), text + "\n")?;
    Ok(manifest)
}

/// Every file under a folder, with its path from there with `/`. Files and
/// folders whose name begins with a dot are left out.
pub fn files_under(folder: &Path) -> io::Result<BTreeMap<String, PathBuf>> {
    let mut found = BTreeMap::new();
    let mut folders = vec![folder.to_owned()];
    while let Some(next) = folders.pop() {
        for entry in std::fs::read_dir(&next)? {
            let path = entry?.path();
            let name = path.file_name().unwrap_or_default().to_string_lossy();
            if name.starts_with('.') {
                continue;
            }
            if path.is_dir() {
                folders.push(path);
            } else if let Ok(inside) = path.strip_prefix(folder) {
                found.insert(inside.to_string_lossy().replace('\\', "/"), path.clone());
            }
        }
    }
    Ok(found)
}

/// A set of bundles that files are read from.
pub struct Bundles {
    folder: PathBuf,
    /// For each file, the bundle it is in and where.
    files: BTreeMap<String, (usize, Entry)>,
    names: Vec<String>,
}

impl Bundles {
    /// Opens the set in a folder: reads its manifest and the list of files
    /// of every bundle, and nothing else yet.
    pub fn open(folder: &Path) -> io::Result<Self> {
        let manifest = Manifest::read(folder)?;
        let mut files = BTreeMap::new();
        let mut names = Vec::new();
        for (number, listed) in manifest.bundles.iter().enumerate() {
            let entries = index(io::BufReader::new(File::open(folder.join(&listed.file))?))?;
            for (path, entry) in entries {
                files.insert(path, (number, entry));
            }
            names.push(listed.file.clone());
        }
        Ok(Self {
            folder: folder.to_owned(),
            files,
            names,
        })
    }

    pub fn has(&self, path: &str) -> bool {
        self.files.contains_key(path)
    }

    /// The paths of all files, sorted.
    pub fn paths(&self) -> impl Iterator<Item = &str> {
        self.files.keys().map(String::as_str)
    }

    /// The contents of a file. `NotFound` if no bundle has it; `InvalidData`
    /// if what is read is not what was packed.
    pub fn read(&self, path: &str) -> io::Result<Vec<u8>> {
        let (bundle, entry) = self
            .files
            .get(path)
            .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, path.to_owned()))?;
        let mut file = File::open(self.folder.join(&self.names[*bundle]))?;
        file.seek(SeekFrom::Start(entry.offset))?;
        let mut bytes = vec![0; usize::try_from(entry.size).map_err(|_| bad("too large"))?];
        file.read_exact(&mut bytes)?;
        if *blake3::hash(&bytes).as_bytes() != entry.hash {
            return Err(bad(format!("{path}: the bundle is damaged")));
        }
        Ok(bytes)
    }

    /// Writes the files below `name/` into `into/name` as files, for what reads a
    /// folder by itself. A file that is there already and is what was packed stays;
    /// one that is another is written again; one that no bundle has is removed.
    /// Returns how many there are and how many were written; nothing is touched
    /// if no bundle has such a file.
    pub fn unpack(&self, name: &str, into: &Path) -> io::Result<(usize, usize)> {
        let begin = format!("{name}/");
        let packed = self.files.range(begin.clone()..);
        let packed = packed.take_while(|(path, _)| path.starts_with(&begin));
        let packed: Vec<(&String, &Entry)> =
            packed.map(|(path, (_, entry))| (path, entry)).collect();
        if packed.is_empty() {
            return Ok((0, 0));
        }
        let folder = into.join(name);
        let mut written = 0;
        for (path, entry) in &packed {
            let file = into.join(path);
            let same = std::fs::read(&file)
                .is_ok_and(|bytes| *blake3::hash(&bytes).as_bytes() == entry.hash);
            if same {
                continue;
            }
            if let Some(parent) = file.parent() {
                std::fs::create_dir_all(parent)?;
            }
            std::fs::write(&file, self.read(path)?)?;
            written += 1;
        }
        for (path, file) in files_under(&folder)? {
            if !self.files.contains_key(&format!("{begin}{path}")) {
                std::fs::remove_file(file)?;
            }
        }
        Ok((packed.len(), written))
    }

    /// Checks every bundle against the manifest. The names of those that are
    /// missing or not what the manifest says.
    pub fn damaged(folder: &Path) -> io::Result<Vec<String>> {
        let manifest = Manifest::read(folder)?;
        let mut damaged = Vec::new();
        for listed in &manifest.bundles {
            let good = std::fs::read(folder.join(&listed.file))
                .is_ok_and(|bytes| hash(&bytes) == listed.hash);
            if !good {
                damaged.push(listed.file.clone());
            }
        }
        Ok(damaged)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn folder(name: &str) -> PathBuf {
        let folder = std::env::temp_dir().join(format!("mmo-bundle-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&folder);
        std::fs::create_dir_all(&folder).unwrap();
        folder
    }

    fn put(folder: &Path, path: &str, bytes: &[u8]) {
        let file = folder.join(path);
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(file, bytes).unwrap();
    }

    #[test]
    fn what_is_packed_is_read_again_and_damage_is_noticed() {
        let assets = folder("assets");
        put(&assets, "ui/hud.json", b"{}");
        put(&assets, "ui/images/frame.png", &[7; 300]);
        put(&assets, "sounds/coin.wav", &[1, 2, 3]);
        put(&assets, "top.txt", b"top");
        put(&assets, ".hidden/secret", b"no");
        // How files are imported goes with them.
        put(&assets, "import.json", b"{}");
        put(&assets, "ui/images/frame.png.meta", b"{}");
        let out = folder("out");
        let files = files_under(&assets).unwrap();
        assert_eq!(files.len(), 6);
        let manifest = pack(&files, &out).unwrap();
        let names: Vec<&str> = manifest.bundles.iter().map(|b| b.file.as_str()).collect();
        assert_eq!(names, ["root.bundle", "sounds.bundle", "ui.bundle"]);

        let bundles = Bundles::open(&out).unwrap();
        assert_eq!(bundles.read("ui/images/frame.png").unwrap(), vec![7; 300]);
        assert_eq!(bundles.read("sounds/coin.wav").unwrap(), [1, 2, 3]);
        assert!(bundles.has("top.txt") && !bundles.has(".hidden/secret"));
        assert!(bundles.has("import.json") && bundles.has("ui/images/frame.png.meta"));
        let missing = bundles.read("ui/none.png").unwrap_err();
        assert_eq!(missing.kind(), io::ErrorKind::NotFound);
        assert!(Bundles::damaged(&out).unwrap().is_empty());

        // One byte of a file is changed.
        let file = out.join("ui.bundle");
        let mut bytes = std::fs::read(&file).unwrap();
        let last = bytes.len() - 1;
        bytes[last] ^= 1;
        std::fs::write(&file, bytes).unwrap();
        assert_eq!(Bundles::damaged(&out).unwrap(), ["ui.bundle"]);
        // The last file of the bundle.
        let damaged = Bundles::open(&out)
            .unwrap()
            .read("ui/images/frame.png.meta");
        assert_eq!(damaged.unwrap_err().kind(), io::ErrorKind::InvalidData);
        for folder in [assets, out] {
            std::fs::remove_dir_all(folder).unwrap();
        }
    }

    #[test]
    fn the_same_files_make_the_same_bundles_and_a_change_touches_one() {
        let assets = folder("same");
        put(&assets, "ui/a.png", &[1; 50]);
        put(&assets, "ui/b.png", &[2; 50]);
        put(&assets, "sounds/a.wav", &[3; 50]);
        let (first, second, third) = (folder("first"), folder("second"), folder("third"));
        let old = pack(&files_under(&assets).unwrap(), &first).unwrap();
        assert_eq!(pack(&files_under(&assets).unwrap(), &second).unwrap(), old);
        put(&assets, "ui/b.png", &[9; 50]);
        put(&assets, "models/new.glb", &[4; 10]);
        std::fs::remove_file(assets.join("sounds/a.wav")).unwrap();
        let new = pack(&files_under(&assets).unwrap(), &third).unwrap();
        let (fetch, gone) = new.changes_from(&old);
        let fetch: Vec<&str> = fetch.iter().map(|b| b.file.as_str()).collect();
        assert_eq!(fetch, ["models.bundle", "ui.bundle"]);
        assert_eq!(gone, ["sounds.bundle"]);
        for folder in [assets, first, second, third] {
            std::fs::remove_dir_all(folder).unwrap();
        }
    }

    #[test]
    fn a_large_group_is_split_by_the_paths_alone() {
        assert_eq!((parts(1), parts(MOST), parts(MOST + 1)), (1, 1, 2));
        assert_eq!(parts(MOST * 5), 8);
        assert_eq!(group("models/textures/stone.png", 1, 1), "models");
        assert_eq!(group("top.txt", 1, 1), "root");
        let part = group("models/barrel.glb", 1, 4);
        assert!(part.starts_with("models-0") && part == group("models/barrel.glb", 1, 4));
        // With enough files every part gets some.
        let used: std::collections::BTreeSet<String> = (0..200)
            .map(|i| group(&format!("models/{i}.glb"), 1, 4))
            .collect();
        assert_eq!(used.len(), 4);
    }

    #[test]
    fn what_is_not_a_bundle_is_refused() {
        assert!(index(&b"MMOX\x01\0\0\0\0\0\0\0\0\0\0\0"[..]).is_err());
        assert!(index(&b"MMOB\x09\0\0\0\0\0\0\0\0\0\0\0"[..]).is_err());
        // It says one file and has none.
        assert!(index(&b"MMOB\x01\0\0\0\x01\0\0\0\0\0\0\0"[..]).is_err());
        assert!(index(&b"MM"[..]).is_err());
    }

    #[test]
    fn a_folder_is_taken_out_and_kept_as_it_was_packed() {
        let assets = folder("unpack-assets");
        put(&assets, "ui/hud.json", b"{}");
        put(&assets, "ui/images/frame.png", &[7; 300]);
        put(&assets, "uix/other.json", b"no");
        let out = folder("unpack-out");
        pack(&files_under(&assets).unwrap(), &out).unwrap();
        let bundles = Bundles::open(&out).unwrap();
        let into = folder("unpack-into");
        assert_eq!(bundles.unpack("ui", &into).unwrap(), (2, 2));
        assert_eq!(
            std::fs::read(into.join("ui/images/frame.png")).unwrap(),
            vec![7; 300]
        );
        assert!(!into.join("uix").exists());
        // Nothing to do; then one file is changed and one is there that was not packed.
        assert_eq!(bundles.unpack("ui", &into).unwrap(), (2, 0));
        put(&into, "ui/hud.json", b"{ }");
        put(&into, "ui/old/gone.json", b"{}");
        assert_eq!(bundles.unpack("ui", &into).unwrap(), (2, 1));
        assert_eq!(std::fs::read(into.join("ui/hud.json")).unwrap(), b"{}");
        assert!(!into.join("ui/old/gone.json").exists());
        // What no bundle has leaves the folder alone.
        assert_eq!(bundles.unpack("data", &into).unwrap(), (0, 0));
        assert!(!into.join("data").exists());
    }
}
