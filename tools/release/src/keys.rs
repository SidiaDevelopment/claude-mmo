//! The key releases are signed with. Its public half is built into the
//! launcher (`MMO_RELEASE_KEY`); the secret half is a file that stays on the
//! PC of whoever makes the releases.

use std::io::Write;
use std::path::Path;

use anyhow::{Context, Result};
use patch::release::Hash;
use patch::SigningKey;

/// Makes a new key. Never over an old one: launchers that are out there
/// only trust the key they were built with.
pub fn new(file: &Path) -> Result<SigningKey> {
    let mut secret = [0; 32];
    getrandom::fill(&mut secret).map_err(|e| anyhow::anyhow!("no random numbers: {e}"))?;
    if let Some(folder) = file.parent() {
        std::fs::create_dir_all(folder)?;
    }
    let mut out = std::fs::File::create_new(file)
        .with_context(|| format!("cannot make {}", file.display()))?;
    writeln!(out, "{}", Hash(secret))?;
    out.sync_all()?;
    Ok(SigningKey::from_bytes(&secret))
}

pub fn read(file: &Path) -> Result<SigningKey> {
    let text = std::fs::read_to_string(file)
        .with_context(|| format!("cannot read the key {}", file.display()))?;
    let secret: Hash = text.trim().parse().map_err(anyhow::Error::msg)?;
    Ok(SigningKey::from_bytes(&secret.0))
}

pub fn public(key: &SigningKey) -> String {
    Hash(key.verifying_key().to_bytes()).to_string()
}
