//! All SQL of the world service. It is the only writer of `owner_core` and
//! `owner_epoch`; every statement that changes one changes the other.

use anyhow::Context;
use gamedata::GameData;
use sqlx::PgPool;
use uuid::Uuid;

/// Initial state of every new character.
pub struct NewCharacter {
    map: String,
    x: f32,
    z: f32,
    hp: i32,
}

impl NewCharacter {
    pub fn from_data(data: &GameData) -> anyhow::Result<Self> {
        let map = data
            .maps
            .get(&data.game.world.start_map)
            .context("start_map does not exist")?;
        let [x, z] = map.spawn;
        let hp = i32::try_from(data.game.player.max_hp).context("player.max_hp is too large")?;
        Ok(Self {
            map: map.key.clone(),
            x,
            z,
            hp,
        })
    }
}

#[derive(sqlx::FromRow)]
pub struct CharacterRow {
    pub id: Uuid,
    pub name: String,
    pub map_key: String,
}

#[derive(sqlx::FromRow)]
pub struct Ownership {
    pub id: Uuid,
    pub map_key: String,
    pub owner_core: Option<String>,
    pub owner_epoch: i64,
}

pub async fn list_characters(pool: &PgPool, account: Uuid) -> sqlx::Result<Vec<CharacterRow>> {
    sqlx::query_as(
        "SELECT id, name, map_key FROM characters WHERE account_id = $1 ORDER BY created_at, id",
    )
    .bind(account)
    .fetch_all(pool)
    .await
}

pub async fn count_characters(pool: &PgPool, account: Uuid) -> sqlx::Result<i64> {
    sqlx::query_scalar("SELECT count(*) FROM characters WHERE account_id = $1")
        .bind(account)
        .fetch_one(pool)
        .await
}

/// `None` if the name is taken.
pub async fn insert_character(
    pool: &PgPool,
    account: Uuid,
    name: &str,
    new: &NewCharacter,
) -> sqlx::Result<Option<CharacterRow>> {
    sqlx::query_as(
        "INSERT INTO characters (account_id, name, map_key, pos_x, pos_y, pos_z, hp) \
         VALUES ($1, $2, $3, $4, 0, $5, $6) \
         ON CONFLICT ON CONSTRAINT characters_name_unique DO NOTHING \
         RETURNING id, name, map_key",
    )
    .bind(account)
    .bind(name)
    .bind(&new.map)
    .bind(new.x)
    .bind(new.z)
    .bind(new.hp)
    .fetch_optional(pool)
    .await
}

/// `None` if the character does not exist or belongs to another account.
pub async fn ownership(
    pool: &PgPool,
    account: Uuid,
    character: Uuid,
) -> sqlx::Result<Option<Ownership>> {
    sqlx::query_as("SELECT id, map_key, owner_core, owner_epoch FROM characters WHERE id = $1 AND account_id = $2")
        .bind(character)
        .bind(account)
        .fetch_optional(pool)
        .await
}

/// The characters of an account that some core owns.
pub async fn owned_characters(pool: &PgPool, account: Uuid) -> sqlx::Result<Vec<Ownership>> {
    sqlx::query_as(
        "SELECT id, map_key, owner_core, owner_epoch FROM characters \
         WHERE account_id = $1 AND owner_core IS NOT NULL",
    )
    .bind(account)
    .fetch_all(pool)
    .await
}

/// Makes a core the owner and returns the new epoch, or `None` if the epoch
/// is no longer `seen_epoch`.
pub async fn assign(
    pool: &PgPool,
    character: Uuid,
    core: &str,
    seen_epoch: i64,
) -> sqlx::Result<Option<i64>> {
    sqlx::query_scalar(
        "UPDATE characters SET owner_core = $2, owner_epoch = owner_epoch + 1 \
         WHERE id = $1 AND owner_epoch = $3 RETURNING owner_epoch",
    )
    .bind(character)
    .bind(core)
    .bind(seen_epoch)
    .fetch_optional(pool)
    .await
}

/// Clears the owner if it is still exactly (core, epoch). Returns whether it
/// was.
pub async fn release(pool: &PgPool, character: Uuid, core: &str, epoch: i64) -> sqlx::Result<bool> {
    let done = sqlx::query(
        "UPDATE characters SET owner_core = NULL, owner_epoch = owner_epoch + 1 \
         WHERE id = $1 AND owner_core = $2 AND owner_epoch = $3",
    )
    .bind(character)
    .bind(core)
    .bind(epoch)
    .execute(pool)
    .await?;
    Ok(done.rows_affected() > 0)
}

pub async fn release_all_of_core(pool: &PgPool, core: &str) -> sqlx::Result<u64> {
    let done = sqlx::query(
        "UPDATE characters SET owner_core = NULL, owner_epoch = owner_epoch + 1 WHERE owner_core = $1",
    )
    .bind(core)
    .execute(pool)
    .await?;
    Ok(done.rows_affected())
}
