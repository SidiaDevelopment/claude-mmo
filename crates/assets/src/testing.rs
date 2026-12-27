//! The assets of the game, for tests.

use std::path::{Path, PathBuf};

use super::{Files, Reader};

pub fn assets() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets")
}

pub fn reader() -> Reader {
    Reader::new(&Files::new(assets()))
}
