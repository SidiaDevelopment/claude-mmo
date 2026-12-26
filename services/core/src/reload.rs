//! For whoever writes stories: with `STORY_RELOAD=1` the core looks at its
//! folder of stories every [`INTERVAL`] and takes on what has changed while it
//! runs. Not for a server that people play on.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, SystemTime};

use gamedata::{DataError, GameData};
use tokio::sync::mpsc::UnboundedSender;

use crate::sim::Control;

const INTERVAL: Duration = Duration::from_secs(2);

/// Name, size and time of every file of a story or a piece.
type Seen = Vec<(PathBuf, u64, Option<SystemTime>)>;

/// Remembers which files were read last.
pub struct Watcher {
    dir: PathBuf,
    /// What the core runs with, but for the stories.
    data: GameData,
    seen: Seen,
}

fn look(dir: &Path) -> Seen {
    let stories = dir.join("stories");
    let mut seen = Seen::new();
    for folder in [stories.join("pieces"), stories] {
        let files = std::fs::read_dir(folder).into_iter().flatten().flatten();
        for file in files {
            let path = file.path();
            if path.extension().is_some_and(|x| x == "json") {
                let about = file.metadata().ok();
                let size = about.as_ref().map_or(0, std::fs::Metadata::len);
                seen.push((path, size, about.and_then(|a| a.modified().ok())));
            }
        }
    }
    seen.sort();
    seen
}

impl Watcher {
    /// `data`: as it was just read from `dir`.
    pub fn new(dir: &Path, data: &GameData) -> Self {
        Self {
            dir: dir.to_owned(),
            data: data.clone(),
            seen: look(dir),
        }
    }

    /// None: nothing has changed. Err: something is wrong with what has, and
    /// the core goes on with the stories that it has.
    pub fn check(&mut self) -> Option<Result<Arc<GameData>, DataError>> {
        let now = look(&self.dir);
        if now == self.seen {
            return None;
        }
        // Also if they are wrong: that is said once, until they change again.
        self.seen = now;
        let stories = self.data.read_stories(&self.dir);
        Some(stories.map(|stories| {
            let mut data = self.data.clone();
            data.stories = stories;
            Arc::new(data)
        }))
    }
}

/// Passes on changed stories, for ever.
pub async fn watch(mut watcher: Watcher, sim: UnboundedSender<Control>) {
    tracing::info!("looking for changed stories");
    loop {
        tokio::time::sleep(INTERVAL).await;
        // Files are read and checked beside the tick and the network.
        let checked = tokio::task::spawn_blocking(move || {
            let changed = watcher.check();
            (watcher, changed)
        });
        let Ok((back, changed)) = checked.await else {
            tracing::error!("the stories could not be looked at: changes are ignored from now on");
            return;
        };
        watcher = back;
        match changed {
            None => {}
            Some(Ok(data)) => {
                if sim.send(Control::Stories(data)).is_err() {
                    return;
                }
            }
            Some(Err(error)) => {
                tracing::error!("the changed stories are not used: {error}");
            }
        }
    }
}
