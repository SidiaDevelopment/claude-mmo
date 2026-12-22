//! One async lock per account, so that session changes and entering the
//! world never interleave for the same account.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use tokio::sync::OwnedMutexGuard;
use uuid::Uuid;

#[derive(Default)]
struct Locks {
    by_account: HashMap<Uuid, Arc<tokio::sync::Mutex<()>>>,
    sweep_at: usize,
}

#[derive(Default)]
pub struct AccountLocks {
    locks: Mutex<Locks>,
}

impl AccountLocks {
    pub async fn lock(&self, account: Uuid) -> OwnedMutexGuard<()> {
        let lock = {
            let mut locks = self.locks.lock().unwrap_or_else(|e| e.into_inner());
            if locks.by_account.len() >= locks.sweep_at {
                // Holders and waiters keep a clone, and clones are only made
                // under this mutex: a count of one means nobody uses it.
                locks.by_account.retain(|_, l| Arc::strong_count(l) > 1);
                locks.sweep_at = (locks.by_account.len() * 2).max(1024);
            }
            locks.by_account.entry(account).or_default().clone()
        };
        lock.lock_owned().await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn unused_locks_are_dropped_and_held_ones_kept() {
        let locks = AccountLocks::default();
        let held = Uuid::new_v4();
        let guard = locks.lock(held).await;
        for _ in 0..5000 {
            locks.lock(Uuid::new_v4()).await;
        }
        assert!(locks.locks.lock().unwrap().by_account.len() <= 1025);
        let blocked =
            tokio::time::timeout(std::time::Duration::from_millis(20), locks.lock(held)).await;
        assert!(blocked.is_err(), "the held lock must survive sweeps");
        drop(guard);
        locks.lock(held).await;
    }
}
