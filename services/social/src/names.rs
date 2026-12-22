//! Character names. The table belongs to world; it is only read here.

use sqlx::PgPool;
use uuid::Uuid;

/// Finds a character by name, in any spelling, and returns its id and the
/// stored spelling. `name` is untrusted.
pub async fn find(pool: &PgPool, name: &str) -> sqlx::Result<Option<(Uuid, String)>> {
    if !protocol::is_valid_name(name) {
        return Ok(None);
    }
    sqlx::query_as("SELECT id, name FROM characters WHERE name_lower = lower($1)")
        .bind(name)
        .fetch_optional(pool)
        .await
}
