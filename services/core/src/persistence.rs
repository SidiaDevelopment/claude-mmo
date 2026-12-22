//! Runs database jobs for the simulation. The simulation pushes a [`Job`]
//! into a channel and continues; the [`JobResult`] comes back later as a
//! command.
//!
//! The simulation has at most one save and one item job of a character under
//! way, so jobs of one kind never overtake each other, and the number of
//! waiting jobs is bounded by the number of characters.

use std::sync::Arc;
use std::time::Duration;

use protocol::EntityId;
use rules::Item;
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender};
use uuid::Uuid;

use crate::sim::Control;
use crate::stats::Stats;
use crate::store::{BoxFuture, CharacterSave, ItemWrite, Store, StoreError, StoredCharacter};

/// A job that takes longer counts as failed (and saves are tried again).
/// Abandoning a transaction rolls it back; if its commit was already on the
/// way, the next save waits for the row lock and overwrites it.
const JOB_TIMEOUT: Duration = Duration::from_secs(8);

/// Item writes limit themselves so that their outcome is known; this is only
/// a backstop, and what it cuts off is uncertain.
const ITEM_TIMEOUT: Duration = Duration::from_secs(12);

/// The loot drop an item write takes the item from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PickedDrop {
    pub map: usize,
    pub entity: EntityId,
    pub drop_id: Uuid,
}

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
    WriteItems {
        instance: u64,
        write: ItemWrite,
        drop: Option<PickedDrop>,
    },
    LoadItems {
        instance: u64,
        character: Uuid,
        epoch: i64,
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
    ItemsWritten {
        instance: u64,
        character: Uuid,
        drop: Option<PickedDrop>,
        result: Result<(), StoreError>,
    },
    ItemsLoaded {
        instance: u64,
        character: Uuid,
        result: Result<Vec<Item>, StoreError>,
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
    match job {
        Job::Load {
            instance,
            character,
            epoch,
        } => {
            let result = limited(
                JOB_TIMEOUT,
                store.load(character, epoch),
                StoreError::Unavailable,
            )
            .await;
            JobResult::Loaded {
                instance,
                character,
                result,
            }
        }
        Job::Save { instance, save } => {
            let character = save.character;
            let result = limited(JOB_TIMEOUT, store.save(save), StoreError::Unavailable).await;
            JobResult::Saved {
                instance,
                character,
                result,
            }
        }
        Job::WriteItems {
            instance,
            write,
            drop,
        } => {
            let character = write.character;
            let result = limited(
                ITEM_TIMEOUT,
                store.write_items(write),
                StoreError::Uncertain,
            )
            .await;
            JobResult::ItemsWritten {
                instance,
                character,
                drop,
                result,
            }
        }
        Job::LoadItems {
            instance,
            character,
            epoch,
        } => {
            let result = limited(
                JOB_TIMEOUT,
                store.load_items(character, epoch),
                StoreError::Unavailable,
            )
            .await;
            JobResult::ItemsLoaded {
                instance,
                character,
                result,
            }
        }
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
