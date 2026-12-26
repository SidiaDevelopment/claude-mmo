//! Database access of the core. Every write is fenced: it first locks the
//! character row and checks that this core still owns it at the epoch it was
//! admitted with (docs/architecture.md, section 4).
//!
//! Experience, quests and story variables are state like the position, except
//! that an exchange of a story writes them together with items and gold. They
//! have a number of their own ([`Progress::rev`]), so that a save which comes
//! late never undoes such an exchange.

use gamedata::ids::InvalidId;
use protocol::{MapId, StoryId};
use std::future::Future;
use std::pin::Pin;
use std::time::Duration;

use protocol::Vec3;
use rules::{Action, Change, Item, Place, Reason};
use sqlx::postgres::{PgConnectOptions, PgPoolOptions};
use sqlx::{PgPool, Postgres, Row, Transaction};
use story::{NodeId, Phase, Quest, VarId, Who};
use uuid::Uuid;

pub type BoxFuture<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

/// What a character owns, as committed. Unlike the rest of its state this
/// only ever changes inside audited transactions.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Possessions {
    pub items: Vec<Item>,
    pub gold: i64,
}

/// The quests of a character, and what stories remember of it. Ascending by
/// id. A variable or regard that is not here is 0.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct StoredStories {
    pub quests: Vec<(StoryId, Quest)>,
    pub vars: Vec<(StoryId, VarId, i32)>,
    /// What people and NPCs think of the character.
    pub regards: Vec<(Who, i32)>,
}

impl StoredStories {
    pub fn is_empty(&self) -> bool {
        self.quests.is_empty() && self.vars.is_empty() && self.regards.is_empty()
    }
}

/// Experience and [`StoredStories`] at one moment, to be written.
#[derive(Debug, Clone, PartialEq)]
pub struct Progress {
    /// Each state that a core wants to write gets the next number. It is
    /// written only over one with a lower number.
    pub rev: i64,
    pub level: u8,
    pub xp: u64,
    /// None: there are none, and never were.
    pub stories: Option<StoredStories>,
}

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
    pub possessions: Possessions,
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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GoldReason {
    Loot,
    ShopBuy,
    ShopSell,
    Trade,
    Story,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ItemChange {
    /// Who has the item afterwards (or had it, if it is destroyed).
    pub owner: Uuid,
    /// Who had it before, if that is somebody else.
    pub previous_owner: Option<Uuid>,
    pub change: Change,
}

#[derive(Debug, Clone, PartialEq)]
pub struct GoldChange {
    pub character: Uuid,
    /// Never 0.
    pub delta: i64,
    pub balance_after: i64,
    pub reason: GoldReason,
    pub counterparty: Option<Uuid>,
}

/// One operation on items and gold, to be written completely or not at all.
#[derive(Debug, Clone, PartialEq)]
pub struct Write {
    /// Marks every audit row of the operation. An operation is written at
    /// most once: a second attempt finds the rows and is refused.
    pub op: Uuid,
    /// The characters it touches, with the epochs this core owns them at.
    /// Two for a trade, otherwise one.
    pub owners: Vec<(Uuid, i64)>,
    /// In the order they have to be made. An item may occur more than once.
    pub items: Vec<ItemChange>,
    pub gold: Vec<GoldChange>,
    /// The state of a character after an exchange of a story. If something
    /// newer is stored, nothing of the operation is written.
    pub progress: Option<(Uuid, Progress)>,
}

/// The committed truth about a character after an operation whose outcome
/// was not known.
#[derive(Debug, Clone, PartialEq)]
pub struct Truth {
    pub possessions: Possessions,
    /// Whether the operation has left audit rows.
    pub written: bool,
    /// [`Progress::rev`] of what is stored. Tells whether an exchange was
    /// written, which may leave no audit rows.
    pub progress_rev: i64,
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
    /// The operation was written before. Nothing was written now.
    #[error("the operation was written before")]
    AlreadyWritten,
    /// The changes may or may not have been written, or do not fit what is
    /// stored. Only [`Store::truth`] can tell.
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
    /// Returns the [`LastSave::id`] of this save.
    fn save(&self, save: CharacterSave) -> BoxFuture<'_, Result<i64, StoreError>>;
    /// Writes changes and their audit rows in one transaction.
    fn write(&self, write: Write) -> BoxFuture<'_, Result<(), StoreError>>;
    /// What a character owns and whether operation `op` was written. Waits
    /// for any transaction of this core on the character that is still
    /// ending, so the answer is final.
    fn truth(
        &self,
        character: Uuid,
        epoch: i64,
        op: Uuid,
    ) -> BoxFuture<'_, Result<Truth, StoreError>>;
    /// Whether this core owns the character at that epoch.
    fn owns(&self, character: Uuid, epoch: i64) -> BoxFuture<'_, Result<bool, StoreError>>;
}

/// Limits for one item or gold transaction: waiting for a connection, before its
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
            "SELECT name, map_id, pos_x, pos_y, pos_z, yaw, hp, mana, xp, gold, progress_rev,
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
        let items = select_items(&mut tx, character).await?;
        let stories = select_stories(&mut tx, character).await?;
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
            possessions: Possessions {
                items,
                gold: row.try_get("gold")?,
            },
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
            write_stories(&mut tx, save.character, stories).await?;
        }
        tx.commit().await?;
        Ok(row.try_get("save_id")?)
    }

    async fn write_changes(&self, write: Write) -> Result<(), StoreError> {
        // Until COMMIT is sent nothing can become permanent, so whatever goes
        // wrong here is a clean failure.
        let timed_out = |_| StoreError::Unavailable("timed out".into());
        let begun = tokio::time::timeout(WAIT_LIMIT, self.pool.begin()).await;
        let mut tx = begun.map_err(timed_out)??;
        let prepared = self.prepare(&mut tx, &write);
        let prepared = tokio::time::timeout(PREPARE_LIMIT, prepared).await;
        prepared.map_err(timed_out)??;
        match tokio::time::timeout(COMMIT_LIMIT, tx.commit()).await {
            Ok(Ok(())) => Ok(()),
            Ok(Err(e)) => Err(StoreError::Uncertain(format!("commit: {e}"))),
            Err(_) => Err(StoreError::Uncertain("commit timed out".into())),
        }
    }

    async fn prepare(
        &self,
        tx: &mut Transaction<'static, Postgres>,
        write: &Write,
    ) -> Result<(), StoreError> {
        // Always in the same order, so that two trades cannot deadlock.
        let mut owners = write.owners.clone();
        owners.sort_unstable();
        for (character, epoch) in &owners {
            self.lock_owned(tx, *character, *epoch).await?;
        }
        // The locks above make earlier attempts visible here, or keep later
        // ones waiting.
        if was_written(tx, write.op).await? {
            return Err(StoreError::AlreadyWritten);
        }
        let epoch_of = |character: Uuid| {
            let owner = owners.iter().find(|(id, _)| *id == character);
            owner
                .map(|(_, epoch)| *epoch)
                .ok_or_else(|| StoreError::Uncertain("a change for somebody else".into()))
        };
        if let Some((character, progress)) = &write.progress {
            epoch_of(*character)?;
            write_progress(tx, *character, progress).await?;
        }
        for item in &write.items {
            let epoch = epoch_of(item.owner)?;
            self.write_item(tx, write.op, epoch, item).await?;
        }
        for gold in &write.gold {
            let epoch = epoch_of(gold.character)?;
            self.write_gold(tx, write.op, epoch, gold).await?;
        }
        Ok(())
    }

    async fn write_item(
        &self,
        tx: &mut Transaction<'static, Postgres>,
        op: Uuid,
        epoch: i64,
        item: &ItemChange,
    ) -> Result<(), StoreError> {
        let change = &item.change;
        let from = change.from().map(to_columns);
        let to = change.to().map(to_columns);
        let holder = item.previous_owner.unwrap_or(item.owner);
        // Every statement names the state it expects, so that a change that
        // does not fit the rows matches none.
        let (action, written) = match change.action {
            Action::Create { at, quantity } => {
                let (location, slot) = to_columns(at);
                // Loot is an item made from one drop, whose id is that of the
                // operation.
                let minted_from = (change.reason == Reason::Loot).then_some(op);
                let inserted = sqlx::query(
                    "INSERT INTO items (id, template_id, owner_character_id, location, slot, quantity, minted_from)
                     VALUES ($1, $2, $3, $4, $5, $6, $7)",
                )
                .bind(change.item)
                .bind(i32::from(change.template))
                .bind(item.owner)
                .bind(location)
                .bind(slot)
                .bind(i32::from(quantity))
                .bind(minted_from)
                .execute(&mut **tx)
                .await?;
                ("mint", inserted)
            }
            Action::Move { from, to, quantity } => {
                let ((from_location, from_slot), (location, slot)) =
                    (to_columns(from), to_columns(to));
                let updated = sqlx::query(
                    "UPDATE items SET owner_character_id = $6, location = $7, slot = $8
                     WHERE id = $1 AND owner_character_id = $2 AND location = $3 AND slot = $4 AND quantity = $5",
                )
                .bind(change.item)
                .bind(holder)
                .bind(from_location)
                .bind(from_slot)
                .bind(i32::from(quantity))
                .bind(item.owner)
                .bind(location)
                .bind(slot)
                .execute(&mut **tx)
                .await?;
                ("move", updated)
            }
            Action::Adjust { at, from, to } => {
                let (location, slot) = to_columns(at);
                let updated = sqlx::query(
                    "UPDATE items SET quantity = $6
                     WHERE id = $1 AND owner_character_id = $2 AND location = $3 AND slot = $4 AND quantity = $5",
                )
                .bind(change.item)
                .bind(holder)
                .bind(location)
                .bind(slot)
                .bind(i32::from(from))
                .bind(i32::from(to))
                .execute(&mut **tx)
                .await?;
                ("adjust", updated)
            }
            Action::Destroy { at, quantity } => {
                let (location, slot) = to_columns(at);
                let deleted = sqlx::query(
                    "DELETE FROM items
                     WHERE id = $1 AND owner_character_id = $2 AND location = $3 AND slot = $4 AND quantity = $5",
                )
                .bind(change.item)
                .bind(holder)
                .bind(location)
                .bind(slot)
                .bind(i32::from(quantity))
                .execute(&mut **tx)
                .await?;
                ("destroy", deleted)
            }
        };
        if written.rows_affected() != 1 {
            return Err(StoreError::Uncertain(format!(
                "item {} is not what it should be",
                change.item
            )));
        }
        sqlx::query(
            "INSERT INTO item_audit (item_id, template_id, action, reason, character_id,
                 from_location, from_slot, to_location, to_slot, core_id, owner_epoch,
                 quantity, from_character_id, op_id)
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13, $14)",
        )
        .bind(change.item)
        .bind(i32::from(change.template))
        .bind(action)
        .bind(reason_text(change.reason))
        .bind(item.owner)
        .bind(from.map(|f| f.0))
        .bind(from.map(|f| f.1))
        .bind(to.map(|t| t.0))
        .bind(to.map(|t| t.1))
        .bind(&self.core_id)
        .bind(epoch)
        .bind(i32::from(change.quantity()))
        .bind(item.previous_owner)
        .bind(op)
        .execute(&mut **tx)
        .await?;
        Ok(())
    }

    async fn write_gold(
        &self,
        tx: &mut Transaction<'static, Postgres>,
        op: Uuid,
        epoch: i64,
        gold: &GoldChange,
    ) -> Result<(), StoreError> {
        let before = gold.balance_after.checked_sub(gold.delta);
        let updated = sqlx::query("UPDATE characters SET gold = $2 WHERE id = $1 AND gold = $3")
            .bind(gold.character)
            .bind(gold.balance_after)
            .bind(before)
            .execute(&mut **tx)
            .await?;
        if updated.rows_affected() != 1 {
            return Err(StoreError::Uncertain(
                "the gold is not what it should be".into(),
            ));
        }
        let reason = match gold.reason {
            GoldReason::Loot => "loot",
            GoldReason::ShopBuy => "shop_buy",
            GoldReason::ShopSell => "shop_sell",
            GoldReason::Trade => "trade",
            GoldReason::Story => "story",
        };
        sqlx::query(
            "INSERT INTO gold_audit (character_id, delta, balance_after, reason, op_id, counterparty,
                 core_id, owner_epoch)
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8)",
        )
        .bind(gold.character)
        .bind(gold.delta)
        .bind(gold.balance_after)
        .bind(reason)
        .bind(op)
        .bind(gold.counterparty)
        .bind(&self.core_id)
        .bind(epoch)
        .execute(&mut **tx)
        .await?;
        Ok(())
    }

    async fn read_truth(&self, character: Uuid, epoch: i64, op: Uuid) -> Result<Truth, StoreError> {
        let mut tx = self.pool.begin().await?;
        self.lock_owned(&mut tx, character, epoch).await?;
        let row = sqlx::query("SELECT gold, progress_rev FROM characters WHERE id = $1")
            .bind(character)
            .fetch_one(&mut *tx)
            .await?;
        let gold = row.try_get("gold")?;
        let progress_rev = row.try_get("progress_rev")?;
        let items = select_items(&mut tx, character).await?;
        let written = was_written(&mut tx, op).await?;
        tx.commit().await?;
        Ok(Truth {
            possessions: Possessions { items, gold },
            written,
            progress_rev,
        })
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
    /// the character. Every write starts with this.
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

    fn write(&self, write: Write) -> BoxFuture<'_, Result<(), StoreError>> {
        Box::pin(self.write_changes(write))
    }

    fn truth(
        &self,
        character: Uuid,
        epoch: i64,
        op: Uuid,
    ) -> BoxFuture<'_, Result<Truth, StoreError>> {
        Box::pin(self.read_truth(character, epoch, op))
    }

    fn owns(&self, character: Uuid, epoch: i64) -> BoxFuture<'_, Result<bool, StoreError>> {
        Box::pin(self.is_owner(character, epoch))
    }
}

/// Whether an operation has left audit rows.
async fn was_written(
    tx: &mut Transaction<'static, Postgres>,
    op: Uuid,
) -> Result<bool, StoreError> {
    let written = sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM item_audit WHERE op_id = $1)
             OR EXISTS (SELECT 1 FROM gold_audit WHERE op_id = $1)",
    )
    .bind(op)
    .fetch_one(&mut **tx)
    .await?;
    Ok(written)
}

/// Experience and stories after an exchange. The caller holds the ownership.
async fn write_progress(
    tx: &mut Transaction<'static, Postgres>,
    character: Uuid,
    progress: &Progress,
) -> Result<(), StoreError> {
    let updated = sqlx::query(
        "UPDATE characters SET level = $2, xp = $3, progress_rev = $4
         WHERE id = $1 AND progress_rev < $4",
    )
    .bind(character)
    .bind(i32::from(progress.level))
    .bind(i64::try_from(progress.xp).unwrap_or(i64::MAX))
    .bind(progress.rev)
    .execute(&mut **tx)
    .await?;
    if updated.rows_affected() != 1 {
        // The exchange itself, or the last save of a character that did not
        // wait for it.
        return Err(StoreError::AlreadyWritten);
    }
    match &progress.stories {
        Some(stories) => write_stories(tx, character, stories).await,
        None => Ok(()),
    }
}

/// `character_regards.who_kind`.
const PERSON: i16 = 1;
const NPC: i16 = 2;

/// Makes the stored quests, variables and regards exactly these.
async fn write_stories(
    tx: &mut Transaction<'static, Postgres>,
    character: Uuid,
    stories: &StoredStories,
) -> Result<(), StoreError> {
    let (mut ids, mut phases, mut stages, mut counts) = (vec![], vec![], vec![], vec![]);
    let mut deadlines = vec![];
    for (id, quest) in &stories.quests {
        let Some(phase) = phase_number(quest.phase) else {
            continue;
        };
        ids.push(i32::from(*id));
        phases.push(phase);
        stages.push(quest.stage.map(|stage| i32::from(stage.0)));
        let deadline = quest.deadline.filter(|_| quest.stage.is_some());
        deadlines.push(deadline.map(|at| i64::try_from(at).unwrap_or(i64::MAX)));
        // An array of arrays of different lengths does not exist in SQL, so
        // each goes as the text of one.
        let numbers: Vec<String> = quest.counts.iter().map(u16::to_string).collect();
        counts.push(format!("{{{}}}", numbers.join(",")));
    }
    sqlx::query("DELETE FROM character_quests WHERE character_id = $1 AND story_id <> ALL ($2)")
        .bind(character)
        .bind(&ids)
        .execute(&mut **tx)
        .await?;
    sqlx::query(
        "INSERT INTO character_quests AS q (character_id, story_id, phase, stage, counts, deadline)
         SELECT $1, story_id, phase, stage, counts::INTEGER[], deadline
         FROM UNNEST($2::INTEGER[], $3::SMALLINT[], $4::INTEGER[], $5::TEXT[], $6::BIGINT[])
              AS new (story_id, phase, stage, counts, deadline)
         ON CONFLICT (character_id, story_id) DO UPDATE
         SET phase = excluded.phase, stage = excluded.stage, counts = excluded.counts,
             deadline = excluded.deadline, updated_at = now()
         WHERE (q.phase, q.stage, q.counts, q.deadline) IS DISTINCT FROM
               (excluded.phase, excluded.stage, excluded.counts, excluded.deadline)",
    )
    .bind(character)
    .bind(&ids)
    .bind(&phases)
    .bind(&stages)
    .bind(&counts)
    .bind(&deadlines)
    .execute(&mut **tx)
    .await?;

    let (mut ids, mut vars, mut values) = (vec![], vec![], vec![]);
    for (story, var, value) in &stories.vars {
        ids.push(i32::from(*story));
        vars.push(i32::from(var.0));
        values.push(*value);
    }
    // Variables are only ever set, never forgotten.
    sqlx::query(
        "INSERT INTO character_story_vars AS v (character_id, story_id, var_id, value)
         SELECT $1, story_id, var_id, value
         FROM UNNEST($2::INTEGER[], $3::INTEGER[], $4::INTEGER[]) AS new (story_id, var_id, value)
         ON CONFLICT (character_id, story_id, var_id) DO UPDATE
         SET value = excluded.value WHERE v.value <> excluded.value",
    )
    .bind(character)
    .bind(&ids)
    .bind(&vars)
    .bind(&values)
    .execute(&mut **tx)
    .await?;

    let (mut kinds, mut ids, mut values) = (vec![], vec![], vec![]);
    for (who, value) in &stories.regards {
        let (kind, id) = match who {
            Who::Person(id) => (PERSON, i32::from(*id)),
            Who::Npc(id) => (NPC, i32::from(*id)),
        };
        kinds.push(kind);
        ids.push(id);
        values.push(*value);
    }
    // The same: what has become 0 again stays as 0.
    sqlx::query(
        "INSERT INTO character_regards AS r (character_id, who_kind, who_id, value)
         SELECT $1, who_kind, who_id, value
         FROM UNNEST($2::SMALLINT[], $3::INTEGER[], $4::INTEGER[]) AS new (who_kind, who_id, value)
         ON CONFLICT (character_id, who_kind, who_id) DO UPDATE
         SET value = excluded.value WHERE r.value <> excluded.value",
    )
    .bind(character)
    .bind(&kinds)
    .bind(&ids)
    .bind(&values)
    .execute(&mut **tx)
    .await?;
    Ok(())
}

async fn select_stories(
    tx: &mut Transaction<'static, Postgres>,
    character: Uuid,
) -> Result<StoredStories, StoreError> {
    let quests = sqlx::query(
        "SELECT story_id, phase, stage, counts, deadline FROM character_quests
         WHERE character_id = $1 ORDER BY story_id",
    )
    .bind(character)
    .fetch_all(&mut **tx)
    .await?;
    let vars = sqlx::query(
        "SELECT story_id, var_id, value FROM character_story_vars
         WHERE character_id = $1 ORDER BY story_id, var_id",
    )
    .bind(character)
    .fetch_all(&mut **tx)
    .await?;
    let regards = sqlx::query(
        "SELECT who_kind, who_id, value FROM character_regards
         WHERE character_id = $1 ORDER BY who_kind, who_id",
    )
    .bind(character)
    .fetch_all(&mut **tx)
    .await?;
    let quest = |row: &sqlx::postgres::PgRow| {
        let phase: i16 = row.try_get("phase")?;
        let stage: Option<i32> = row.try_get("stage")?;
        let counts: Vec<i32> = row.try_get("counts")?;
        let deadline: Option<i64> = row.try_get("deadline")?;
        let quest = Quest {
            phase: match phase {
                1 => Phase::Active,
                2 => Phase::Done,
                3 => Phase::Failed,
                _ => return Err(out_of_range("phase")),
            },
            stage: stage.map(small).transpose()?.map(NodeId),
            counts: counts.into_iter().map(small).collect::<Result<_, _>>()?,
            deadline: deadline
                .map(u64::try_from)
                .transpose()
                .map_err(|_| out_of_range("deadline"))?,
        };
        Ok((stored_id(row.try_get("story_id")?)?, quest))
    };
    let var = |row: &sqlx::postgres::PgRow| {
        let var = VarId(small(row.try_get("var_id")?)?);
        let story = stored_id(row.try_get("story_id")?)?;
        Ok((story, var, row.try_get("value")?))
    };
    let regard = |row: &sqlx::postgres::PgRow| {
        let who = match row.try_get::<i16, _>("who_kind")? {
            PERSON => Who::Person(stored_id(row.try_get("who_id")?)?),
            NPC => Who::Npc(stored_id(row.try_get("who_id")?)?),
            _ => return Err(out_of_range("kind of person")),
        };
        Ok((who, row.try_get::<i16, _>("value")?.into()))
    };
    Ok(StoredStories {
        quests: quests
            .iter()
            .map(quest)
            .collect::<Result<_, StoreError>>()?,
        vars: vars.iter().map(var).collect::<Result<_, StoreError>>()?,
        regards: regards
            .iter()
            .map(regard)
            .collect::<Result<_, StoreError>>()?,
    })
}

/// `character_quests.phase`. None: there is no row.
fn phase_number(phase: Phase) -> Option<i16> {
    match phase {
        Phase::None => None,
        Phase::Active => Some(1),
        Phase::Done => Some(2),
        Phase::Failed => Some(3),
    }
}

fn small(number: i32) -> Result<u16, StoreError> {
    u16::try_from(number).map_err(|_| out_of_range("number"))
}

/// The tables have a CHECK for this.
fn out_of_range(what: &str) -> StoreError {
    StoreError::Unavailable(format!("a stored {what} is out of range"))
}

async fn select_items(
    tx: &mut Transaction<'static, Postgres>,
    character: Uuid,
) -> Result<Vec<Item>, StoreError> {
    let rows = sqlx::query(
        "SELECT id, template_id, location, slot, quantity FROM items WHERE owner_character_id = $1",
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
                template: stored_id(row.try_get("template_id")?)?,
                place,
                // Out of range is refused by the rules when it is restored.
                quantity: u16::try_from(row.try_get::<i32, _>("quantity")?).unwrap_or(0),
            })
        })
        .collect()
}

/// An id from the database. The tables have a CHECK, so a wrong one never
/// gets there; if it did, the character could not be loaded.
fn stored_id<I: TryFrom<i32, Error = InvalidId>>(number: i32) -> Result<I, StoreError> {
    I::try_from(number).map_err(|e| StoreError::Unavailable(e.to_string()))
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
        Reason::Use => "use",
        Reason::Merge => "merge",
        Reason::ShopBuy => "shop_buy",
        Reason::ShopSell => "shop_sell",
        Reason::Trade => "trade",
        Reason::Story => "story",
    }
}
