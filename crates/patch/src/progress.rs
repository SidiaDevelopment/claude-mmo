//! How far an update is, for whoever watches from another thread.

use std::sync::atomic::{AtomicBool, AtomicU64, AtomicU8, Ordering::Relaxed};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Phase {
    /// Reads the files that are there.
    Checking,
    /// Takes over what the old files have in common with the new ones.
    Preparing,
    Downloading,
    /// Puts the new files in place. Cannot be stopped.
    Finishing,
}

const PHASES: [Phase; 4] = [
    Phase::Checking,
    Phase::Preparing,
    Phase::Downloading,
    Phase::Finishing,
];

#[derive(Debug, Default)]
pub struct Progress {
    phase: AtomicU8,
    done: AtomicU64,
    total: AtomicU64,
    stop: AtomicBool,
}

impl Progress {
    /// The phase, and how many bytes of it are done, of how many.
    pub fn now(&self) -> (Phase, u64, u64) {
        let phase = PHASES[usize::from(self.phase.load(Relaxed)) % PHASES.len()];
        (phase, self.done.load(Relaxed), self.total.load(Relaxed))
    }

    /// Asks the update to stop. What was fetched is kept for the next time.
    pub fn stop(&self) {
        self.stop.store(true, Relaxed);
    }

    pub fn stopped(&self) -> bool {
        self.stop.load(Relaxed)
    }

    pub(crate) fn go_on(&self) -> crate::Result<()> {
        if self.stopped() {
            return Err(crate::Problem::Stopped);
        }
        Ok(())
    }

    pub(crate) fn begin(&self, phase: Phase, total: u64) {
        self.done.store(0, Relaxed);
        self.total.store(total, Relaxed);
        self.phase.store(phase as u8, Relaxed);
    }

    pub(crate) fn add(&self, bytes: u64) {
        self.done.fetch_add(bytes, Relaxed);
    }

    /// Bytes that have to be fetched again.
    pub(crate) fn take_back(&self, bytes: u64) {
        self.done.fetch_sub(bytes, Relaxed);
    }
}
