//! From the channel for trying to the one players are on.

use std::io::Write;
use std::path::Path;

use anyhow::{Context, Result};
use patch::{Release, SigningKey};

use crate::make::NEXT;

pub const STABLE: &str = "stable";

/// The release a channel is at, if there is one.
pub fn read(store: &Path, channel: &str, key: &SigningKey) -> Result<Option<Release>> {
    match std::fs::read(store.join(format!("{channel}.release"))) {
        Ok(sealed) => {
            let release = Release::open(&sealed, &key.verifying_key());
            Ok(Some(release.with_context(|| {
                format!("{channel}.release was not signed with this key")
            })?))
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e.into()),
    }
}

/// Signs a release and puts it on its channel.
pub fn write(store: &Path, release: &Release, key: &SigningKey) -> Result<()> {
    let sealed = release.seal(key).map_err(anyhow::Error::msg)?;
    write_whole(&store.join(format!("{}.release", release.channel)), &sealed)
}

fn write_whole(path: &Path, bytes: &[u8]) -> Result<()> {
    let new = path.with_extension("new");
    let mut file = std::fs::File::create(&new)?;
    file.write_all(bytes)?;
    file.sync_all()?;
    drop(file);
    std::fs::rename(&new, path)?;
    Ok(())
}

/// Gives the release that was tried to the players.
pub fn publish(store: &Path, key: &SigningKey) -> Result<Release> {
    let next = read(store, NEXT, key)?;
    let mut release = next.context("there is no release to publish; make one first")?;
    STABLE.clone_into(&mut release.channel);
    write(store, &release, key)?;
    Ok(release)
}

/// Copies what is new of a store to another folder, the one a web server
/// hands out. Packs first: nobody is told of a release that is not there yet.
/// Returns how many bytes were copied.
pub fn copy(store: &Path, to: &Path, key: &SigningKey) -> Result<u64> {
    std::fs::create_dir_all(to.join("packs"))?;
    let mut copied = 0;
    let release = read(store, STABLE, key)?.context("nothing was published yet")?;
    for pack in &release.packs {
        let name = pack.to_string();
        let (from, to) = (
            store.join("packs").join(&name),
            to.join("packs").join(&name),
        );
        let size = std::fs::metadata(&from)
            .with_context(|| format!("{} is missing", from.display()))?
            .len();
        if std::fs::metadata(&to).is_ok_and(|there| there.len() == size) {
            continue;
        }
        let new = to.with_extension("new");
        std::fs::copy(&from, &new)?;
        std::fs::rename(&new, &to)?;
        copied += size;
    }
    let sealed = std::fs::read(store.join(format!("{STABLE}.release")))?;
    write_whole(&to.join(format!("{STABLE}.release")), &sealed)?;
    Ok(copied)
}
