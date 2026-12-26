//! `bots audit`: is every item and all gold in the database accounted for?

use std::collections::{BTreeMap, HashMap};

use anyhow::{ensure, Context, Result};
use gamedata::GameData;
use protocol::{ItemId, ItemLocation, ItemView, MapId, BAG_SLOTS};
use sqlx::postgres::PgConnection;
use sqlx::{Connection, PgPool};
use uuid::Uuid;

#[derive(Debug, Default)]
pub struct Audit {
    pub items: i64,
    pub units: i64,
    pub characters: i64,
    pub audit_entries: i64,
    /// All gold there is, and the entries that explain it.
    pub gold: i64,
    pub gold_entries: i64,
    pub trades: i64,
    /// Everything that is wrong, in words. Empty means clean.
    pub problems: Vec<String>,
}

/// One item row.
#[derive(Debug, Clone, sqlx::FromRow)]
struct Row {
    id: Uuid,
    #[sqlx(rename = "template_id", try_from = "i32")]
    template: ItemId,
    owner_character_id: Uuid,
    location: String,
    slot: i16,
    quantity: i32,
    /// `None` for bought items.
    minted_from: Option<Uuid>,
}

pub async fn run(pool: &PgPool, data: &GameData) -> Result<Audit> {
    let mut audit = Audit::default();
    // One snapshot, so that running services cannot make the parts disagree.
    let mut tx = pool.begin().await.context("connect to the database")?;
    sqlx::query("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ READ ONLY")
        .execute(&mut *tx)
        .await?;
    (audit.characters, audit.audit_entries) = sqlx::query_as(
        "SELECT (SELECT count(*) FROM characters), (SELECT count(*) FROM item_audit)",
    )
    .fetch_one(&mut *tx)
    .await?;
    item_history(&mut tx, &mut audit).await?;

    let rows: Vec<Row> = sqlx::query_as(
        "SELECT id, template_id, owner_character_id, location, slot, quantity, minted_from FROM items",
    )
    .fetch_all(&mut *tx)
    .await?;
    audit.items = rows.len() as i64;
    audit.units = rows.iter().map(|r| i64::from(r.quantity)).sum();
    audit.problems.extend(item_problems(&rows, data));
    trades(&mut tx, &mut audit).await?;
    gold(&mut tx, &mut audit).await?;
    Ok(audit)
}

async fn item_history(tx: &mut PgConnection, audit: &mut Audit) -> Result<()> {
    let mismatches: Vec<(Uuid, String)> =
        sqlx::query_as("SELECT item_id, problem FROM item_audit_mismatches")
            .fetch_all(&mut *tx)
            .await?;
    audit.problems.extend(
        mismatches
            .iter()
            .map(|(id, what)| format!("item {id}: {what}")),
    );
    let breaks: Vec<(i64, Uuid, String)> =
        sqlx::query_as("SELECT seq, item_id, action FROM item_audit_chain_breaks")
            .fetch_all(&mut *tx)
            .await?;
    audit
        .problems
        .extend(breaks.iter().map(|(seq, id, action)| {
            format!(
                "item {id}: audit entry {seq} ({action}) does not follow from the entry before it"
            )
        }));
    let twice: Vec<Uuid> = sqlx::query_scalar(
        "SELECT item_id FROM item_audit WHERE action = 'mint' GROUP BY item_id HAVING count(*) > 1",
    )
    .fetch_all(&mut *tx)
    .await?;
    audit.problems.extend(
        twice
            .iter()
            .map(|id| format!("item {id} was created twice")),
    );
    Ok(())
}

/// In a trade things change hands, and merging stacks moves units; none may
/// appear or vanish. The views do not check this for items, so it is counted
/// here: the units of each template before and after must be the same.
async fn trades(tx: &mut PgConnection, audit: &mut Audit) -> Result<()> {
    audit.trades = sqlx::query_scalar(
        "SELECT count(DISTINCT op_id) FROM (
             SELECT op_id FROM item_audit WHERE reason = 'trade'
             UNION ALL SELECT op_id FROM gold_audit WHERE reason = 'trade') t",
    )
    .fetch_one(&mut *tx)
    .await?;
    let uneven: Vec<(Option<Uuid>, i32, i64)> = sqlx::query_as(
        "WITH steps AS (
             SELECT seq, item_id, op_id, reason, template_id, action, quantity,
                    LAG(quantity) OVER (PARTITION BY item_id ORDER BY seq) AS before
             FROM item_audit)
         SELECT op_id, template_id,
                SUM(CASE action WHEN 'mint' THEN quantity
                                WHEN 'destroy' THEN -quantity
                                ELSE quantity - before END)::BIGINT
         FROM steps
         WHERE op_id IN (SELECT op_id FROM item_audit WHERE reason IN ('trade', 'merge'))
         GROUP BY op_id, template_id
         HAVING SUM(CASE action WHEN 'mint' THEN quantity
                                WHEN 'destroy' THEN -quantity
                                ELSE quantity - before END) <> 0",
    )
    .fetch_all(&mut *tx)
    .await?;
    audit
        .problems
        .extend(uneven.iter().map(|(op, template, units)| {
            format!("trade or merge {op:?} changed the number of item {template} by {units}")
        }));
    // Moving a stack never changes how many units it has.
    let grown: Vec<(i64, Uuid)> = sqlx::query_as(
        "SELECT seq, item_id FROM (
             SELECT seq, item_id, action, quantity,
                    LAG(quantity) OVER (PARTITION BY item_id ORDER BY seq) AS before
             FROM item_audit) t
         WHERE action IN ('move', 'destroy') AND quantity <> before",
    )
    .fetch_all(&mut *tx)
    .await?;
    audit.problems.extend(
        grown.iter().map(|(seq, id)| {
            format!("item {id}: audit entry {seq} changed its quantity unnoticed")
        }),
    );
    Ok(())
}

async fn gold(tx: &mut PgConnection, audit: &mut Audit) -> Result<()> {
    let explained: i64;
    (audit.gold, explained, audit.gold_entries) = sqlx::query_as(
        "SELECT (SELECT COALESCE(SUM(gold), 0)::BIGINT FROM characters),
                (SELECT COALESCE(SUM(delta), 0)::BIGINT FROM gold_audit),
                (SELECT count(*) FROM gold_audit)",
    )
    .fetch_one(&mut *tx)
    .await?;
    if audit.gold != explained {
        audit.problems.push(format!(
            "all characters together have {} gold, but the audit explains {explained}",
            audit.gold
        ));
    }
    let mismatches: Vec<(Uuid, i64, i64)> = sqlx::query_as(
        "SELECT character_id, gold, audited_total::BIGINT FROM gold_audit_mismatches",
    )
    .fetch_all(&mut *tx)
    .await?;
    audit
        .problems
        .extend(mismatches.iter().map(|(id, gold, audited)| {
            format!("character {id} has {gold} gold, but the audit says {audited}")
        }));
    let unbalanced: Vec<(Option<Uuid>, i64)> =
        sqlx::query_as("SELECT op_id, net::BIGINT FROM gold_audit_unbalanced_trades")
            .fetch_all(&mut *tx)
            .await?;
    audit.problems.extend(
        unbalanced
            .iter()
            .map(|(op, net)| format!("trade {op:?} created {net} gold")),
    );
    Ok(())
}

/// The rules the schema's constraints promise, checked independently of them.
fn item_problems(rows: &[Row], data: &GameData) -> Vec<String> {
    let mut problems = Vec::new();
    let (mut ids, mut origins, mut places) = (HashMap::new(), HashMap::new(), HashMap::new());
    for row in rows {
        let id = row.id;
        if ids.insert(id, ()).is_some() {
            problems.push(format!("item {id} exists twice"));
        }
        if let Some(other) = row.minted_from.and_then(|drop| origins.insert(drop, id)) {
            problems.push(format!(
                "items {other} and {id} come from the same loot drop"
            ));
        }
        if let Some(other) = places.insert((row.owner_character_id, &row.location, row.slot), id) {
            problems.push(format!("items {other} and {id} are in the same place"));
        }
        let Some(def) = data.items.get(row.template) else {
            problems.push(format!("item {id} is an unknown {}", row.template));
            continue;
        };
        let fits = match row.location.as_str() {
            "bag" => (0..BAG_SLOTS as i16).contains(&row.slot),
            "equipped" => {
                def.kind.equip_slot() == u16::try_from(row.slot).ok() && row.quantity == 1
            }
            _ => false,
        };
        if !fits {
            problems.push(format!(
                "item {id} ({}) cannot be in {} slot {}",
                def.key, row.location, row.slot
            ));
        }
        if !(1..=i32::from(def.max_stack.max(1))).contains(&row.quantity) {
            problems.push(format!(
                "item {id} is a stack of {} {}, allowed are {}",
                row.quantity, def.key, def.max_stack
            ));
        }
    }
    problems
}

/// The items of a character as the database has them, sorted by id.
pub async fn items_of(pool: &PgPool, character: Uuid) -> Result<Vec<ItemView>> {
    let mut conn = pool.acquire().await?;
    read_items(&mut conn, character).await
}

async fn read_items(conn: &mut PgConnection, character: Uuid) -> Result<Vec<ItemView>> {
    let rows: Vec<Row> = sqlx::query_as(
        "SELECT id, template_id, owner_character_id, location, slot, quantity, minted_from \
         FROM items WHERE owner_character_id = $1 ORDER BY id",
    )
    .bind(character)
    .fetch_all(conn)
    .await?;
    rows.into_iter()
        .map(|row| {
            let location = match row.location.as_str() {
                "bag" => ItemLocation::Bag,
                "equipped" => ItemLocation::Equipped,
                other => anyhow::bail!("item {}: unknown location {other}", row.id),
            };
            Ok(ItemView {
                id: row.id,
                template: row.template,
                location,
                slot: u16::try_from(row.slot)?,
                quantity: u16::try_from(row.quantity)?,
            })
        })
        .collect()
}

/// Everything a character has that must never be lost or doubled, and where
/// it is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Holdings {
    /// Sorted by id.
    pub items: Vec<ItemView>,
    pub gold: i64,
    pub map: MapId,
    pub owner_core: Option<String>,
    pub owner_epoch: i64,
}

impl Holdings {
    /// Units of each template.
    pub fn units(&self) -> BTreeMap<ItemId, u32> {
        let mut units = BTreeMap::new();
        for item in &self.items {
            *units.entry(item.template).or_default() += u32::from(item.quantity);
        }
        units
    }
}

/// What the database has for these characters, all from one snapshot.
pub async fn holdings<const N: usize>(
    pool: &PgPool,
    characters: [Uuid; N],
) -> Result<[Holdings; N]> {
    let mut conn = pool.acquire().await?;
    let mut tx = conn.begin().await?;
    sqlx::query("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ READ ONLY")
        .execute(&mut *tx)
        .await?;
    let mut all = Vec::with_capacity(N);
    for character in characters {
        let (gold, map, owner_core, owner_epoch): (_, i32, _, _) = sqlx::query_as(
            "SELECT gold, map_id, owner_core, owner_epoch FROM characters WHERE id = $1",
        )
        .bind(character)
        .fetch_one(&mut *tx)
        .await
        .with_context(|| format!("character {character} is not in the database"))?;
        all.push(Holdings {
            items: read_items(&mut tx, character).await?,
            gold,
            map: map.try_into()?,
            owner_core,
            owner_epoch,
        });
    }
    all.try_into()
        .map_err(|_| anyhow::anyhow!("a character is missing"))
}

/// Checks the gold a player was told about against the database. Looted gold
/// may have been stored just before the news of it was cut off; it must then
/// be among the newest entries of the audit. Returns how many such entries
/// there are.
pub async fn explain_gold(pool: &PgPool, character: Uuid, told: u64) -> Result<usize> {
    let stored: i64 = sqlx::query_scalar("SELECT gold FROM characters WHERE id = $1")
        .bind(character)
        .fetch_one(pool)
        .await?;
    let newest: Vec<(i64, i64, String)> = sqlx::query_as(
        "SELECT balance_after, delta, reason FROM gold_audit WHERE character_id = $1 \
         ORDER BY seq DESC LIMIT 5",
    )
    .bind(character)
    .fetch_all(pool)
    .await?;
    let told = i64::try_from(told)?;
    let mut balance = stored;
    for (untold, (after, delta, reason)) in newest.iter().enumerate() {
        ensure!(*after == balance, "the gold audit does not add up");
        if balance == told {
            return Ok(untold);
        }
        ensure!(
            reason == "loot",
            "told {told} gold, but the database has {stored}, last changed by {reason}"
        );
        balance -= delta;
    }
    ensure!(
        balance == told,
        "told {told} gold, but the database has {stored}: {newest:?}"
    );
    Ok(newest.len())
}

impl Audit {
    pub fn print(&self) {
        println!(
            "database: {} characters, {} items ({} units), {} audit entries, {} gold in {} entries, {} trades",
            self.characters,
            self.items,
            self.units,
            self.audit_entries,
            self.gold,
            self.gold_entries,
            self.trades
        );
        for problem in self.problems.iter().take(20) {
            println!("  PROBLEM: {problem}");
        }
        if self.problems.is_empty() {
            println!("audit clean: every item has one owner, one place and an unbroken history; all gold is accounted for");
        }
    }

    pub fn ensure_clean(&self) -> Result<()> {
        let count = self.problems.len();
        ensure!(
            count == 0,
            "the audit found {count} problems, first: {}",
            self.problems[0]
        );
        Ok(())
    }
}

/// Audits, prints and judges.
pub async fn check(pool: &PgPool, data: &GameData) -> Result<Audit> {
    let audit = run(pool, data).await?;
    audit.print();
    audit.ensure_clean()?;
    Ok(audit)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn broken_rows_are_found() {
        let data = GameData::load(concat!(env!("CARGO_MANIFEST_DIR"), "/../../data")).unwrap();
        let owner = Uuid::new_v4();
        let row = |template: &str, location: &str, slot| Row {
            id: Uuid::new_v4(),
            template: data.items.id_of(template).unwrap_or(ItemId(60_000)),
            owner_character_id: owner,
            location: location.into(),
            slot,
            quantity: 1,
            minted_from: Some(Uuid::new_v4()),
        };
        let good = vec![
            row("wolf_pelt", "bag", 0),
            row("rusty_sword", "equipped", 0),
            row("wolf_pelt", "bag", 29),
            row("copper_ring", "equipped", 3),
        ];
        let mut bought = good.clone();
        bought.iter_mut().for_each(|r| r.minted_from = None);
        assert_eq!(item_problems(&bought, &data), Vec::<String>::new());
        let stack = |quantity| {
            let mut stack = row("wolf_pelt", "bag", 0);
            stack.quantity = quantity;
            vec![stack]
        };
        assert_eq!(item_problems(&stack(20), &data), Vec::<String>::new());
        assert_eq!(item_problems(&good, &data), Vec::<String>::new());

        let mut same_id = good.clone();
        same_id[2].id = same_id[0].id;
        let mut same_drop = good.clone();
        same_drop[2].minted_from = same_drop[0].minted_from;
        for (rows, expected) in [
            (same_id, "exists twice"),
            (same_drop, "same loot drop"),
            (
                vec![row("wolf_pelt", "bag", 3), row("wolf_pelt", "bag", 3)],
                "same place",
            ),
            (vec![row("wolf_pelt", "bag", 30)], "cannot be in"),
            (vec![row("wolf_pelt", "equipped", 0)], "cannot be in"),
            (vec![row("copper_ring", "equipped", 0)], "cannot be in"),
            (vec![row("unknown", "bag", 0)], "unknown"),
            (stack(21), "allowed are 20"),
            (stack(0), "allowed are 20"),
        ] {
            let problems = item_problems(&rows, &data);
            assert!(
                problems.len() == 1 && problems[0].contains(expected),
                "{expected}: {problems:?}"
            );
        }
    }
}
