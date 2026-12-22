//! Session tickets: 32 random bytes, handed out as base64url. Only the
//! SHA-256 hash of the bytes is stored.

use std::time::Duration;

use base64::prelude::{Engine, BASE64_URL_SAFE_NO_PAD};
use sha2::{Digest, Sha256};
use sqlx::PgPool;
use uuid::Uuid;

pub async fn issue(pool: &PgPool, account: Uuid, lifetime: Duration) -> anyhow::Result<String> {
    let mut bytes = [0u8; 32];
    getrandom::fill(&mut bytes).map_err(|e| anyhow::anyhow!("no secure random numbers: {e}"))?;
    sqlx::query(
        "INSERT INTO session_tickets (ticket_hash, account_id, expires_at) \
         VALUES ($1, $2, now() + make_interval(secs => $3))",
    )
    .bind(Sha256::digest(bytes).to_vec())
    .bind(account)
    .bind(lifetime.as_secs_f64())
    .execute(pool)
    .await?;
    Ok(BASE64_URL_SAFE_NO_PAD.encode(bytes))
}

/// Consumes a ticket. `None` if it is malformed, unknown, expired or used.
/// Deleting and reading in one statement is what makes it single-use: of two
/// concurrent calls, only one can delete the row.
pub async fn redeem(pool: &PgPool, ticket: &str) -> sqlx::Result<Option<Uuid>> {
    // 43 characters encode 32 bytes; check before decoding untrusted lengths.
    if ticket.len() != 43 {
        return Ok(None);
    }
    let Ok(bytes) = BASE64_URL_SAFE_NO_PAD.decode(ticket) else {
        return Ok(None);
    };
    sqlx::query_scalar("DELETE FROM session_tickets WHERE ticket_hash = $1 AND expires_at > now() RETURNING account_id")
        .bind(Sha256::digest(bytes).to_vec())
        .fetch_optional(pool)
        .await
}

pub async fn cleanup_loop(pool: PgPool, interval: Duration) {
    let mut timer = tokio::time::interval(interval);
    timer.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    loop {
        timer.tick().await;
        match sqlx::query("DELETE FROM session_tickets WHERE expires_at <= now()")
            .execute(&pool)
            .await
        {
            Ok(done) if done.rows_affected() > 0 => {
                tracing::debug!(count = done.rows_affected(), "expired tickets removed");
            }
            Ok(_) => {}
            Err(e) => tracing::warn!("cannot remove expired tickets: {e}"),
        }
    }
}
