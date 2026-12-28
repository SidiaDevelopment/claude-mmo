//! A release: every file of the game, cut into pieces, and where the
//! download server has each piece. It is signed, so that whoever takes over
//! the server still cannot hand out another game.

use std::collections::HashSet;
use std::io::Read;

use ed25519_dalek::{Signature, Signer, SigningKey, VerifyingKey};
use serde::{Deserialize, Deserializer, Serialize, Serializer};

use crate::{Problem, Result};

/// What this program understands. A release that `needs` more is only for a
/// newer launcher.
pub const FORMAT: u32 = 1;
/// The largest piece. What is fetched is kept piece by piece.
pub const PIECE: u32 = 1024 * 1024;
/// The largest list this program reads, before and after unpacking.
pub const MOST_SEALED: u64 = 32 * 1024 * 1024;
const MOST_TEXT: u64 = 256 * 1024 * 1024;
/// Signed with the list, so that a signature is good for nothing else.
const MAGIC: &[u8; 8] = b"MMOREL01";
const SIGNATURE: usize = 64;

/// BLAKE3, as text in the list.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Hash(pub [u8; 32]);

impl Hash {
    pub fn of(bytes: &[u8]) -> Self {
        Self(*blake3::hash(bytes).as_bytes())
    }
}

impl std::fmt::Display for Hash {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&blake3::Hash::from_bytes(self.0).to_hex())
    }
}

impl std::str::FromStr for Hash {
    type Err = String;
    fn from_str(text: &str) -> std::result::Result<Self, String> {
        let hash = blake3::Hash::from_hex(text).map_err(|e| e.to_string())?;
        Ok(Self(*hash.as_bytes()))
    }
}

impl Serialize for Hash {
    fn serialize<S: Serializer>(&self, to: S) -> std::result::Result<S::Ok, S::Error> {
        to.collect_str(self)
    }
}

impl<'de> Deserialize<'de> for Hash {
    fn deserialize<D: Deserializer<'de>>(from: D) -> std::result::Result<Self, D::Error> {
        let text = String::deserialize(from)?;
        text.parse().map_err(serde::de::Error::custom)
    }
}

/// How a piece is stored if not as it is: compressed with zstd.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Packed {
    pub size: u32,
    /// Checked before anything is unpacked.
    pub hash: Hash,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Piece {
    /// Of the bytes in the file.
    pub hash: Hash,
    pub size: u32,
    /// Which of [`Release::packs`] has it, and from which byte on.
    pub pack: u32,
    pub at: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub packed: Option<Packed>,
}

impl Piece {
    /// Its bytes on the server.
    pub fn stored(&self) -> u32 {
        self.packed.as_ref().map_or(self.size, |packed| packed.size)
    }

    /// The bytes of the file, from those on the server.
    pub fn unpack(&self, stored: Vec<u8>) -> Option<Vec<u8>> {
        let bytes = match &self.packed {
            None => stored,
            Some(packed) => {
                if Hash::of(&stored) != packed.hash {
                    return None;
                }
                zstd::bulk::decompress(&stored, self.size as usize).ok()?
            }
        };
        (Hash::of(&bytes) == self.hash).then_some(bytes)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileEntry {
    /// From the folder of the game, with `/`.
    pub path: String,
    pub size: u64,
    pub hash: Hash,
    /// One after the other they are the file.
    pub pieces: Vec<Piece>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Release {
    /// The [`FORMAT`] a launcher has to understand.
    pub needs: u32,
    /// Only ever goes up.
    pub number: u64,
    /// What players call it, "0.3".
    pub name: String,
    /// Who it is for: "stable", "next".
    pub channel: String,
    /// What is new, for the window of the launcher.
    pub notes: String,
    /// The file that is started.
    pub run: String,
    /// The files on the server that hold the pieces.
    pub packs: Vec<Hash>,
    pub files: Vec<FileEntry>,
    /// The launcher itself. Not a file of the game.
    pub launcher: Option<FileEntry>,
}

impl Release {
    pub fn size(&self) -> u64 {
        self.files.iter().map(|file| file.size).sum()
    }

    pub fn file(&self, path: &str) -> Option<&FileEntry> {
        self.files.iter().find(|file| file.path == path)
    }

    fn check(&self) -> std::result::Result<(), String> {
        let mut paths = HashSet::new();
        for file in &self.files {
            check_path(&file.path)?;
            // Windows does not tell them apart.
            if !paths.insert(file.path.to_lowercase()) {
                return Err(format!("{} is in it twice", file.path));
            }
        }
        if self.file(&self.run).is_none() {
            return Err(format!("{} is to be started and is missing", self.run));
        }
        for file in self.files.iter().chain(&self.launcher) {
            let mut size = 0;
            for piece in &file.pieces {
                let good = (1..=PIECE).contains(&piece.size)
                    && (1..=piece.size).contains(&piece.stored())
                    && (piece.pack as usize) < self.packs.len()
                    && piece.at.checked_add(u64::from(PIECE)).is_some();
                if !good {
                    return Err(format!("a piece of {} makes no sense", file.path));
                }
                size += u64::from(piece.size);
            }
            if size != file.size {
                return Err(format!("the pieces of {} are not the file", file.path));
            }
        }
        Ok(())
    }

    /// The list with its signature, as it is on the server.
    pub fn seal(&self, key: &SigningKey) -> std::result::Result<Vec<u8>, String> {
        self.check()?;
        let text = serde_json::to_vec(self).map_err(|e| e.to_string())?;
        let packed = zstd::bulk::compress(&text, 19).map_err(|e| e.to_string())?;
        let mut signed = MAGIC.to_vec();
        signed.extend(packed);
        let signature = key.sign(&signed).to_bytes();
        signed.splice(MAGIC.len()..MAGIC.len(), signature);
        Ok(signed)
    }

    /// Reads a list from [`Release::seal`]. Nothing of it is looked at before
    /// its signature was found to be good.
    pub fn open(sealed: &[u8], key: &VerifyingKey) -> Result<Self> {
        let untrusted = |why: &str| Problem::Untrusted(why.to_owned());
        let rest = sealed
            .strip_prefix(MAGIC)
            .ok_or_else(|| untrusted("it is no release"))?;
        let (signature, packed) = rest
            .split_first_chunk::<SIGNATURE>()
            .ok_or_else(|| untrusted("it is cut off"))?;
        let mut signed = MAGIC.to_vec();
        signed.extend(packed);
        key.verify_strict(&signed, &Signature::from_bytes(signature))
            .map_err(|_| untrusted("its signature is wrong"))?;

        let read = || -> std::io::Result<Vec<u8>> {
            let mut text = Vec::new();
            zstd::stream::read::Decoder::new(packed)?
                .take(MOST_TEXT)
                .read_to_end(&mut text)?;
            Ok(text)
        };
        let text = read().map_err(|e| Problem::Untrusted(e.to_string()))?;
        // First only this: the rest may look different one day.
        #[derive(Deserialize)]
        struct Needs {
            needs: u32,
        }
        let needs: Needs =
            serde_json::from_slice(&text).map_err(|e| Problem::Untrusted(e.to_string()))?;
        if needs.needs > FORMAT {
            return Err(Problem::OldLauncher);
        }
        let release: Self =
            serde_json::from_slice(&text).map_err(|e| Problem::Untrusted(e.to_string()))?;
        release.check().map_err(Problem::Untrusted)?;
        Ok(release)
    }
}

/// Paths are plain and stay inside the folder of the game. What the launcher
/// and the player keep there is not for a release to write.
fn check_path(path: &str) -> std::result::Result<(), String> {
    let plain = |c: char| c.is_ascii_alphanumeric() || "._- ".contains(c);
    let good = |part: &str| {
        let stem = part.split('.').next().unwrap_or_default().to_lowercase();
        let numbered = |name: &str| {
            stem.strip_prefix(name)
                .is_some_and(|rest| rest.len() == 1 && rest.as_bytes()[0].is_ascii_digit())
        };
        let device = ["con", "prn", "aux", "nul"].contains(&stem.as_str());
        !part.is_empty()
            && !part.starts_with(['.', ' '])
            && !part.ends_with(['.', ' '])
            && part.chars().all(plain)
            && !device
            && !numbered("com")
            && !numbered("lpt")
    };
    let kept = ["settings.json", "game.log", crate::install::INSTALLED];
    if path.len() > 200 || !path.split('/').all(good) || kept.contains(&&*path.to_lowercase()) {
        return Err(format!("{path:?} is not a path for a file of the game"));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn release() -> Release {
        let piece = Piece {
            hash: Hash::of(b"game"),
            size: 4,
            pack: 0,
            at: 0,
            packed: None,
        };
        let file = FileEntry {
            path: "game.exe".into(),
            size: 4,
            hash: Hash::of(b"game"),
            pieces: vec![piece],
        };
        Release {
            needs: FORMAT,
            number: 3,
            name: "0.3".into(),
            channel: "stable".into(),
            notes: String::new(),
            run: "game.exe".into(),
            packs: vec![Hash::of(b"pack")],
            files: vec![file],
            launcher: None,
        }
    }

    #[test]
    fn only_what_was_signed_with_the_key_is_read() {
        let key = SigningKey::from_bytes(&[7; 32]);
        let sealed = release().seal(&key).unwrap();
        assert_eq!(
            Release::open(&sealed, &key.verifying_key()).unwrap(),
            release()
        );
        let other = SigningKey::from_bytes(&[8; 32]).verifying_key();
        let untrusted = |sealed: &[u8], key: &VerifyingKey| {
            matches!(Release::open(sealed, key), Err(Problem::Untrusted(_)))
        };
        assert!(untrusted(&sealed, &other));
        // Every single byte counts, and every length.
        for at in 0..sealed.len() {
            let mut changed = sealed.clone();
            changed[at] ^= 1;
            assert!(untrusted(&changed, &key.verifying_key()), "byte {at}");
            assert!(untrusted(&sealed[..at], &key.verifying_key()), "cut {at}");
        }
    }

    #[test]
    fn a_release_for_a_newer_launcher_says_so() {
        let key = SigningKey::from_bytes(&[7; 32]);
        let mut newer = release();
        newer.needs = FORMAT + 1;
        let sealed = newer.seal(&key).unwrap();
        let opened = Release::open(&sealed, &key.verifying_key());
        assert!(matches!(opened, Err(Problem::OldLauncher)));
    }

    #[test]
    fn paths_stay_in_the_folder_of_the_game() {
        for good in ["mmo-client.exe", "bundles/world-00.bundle", "certs/ca.pem"] {
            assert_eq!(check_path(good), Ok(()));
        }
        for bad in [
            "",
            "/a",
            "../a",
            "a/../b",
            "a//b",
            "a/",
            "C:/a",
            "a\\b",
            "a:b",
            ".update/x",
            "a/.b",
            "a.",
            "a ",
            "nul",
            "a/COM1.txt",
            "Settings.json",
            "installed.release",
            "\u{e9}",
        ] {
            assert!(check_path(bad).is_err(), "{bad:?} must be refused");
        }
    }

    #[test]
    fn a_list_that_makes_no_sense_is_refused() {
        type Change = fn(&mut Release);
        let changes: [Change; 7] = [
            |r| r.files[0].size = 5,
            |r| r.files[0].pieces[0].pack = 1,
            |r| r.files[0].pieces[0].size = 0,
            |r| r.files[0].pieces[0].at = u64::MAX,
            |r| r.run = "other.exe".into(),
            |r| {
                let mut twice = r.files[0].clone();
                twice.path = "GAME.exe".into();
                r.files.push(twice);
            },
            |r| {
                r.files[0].pieces[0].packed = Some(Packed {
                    size: 5,
                    hash: Hash::of(b"x"),
                });
            },
        ];
        assert_eq!(release().check(), Ok(()));
        for (number, change) in changes.iter().enumerate() {
            let mut changed = release();
            change(&mut changed);
            assert!(changed.check().is_err(), "change {number}");
        }
    }
}
