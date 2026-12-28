//! From a folder with the game to what the download server hands out.
//!
//! The server never holds the files of the game, only their pieces, in packs.
//! A release adds one pack with the pieces that no earlier one has, so what
//! has to be uploaded is as small as what players fetch.

use std::collections::{BTreeMap, HashMap};
use std::fs::File;
use std::io::{BufReader, BufWriter, Read, Write};
use std::path::{Path, PathBuf};

use anyhow::{ensure, Context, Result};
use patch::release::{FileEntry, Hash, Packed, Piece, FORMAT, PIECE};
use patch::{Release, SigningKey};

use crate::publish;

/// The channel a new release goes to. Players are on [`publish::STABLE`].
pub const NEXT: &str = "next";

pub struct Details<'a> {
    pub name: &'a str,
    pub notes: &'a str,
    /// The program to start, a file of the folder.
    pub run: &'a str,
    pub launcher: Option<&'a Path>,
}

/// Where a piece is on the server.
#[derive(Clone)]
struct Stored {
    pack: Hash,
    at: u64,
    packed: Option<Packed>,
}

struct Packer {
    known: HashMap<Hash, Stored>,
    /// The new pack. Its name is its hash, known only at the end; until then
    /// its pieces are filed under `NEW`.
    out: BufWriter<File>,
    hasher: blake3::Hasher,
    written: u64,
}

const NEW: Hash = Hash([0; 32]);

pub struct Made {
    pub release: Release,
    /// Bytes of the new pack: what has to be uploaded.
    pub new_bytes: u64,
}

/// Makes the release after those in `store` and signs it. It is put on the
/// channel [`NEXT`]; nobody else's launcher looks there.
pub fn make(folder: &Path, store: &Path, details: &Details, key: &SigningKey) -> Result<Made> {
    let packs = store.join("packs");
    std::fs::create_dir_all(&packs)?;
    let mut known = HashMap::new();
    let mut number = 0;
    for channel in [publish::STABLE, NEXT] {
        let Some(old) = publish::read(store, channel, key)? else {
            continue;
        };
        number = number.max(old.number);
        for piece in old
            .files
            .iter()
            .chain(&old.launcher)
            .flat_map(|f| &f.pieces)
        {
            let pack = old.packs[piece.pack as usize];
            if packs.join(pack.to_string()).is_file() {
                let (at, packed) = (piece.at, piece.packed.clone());
                known.insert(piece.hash, Stored { pack, at, packed });
            }
        }
    }

    let unfinished = store.join("pack.new");
    let mut packer = Packer {
        known,
        out: BufWriter::new(File::create(&unfinished)?),
        hasher: blake3::Hasher::new(),
        written: 0,
    };
    let mut files = Vec::new();
    for (path, file) in files_under(folder)? {
        files.push(packer.file(path, &file)?);
    }
    let launcher = match details.launcher {
        Some(file) => {
            let name = file.file_name().unwrap_or_default().to_string_lossy();
            Some(packer.file(name.into_owned(), file)?)
        }
        None => None,
    };
    let Packer {
        out,
        hasher,
        written,
        ..
    } = packer;
    out.into_inner()?.sync_all()?;
    let new = Hash(*hasher.finalize().as_bytes());
    if written > 0 {
        std::fs::rename(&unfinished, packs.join(new.to_string()))?;
    } else {
        std::fs::remove_file(&unfinished)?;
    }

    // Until here a piece has the number of its pack in `names`.
    let mut release = Release {
        needs: FORMAT,
        number: number + 1,
        name: details.name.to_owned(),
        channel: NEXT.to_owned(),
        notes: details.notes.to_owned(),
        run: details.run.to_owned(),
        packs: Vec::new(),
        files: Vec::new(),
        launcher: None,
    };
    let mut numbers: BTreeMap<Hash, u32> = BTreeMap::new();
    let mut finished = |(mut entry, stored): (FileEntry, Vec<Hash>)| {
        for (piece, pack) in entry.pieces.iter_mut().zip(stored) {
            let pack = if pack == NEW { new } else { pack };
            piece.pack = *numbers.entry(pack).or_insert_with(|| {
                release.packs.push(pack);
                release.packs.len() as u32 - 1
            });
        }
        entry
    };
    let files: Vec<FileEntry> = files.into_iter().map(&mut finished).collect();
    let launcher = launcher.map(&mut finished);
    release.files = files;
    release.launcher = launcher;
    publish::write(store, &release, key)?;
    Ok(Made {
        release,
        new_bytes: written,
    })
}

impl Packer {
    /// Cuts a file into pieces and stores those that are new. The hashes are
    /// the packs of the pieces.
    fn file(&mut self, path: String, from: &Path) -> Result<(FileEntry, Vec<Hash>)> {
        let whole = std::fs::metadata(from)?.len();
        // Encrypted: compressing that is of no use.
        let is_bundle = path.ends_with(".bundle");
        let cuts = if is_bundle {
            bundle_cuts(from, whole).with_context(|| path.clone())?
        } else {
            vec![whole]
        };
        let mut reader = BufReader::with_capacity(1 << 20, File::open(from)?);
        let mut hasher = blake3::Hasher::new();
        let (mut pieces, mut packs) = (Vec::new(), Vec::new());
        let mut at = 0;
        for cut in cuts {
            while at < cut {
                let size = (cut - at).min(u64::from(PIECE)) as usize;
                let mut bytes = vec![0; size];
                reader.read_exact(&mut bytes)?;
                hasher.update(&bytes);
                at += size as u64;
                let hash = Hash::of(&bytes);
                let stored = self.piece(hash, bytes, !is_bundle)?;
                packs.push(stored.pack);
                pieces.push(Piece {
                    hash,
                    size: size as u32,
                    pack: 0,
                    at: stored.at,
                    packed: stored.packed,
                });
            }
        }
        let entry = FileEntry {
            path,
            size: whole,
            hash: Hash(*hasher.finalize().as_bytes()),
            pieces,
        };
        Ok((entry, packs))
    }

    fn piece(&mut self, hash: Hash, bytes: Vec<u8>, compress: bool) -> Result<Stored> {
        if let Some(stored) = self.known.get(&hash) {
            return Ok(stored.clone());
        }
        let smaller = if compress {
            let packed = zstd::bulk::compress(&bytes, 19)?;
            (packed.len() < bytes.len()).then_some(packed)
        } else {
            None
        };
        let packed = smaller.as_ref().map(|packed| Packed {
            size: packed.len() as u32,
            hash: Hash::of(packed),
        });
        let bytes = smaller.unwrap_or(bytes);
        let stored = Stored {
            pack: NEW,
            at: self.written,
            packed,
        };
        self.out.write_all(&bytes)?;
        self.hasher.update(&bytes);
        self.written += bytes.len() as u64;
        self.known.insert(hash, stored.clone());
        Ok(stored)
    }
}

/// Where the files in a bundle end. An unchanged file is the same bytes in
/// every bundle, only in another place: cut there, its pieces stay the same.
fn bundle_cuts(file: &Path, whole: u64) -> Result<Vec<u64>> {
    let entries = bundle::index(BufReader::new(File::open(file)?))?;
    let mut cuts: Vec<u64> = entries
        .values()
        .flat_map(|entry| [entry.offset, entry.offset + entry.size])
        .chain([whole])
        .collect();
    cuts.sort_unstable();
    cuts.dedup();
    ensure!(cuts.last() == Some(&whole), "its list is not of this file");
    Ok(cuts)
}

/// Every file, by its path with `/`. Unlike for bundles nothing is left out:
/// what does not belong in the game does not belong in the folder.
fn files_under(folder: &Path) -> Result<BTreeMap<String, PathBuf>> {
    let mut found = BTreeMap::new();
    let mut folders = vec![folder.to_owned()];
    while let Some(next) = folders.pop() {
        let entries = std::fs::read_dir(&next);
        for entry in entries.with_context(|| format!("cannot read {}", next.display()))? {
            let path = entry?.path();
            if path.is_dir() {
                folders.push(path);
            } else {
                let inside = path.strip_prefix(folder)?.to_string_lossy();
                found.insert(inside.replace('\\', "/"), path.clone());
            }
        }
    }
    Ok(found)
}
