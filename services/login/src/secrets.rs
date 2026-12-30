//! What is handed out as a secret: 32 random bytes as base64url. The database
//! only has the SHA-256 hash of the bytes. They are random, so a fast hash is
//! enough: there is nothing to guess.

use base64::prelude::{Engine, BASE64_URL_SAFE_NO_PAD};
use sha2::{Digest, Sha256};

pub struct Secret {
    /// For whoever it is handed to; never stored or logged.
    pub text: String,
    pub hash: Vec<u8>,
}

impl Secret {
    pub fn random() -> anyhow::Result<Self> {
        let mut bytes = [0u8; 32];
        getrandom::fill(&mut bytes)
            .map_err(|e| anyhow::anyhow!("no secure random numbers: {e}"))?;
        Ok(Self {
            text: BASE64_URL_SAFE_NO_PAD.encode(bytes),
            hash: Sha256::digest(bytes).to_vec(),
        })
    }
}

/// The hash to look for. `None` if this cannot be a secret of ours.
pub fn hash_of(text: &str) -> Option<Vec<u8>> {
    // 43 characters encode 32 bytes; check before decoding untrusted lengths.
    if text.len() != 43 {
        return None;
    }
    let bytes = BASE64_URL_SAFE_NO_PAD.decode(text).ok()?;
    Some(Sha256::digest(bytes).to_vec())
}
