//! Session tickets: 32 random bytes, handed out as base64url. Only the
//! SHA-256 hash of the bytes is stored. See also the `keys` module.

use std::time::Duration;

use sqlx::PgPool;
use uuid::Uuid;

use crate::secrets::{hash_of, Secret};

pub async fn issue(pool: &PgPool, account: Uuid, lifetime: Duration) -> anyhow::Result<String> {
    let ticket = Secret::random()?;
    sqlx::query(
        "INSERT INTO session_tickets (ticket_hash, account_id, expires_at) \
         VALUES ($1, $2, now() + make_interval(secs => $3))",
    )
    .bind(&ticket.hash)
    .bind(account)
    .bind(lifetime.as_secs_f64())
    .execute(pool)
    .await?;
    Ok(ticket.text)
}

/// Consumes a ticket. `None` if it is malformed, unknown, expired or used.
/// Deleting and reading in one statement is what makes it single-use: of two
/// concurrent calls, only one can delete the row.
pub async fn redeem(pool: &PgPool, ticket: &str) -> sqlx::Result<Option<Uuid>> {
    let Some(hash) = hash_of(ticket) else {
        return Ok(None);
    };
    sqlx::query_scalar("DELETE FROM session_tickets WHERE ticket_hash = $1 AND expires_at > now() RETURNING account_id")
        .bind(hash)
        .fetch_optional(pool)
        .await
}

/// Removes what has expired: tickets and login keys.
pub async fn cleanup_loop(pool: PgPool, interval: Duration) {
    let mut timer = tokio::time::interval(interval);
    timer.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    loop {
        timer.tick().await;
        for (what, sql) in [
            (
                "tickets",
                "DELETE FROM session_tickets WHERE expires_at <= now()",
            ),
            (
                "login keys",
                "DELETE FROM login_keys WHERE expires_at <= now()",
            ),
        ] {
            match sqlx::query(sql).execute(&pool).await {
                Ok(done) if done.rows_affected() > 0 => {
                    tracing::debug!(count = done.rows_affected(), "expired {what} removed");
                }
                Ok(_) => {}
                Err(e) => tracing::warn!("cannot remove expired {what}: {e}"),
            }
        }
    }
}
