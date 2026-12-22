//! Friends and ignore lists.

use protocol::{SocialError, MAX_FRIENDS, MAX_IGNORES};
use sqlx::PgPool;
use uuid::Uuid;

use crate::failure::{retry, Failure};

/// The statements for one of the two tables.
pub struct List {
    max: usize,
    entries: &'static str,
    insert: &'static str,
    delete: &'static str,
}

pub static FRIENDS: List = List {
    max: MAX_FRIENDS,
    entries: "SELECT friend_id FROM friends WHERE character_id = $1",
    insert: "INSERT INTO friends (character_id, friend_id) VALUES ($1, $2)",
    delete: "DELETE FROM friends WHERE character_id = $1 AND friend_id = $2",
};

pub static IGNORES: List = List {
    max: MAX_IGNORES,
    entries: "SELECT ignored_id FROM ignores WHERE character_id = $1",
    insert: "INSERT INTO ignores (character_id, ignored_id) VALUES ($1, $2)",
    delete: "DELETE FROM ignores WHERE character_id = $1 AND ignored_id = $2",
};

impl List {
    pub async fn add(&self, pool: &PgPool, owner: Uuid, other: Uuid) -> Result<(), Failure> {
        retry!(self.try_add(pool, owner, other))
    }

    async fn try_add(&self, pool: &PgPool, owner: Uuid, other: Uuid) -> Result<(), Failure> {
        let mut tx = pool.begin().await?;
        // One change of a character's lists at a time, or two could both see
        // the last free place.
        sqlx::query("SELECT pg_advisory_xact_lock(hashtextextended($1, 0))")
            .bind(owner.to_string())
            .execute(&mut *tx)
            .await?;
        let entries: Vec<Uuid> = sqlx::query_scalar(self.entries)
            .bind(owner)
            .fetch_all(&mut *tx)
            .await?;
        if entries.contains(&other) {
            return Err(SocialError::AlreadyListed.into());
        }
        if entries.len() >= self.max {
            return Err(SocialError::ListFull.into());
        }
        sqlx::query(self.insert)
            .bind(owner)
            .bind(other)
            .execute(&mut *tx)
            .await?;
        tx.commit().await?;
        Ok(())
    }

    pub async fn remove(&self, pool: &PgPool, owner: Uuid, other: Uuid) -> Result<(), Failure> {
        let done = sqlx::query(self.delete)
            .bind(owner)
            .bind(other)
            .execute(pool)
            .await?;
        if done.rows_affected() == 0 {
            return Err(SocialError::NotListed.into());
        }
        Ok(())
    }
}

pub async fn is_ignored(pool: &PgPool, by: Uuid, who: Uuid) -> sqlx::Result<bool> {
    sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM ignores WHERE character_id = $1 AND ignored_id = $2)",
    )
    .bind(by)
    .bind(who)
    .fetch_one(pool)
    .await
}
