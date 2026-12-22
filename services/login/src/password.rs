//! Argon2id hashing on the blocking thread pool, with bounded parallelism:
//! one hash takes tens of milliseconds and 19 MiB, so a burst of logins must
//! queue instead of taking every CPU and all memory.

use std::sync::Arc;
use std::time::Duration;

use argon2::password_hash::phc::PasswordHash;
use argon2::password_hash::{PasswordHasher, PasswordVerifier};
use argon2::Argon2;
use tokio::sync::Semaphore;

const QUEUE_TIMEOUT: Duration = Duration::from_secs(8);

/// Too many hashes are waiting; the caller should answer "try again later".
#[derive(Debug)]
pub struct Overloaded;

#[derive(Clone)]
pub struct Passwords {
    slots: Arc<Semaphore>,
    /// Hash of a random password, verified when an account does not exist.
    dummy: Arc<str>,
}

impl Passwords {
    pub async fn new() -> anyhow::Result<Self> {
        let cpus = std::thread::available_parallelism().map_or(2, usize::from);
        let mut random = [0u8; 32];
        getrandom::fill(&mut random)
            .map_err(|e| anyhow::anyhow!("no secure random numbers: {e}"))?;
        let dummy = tokio::task::spawn_blocking(move || hash(&random)).await??;
        Ok(Self {
            slots: Arc::new(Semaphore::new((cpus / 2).clamp(1, 8))),
            dummy: dummy.into(),
        })
    }

    pub async fn hash(&self, password: String) -> Result<String, Overloaded> {
        self.run(move || hash(password.as_bytes()))
            .await?
            .map_err(|e| {
                tracing::error!("password hashing failed: {e}");
                Overloaded
            })
    }

    /// Checks a password against a stored hash. `None` does the same work
    /// against a dummy hash and answers false.
    pub async fn verify(
        &self,
        password: String,
        stored: Option<String>,
    ) -> Result<bool, Overloaded> {
        let exists = stored.is_some();
        let stored = stored.unwrap_or_else(|| self.dummy.to_string());
        let matches = self
            .run(move || match PasswordHash::new(&stored) {
                Ok(parsed) => Argon2::default()
                    .verify_password(password.as_bytes(), &parsed)
                    .is_ok(),
                Err(e) => {
                    tracing::error!("a stored password hash is unreadable: {e}");
                    false
                }
            })
            .await?;
        Ok(matches && exists)
    }

    async fn run<T: Send + 'static>(
        &self,
        work: impl FnOnce() -> T + Send + 'static,
    ) -> Result<T, Overloaded> {
        let slot = tokio::time::timeout(QUEUE_TIMEOUT, self.slots.clone().acquire_owned())
            .await
            .map_err(|_| Overloaded)?
            .map_err(|_| Overloaded)?;
        // The slot travels with the work: if the client hangs up, the hash
        // still runs to its end and still counts.
        tokio::task::spawn_blocking(move || {
            let _slot = slot;
            work()
        })
        .await
        .map_err(|_| Overloaded)
    }
}

/// Argon2id v19 with the crate's defaults (19 MiB, 2 passes), the OWASP
/// recommendation.
fn hash(password: &[u8]) -> anyhow::Result<String> {
    Argon2::default()
        .hash_password(password)
        .map(|h| h.to_string())
        .map_err(|e| anyhow::anyhow!("argon2: {e}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn hashes_are_argon2id_and_verify() {
        let p = Passwords::new().await.unwrap();
        let h = p.hash("correct horse".into()).await.unwrap();
        assert!(h.starts_with("$argon2id$v=19$"), "{h}");
        assert_ne!(h, p.hash("correct horse".into()).await.unwrap(), "salted");
        assert!(p
            .verify("correct horse".into(), Some(h.clone()))
            .await
            .unwrap());
        assert!(!p.verify("wrong horse".into(), Some(h)).await.unwrap());
        assert!(!p.verify("anything".into(), None).await.unwrap());
        assert!(!p
            .verify("anything".into(), Some("not a hash".into()))
            .await
            .unwrap());
    }
}
