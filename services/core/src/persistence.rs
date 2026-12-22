//! Runs database jobs for the simulation. The simulation pushes a [`Job`]
//! into a channel and continues; the [`JobResult`] comes back later as a
//! command.
//!
//! The simulation has at most one save and one item or gold job of a
//! character under way, so jobs of one kind never overtake each other, and
//! the number of waiting jobs is bounded by the number of characters.

use std::sync::Arc;
use std::time::Duration;

use protocol::EntityId;
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender};
use uuid::Uuid;

use crate::sim::Control;
use crate::stats::Stats;
use crate::store::{BoxFuture, CharacterSave, Store, StoreError, StoredCharacter, Truth, Write};

/// A job that takes longer counts as failed (and saves are tried again).
/// Abandoning a transaction rolls it back; if its commit was already on the
/// way, the next save waits for the row lock and overwrites it.
const JOB_TIMEOUT: Duration = Duration::from_secs(8);

/// Writes limit themselves so that their outcome is known; this is only a
/// backstop, and what it cuts off is uncertain.
const WRITE_TIMEOUT: Duration = Duration::from_secs(18);

/// The loot drop an item is taken from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PickedDrop {
    pub map: usize,
    pub entity: EntityId,
    pub drop_id: Uuid,
}

/// One stay of a character on this core. Results for an earlier stay are
/// recognised by the instance and ignored.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StayId {
    pub character: Uuid,
    pub instance: u64,
}

#[derive(Debug)]
pub enum Job {
    Load {
        stay: StayId,
        epoch: i64,
    },
    Save {
        stay: StayId,
        save: CharacterSave,
    },
    Write {
        /// The characters of `write.owners`, in the same order.
        stays: Vec<StayId>,
        write: Write,
        drop: Option<PickedDrop>,
    },
    /// Finds out what became of operation `op`.
    Truth {
        stay: StayId,
        epoch: i64,
        op: Uuid,
    },
    Owns {
        stay: StayId,
        epoch: i64,
    },
}

#[derive(Debug)]
pub enum JobResult {
    Loaded {
        stay: StayId,
        result: Result<StoredCharacter, StoreError>,
    },
    Saved {
        stay: StayId,
        result: Result<i64, StoreError>,
    },
    Written {
        stays: Vec<StayId>,
        op: Uuid,
        drop: Option<PickedDrop>,
        result: Result<(), StoreError>,
    },
    Truth {
        stay: StayId,
        op: Uuid,
        result: Result<Truth, StoreError>,
    },
    Owns {
        stay: StayId,
        result: Result<bool, StoreError>,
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

/// Runs one job to its end, successful or not.
pub async fn execute(store: &dyn Store, job: Job) -> JobResult {
    let unavailable = StoreError::Unavailable;
    match job {
        Job::Load { stay, epoch } => JobResult::Loaded {
            stay,
            result: limited(JOB_TIMEOUT, store.load(stay.character, epoch), unavailable).await,
        },
        Job::Save { stay, save } => JobResult::Saved {
            stay,
            result: limited(JOB_TIMEOUT, store.save(save), unavailable).await,
        },
        Job::Write { stays, write, drop } => JobResult::Written {
            stays,
            op: write.op,
            drop,
            result: limited(WRITE_TIMEOUT, store.write(write), StoreError::Uncertain).await,
        },
        Job::Truth { stay, epoch, op } => {
            let truth = store.truth(stay.character, epoch, op);
            JobResult::Truth {
                stay,
                op,
                result: limited(JOB_TIMEOUT, truth, unavailable).await,
            }
        }
        Job::Owns { stay, epoch } => JobResult::Owns {
            stay,
            result: limited(JOB_TIMEOUT, store.owns(stay.character, epoch), unavailable).await,
        },
    }
}

async fn limited<T>(
    limit: Duration,
    work: BoxFuture<'_, Result<T, StoreError>>,
    timed_out: fn(String) -> StoreError,
) -> Result<T, StoreError> {
    tokio::time::timeout(limit, work)
        .await
        .unwrap_or_else(|_| Err(timed_out("timed out".into())))
}
