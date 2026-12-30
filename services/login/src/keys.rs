//! Login keys, for players who stay logged in on their computer: worth as much
//! as the password for logging in, but revocable one by one. A key can be used
//! again and again, and ends when it was not used for `lifetime`.

use std::time::Duration;

use sqlx::PgPool;
use uuid::Uuid;

use crate::secrets::{hash_of, Secret};

/// Computers on which one account stays logged in. With one more, the key that
/// was not used for the longest time ends.
const PER_ACCOUNT: i64 = 10;

pub async fn issue(pool: &PgPool, account: Uuid, lifetime: Duration) -> anyhow::Result<String> {
    let key = Secret::random()?;
    let mut tx = pool.begin().await?;
    sqlx::query(
        "INSERT INTO login_keys (key_hash, account_id, expires_at) \
         VALUES ($1, $2, now() + make_interval(secs => $3))",
    )
    .bind(&key.hash)
    .bind(account)
    .bind(lifetime.as_secs_f64())
    .execute(&mut *tx)
    .await?;
    sqlx::query(
        "DELETE FROM login_keys WHERE key_hash IN \
         (SELECT key_hash FROM login_keys WHERE account_id = $1 AND key_hash <> $2 \
          ORDER BY expires_at DESC OFFSET $3)",
    )
    .bind(account)
    .bind(&key.hash)
    .bind(PER_ACCOUNT - 1)
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(key.text)
}

/// Whose key it is; it lasts for another `lifetime` from now. `None` if it is
/// malformed, unknown, expired or revoked.
pub async fn renew(pool: &PgPool, key: &str, lifetime: Duration) -> sqlx::Result<Option<Uuid>> {
    let Some(hash) = hash_of(key) else {
        return Ok(None);
    };
    sqlx::query_scalar(
        "UPDATE login_keys SET expires_at = now() + make_interval(secs => $2) \
         WHERE key_hash = $1 AND expires_at > now() RETURNING account_id",
    )
    .bind(hash)
    .bind(lifetime.as_secs_f64())
    .fetch_optional(pool)
    .await
}

/// Nothing happens if there is no such key.
pub async fn revoke(pool: &PgPool, key: &str) -> sqlx::Result<()> {
    if let Some(hash) = hash_of(key) {
        sqlx::query("DELETE FROM login_keys WHERE key_hash = $1")
            .bind(hash)
            .execute(pool)
            .await?;
    }
    Ok(())
}
