//! 0003_numeric_ids.sql on databases with characters, items and audit rows
//! from before it. Each test has a database of its own.

use std::path::Path;

use gamedata::{GameData, Registry, Thing};
use sqlx::migrate::Migrator;
use sqlx::PgPool;
use uuid::Uuid;

static MIGRATOR: Migrator = sqlx::migrate!("../../migrations");

/// The last migration before the one tested here.
const BEFORE: i64 = 2;
const TESTED: i64 = 3;
/// The highest id of an item that had a key in the database before.
const LAST_ITEM: u16 = 15;

fn data() -> GameData {
    GameData::load(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../data")).unwrap()
}

/// Every row of a table as text.
async fn rows(db: &PgPool, table: &'static str) -> Vec<String> {
    let query = match table {
        "characters" => "SELECT to_jsonb(t)::text FROM characters t ORDER BY id",
        "items" => "SELECT to_jsonb(t)::text FROM items t ORDER BY id",
        "item_audit" => "SELECT to_jsonb(t)::text FROM item_audit t ORDER BY seq",
        "gold_audit" => "SELECT to_jsonb(t)::text FROM gold_audit t ORDER BY seq",
        other => panic!("{other}"),
    };
    sqlx::query_scalar(query).fetch_all(db).await.unwrap()
}

async fn count(db: &PgPool, view: &'static str) -> i64 {
    let query = match view {
        "mismatches" => "SELECT COUNT(*) FROM item_audit_mismatches",
        "chain breaks" => "SELECT COUNT(*) FROM item_audit_chain_breaks",
        "gold" => "SELECT COUNT(*) FROM gold_audit_mismatches",
        other => panic!("{other}"),
    };
    sqlx::query_scalar(query).fetch_one(db).await.unwrap()
}

/// Two characters, one on each map. Each has one item of every kind there was;
/// some of them have been moved, traded, used up or destroyed.
async fn fill(db: &PgPool, data: &GameData) {
    let account: Uuid = sqlx::query_scalar(
        "INSERT INTO accounts (username, password_hash) VALUES ('old', 'x') RETURNING id",
    )
    .fetch_one(db)
    .await
    .unwrap();
    let mut owners = Vec::new();
    for map in &data.maps {
        let owner: Uuid = sqlx::query_scalar(
            "INSERT INTO characters (account_id, name, map_key, pos_x, pos_y, pos_z, hp, gold) \
             VALUES ($1, $2, $3, 1.5, 0, -2.5, 77, 40) RETURNING id",
        )
        .bind(account)
        .bind(format!("Hero{}", map.id))
        .bind(&map.key)
        .fetch_one(db)
        .await
        .unwrap();
        sqlx::query(
            "INSERT INTO gold_audit (character_id, delta, balance_after, reason, core_id, owner_epoch) \
             VALUES ($1, 40, 40, 'loot', 'core-1', 1)",
        )
        .bind(owner)
        .execute(db)
        .await
        .unwrap();
        owners.push(owner);
    }
    for (n, owner) in owners.iter().enumerate() {
        let other = owners[(n + 1) % owners.len()];
        let known = data.items.iter().filter(|i| i.id.0 <= LAST_ITEM);
        for (slot, item) in known.enumerate() {
            let slot = i16::try_from(slot).unwrap();
            let id = Uuid::from_u128((n as u128) << 64 | u128::from(item.id.0));
            audit(
                db,
                id,
                &item.key,
                "mint",
                "loot",
                *owner,
                None,
                None,
                Some(slot),
            )
            .await;
            // What is left of it: with whom, and where.
            let kept = match slot % 4 {
                0 => {
                    audit(
                        db,
                        id,
                        &item.key,
                        "destroy",
                        "destroy",
                        *owner,
                        None,
                        Some(slot),
                        None,
                    )
                    .await;
                    None
                }
                1 => {
                    let to = slot + 14;
                    audit(
                        db,
                        id,
                        &item.key,
                        "move",
                        "trade",
                        other,
                        Some(*owner),
                        Some(slot),
                        Some(to),
                    )
                    .await;
                    Some((other, to))
                }
                _ => Some((*owner, slot)),
            };
            if let Some((owner, slot)) = kept {
                sqlx::query(
                    "INSERT INTO items (id, template_key, owner_character_id, location, slot, quantity) \
                     VALUES ($1, $2, $3, 'bag', $4, 3)",
                )
                .bind(id)
                .bind(&item.key)
                .bind(owner)
                .bind(slot)
                .execute(db)
                .await
                .unwrap();
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
async fn audit(
    db: &PgPool,
    item: Uuid,
    key: &str,
    action: &str,
    reason: &str,
    owner: Uuid,
    previous: Option<Uuid>,
    from: Option<i16>,
    to: Option<i16>,
) {
    sqlx::query(
        "INSERT INTO item_audit (item_id, template_key, action, reason, character_id, \
         from_character_id, from_location, from_slot, to_location, to_slot, quantity, core_id, owner_epoch) \
         VALUES ($1, $2, $3, $4, $5, $6, CASE WHEN $7::int2 IS NULL THEN NULL ELSE 'bag' END, $7, \
         CASE WHEN $8::int2 IS NULL THEN NULL ELSE 'bag' END, $8, 3, 'core-1', 1)",
    )
    .bind(item)
    .bind(key)
    .bind(action)
    .bind(reason)
    .bind(owner)
    .bind(previous)
    .bind(from)
    .bind(to)
    .execute(db)
    .await
    .unwrap();
}

/// A row as it must be afterwards: `"template_key": "wolf_pelt"` has become
/// `"template_id": 13`, and nothing else is different.
fn converted<T: Thing>(row: &str, old: &str, new: &str, things: &Registry<T>) -> String {
    let start = format!("\"{old}\": \"");
    let (before, rest) = row.split_once(&start).unwrap();
    let (key, after) = rest.split_once('"').unwrap();
    let id = ids_number(things, key);
    format!("{before}\"{new}\": {id}{after}")
}

fn ids_number<T: Thing>(things: &Registry<T>, key: &str) -> u16 {
    gamedata::ids::Id::number(things.id_of(key).unwrap())
}

/// The fields of a row, sorted: `jsonb` orders them by the length of their
/// names, which are other ones afterwards.
fn fields(row: &str) -> Vec<String> {
    let row = row.trim_start_matches('{').trim_end_matches('}');
    let mut fields: Vec<String> = row.split(", ").map(str::to_owned).collect();
    fields.sort();
    fields
}

#[sqlx::test(migrations = false)]
async fn every_row_keeps_what_it_is(db: PgPool) {
    let data = data();
    MIGRATOR.run_to(BEFORE, &db).await.unwrap();
    fill(&db, &data).await;
    let mut before = Vec::new();
    for table in ["characters", "items", "item_audit", "gold_audit"] {
        before.push(rows(&db, table).await);
    }
    let amounts: Vec<usize> = before.iter().map(Vec::len).collect();
    println!("characters, items, item_audit, gold_audit: {amounts:?}");
    assert_eq!(amounts, [2, 22, 46, 2]);
    assert_eq!(count(&db, "mismatches").await, 0);
    assert_eq!(count(&db, "chain breaks").await, 0);

    MIGRATOR.run_to(TESTED, &db).await.unwrap();

    let template = |row: &String| converted(row, "template_key", "template_id", &data.items);
    let map = |row: &String| converted(row, "map_key", "map_id", &data.maps);
    let expected: [Vec<String>; 4] = [
        before[0].iter().map(map).collect(),
        before[1].iter().map(template).collect(),
        before[2].iter().map(template).collect(),
        before[3].clone(),
    ];
    for (table, expected) in ["characters", "items", "item_audit", "gold_audit"]
        .into_iter()
        .zip(expected)
    {
        let after = rows(&db, table).await;
        let sorted = |rows: &[String]| rows.iter().map(|r| fields(r)).collect::<Vec<_>>();
        assert_eq!(sorted(&after), sorted(&expected), "{table}");
    }
    for view in ["mismatches", "chain breaks", "gold"] {
        assert_eq!(count(&db, view).await, 0, "{view}");
    }

    // The audit is as closed as before, and the view still compares.
    let change = sqlx::query("UPDATE item_audit SET template_id = 1");
    let error = change.execute(&db).await.unwrap_err().to_string();
    assert!(error.contains("append-only"), "{error}");
    let truncate = sqlx::query("TRUNCATE item_audit").execute(&db).await;
    assert!(truncate.is_err());
    for wrong in ["0", "-1", "65536", "NULL"] {
        let change = "UPDATE items SET template_id = $1::int4";
        let number = wrong.parse::<i32>().ok();
        let changed = sqlx::query(change).bind(number).execute(&db).await;
        assert!(changed.is_err(), "{wrong}");
    }
    let other = "UPDATE items SET template_id = 65535 WHERE id = (SELECT id FROM items LIMIT 1)";
    sqlx::query(other).execute(&db).await.unwrap();
    assert_eq!(count(&db, "mismatches").await, 1);
}

/// One row with a key that has no id is enough to stop everything.
#[sqlx::test(migrations = false)]
async fn an_unknown_key_stops_it_and_changes_nothing(db: PgPool) {
    let data = data();
    MIGRATOR.run_to(BEFORE, &db).await.unwrap();
    fill(&db, &data).await;
    let item =
        "UPDATE items SET template_key = $1 WHERE id = (SELECT MIN(id::text)::uuid FROM items)";
    let map = "UPDATE characters SET map_key = $1 WHERE name = 'Hero1'";
    for (change, wrong, good, place) in [
        (item, "lost_relic", "iron_sword", "items.template_key"),
        (item, "", "iron_sword", "items.template_key"),
        (item, "Iron_Sword", "iron_sword", "items.template_key"),
        (map, "atlantis", "town", "characters.map_key"),
    ] {
        sqlx::query(change).bind(wrong).execute(&db).await.unwrap();
        let mut before = Vec::new();
        for table in ["characters", "items", "item_audit"] {
            before.push(rows(&db, table).await);
        }
        let error = MIGRATOR.run_to(TESTED, &db).await.unwrap_err();
        let error = format!("{error:?}");
        assert!(error.contains(place) && error.contains(wrong), "{error}");
        for (table, before) in ["characters", "items", "item_audit"]
            .into_iter()
            .zip(before)
        {
            assert_eq!(rows(&db, table).await, before, "{table}");
        }
        assert_eq!(count(&db, "chain breaks").await, 0);
        sqlx::query(change).bind(good).execute(&db).await.unwrap();
    }
    // Also one that is only in the history of an item that is long gone.
    let gone = Uuid::from_u128(u128::MAX);
    let owner: Uuid = sqlx::query_scalar("SELECT id FROM characters LIMIT 1")
        .fetch_one(&db)
        .await
        .unwrap();
    audit(
        &db,
        gone,
        "lost_relic",
        "mint",
        "loot",
        owner,
        None,
        None,
        Some(0),
    )
    .await;
    audit(
        &db,
        gone,
        "lost_relic",
        "destroy",
        "destroy",
        owner,
        None,
        Some(0),
        None,
    )
    .await;
    let error = format!("{:?}", MIGRATOR.run_to(TESTED, &db).await.unwrap_err());
    assert!(
        error.contains("item_audit.template_key 'lost_relic' (2 rows)"),
        "{error}"
    );
}
