//! Cores played by the test, and characters in the real database.
#![allow(dead_code)]

use std::path::PathBuf;
use std::sync::OnceLock;

use gamedata::GameData;
use keeping::{Act, Ask, ToKeeper};
use protocol::ItemId;
use sqlx::PgPool;
use uuid::Uuid;

/// Data made for the tests of the core.
pub fn data_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../core/tests/data")
}

pub fn data() -> &'static GameData {
    static DATA: OnceLock<GameData> = OnceLock::new();
    DATA.get_or_init(|| GameData::load(data_dir()).unwrap())
}

pub fn item(key: &str) -> ItemId {
    data().items[key].id
}

pub fn ask(character: Uuid, epoch: i64, act: Act) -> Ask {
    Ask {
        id: Uuid::new_v4(),
        character,
        epoch,
        act,
        withdrawn: false,
    }
}

pub fn enter(character: Uuid, epoch: i64) -> ToKeeper {
    ToKeeper::Enter {
        character,
        epoch,
        fresh: true,
    }
}

// ------------------------------------------------------------- database ---

/// A character of a core, at epoch 1, with gold that is accounted for.
pub async fn create_character(pool: &PgPool, name: &str, core: &str, gold: i64) -> Uuid {
    let account: Uuid = sqlx::query_scalar(
        "INSERT INTO accounts (username, password_hash) VALUES ($1, 'x') RETURNING id",
    )
    .bind(name)
    .fetch_one(pool)
    .await
    .unwrap();
    let character: Uuid = sqlx::query_scalar(
        "INSERT INTO characters (account_id, name, owner_core, owner_epoch, map_id, pos_x, pos_y, pos_z, yaw, hp)
         VALUES ($1, $2, $3, 1, 2, 0, 0, 0, 0, 80) RETURNING id",
    )
    .bind(account)
    .bind(name)
    .bind(core)
    .fetch_one(pool)
    .await
    .unwrap();
    if gold > 0 {
        sqlx::query(
            "WITH paid AS (UPDATE characters SET gold = $2 WHERE id = $1)
             INSERT INTO gold_audit (character_id, delta, balance_after, reason, op_id, core_id, owner_epoch)
             VALUES ($1, $2, $2, 'loot', $3, 'test', 0)",
        )
        .bind(character)
        .bind(gold)
        .bind(Uuid::new_v4())
        .execute(pool)
        .await
        .unwrap();
    }
    character
}

pub async fn give(pool: &PgPool, character: Uuid, key: &str, slot: i16, quantity: i32) -> Uuid {
    let id = Uuid::new_v4();
    sqlx::query(
        "WITH item AS (
             INSERT INTO items (id, template_id, owner_character_id, location, slot, minted_from, quantity)
             VALUES ($1, $2, $3, 'bag', $4, $1, $5))
         INSERT INTO item_audit (item_id, template_id, action, reason, character_id, to_location, to_slot, core_id,
             owner_epoch, quantity, op_id)
         VALUES ($1, $2, 'mint', 'loot', $3, 'bag', $4, 'test', 0, $5, $1)",
    )
    .bind(id)
    .bind(i32::from(item(key)))
    .bind(character)
    .bind(slot)
    .bind(quantity)
    .execute(pool)
    .await
    .unwrap();
    id
}

pub async fn gold_of(pool: &PgPool, character: Uuid) -> i64 {
    sqlx::query_scalar("SELECT gold FROM characters WHERE id = $1")
        .bind(character)
        .fetch_one(pool)
        .await
        .unwrap()
}

pub async fn owner_of(pool: &PgPool, item: Uuid) -> Option<Uuid> {
    sqlx::query_scalar("SELECT owner_character_id FROM items WHERE id = $1")
        .bind(item)
        .fetch_optional(pool)
        .await
        .unwrap()
}

/// The four consistency views must always be empty.
pub async fn assert_audit_clean(pool: &PgPool) {
    let counts: (i64, i64, i64, i64) = sqlx::query_as(
        "SELECT (SELECT count(*) FROM item_audit_mismatches), (SELECT count(*) FROM item_audit_chain_breaks),
                (SELECT count(*) FROM gold_audit_mismatches), (SELECT count(*) FROM gold_audit_unbalanced_trades)",
    )
    .fetch_one(pool)
    .await
    .unwrap();
    assert_eq!(counts, (0, 0, 0, 0));
}
