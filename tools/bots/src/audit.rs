//! `bots audit`: is every item in the database accounted for?

use std::collections::HashMap;

use anyhow::{ensure, Context, Result};
use gamedata::{GameData, ItemKind};
use protocol::{ItemLocation, ItemView, BAG_SLOTS, EQUIP_SLOT_WEAPON};
use sqlx::PgPool;
use uuid::Uuid;

#[derive(Debug, Default)]
pub struct Audit {
    pub items: i64,
    pub characters: i64,
    pub audit_entries: i64,
    /// Everything that is wrong, in words. Empty means clean.
    pub problems: Vec<String>,
}

/// One item row.
#[derive(Debug, Clone, sqlx::FromRow)]
struct Row {
    id: Uuid,
    template_key: String,
    owner_character_id: Uuid,
    location: String,
    slot: i16,
    minted_from: Uuid,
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

    let rows: Vec<Row> = sqlx::query_as(
        "SELECT id, template_key, owner_character_id, location, slot, minted_from FROM items",
    )
    .fetch_all(&mut *tx)
    .await?;
    audit.items = rows.len() as i64;
    audit.problems.extend(item_problems(&rows, data));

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
    Ok(audit)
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
        if let Some(other) = origins.insert(row.minted_from, id) {
            problems.push(format!(
                "items {other} and {id} come from the same loot drop"
            ));
        }
        if let Some(other) = places.insert((row.owner_character_id, &row.location, row.slot), id) {
            problems.push(format!("items {other} and {id} are in the same place"));
        }
        let kind = data.items.get(&row.template_key).map(|def| def.kind);
        let fits = match (row.location.as_str(), kind) {
            (_, None) => false,
            ("bag", _) => (0..BAG_SLOTS as i16).contains(&row.slot),
            ("equipped", Some(ItemKind::Weapon)) => row.slot == EQUIP_SLOT_WEAPON as i16,
            _ => false,
        };
        if !fits {
            problems.push(format!(
                "item {id} ({}) cannot be in {} slot {}",
                row.template_key, row.location, row.slot
            ));
        }
    }
    problems
}

/// The items of a character as the database has them, sorted by id.
pub async fn items_of(pool: &PgPool, character: Uuid) -> Result<Vec<ItemView>> {
    let rows: Vec<Row> = sqlx::query_as(
        "SELECT id, template_key, owner_character_id, location, slot, minted_from \
         FROM items WHERE owner_character_id = $1 ORDER BY id",
    )
    .bind(character)
    .fetch_all(pool)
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
                template: row.template_key,
                location,
                slot: u16::try_from(row.slot)?,
            })
        })
        .collect()
}

impl Audit {
    pub fn print(&self) {
        println!(
            "database: {} characters, {} items, {} audit entries",
            self.characters, self.items, self.audit_entries
        );
        for problem in self.problems.iter().take(20) {
            println!("  PROBLEM: {problem}");
        }
        if self.problems.is_empty() {
            println!("audit clean: every item has one owner, one place and an unbroken history");
        }
    }

    pub fn ensure_clean(&self) -> Result<()> {
        let count = self.problems.len();
        ensure!(
            count == 0,
            "the item audit found {count} problems, first: {}",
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
            template_key: template.into(),
            owner_character_id: owner,
            location: location.into(),
            slot,
            minted_from: Uuid::new_v4(),
        };
        let good = vec![
            row("wolf_pelt", "bag", 0),
            row("rusty_sword", "equipped", 0),
            row("wolf_pelt", "bag", 29),
        ];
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
            (vec![row("unknown", "bag", 0)], "cannot be in"),
        ] {
            let problems = item_problems(&rows, &data);
            assert!(
                problems.len() == 1 && problems[0].contains(expected),
                "{expected}: {problems:?}"
            );
        }
    }
}
