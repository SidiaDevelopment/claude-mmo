//! Database access of the core. Every write is fenced: it first locks the
//! character row and checks that this core still owns it at the epoch it was
//! admitted with (docs/architecture.md, section 4).

use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;
use std::time::Duration;

use protocol::Vec3;
use sqlx::postgres::PgPoolOptions;
use sqlx::{PgPool, Postgres, Row, Transaction};
use uuid::Uuid;

pub type BoxFuture<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

/// A character as stored. Values are as found in the database, unchecked.
#[derive(Debug, Clone, PartialEq)]
pub struct StoredCharacter {
    pub name: String,
    pub map_key: String,
    pub position: Vec3,
    pub yaw: f32,
    pub hp: i32,
}

/// The simulation state of a character to be written.
#[derive(Debug, Clone, PartialEq)]
pub struct CharacterSave {
    pub character: Uuid,
    pub epoch: i64,
    pub map_key: Arc<str>,
    pub position: Vec3,
    pub yaw: f32,
    pub hp: u32,
}

#[derive(Debug, thiserror::Error)]
pub enum StoreError {
    #[error("the character does not exist")]
    NotFound,
    /// The fencing check failed. Permanent: the epoch never comes back.
    #[error("this core does not own the character at that epoch")]
    NotOwner,
    /// Anything that may work when tried again.
    #[error("database: {0}")]
    Unavailable(String),
}

impl From<sqlx::Error> for StoreError {
    fn from(e: sqlx::Error) -> Self {
        Self::Unavailable(e.to_string())
    }
}

/// What the simulation needs from the database. A trait so that tests can
/// make it slow or failing.
pub trait Store: Send + Sync + 'static {
    fn load(
        &self,
        character: Uuid,
        epoch: i64,
    ) -> BoxFuture<'_, Result<StoredCharacter, StoreError>>;
    fn save(&self, save: CharacterSave) -> BoxFuture<'_, Result<(), StoreError>>;
}

pub struct PgStore {
    pool: PgPool,
    core_id: String,
}

impl PgStore {
    /// Does not connect yet, so a core can start while PostgreSQL is down.
    pub fn connect_lazy(url: &str, core_id: &str) -> anyhow::Result<Self> {
        let pool = PgPoolOptions::new()
            .max_connections(8)
            .acquire_timeout(Duration::from_secs(5))
            .connect_lazy(url)?;
        Ok(Self::new(pool, core_id))
    }

    pub fn new(pool: PgPool, core_id: &str) -> Self {
        Self {
            pool,
            core_id: core_id.to_owned(),
        }
    }

    async fn load_character(
        &self,
        character: Uuid,
        epoch: i64,
    ) -> Result<StoredCharacter, StoreError> {
        let row = sqlx::query(
            "SELECT name, map_key, pos_x, pos_y, pos_z, yaw, hp,
                    (owner_core IS NOT DISTINCT FROM $2 AND owner_epoch = $3) AS owned
             FROM characters WHERE id = $1",
        )
        .bind(character)
        .bind(&self.core_id)
        .bind(epoch)
        .fetch_optional(&self.pool)
        .await?
        .ok_or(StoreError::NotFound)?;
        if !row.try_get::<bool, _>("owned")? {
            return Err(StoreError::NotOwner);
        }
        Ok(StoredCharacter {
            name: row.try_get("name")?,
            map_key: row.try_get("map_key")?,
            position: Vec3::new(
                row.try_get("pos_x")?,
                row.try_get("pos_y")?,
                row.try_get("pos_z")?,
            ),
            yaw: row.try_get("yaw")?,
            hp: row.try_get("hp")?,
        })
    }

    async fn save_character(&self, save: CharacterSave) -> Result<(), StoreError> {
        let mut tx = self.begin_owned(save.character, save.epoch).await?;
        sqlx::query(
            "UPDATE characters
             SET map_key = $2, pos_x = $3, pos_y = $4, pos_z = $5, yaw = $6, hp = $7, saved_at = now()
             WHERE id = $1",
        )
        .bind(save.character)
        .bind(&*save.map_key)
        .bind(save.position.x)
        .bind(save.position.y)
        .bind(save.position.z)
        .bind(save.yaw)
        .bind(i32::try_from(save.hp).unwrap_or(i32::MAX))
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;
        Ok(())
    }

    /// Starts a transaction that holds the ownership of a character: world
    /// cannot change the owner until it ends. Every write starts with this.
    async fn begin_owned(
        &self,
        character: Uuid,
        epoch: i64,
    ) -> Result<Transaction<'static, Postgres>, StoreError> {
        let mut tx = self.pool.begin().await?;
        let owned: Option<i32> = sqlx::query_scalar(
            "SELECT 1 FROM characters WHERE id = $1 AND owner_core = $2 AND owner_epoch = $3 FOR SHARE",
        )
        .bind(character)
        .bind(&self.core_id)
        .bind(epoch)
        .fetch_optional(&mut *tx)
        .await?;
        if owned.is_none() {
            tx.rollback().await?;
            return Err(StoreError::NotOwner);
        }
        Ok(tx)
    }
}

impl Store for PgStore {
    fn load(
        &self,
        character: Uuid,
        epoch: i64,
    ) -> BoxFuture<'_, Result<StoredCharacter, StoreError>> {
        Box::pin(self.load_character(character, epoch))
    }

    fn save(&self, save: CharacterSave) -> BoxFuture<'_, Result<(), StoreError>> {
        Box::pin(self.save_character(save))
    }
}
