//! Database access of the core. Every write is fenced: it first locks the
//! character row and checks that this core still owns it at the epoch it was
//! admitted with (docs/architecture.md, section 4).

use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;
use std::time::Duration;

use protocol::Vec3;
use rules::{Change, Item, Place, Reason};
use sqlx::postgres::{PgConnectOptions, PgPoolOptions};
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
    pub items: Vec<Item>,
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

/// The changes of one item operation, to be written completely or not at all.
#[derive(Debug, Clone, PartialEq)]
pub struct ItemWrite {
    pub character: Uuid,
    pub epoch: i64,
    pub changes: Vec<Change>,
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
    /// The item was created before. Nothing was written now.
    #[error("the item exists already")]
    AlreadyMinted,
    /// The changes may or may not have been written, or do not fit what is
    /// stored. Only [`Store::load_items`] can tell what is true.
    #[error("uncertain outcome: {0}")]
    Uncertain(String),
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
    /// Writes item changes and their audit rows in one transaction.
    fn write_items(&self, write: ItemWrite) -> BoxFuture<'_, Result<(), StoreError>>;
    /// The items as committed. Waits for any transaction of this core on the
    /// character that is still ending, so the answer is final.
    fn load_items(
        &self,
        character: Uuid,
        epoch: i64,
    ) -> BoxFuture<'_, Result<Vec<Item>, StoreError>>;
}

/// Limits for one item transaction: waiting for a connection, before its
/// commit, and during it. They end a write in a known state whenever that is
/// possible. Waiting has its own limit: if it counted as work, a slow database
/// would be kept busy with transactions that are given up half way.
const WAIT_LIMIT: Duration = Duration::from_secs(6);
const PREPARE_LIMIT: Duration = Duration::from_secs(5);
const COMMIT_LIMIT: Duration = Duration::from_secs(5);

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
        // One transaction, so that the items belong to the checked epoch.
        let mut tx = self.pool.begin().await?;
        let row = sqlx::query(
            "SELECT name, map_key, pos_x, pos_y, pos_z, yaw, hp,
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
        let items = select_items(&mut tx, character).await?;
        tx.commit().await?;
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
            items,
        })
    }

    async fn save_character(&self, save: CharacterSave) -> Result<(), StoreError> {
        let mut tx = self.pool.begin().await?;
        self.lock_owned(&mut tx, save.character, save.epoch).await?;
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

    async fn write_item_changes(&self, write: ItemWrite) -> Result<(), StoreError> {
        // Until COMMIT is sent nothing can become permanent, so whatever goes
        // wrong here is a clean failure.
        let timed_out = |_| StoreError::Unavailable("timed out".into());
        let begun = tokio::time::timeout(WAIT_LIMIT, self.pool.begin()).await;
        let mut tx = begun.map_err(timed_out)??;
        let prepared = self.prepare_item_changes(&mut tx, &write);
        let prepared = tokio::time::timeout(PREPARE_LIMIT, prepared).await;
        prepared.map_err(timed_out)??;
        match tokio::time::timeout(COMMIT_LIMIT, tx.commit()).await {
            Ok(Ok(())) => Ok(()),
            Ok(Err(e)) => Err(StoreError::Uncertain(format!("commit: {e}"))),
            Err(_) => Err(StoreError::Uncertain("commit timed out".into())),
        }
    }

    async fn prepare_item_changes(
        &self,
        tx: &mut Transaction<'static, Postgres>,
        write: &ItemWrite,
    ) -> Result<(), StoreError> {
        self.lock_owned(tx, write.character, write.epoch).await?;
        for change in &write.changes {
            let from = change.from.map(to_columns);
            let to = change.to.map(to_columns);
            let (action, written) = match (from, to) {
                (None, Some((location, slot))) => {
                    // The id of a new item is the id of the drop it comes
                    // from, and the audit remembers destroyed items too.
                    let known: bool = sqlx::query_scalar(
                        "SELECT EXISTS (SELECT 1 FROM item_audit WHERE item_id = $1)",
                    )
                    .bind(change.item)
                    .fetch_one(&mut **tx)
                    .await?;
                    if known {
                        return Err(StoreError::AlreadyMinted);
                    }
                    let inserted = sqlx::query(
                        "INSERT INTO items (id, template_key, owner_character_id, location, slot, minted_from)
                         VALUES ($1, $2, $3, $4, $5, $1)",
                    )
                    .bind(change.item)
                    .bind(&change.template)
                    .bind(write.character)
                    .bind(location)
                    .bind(slot)
                    .execute(&mut **tx)
                    .await;
                    match inserted {
                        Err(sqlx::Error::Database(e)) if e.is_unique_violation() => {
                            return Err(StoreError::AlreadyMinted)
                        }
                        other => ("mint", other?),
                    }
                }
                (Some((from_location, from_slot)), Some((location, slot))) => {
                    let updated = sqlx::query(
                        "UPDATE items SET location = $5, slot = $6
                         WHERE id = $1 AND owner_character_id = $2 AND location = $3 AND slot = $4",
                    )
                    .bind(change.item)
                    .bind(write.character)
                    .bind(from_location)
                    .bind(from_slot)
                    .bind(location)
                    .bind(slot)
                    .execute(&mut **tx)
                    .await?;
                    ("move", updated)
                }
                (Some((from_location, from_slot)), None) => {
                    let deleted = sqlx::query(
                        "DELETE FROM items
                         WHERE id = $1 AND owner_character_id = $2 AND location = $3 AND slot = $4",
                    )
                    .bind(change.item)
                    .bind(write.character)
                    .bind(from_location)
                    .bind(from_slot)
                    .execute(&mut **tx)
                    .await?;
                    ("destroy", deleted)
                }
                (None, None) => {
                    return Err(StoreError::Uncertain("a change without places".into()))
                }
            };
            if written.rows_affected() != 1 {
                return Err(StoreError::Uncertain(format!(
                    "item {} is not where it should be",
                    change.item
                )));
            }
            sqlx::query(
                "INSERT INTO item_audit (item_id, template_key, action, reason, character_id,
                     from_location, from_slot, to_location, to_slot, core_id, owner_epoch)
                 VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11)",
            )
            .bind(change.item)
            .bind(&change.template)
            .bind(action)
            .bind(reason_text(change.reason))
            .bind(write.character)
            .bind(from.map(|f| f.0))
            .bind(from.map(|f| f.1))
            .bind(to.map(|t| t.0))
            .bind(to.map(|t| t.1))
            .bind(&self.core_id)
            .bind(write.epoch)
            .execute(&mut **tx)
            .await?;
        }
        Ok(())
    }

    async fn load_committed_items(
        &self,
        character: Uuid,
        epoch: i64,
    ) -> Result<Vec<Item>, StoreError> {
        let mut tx = self.pool.begin().await?;
        // Conflicts with the FOR SHARE lock that every item transaction
        // holds from its start to its end.
        let owned: Option<i32> = sqlx::query_scalar(
            "SELECT 1 FROM characters WHERE id = $1 AND owner_core = $2 AND owner_epoch = $3 FOR NO KEY UPDATE",
        )
        .bind(character)
        .bind(&self.core_id)
        .bind(epoch)
        .fetch_optional(&mut *tx)
        .await?;
        if owned.is_none() {
            return Err(StoreError::NotOwner);
        }
        let items = select_items(&mut tx, character).await?;
        tx.commit().await?;
        Ok(items)
    }

    /// Makes a transaction hold the ownership of a character: world cannot
    /// change the owner until it ends. Every write starts with this.
    async fn lock_owned(
        &self,
        tx: &mut Transaction<'static, Postgres>,
        character: Uuid,
        epoch: i64,
    ) -> Result<(), StoreError> {
        let owned: Option<i32> = sqlx::query_scalar(
            "SELECT 1 FROM characters WHERE id = $1 AND owner_core = $2 AND owner_epoch = $3 FOR SHARE",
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

    fn save(&self, save: CharacterSave) -> BoxFuture<'_, Result<(), StoreError>> {
        Box::pin(self.save_character(save))
    }

    fn write_items(&self, write: ItemWrite) -> BoxFuture<'_, Result<(), StoreError>> {
        Box::pin(self.write_item_changes(write))
    }

    fn load_items(
        &self,
        character: Uuid,
        epoch: i64,
    ) -> BoxFuture<'_, Result<Vec<Item>, StoreError>> {
        Box::pin(self.load_committed_items(character, epoch))
    }
}

async fn select_items(
    tx: &mut Transaction<'static, Postgres>,
    character: Uuid,
) -> Result<Vec<Item>, StoreError> {
    let rows = sqlx::query(
        "SELECT id, template_key, location, slot FROM items WHERE owner_character_id = $1",
    )
    .bind(character)
    .fetch_all(&mut **tx)
    .await?;
    rows.iter()
        .map(|row| {
            let slot = u16::try_from(row.try_get::<i16, _>("slot")?).unwrap_or(u16::MAX);
            let place = match row.try_get::<&str, _>("location")? {
                "bag" => Place::Bag(slot),
                "equipped" => Place::Equipped(slot),
                other => {
                    return Err(StoreError::Unavailable(format!(
                        "unknown item location {other:?}"
                    )))
                }
            };
            Ok(Item {
                id: row.try_get("id")?,
                template: row.try_get("template_key")?,
                place,
            })
        })
        .collect()
}

/// `location` and `slot` columns of a place.
fn to_columns(place: Place) -> (&'static str, i16) {
    let (location, slot) = match place {
        Place::Bag(slot) => ("bag", slot),
        Place::Equipped(slot) => ("equipped", slot),
    };
    // Out of range fails the table's CHECK instead of wrapping around.
    (location, i16::try_from(slot).unwrap_or(-1))
}

fn reason_text(reason: Reason) -> &'static str {
    match reason {
        Reason::Loot => "loot",
        Reason::Equip => "equip",
        Reason::Unequip => "unequip",
        Reason::Rearrange => "rearrange",
        Reason::Destroy => "destroy",
    }
}
