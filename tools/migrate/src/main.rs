//! One-off step that brings the database schema up to date. Run before the
//! services start (Docker Compose runs it as the `migrate` service).
//!
//! Reads `DATABASE_URL`. Waits up to 60 seconds for PostgreSQL to accept
//! connections, creates the database if it does not exist (useful for test
//! databases), applies the migrations embedded from `migrations/`, exits.

use std::time::Duration;

use sqlx::migrate::MigrateDatabase;

static MIGRATOR: sqlx::migrate::Migrator = sqlx::migrate!("../../migrations");

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let url =
        std::env::var("DATABASE_URL").map_err(|_| anyhow::anyhow!("DATABASE_URL is required"))?;
    let mut last_err = None;
    for _ in 0..60 {
        match try_migrate(&url).await {
            Ok(()) => {
                println!("migrations applied");
                return Ok(());
            }
            Err(e) => {
                last_err = Some(e);
                tokio::time::sleep(Duration::from_secs(1)).await;
            }
        }
    }
    Err(anyhow::anyhow!("could not migrate: {:?}", last_err))
}

async fn try_migrate(url: &str) -> anyhow::Result<()> {
    if !sqlx::Postgres::database_exists(url).await? {
        sqlx::Postgres::create_database(url).await?;
    }
    let pool = sqlx::postgres::PgPoolOptions::new()
        .max_connections(1)
        .connect(url)
        .await?;
    MIGRATOR.run(&pool).await?;
    pool.close().await;
    Ok(())
}
