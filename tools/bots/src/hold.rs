//! Stopping a database transaction of the backend at a chosen point, so that
//! a check can break something exactly there and prove that it did: the
//! database itself says who waits for whom, and with which statement.

use std::time::Duration;

use anyhow::{bail, ensure, Context, Result};
use sqlx::postgres::PgConnection;
use sqlx::{Connection, PgPool};
use tokio::time::Instant;
use uuid::Uuid;

use crate::backend::Backend;

/// The backend gives up a transaction after 5 s, so everything done during a
/// hold has to be quicker. Waiting for the hold to take effect may be longer.
const REACH_LIMIT: Duration = Duration::from_secs(10);

/// What the backend cannot get past.
#[derive(Debug, Clone, Copy)]
pub enum Point {
    /// Locking or writing the row of this character: ownership checks,
    /// saves, and changes of the owner.
    Character(Uuid),
    /// Writing the first entry about an item. The item itself has already
    /// been changed by the same transaction.
    ItemAudit,
    /// Writing the first entry about gold, after all changes of items.
    GoldAudit,
}

/// A lock held by a connection of its own. Dropping it closes that
/// connection, which lets the backend go on.
pub struct Hold {
    conn: PgConnection,
    pid: i32,
    pool: PgPool,
}

/// A server process of PostgreSQL that is being held up.
#[derive(Debug, Clone, sqlx::FromRow)]
pub struct Waiting {
    pub pid: i32,
    pub query: String,
}

impl Hold {
    pub async fn at(backend: &Backend, point: Point) -> Result<Self> {
        let mut conn = PgConnection::connect_with(&backend.database_options()?)
            .await
            .context("connect to the database for a lock")?;
        let pid = sqlx::query_scalar("SELECT pg_backend_pid()")
            .fetch_one(&mut conn)
            .await?;
        sqlx::query("SET lock_timeout = '5s'")
            .execute(&mut conn)
            .await?;
        sqlx::query("BEGIN").execute(&mut conn).await?;
        let taken = match point {
            Point::Character(id) => {
                sqlx::query("SELECT 1 FROM characters WHERE id = $1 FOR NO KEY UPDATE")
                    .bind(id)
                    .execute(&mut conn)
                    .await
            }
            // Conflicts with writing, not with reading.
            Point::ItemAudit => {
                sqlx::query("LOCK TABLE item_audit IN SHARE MODE")
                    .execute(&mut conn)
                    .await
            }
            Point::GoldAudit => {
                sqlx::query("LOCK TABLE gold_audit IN SHARE MODE")
                    .execute(&mut conn)
                    .await
            }
        };
        taken.with_context(|| format!("take the lock for {point:?}"))?;
        Ok(Self {
            conn,
            pid,
            pool: backend.database()?,
        })
    }

    /// Waits until somebody waits for this lock with a statement that starts
    /// with `statement`.
    pub async fn caught(&self, statement: &str) -> Result<Waiting> {
        let deadline = Instant::now() + REACH_LIMIT;
        let mut others: Vec<Waiting> = Vec::new();
        loop {
            let waiting: Vec<Waiting> = sqlx::query_as(
                "SELECT pid, query FROM pg_stat_activity WHERE $1 = ANY(pg_blocking_pids(pid))",
            )
            .bind(self.pid)
            .fetch_all(&self.pool)
            .await?;
            for waiting in waiting {
                if waiting.query.trim_start().starts_with(statement) {
                    return Ok(waiting);
                }
                others.push(waiting);
            }
            ensure!(
                Instant::now() < deadline,
                "nothing got stuck at {statement:?} within {} s; other statements that did: {others:?}",
                REACH_LIMIT.as_secs()
            );
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    }

    /// Fails unless this process still waits for the lock, so that something
    /// done meanwhile is known to have been done during the wait.
    pub async fn ensure_still_waiting(&self, waiting: &Waiting) -> Result<()> {
        let still: bool = sqlx::query_scalar("SELECT $1 = ANY(pg_blocking_pids($2))")
            .bind(self.pid)
            .bind(waiting.pid)
            .fetch_one(&self.pool)
            .await?;
        ensure!(
            still,
            "inconclusive: the backend gave up waiting too early: {}",
            waiting.query
        );
        Ok(())
    }

    pub async fn release(mut self) -> Result<()> {
        sqlx::query("ROLLBACK").execute(&mut self.conn).await?;
        self.conn.close().await?;
        Ok(())
    }
}

/// Holds every transaction at the moment after its commit has been written to
/// disk and before anybody is told: PostgreSQL waits for a replica that does
/// not exist. Must be ended with [`CommitHold::release`], or [`clear`].
pub struct CommitHold {
    pool: PgPool,
}

impl CommitHold {
    pub async fn start(backend: &Backend) -> Result<Self> {
        let pool = backend.database()?;
        sqlx::query("ALTER SYSTEM SET synchronous_standby_names = 'nobody'")
            .execute(&pool)
            .await?;
        let hold = Self { pool };
        if let Err(error) = hold.wait_for("nobody").await {
            clear(&hold.pool).await?;
            return Err(error);
        }
        Ok(hold)
    }

    async fn wait_for(&self, wanted: &str) -> Result<()> {
        sqlx::query("SELECT pg_reload_conf()")
            .execute(&self.pool)
            .await?;
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            let now: String =
                sqlx::query_scalar("SELECT current_setting('synchronous_standby_names')")
                    .fetch_one(&self.pool)
                    .await?;
            if now == wanted {
                // Other server processes notice a little later.
                tokio::time::sleep(Duration::from_millis(100)).await;
                return Ok(());
            }
            if Instant::now() > deadline {
                bail!("PostgreSQL did not take over its new settings");
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    }

    /// Waits until this process hangs in its commit.
    pub async fn caught(&self, pid: i32) -> Result<()> {
        let deadline = Instant::now() + REACH_LIMIT;
        loop {
            let state: Option<(Option<String>, String)> =
                sqlx::query_as("SELECT wait_event, query FROM pg_stat_activity WHERE pid = $1")
                    .bind(pid)
                    .fetch_optional(&self.pool)
                    .await?;
            let Some((wait, query)) = &state else {
                bail!("the database connection of the core is gone")
            };
            if wait.as_deref() == Some("SyncRep") && query.starts_with("COMMIT") {
                return Ok(());
            }
            ensure!(
                Instant::now() < deadline,
                "the transaction did not get to its commit: {state:?}"
            );
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    }

    pub async fn release(self) -> Result<()> {
        clear(&self.pool).await
    }
}

/// Lets all commits go on, also those of a check that failed half way.
pub async fn clear(pool: &PgPool) -> Result<()> {
    sqlx::query("ALTER SYSTEM RESET synchronous_standby_names")
        .execute(pool)
        .await?;
    sqlx::query("SELECT pg_reload_conf()").execute(pool).await?;
    Ok(())
}

/// Cuts a database connection of the backend, as a network failure would.
pub async fn cut(pool: &PgPool, waiting: &Waiting) -> Result<()> {
    let cut: bool = sqlx::query_scalar("SELECT pg_terminate_backend($1)")
        .bind(waiting.pid)
        .fetch_one(pool)
        .await?;
    ensure!(cut, "PostgreSQL could not end process {}", waiting.pid);
    Ok(())
}
