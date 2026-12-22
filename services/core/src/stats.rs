//! Numbers for `CoreControl.GetStats`.

use std::collections::VecDeque;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use rpc::core::CoreStats;

/// The window keeps the newest hour of ticks unless it is reset earlier.
const MAX_WINDOW: usize = 3600 * protocol::TICK_HZ as usize;
const OVERRUN_MICROS: u32 = 1_000_000 / protocol::TICK_HZ;

pub struct Stats {
    core_id: String,
    started: Instant,
    /// Work time of each tick in microseconds. Locked only for a push by the
    /// simulation and for a memory copy by readers.
    ticks: Mutex<VecDeque<u32>>,
    players: AtomicU32,
    monsters: AtomicU32,
    pending_jobs: AtomicU32,
}

impl Stats {
    pub fn new(core_id: &str) -> Self {
        Self {
            core_id: core_id.to_owned(),
            started: Instant::now(),
            ticks: Mutex::new(VecDeque::with_capacity(MAX_WINDOW)),
            players: AtomicU32::new(0),
            monsters: AtomicU32::new(0),
            pending_jobs: AtomicU32::new(0),
        }
    }

    pub fn record_tick(&self, work: Duration) {
        let mut ticks = self.lock();
        if ticks.len() == MAX_WINDOW {
            ticks.pop_front();
        }
        ticks.push_back(u32::try_from(work.as_micros()).unwrap_or(u32::MAX));
    }

    pub fn set_counts(&self, players: usize, monsters: usize) {
        self.players.store(
            u32::try_from(players).unwrap_or(u32::MAX),
            Ordering::Relaxed,
        );
        self.monsters.store(
            u32::try_from(monsters).unwrap_or(u32::MAX),
            Ordering::Relaxed,
        );
    }

    pub fn players(&self) -> u32 {
        self.players.load(Ordering::Relaxed)
    }

    pub fn job_started(&self) {
        self.pending_jobs.fetch_add(1, Ordering::Relaxed);
    }

    pub fn job_finished(&self) {
        self.pending_jobs.fetch_sub(1, Ordering::Relaxed);
    }

    pub fn snapshot(&self, reset: bool) -> CoreStats {
        let mut ticks: Vec<u32> = {
            let mut window = self.lock();
            let copy = window.iter().copied().collect();
            if reset {
                window.clear();
            }
            copy
        };
        ticks.sort_unstable();
        CoreStats {
            core_id: self.core_id.clone(),
            uptime_secs: self.started.elapsed().as_secs(),
            ticks: ticks.len() as u64,
            tick_p50_micros: percentile(&ticks, 50),
            tick_p99_micros: percentile(&ticks, 99),
            tick_max_micros: ticks.last().copied().unwrap_or(0),
            overrun_ticks: ticks.iter().filter(|t| **t > OVERRUN_MICROS).count() as u32,
            players: self.players(),
            monsters: self.monsters.load(Ordering::Relaxed),
            memory_rss_bytes: memory_stats::memory_stats().map_or(0, |m| m.physical_mem as u64),
            pending_db_jobs: self.pending_jobs.load(Ordering::Relaxed),
        }
    }

    fn lock(&self) -> MutexGuard<'_, VecDeque<u32>> {
        // The data is plain numbers, valid even if a holder panicked.
        self.ticks.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// Smallest value that at least `percent` percent of the values do not exceed.
fn percentile(sorted: &[u32], percent: usize) -> u32 {
    let rank = (sorted.len() * percent).div_ceil(100).max(1);
    sorted.get(rank - 1).copied().unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn percentiles_overruns_and_reset() {
        let stats = Stats::new("c");
        assert_eq!(stats.snapshot(false).tick_p99_micros, 0);
        for ms in 1..=100 {
            stats.record_tick(Duration::from_millis(ms));
        }
        let s = stats.snapshot(true);
        assert_eq!(
            (s.ticks, s.tick_p50_micros, s.tick_p99_micros),
            (100, 50_000, 99_000)
        );
        assert_eq!((s.tick_max_micros, s.overrun_ticks), (100_000, 50));
        assert_eq!(stats.snapshot(false).ticks, 0);
    }
}
