//! Runs database jobs for the simulation. The simulation pushes a [`Job`]
//! into a channel and continues; the [`JobResult`] comes back later as a
//! command.
//!
//! The simulation has at most one save of a character under way, so saves of
//! one character never overtake each other, and the number of waiting jobs is
//! bounded by the number of characters.

use std::sync::Arc;
use std::time::Duration;

use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender};
use uuid::Uuid;

use crate::sim::Control;
use crate::stats::Stats;
use crate::store::{CharacterSave, Store, StoreError, StoredCharacter};

/// A job that takes longer counts as failed (and saves are tried again).
/// Abandoning a transaction rolls it back; if its commit was already on the
/// way, the next save waits for the row lock and overwrites it.
const JOB_TIMEOUT: Duration = Duration::from_secs(8);

/// `instance` identifies one stay of a character on this core. Results for an
/// earlier stay are recognised by it and ignored.
#[derive(Debug)]
pub enum Job {
    Load {
        instance: u64,
        character: Uuid,
        epoch: i64,
    },
    Save {
        instance: u64,
        save: CharacterSave,
    },
}

#[derive(Debug)]
pub enum JobResult {
    Loaded {
        instance: u64,
        character: Uuid,
        result: Result<StoredCharacter, StoreError>,
    },
    Saved {
        instance: u64,
        character: Uuid,
        result: Result<(), StoreError>,
    },
}

/// Runs until the simulation drops its end of the channel.
pub async fn run(
    mut jobs: UnboundedReceiver<Job>,
    results: UnboundedSender<Control>,
    store: Arc<dyn Store>,
    stats: Arc<Stats>,
) {
    while let Some(job) = jobs.recv().await {
        let (results, store, stats) = (results.clone(), store.clone(), stats.clone());
        stats.job_started();
        tokio::spawn(async move {
            let result = execute(&*store, job).await;
            stats.job_finished();
            // Fails only when the simulation has already ended.
            let _ = results.send(Control::Job(result));
        });
    }
}

async fn execute(store: &dyn Store, job: Job) -> JobResult {
    let timed_out = || StoreError::Unavailable("timed out".into());
    match job {
        Job::Load {
            instance,
            character,
            epoch,
        } => {
            let result = tokio::time::timeout(JOB_TIMEOUT, store.load(character, epoch)).await;
            JobResult::Loaded {
                instance,
                character,
                result: result.unwrap_or_else(|_| Err(timed_out())),
            }
        }
        Job::Save { instance, save } => {
            let character = save.character;
            let result = tokio::time::timeout(JOB_TIMEOUT, store.save(save)).await;
            JobResult::Saved {
                instance,
                character,
                result: result.unwrap_or_else(|_| Err(timed_out())),
            }
        }
    }
}
