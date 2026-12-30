//! Database access of the core: the state of characters, but not their items and
//! gold, which only the keeper writes. Every write is fenced: it checks that this
//! core still owns the character at the epoch it was admitted with
//! (docs/architecture.md, section 4).
//!
//! Experience, quests and story variables are state like the position, except
//! that the keeper writes them together with the exchange of a story. They
//! have a number of their own ([`Progress::rev`]), so that a save which comes
//! late never undoes such an exchange.

use std::future::Future;
use std::pin::Pin;
use std::time::Duration;

use keeping::stories::{self, stored_id};
use keeping::{Progress, StoredStories};
use protocol::{MapId, Vec3};
use sqlx::postgres::{PgConnectOptions, PgPoolOptions};
use sqlx::{PgPool, Postgres, Row, Transaction};
use uuid::Uuid;

pub type BoxFuture<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

/// When a character was last saved. Every core saves a character before it
/// gives it away, so this says how long it has been out of play.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LastSave {
    /// Identifies the save; see [`Store::save`].
    pub id: i64,
    /// None if it was never saved: the character is new.
    pub age: Option<Duration>,
}

/// A character as stored. Values are as found in the database, unchecked.
#[derive(Debug, Clone, PartialEq)]
pub struct StoredCharacter {
    pub name: String,
    pub map: MapId,
    pub position: Vec3,
    pub yaw: f32,
    pub hp: i32,
    pub mana: i32,
    pub xp: i64,
    /// [`Progress::rev`] of what is stored.
    pub progress_rev: i64,
    pub stories: StoredStories,
    pub last_save: LastSave,
}

/// The simulation state of a character to be written.
#[derive(Debug, Clone, PartialEq)]
pub struct CharacterSave {
    pub character: Uuid,
    pub epoch: i64,
    pub map: MapId,
    pub position: Vec3,
    pub yaw: f32,
    pub hp: u32,
    pub mana: u32,
    pub progress: Progress,
    /// The number of an exchange whose outcome was not known when the state
    /// was taken. If it has been written, its progress stays: that is newer
    /// in what matters.
    pub uncertain: Option<i64>,
}

#[derive(Debug, thiserror::Error)]
pub enum StoreError {
    #[error("the character does not exist")]
    NotFound,
    /// The fencing check failed. Permanent: the epoch never comes back.
    #[error("this core does not own the character at that epoch")]
    NotOwner,
    /// Nothing was written; it may work when tried again.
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
    /// Returns the [`LastSave::id`] of this save.
    fn save(&self, save: CharacterSave) -> BoxFuture<'_, Result<i64, StoreError>>;
    /// Whether this core owns the character at that epoch.
    fn owns(&self, character: Uuid, epoch: i64) -> BoxFuture<'_, Result<bool, StoreError>>;
}

pub struct PgStore {
    pool: PgPool,
    core_id: String,
}

impl PgStore {
    /// Does not connect yet, so a core can start while PostgreSQL is down.
    pub fn connect_lazy(url: &str, core_id: &str) -> anyhow::Result<Self> {
        // If this core dies without closing its connections, the server ends
        // what they were doing and frees the locks.
        let limits = [
            ("statement_timeout", "10000"),
            ("idle_in_transaction_session_timeout", "10000"),
        ];
        let options = url.parse::<PgConnectOptions>()?.options(limits);
        let pool = PgPoolOptions::new()
            .max_connections(8)
            .acquire_timeout(Duration::from_secs(5))
            .connect_lazy_with(options);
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
        // One transaction, so that the stories belong to the checked epoch.
        let mut tx = self.pool.begin().await?;
        let row = sqlx::query(
            "SELECT name, map_id, pos_x, pos_y, pos_z, yaw, hp, mana, xp, progress_rev,
                    (EXTRACT(EPOCH FROM saved_at) * 1000000)::BIGINT AS save_id,
                    saved_at = created_at AS never_saved,
                    EXTRACT(EPOCH FROM clock_timestamp() - saved_at)::DOUBLE PRECISION AS save_age,
                    (owner_core IS NOT DISTINCT FROM $2 AND owner_epoch = $3) AS owned
             FROM characters WHERE id = $1 FOR SHARE",
        )
        .bind(character)
        .bind(&self.core_id)
        .bind(epoch)
        .fetch_optional(&mut *tx)
        .await?
        .ok_or(StoreError::NotFound)?;
        if !row.try_get::<bool, _>("owned")? {
            return Err(StoreError::NotOwner);
        }
        let stories = stories::select(&mut tx, character).await?;
        tx.commit().await?;
        let age = Duration::try_from_secs_f64(row.try_get("save_age")?).unwrap_or_default();
        let new = row.try_get::<bool, _>("never_saved")?;
        Ok(StoredCharacter {
            name: row.try_get("name")?,
            map: stored_id(row.try_get("map_id")?)?,
            position: Vec3::new(
                row.try_get("pos_x")?,
                row.try_get("pos_y")?,
                row.try_get("pos_z")?,
            ),
            yaw: row.try_get("yaw")?,
            hp: row.try_get("hp")?,
            mana: row.try_get("mana")?,
            xp: row.try_get("xp")?,
            progress_rev: row.try_get("progress_rev")?,
            stories,
            last_save: LastSave {
                id: row.try_get("save_id")?,
                age: (!new).then_some(age),
            },
        })
    }

    async fn save_character(&self, save: CharacterSave) -> Result<i64, StoreError> {
        // The fencing check and the write are one statement. Level is derived
        // from the experience; it is stored for others to read. All columns on
        // the right are as they were before.
        let progress = &save.progress;
        let query = sqlx::query(
            "UPDATE characters
             SET map_id = $4, pos_x = $5, pos_y = $6, pos_z = $7, yaw = $8, hp = $9, mana = $10,
                 level = CASE WHEN progress_rev < $13 AND progress_rev IS DISTINCT FROM $14
                         THEN $11 ELSE level END,
                 xp = CASE WHEN progress_rev < $13 AND progress_rev IS DISTINCT FROM $14
                      THEN $12 ELSE xp END,
                 progress_rev = CASE WHEN progress_rev < $13 AND progress_rev IS DISTINCT FROM $14
                                THEN $13 ELSE progress_rev END,
                 saved_at = now()
             WHERE id = $1 AND owner_core = $2 AND owner_epoch = $3
             RETURNING (EXTRACT(EPOCH FROM saved_at) * 1000000)::BIGINT AS save_id,
                       progress_rev = $13 AS is_newest",
        )
        .bind(save.character)
        .bind(&self.core_id)
        .bind(save.epoch)
        .bind(i32::from(save.map))
        .bind(save.position.x)
        .bind(save.position.y)
        .bind(save.position.z)
        .bind(save.yaw)
        .bind(i32::try_from(save.hp).unwrap_or(i32::MAX))
        .bind(i32::try_from(save.mana).unwrap_or(i32::MAX))
        .bind(i32::from(progress.level))
        .bind(i64::try_from(progress.xp).unwrap_or(i64::MAX))
        .bind(progress.rev)
        .bind(save.uncertain);
        let Some(stories) = &progress.stories else {
            let row = query.fetch_optional(&self.pool).await?;
            return Ok(row.ok_or(StoreError::NotOwner)?.try_get("save_id")?);
        };
        let mut tx = self.pool.begin().await?;
        let row = query.fetch_optional(&mut *tx).await?;
        let row = row.ok_or(StoreError::NotOwner)?;
        if row.try_get("is_newest")? {
            stories::write(&mut tx, save.character, stories).await?;
        }
        tx.commit().await?;
        Ok(row.try_get("save_id")?)
    }

    async fn is_owner(&self, character: Uuid, epoch: i64) -> Result<bool, StoreError> {
        let mut tx = self.pool.begin().await?;
        let owned = match self.lock_owned(&mut tx, character, epoch).await {
            Ok(()) => true,
            Err(StoreError::NotOwner) => false,
            Err(e) => return Err(e),
        };
        tx.commit().await?;
        Ok(owned)
    }

    /// Makes a transaction hold the ownership of a character: until it ends,
    /// world cannot change the owner and no other transaction can write to
    /// the character.
    async fn lock_owned(
        &self,
        tx: &mut Transaction<'static, Postgres>,
        character: Uuid,
        epoch: i64,
    ) -> Result<(), StoreError> {
        let owned: Option<i32> = sqlx::query_scalar(
            "SELECT 1 FROM characters WHERE id = $1 AND owner_core = $2 AND owner_epoch = $3 FOR NO KEY UPDATE",
        )
        .bind(character)
        .bind(&self.core_id)
        .bind(epoch)
        .fetch_optional(&mut **tx)
        .await?;
        if owned.is_none() {
            return Err(StoreError::NotOwner);
        }
        Ok(())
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

    fn save(&self, save: CharacterSave) -> BoxFuture<'_, Result<i64, StoreError>> {
        Box::pin(self.save_character(save))
    }

    fn owns(&self, character: Uuid, epoch: i64) -> BoxFuture<'_, Result<bool, StoreError>> {
        Box::pin(self.is_owner(character, epoch))
    }
}
