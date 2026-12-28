//! What a release of the game is, and how an installation is brought up to
//! it: a signed list of files cut into pieces ([`release`]), a server that
//! hands out pieces ([`download`]) and the folder they are put together in
//! ([`install`]). No window here, and no knowledge of what is in the files.
//! See `launcher/README.md`.

pub mod download;
pub mod install;
pub mod progress;
pub mod release;

use std::io;
use std::path::Path;

pub use download::Download;
pub use ed25519_dalek::{SigningKey, VerifyingKey};
pub use install::Install;
pub use progress::{Phase, Progress};
pub use release::Release;

/// Why something did not work, in words for the player.
#[derive(Debug, thiserror::Error)]
pub enum Problem {
    #[error("The download server cannot be reached ({0}).")]
    Offline(String),
    #[error("The download server gave a wrong answer: {0}.")]
    Server(String),
    #[error("The release on the download server cannot be trusted: {0}.")]
    Untrusted(String),
    #[error("The download server offers release {offered}, which is older than the installed {installed}.")]
    Older { offered: u64, installed: u64 },
    #[error("This release needs a newer launcher. Please download it again.")]
    OldLauncher,
    #[error("The game is still running. Close it and try again.")]
    GameRunning,
    #[error("Another launcher is already working in this folder.")]
    LauncherRunning,
    #[error("There is not enough free disk space: {} more needed.", megabytes(*missing))]
    DiskFull { missing: u64 },
    #[error("Stopped.")]
    Stopped,
    #[error("{what}: {error}")]
    File { what: String, error: io::Error },
}

pub type Result<T> = std::result::Result<T, Problem>;

pub fn megabytes(bytes: u64) -> String {
    #[allow(clippy::cast_precision_loss)]
    let megabytes = bytes as f64 / 1_048_576.0;
    if megabytes >= 1000.0 {
        format!("{:.1} GB", megabytes / 1024.0)
    } else {
        format!("{megabytes:.1} MB")
    }
}

/// Names the file an error is about.
pub(crate) trait About<T> {
    fn about(self, doing: &str, path: &Path) -> Result<T>;
}

impl<T> About<T> for io::Result<T> {
    fn about(self, doing: &str, path: &Path) -> Result<T> {
        self.map_err(|error| Problem::File {
            what: format!("Cannot {doing} {}", path.display()),
            error,
        })
    }
}
