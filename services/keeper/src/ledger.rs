//! The database side of the keeper: writing batches, and reading what a
//! character has.
//!
//! All writes go over one connection, one transaction after the other. That
//! connection holds a lock of the whole database, so there is one writer at
//! most, even if somebody starts a second keeper. A batch costs the same few
//! statements whether it holds one request or some hundred: rows go as arrays.

use std::collections::HashMap;
use std::time::{Duration, Instant};

use keeping::stories::{self, stored_id};
use rules::{Action, Item, Place, Reason};
use sqlx::postgres::{PgConnectOptions, PgPoolOptions};
use sqlx::{Connection, PgConnection, PgPool, Row};
use tokio::time::timeout;
use uuid::Uuid;

use crate::write::{GoldChange, GoldReason, ItemChange, Owner, Stored, Write, WriteError};

/// Whoever has this advisory lock is the keeper.
const KEEPER_LOCK: i64 = 0x6b65_6570_6572;
/// Limits of one batch: for getting a connection, for the work before the commit,
/// and for the commit. The database gives up on a row that somebody else has
/// locked even sooner.
const CONNECT_LIMIT: Duration = Duration::from_secs(3);
const PREPARE_LIMIT: Duration = Duration::from_secs(6);
const COMMIT_LIMIT: Duration = Duration::from_secs(6);
/// After a failed attempt to connect, everything fails at once for this long.
const PAUSE: Duration = Duration::from_millis(500);
/// Requests that have changed something are remembered at least this long.
const REMEMBER: &str = "10 minutes";

fn options(url: &str) -> anyhow::Result<PgConnectOptions> {
    let limits = [
        ("statement_timeout", "5000"),
        ("lock_timeout", "2000"),
        ("idle_in_transaction_session_timeout", "10000"),
        ("application_name", "keeper"),
    ];
    Ok(url.parse::<PgConnectOptions>()?.options(limits))
}

fn unavailable(error: impl std::fmt::Display) -> WriteError {
    WriteError::Unavailable(error.to_string())
}

/// What an error before the commit means.
fn failure(error: sqlx::Error) -> WriteError {
    let sqlx::Error::Database(database) = &error else {
        return unavailable(error);
    };
    let code = database.code().unwrap_or_default().into_owned();
    if database.constraint() == Some("keeper_requests_pkey") {
        return WriteError::Repeated;
    }
    match code.as_str() {
        // Somebody else is in the way, for the moment.
        "40001" | "40P01" | "55P03" | "57014" => WriteError::Contended(error.to_string()),
        // Constraints and values.
        _ if code.starts_with("22") || code.starts_with("23") => {
            WriteError::Refused(error.to_string())
        }
        _ => unavailable(error),
    }
}

/// The one connection that writes.
pub struct Ledger {
    options: PgConnectOptions,
    /// Of this keeper.
    boot: Uuid,
    connection: Option<PgConnection>,
    /// It has written its name into the database once.
    reigns: bool,
    deposed: bool,
    down_until: Option<Instant>,
}

impl Ledger {
    /// Does not connect yet.
    pub fn new(options: PgConnectOptions) -> Self {
        Self {
            options,
            boot: Uuid::new_v4(),
            connection: None,
            reigns: false,
            deposed: false,
            down_until: None,
        }
    }

    pub fn at(url: &str) -> anyhow::Result<Self> {
        Ok(Self::new(options(url)?))
    }

    /// Another keeper has written since. What this one has in memory is worth
    /// nothing any more, and it can write nothing.
    pub fn is_deposed(&self) -> bool {
        self.deposed
    }

    /// The requests of the last minutes in which there was a keeper.
    pub async fn done(&mut self) -> Result<Vec<Uuid>, WriteError> {
        let connection = self.connection().await?;
        sqlx::query_scalar(
            "SELECT id FROM keeper_requests
             WHERE at > (SELECT MAX(at) FROM keeper_requests) - INTERVAL '5 minutes'",
        )
        .fetch_all(connection)
        .await
        .map_err(unavailable)
    }

    /// Forgets requests that nobody repeats any more.
    pub async fn clean(&mut self) -> Result<(), WriteError> {
        let connection = self.connection().await?;
        let query =
            sqlx::query("DELETE FROM keeper_requests WHERE at < now() - $1::TEXT::INTERVAL")
                .bind(REMEMBER)
                .execute(connection);
        let result = timeout(PREPARE_LIMIT, query).await;
        if !matches!(result, Ok(Ok(_))) {
            self.connection = None;
        }
        result.map_err(unavailable)?.map_err(unavailable)?;
        Ok(())
    }

    async fn connection(&mut self) -> Result<&mut PgConnection, WriteError> {
        if self.connection.is_none() {
            if self.deposed {
                return Err(unavailable("another keeper has taken over"));
            }
            if self.down_until.is_some_and(|until| Instant::now() < until) {
                return Err(unavailable("no connection"));
            }
            let connected = timeout(CONNECT_LIMIT, self.connect()).await;
            match connected.map_err(unavailable).and_then(|c| c) {
                Ok(connection) => self.connection = Some(connection),
                Err(error) => {
                    self.down_until = Some(Instant::now() + PAUSE);
                    return Err(error);
                }
            }
        }
        self.connection.as_mut().ok_or(unavailable("no connection"))
    }

    async fn connect(&mut self) -> Result<PgConnection, WriteError> {
        let connected = PgConnection::connect_with(&self.options).await;
        let mut connection = connected.map_err(unavailable)?;
        // Ours from before, or another keeper's: it is free once that connection
        // is gone, and with it everything that it was still doing.
        sqlx::query("SELECT pg_advisory_lock($1)")
            .bind(KEEPER_LOCK)
            .execute(&mut connection)
            .await
            .map_err(unavailable)?;
        if self.reigns {
            let boot: Uuid = sqlx::query_scalar("SELECT boot FROM keeper_reign")
                .fetch_one(&mut connection)
                .await
                .map_err(unavailable)?;
            self.deposed = boot != self.boot;
            if self.deposed {
                return Err(unavailable("another keeper has taken over"));
            }
        } else {
            sqlx::query(
                "INSERT INTO keeper_reign (boot) VALUES ($1)
                 ON CONFLICT (one) DO UPDATE SET boot = excluded.boot, since = now()",
            )
            .bind(self.boot)
            .execute(&mut connection)
            .await
            .map_err(unavailable)?;
            self.reigns = true;
        }
        Ok(connection)
    }

    /// Writes all of it in one transaction, or nothing. The answer is certain: if
    /// the connection is lost during the commit, this goes on until the database
    /// says what has become of it.
    pub async fn write(&mut self, writes: &[Write]) -> Result<(), WriteError> {
        let connection = self.connection().await?;
        let mut tx = match timeout(CONNECT_LIMIT, connection.begin()).await {
            Ok(Ok(tx)) => tx,
            broken => {
                drop(broken);
                self.connection = None;
                return Err(unavailable("could not begin a transaction"));
            }
        };
        let prepared = timeout(PREPARE_LIMIT, prepare(&mut tx, writes)).await;
        let prepared = prepared.unwrap_or_else(|_| Err(unavailable("timed out")));
        if let Err(error) = prepared {
            // Until COMMIT is sent nothing can become permanent.
            let undone = timeout(CONNECT_LIMIT, tx.rollback()).await;
            if !matches!(undone, Ok(Ok(()))) || matches!(error, WriteError::Unavailable(_)) {
                self.connection = None;
            }
            return Err(error);
        }
        let error = match timeout(COMMIT_LIMIT, tx.commit()).await {
            Ok(Ok(())) => return Ok(()),
            // A deferred constraint: the database has said no.
            Ok(Err(sqlx::Error::Database(e))) => return Err(failure(sqlx::Error::Database(e))),
            Ok(Err(error)) => error.to_string(),
            Err(_) => "timed out".into(),
        };
        self.connection = None;
        tracing::warn!(requests = writes.len(), %error, "the outcome of a commit is not known");
        self.find_out(writes).await
    }

    async fn find_out(&mut self, writes: &[Write]) -> Result<(), WriteError> {
        let Some(first) = writes.first() else {
            return Ok(());
        };
        loop {
            // A new connection waits for the end of the old one.
            if let Ok(connection) = self.connection().await {
                let query = "SELECT EXISTS (SELECT 1 FROM keeper_requests WHERE id = $1)";
                let written = sqlx::query_scalar(query).bind(first.op);
                match timeout(PREPARE_LIMIT, written.fetch_one(connection)).await {
                    Ok(Ok(true)) => return Ok(()),
                    Ok(Ok(false)) => return Err(unavailable("the commit was lost")),
                    _ => self.connection = None,
                }
            }
            if self.deposed {
                return Err(unavailable("another keeper has taken over"));
            }
            tokio::time::sleep(PAUSE).await;
        }
    }
}

// -------------------------------------------------------------- one batch ---

/// An item before and after a batch, however often it is changed in between.
struct Net {
    template: i32,
    before: Option<(Uuid, Place, u16)>,
    after: Option<(Uuid, Place, u16)>,
    minted_from: Option<Uuid>,
}

/// The rows of some items as columns.
#[derive(Default)]
struct Rows {
    ids: Vec<Uuid>,
    owners: Vec<Uuid>,
    locations: Vec<&'static str>,
    slots: Vec<i16>,
    quantities: Vec<i32>,
}

impl Rows {
    fn push(&mut self, id: Uuid, (owner, place, quantity): (Uuid, Place, u16)) {
        let (location, slot) = to_columns(place);
        self.ids.push(id);
        self.owners.push(owner);
        self.locations.push(location);
        self.slots.push(slot);
        self.quantities.push(quantity.into());
    }
}

fn expect(rows: u64, wanted: usize, what: &str) -> Result<(), WriteError> {
    if rows == wanted as u64 {
        return Ok(());
    }
    Err(WriteError::Refused(format!(
        "{what}: {rows} of {wanted} rows are as expected"
    )))
}

async fn prepare(tx: &mut PgConnection, writes: &[Write]) -> Result<(), WriteError> {
    let ids: Vec<Uuid> = writes.iter().map(|w| w.op).collect();
    sqlx::query("INSERT INTO keeper_requests (id) SELECT UNNEST($1::UUID[])")
        .bind(&ids)
        .execute(&mut *tx)
        .await
        .map_err(failure)?;
    for write in writes {
        if let Some((character, progress)) = &write.progress {
            let owner = owner_of(write, *character)?;
            write_progress(tx, *character, owner, progress).await?;
        }
    }
    write_items(tx, writes).await?;
    write_gold(tx, writes).await
}

fn owner_of(write: &Write, character: Uuid) -> Result<&Owner, WriteError> {
    let mut owners = write.owners.iter();
    let owner = owners.find(|(id, _)| *id == character);
    let owner = owner.map(|(_, owner)| owner);
    owner.ok_or_else(|| WriteError::Refused("a change for somebody else".into()))
}

/// Experience and stories after an exchange. The only thing here that the owning
/// core writes as well, so the database has to say who that is.
async fn write_progress(
    tx: &mut PgConnection,
    character: Uuid,
    owner: &Owner,
    progress: &keeping::Progress,
) -> Result<(), WriteError> {
    let row = sqlx::query(
        "SELECT owner_core IS NOT DISTINCT FROM $2 AND owner_epoch = $3 AS owned,
                progress_rev < $4 AS newer
         FROM characters WHERE id = $1 FOR NO KEY UPDATE",
    )
    .bind(character)
    .bind(&*owner.core)
    .bind(owner.epoch)
    .bind(progress.rev)
    .fetch_optional(&mut *tx)
    .await
    .map_err(failure)?
    .ok_or(WriteError::NotOwner)?;
    if !row.try_get::<bool, _>("owned").map_err(failure)? {
        return Err(WriteError::NotOwner);
    }
    if !row.try_get::<bool, _>("newer").map_err(failure)? {
        return Err(WriteError::Outdated);
    }
    sqlx::query("UPDATE characters SET level = $2, xp = $3, progress_rev = $4 WHERE id = $1")
        .bind(character)
        .bind(i32::from(progress.level))
        .bind(i64::try_from(progress.xp).unwrap_or(i64::MAX))
        .bind(progress.rev)
        .execute(&mut *tx)
        .await
        .map_err(failure)?;
    match &progress.stories {
        Some(stories) => stories::write(tx, character, stories)
            .await
            .map_err(failure),
        None => Ok(()),
    }
}

async fn write_items(tx: &mut PgConnection, writes: &[Write]) -> Result<(), WriteError> {
    let all = || {
        let items = |w: &'_ Write| w.items.len();
        writes.iter().map(items).sum::<usize>()
    };
    if all() == 0 {
        return Ok(());
    }
    let mut order: Vec<Uuid> = Vec::new();
    let mut nets: HashMap<Uuid, Net> = HashMap::new();
    for (write, item) in writes
        .iter()
        .flat_map(|w| w.items.iter().map(move |i| (w, i)))
    {
        let change = &item.change;
        let holder = item.previous_owner.unwrap_or(item.owner);
        let quantity = match change.action {
            Action::Adjust { from, .. } => from,
            _ => change.quantity(),
        };
        let net = nets.entry(change.item).or_insert_with(|| {
            order.push(change.item);
            Net {
                template: change.template.into(),
                before: change.from().map(|from| (holder, from, quantity)),
                after: None,
                // Loot is an item made from one drop, whose id is that of the
                // request.
                minted_from: (change.reason == Reason::Loot).then_some(write.op),
            }
        });
        net.after = change.to().map(|to| (item.owner, to, change.quantity()));
    }

    let (mut deleted, mut inserted) = (Rows::default(), Rows::default());
    let (mut from, mut to) = (Rows::default(), Rows::default());
    let (mut templates, mut minted) = (Vec::new(), Vec::new());
    for id in &order {
        let net = &nets[id];
        match (net.before, net.after) {
            (Some(before), Some(after)) if before != after => {
                from.push(*id, before);
                to.push(*id, after);
            }
            (Some(before), None) => deleted.push(*id, before),
            (None, Some(after)) => {
                inserted.push(*id, after);
                templates.push(net.template);
                minted.push(net.minted_from);
            }
            // As it was, or made and gone within the batch.
            _ => {}
        }
    }
    // Every statement names the rows as they have to be, so that a change that
    // does not fit matches none.
    if !deleted.ids.is_empty() {
        let result = sqlx::query(
            "DELETE FROM items i
             USING UNNEST($1::UUID[], $2::UUID[], $3::TEXT[], $4::SMALLINT[], $5::INTEGER[])
                   AS old (id, owner, location, slot, quantity)
             WHERE i.id = old.id AND i.owner_character_id = old.owner
               AND i.location = old.location AND i.slot = old.slot AND i.quantity = old.quantity",
        )
        .bind(&deleted.ids)
        .bind(&deleted.owners)
        .bind(&deleted.locations)
        .bind(&deleted.slots)
        .bind(&deleted.quantities)
        .execute(&mut *tx)
        .await
        .map_err(failure)?;
        expect(result.rows_affected(), deleted.ids.len(), "deleted items")?;
    }
    if !from.ids.is_empty() {
        let result = sqlx::query(
            "UPDATE items i
             SET owner_character_id = t.new_owner, location = t.new_location,
                 slot = t.new_slot, quantity = t.new_quantity
             FROM UNNEST($1::UUID[], $2::UUID[], $3::TEXT[], $4::SMALLINT[], $5::INTEGER[],
                         $6::UUID[], $7::TEXT[], $8::SMALLINT[], $9::INTEGER[])
                  AS t (id, owner, location, slot, quantity,
                        new_owner, new_location, new_slot, new_quantity)
             WHERE i.id = t.id AND i.owner_character_id = t.owner
               AND i.location = t.location AND i.slot = t.slot AND i.quantity = t.quantity",
        )
        .bind(&from.ids)
        .bind(&from.owners)
        .bind(&from.locations)
        .bind(&from.slots)
        .bind(&from.quantities)
        .bind(&to.owners)
        .bind(&to.locations)
        .bind(&to.slots)
        .bind(&to.quantities)
        .execute(&mut *tx)
        .await
        .map_err(failure)?;
        expect(result.rows_affected(), from.ids.len(), "changed items")?;
    }
    if !inserted.ids.is_empty() {
        sqlx::query(
            "INSERT INTO items (id, template_id, owner_character_id, location, slot, quantity, minted_from)
             SELECT * FROM UNNEST($1::UUID[], $2::INTEGER[], $3::UUID[], $4::TEXT[],
                                  $5::SMALLINT[], $6::INTEGER[], $7::UUID[])",
        )
        .bind(&inserted.ids)
        .bind(&templates)
        .bind(&inserted.owners)
        .bind(&inserted.locations)
        .bind(&inserted.slots)
        .bind(&inserted.quantities)
        .bind(&minted)
        .execute(&mut *tx)
        .await
        .map_err(failure)?;
    }
    audit_items(tx, writes).await
}

/// One row for each change, in their order.
async fn audit_items(tx: &mut PgConnection, writes: &[Write]) -> Result<(), WriteError> {
    let (mut items, mut templates, mut actions, mut reasons) = (vec![], vec![], vec![], vec![]);
    let (mut characters, mut previous, mut ops) = (vec![], vec![], vec![]);
    let (mut from_locations, mut from_slots) = (vec![], vec![]);
    let (mut to_locations, mut to_slots) = (vec![], vec![]);
    let (mut cores, mut epochs, mut quantities) = (vec![], vec![], vec![]);
    for write in writes {
        for ItemChange {
            owner,
            previous_owner,
            change,
        } in &write.items
        {
            let (from, to) = (change.from().map(to_columns), change.to().map(to_columns));
            let holder = owner_of(write, *owner)?;
            items.push(change.item);
            templates.push(i32::from(change.template));
            actions.push(match change.action {
                Action::Create { .. } => "mint",
                Action::Move { .. } => "move",
                Action::Adjust { .. } => "adjust",
                Action::Destroy { .. } => "destroy",
            });
            reasons.push(reason_text(change.reason));
            characters.push(*owner);
            from_locations.push(from.map(|f| f.0));
            from_slots.push(from.map(|f| f.1));
            to_locations.push(to.map(|t| t.0));
            to_slots.push(to.map(|t| t.1));
            cores.push(&*holder.core);
            epochs.push(holder.epoch);
            quantities.push(i32::from(change.quantity()));
            previous.push(*previous_owner);
            ops.push(write.op);
        }
    }
    sqlx::query(
        "INSERT INTO item_audit (item_id, template_id, action, reason, character_id,
             from_location, from_slot, to_location, to_slot, core_id, owner_epoch,
             quantity, from_character_id, op_id)
         SELECT item, template, action, reason, character, from_location, from_slot,
                to_location, to_slot, core, epoch, quantity, previous, op
         FROM UNNEST($1::UUID[], $2::INTEGER[], $3::TEXT[], $4::TEXT[], $5::UUID[], $6::TEXT[],
                     $7::SMALLINT[], $8::TEXT[], $9::SMALLINT[], $10::TEXT[], $11::BIGINT[],
                     $12::INTEGER[], $13::UUID[], $14::UUID[]) WITH ORDINALITY
              AS t (item, template, action, reason, character, from_location, from_slot,
                    to_location, to_slot, core, epoch, quantity, previous, op, n)
         ORDER BY n",
    )
    .bind(&items)
    .bind(&templates)
    .bind(&actions)
    .bind(&reasons)
    .bind(&characters)
    .bind(&from_locations)
    .bind(&from_slots)
    .bind(&to_locations)
    .bind(&to_slots)
    .bind(&cores)
    .bind(&epochs)
    .bind(&quantities)
    .bind(&previous)
    .bind(&ops)
    .execute(&mut *tx)
    .await
    .map_err(failure)?;
    Ok(())
}

async fn write_gold(tx: &mut PgConnection, writes: &[Write]) -> Result<(), WriteError> {
    let mut nets: HashMap<Uuid, (i64, i64)> = HashMap::new();
    let (mut characters, mut deltas, mut balances) = (vec![], vec![], vec![]);
    let (mut reasons, mut ops, mut others) = (vec![], vec![], vec![]);
    let (mut cores, mut epochs) = (vec![], vec![]);
    for write in writes {
        for gold in &write.gold {
            let GoldChange {
                character,
                delta,
                balance_after,
                ..
            } = *gold;
            let holder = owner_of(write, character)?;
            let before = balance_after.checked_sub(delta);
            let before = before.ok_or(WriteError::Refused("impossible gold".into()))?;
            nets.entry(character).or_insert((before, 0)).1 = balance_after;
            characters.push(character);
            deltas.push(delta);
            balances.push(balance_after);
            reasons.push(match gold.reason {
                GoldReason::Loot => "loot",
                GoldReason::ShopBuy => "shop_buy",
                GoldReason::ShopSell => "shop_sell",
                GoldReason::Trade => "trade",
                GoldReason::Story => "story",
            });
            ops.push(write.op);
            others.push(gold.counterparty);
            cores.push(&*holder.core);
            epochs.push(holder.epoch);
        }
    }
    if characters.is_empty() {
        return Ok(());
    }
    let (mut ids, mut before, mut after) = (vec![], vec![], vec![]);
    for (id, (old, new)) in &nets {
        ids.push(*id);
        before.push(*old);
        after.push(*new);
    }
    // The cores save positions in the same rows, one row at a time, so nobody
    // waits here for long and nobody in circles.
    let result = sqlx::query(
        "UPDATE characters c SET gold = t.after
         FROM UNNEST($1::UUID[], $2::BIGINT[], $3::BIGINT[]) AS t (id, before, after)
         WHERE c.id = t.id AND c.gold = t.before",
    )
    .bind(&ids)
    .bind(&before)
    .bind(&after)
    .execute(&mut *tx)
    .await
    .map_err(failure)?;
    expect(result.rows_affected(), ids.len(), "balances")?;
    sqlx::query(
        "INSERT INTO gold_audit (character_id, delta, balance_after, reason, op_id, counterparty,
             core_id, owner_epoch)
         SELECT character, delta, balance, reason, op, other, core, epoch
         FROM UNNEST($1::UUID[], $2::BIGINT[], $3::BIGINT[], $4::TEXT[], $5::UUID[], $6::UUID[],
                     $7::TEXT[], $8::BIGINT[]) WITH ORDINALITY
              AS t (character, delta, balance, reason, op, other, core, epoch, n)
         ORDER BY n",
    )
    .bind(&characters)
    .bind(&deltas)
    .bind(&balances)
    .bind(&reasons)
    .bind(&ops)
    .bind(&others)
    .bind(&cores)
    .bind(&epochs)
    .execute(&mut *tx)
    .await
    .map_err(failure)?;
    Ok(())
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

// ---------------------------------------------------------------- reading ---

/// Reads what characters have. Never waits for the writing connection.
#[derive(Clone)]
pub struct Reader {
    pool: PgPool,
}

impl Reader {
    pub fn new(pool: PgPool) -> Self {
        Self { pool }
    }

    /// Does not connect yet.
    pub fn at(url: &str) -> anyhow::Result<Self> {
        let pool = PgPoolOptions::new()
            .max_connections(4)
            .acquire_timeout(Duration::from_secs(3))
            .connect_lazy_with(options(url)?);
        Ok(Self::new(pool))
    }

    pub async fn look_up(&self, character: Uuid) -> Result<Option<Stored>, String> {
        let read = timeout(PREPARE_LIMIT, self.read(character)).await;
        let read = read.map_err(|_| "timed out".to_owned())?;
        read.map_err(|error| error.to_string())
    }

    async fn read(&self, character: Uuid) -> Result<Option<Stored>, sqlx::Error> {
        let mut connection = self.pool.acquire().await?;
        let row =
            sqlx::query("SELECT name, gold, owner_core, owner_epoch FROM characters WHERE id = $1")
                .bind(character)
                .fetch_optional(&mut *connection)
                .await?;
        let Some(row) = row else { return Ok(None) };
        let core: Option<String> = row.try_get("owner_core")?;
        let epoch = row.try_get("owner_epoch")?;
        // Nobody else writes these, and the keeper writes nothing for a character
        // that it is still reading. So the two queries see the same state.
        let items = select_items(&mut connection, character).await?;
        Ok(Some(Stored {
            name: row.try_get("name")?,
            owner: core.map(|core| Owner {
                core: core.into(),
                epoch,
            }),
            items,
            gold: row.try_get("gold")?,
        }))
    }
}

async fn select_items(
    connection: &mut PgConnection,
    character: Uuid,
) -> Result<Vec<Item>, sqlx::Error> {
    let rows = sqlx::query(
        "SELECT id, template_id, location, slot, quantity FROM items WHERE owner_character_id = $1",
    )
    .bind(character)
    .fetch_all(connection)
    .await?;
    let item = |row: &sqlx::postgres::PgRow| {
        let slot = u16::try_from(row.try_get::<i16, _>("slot")?).unwrap_or(u16::MAX);
        let place = match row.try_get::<&str, _>("location")? {
            "bag" => Place::Bag(slot),
            "equipped" => Place::Equipped(slot),
            other => {
                let error = format!("unknown item location {other:?}");
                return Err(sqlx::Error::Decode(error.into()));
            }
        };
        Ok(Item {
            id: row.try_get("id")?,
            template: stored_id(row.try_get("template_id")?)?,
            place,
            // Out of range is refused by the rules when it is restored.
            quantity: u16::try_from(row.try_get::<i32, _>("quantity")?).unwrap_or(0),
        })
    };
    rows.iter().map(item).collect()
}
