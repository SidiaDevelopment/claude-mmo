//! All SQL of the world service. It is the only writer of `owner_core` and
//! `owner_epoch`; every statement that changes one changes the other. The
//! map and position of a character belong to its core, except in the statements
//! of a transfer, a hand-over and a move to another map at entering, which
//! change them together with the owner.

use anyhow::Context;
use gamedata::GameData;
use protocol::MapId;
use sqlx::PgPool;
use uuid::Uuid;

use crate::transfer::Spot;

/// Initial state of every new character.
pub struct NewCharacter {
    map: MapId,
    x: f32,
    z: f32,
    hp: i32,
}

impl NewCharacter {
    pub fn from_data(data: &GameData) -> anyhow::Result<Self> {
        let map = data
            .maps
            .get(data.game.world.start_map)
            .context("start_map does not exist")?;
        let [x, z] = map.spawn;
        let hp = i32::try_from(data.game.player.max_hp).context("player.max_hp is too large")?;
        Ok(Self {
            map: map.id,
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
    #[sqlx(try_from = "i32")]
    pub map_id: MapId,
}

#[derive(sqlx::FromRow)]
pub struct Ownership {
    pub id: Uuid,
    pub name: String,
    #[sqlx(try_from = "i32")]
    pub map_id: MapId,
    pub pos_x: f32,
    pub pos_z: f32,
    pub owner_core: Option<String>,
    pub owner_epoch: i64,
}

pub async fn list_characters(pool: &PgPool, account: Uuid) -> sqlx::Result<Vec<CharacterRow>> {
    sqlx::query_as(
        "SELECT id, name, map_id FROM characters WHERE account_id = $1 ORDER BY created_at, id",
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
        "INSERT INTO characters (account_id, name, map_id, pos_x, pos_y, pos_z, hp) \
         VALUES ($1, $2, $3, $4, 0, $5, $6) \
         ON CONFLICT ON CONSTRAINT characters_name_unique DO NOTHING \
         RETURNING id, name, map_id",
    )
    .bind(account)
    .bind(name)
    .bind(i32::from(new.map))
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
    sqlx::query_as("SELECT id, name, map_id, pos_x, pos_z, owner_core, owner_epoch FROM characters WHERE id = $1 AND account_id = $2")
        .bind(character)
        .bind(account)
        .fetch_optional(pool)
        .await
}

/// The characters of an account that some core owns.
pub async fn owned_characters(pool: &PgPool, account: Uuid) -> sqlx::Result<Vec<Ownership>> {
    sqlx::query_as(
        "SELECT id, name, map_id, pos_x, pos_z, owner_core, owner_epoch FROM characters \
         WHERE account_id = $1 AND owner_core IS NOT NULL",
    )
    .bind(account)
    .fetch_all(pool)
    .await
}

/// Makes a core the owner, puts the character on `to` if that is given, and
/// returns the new epoch, or `None` if the epoch is no longer `seen_epoch`.
pub async fn assign(
    pool: &PgPool,
    character: Uuid,
    core: &str,
    seen_epoch: i64,
    to: Option<&Spot>,
) -> sqlx::Result<Option<i64>> {
    sqlx::query_scalar(
        "UPDATE characters SET owner_core = $2, owner_epoch = owner_epoch + 1, \
         map_id = COALESCE($4, map_id), pos_x = COALESCE($5, pos_x), pos_z = COALESCE($6, pos_z) \
         WHERE id = $1 AND owner_epoch = $3 RETURNING owner_epoch",
    )
    .bind(character)
    .bind(core)
    .bind(seen_epoch)
    .bind(to.map(|spot| i32::from(spot.map)))
    .bind(to.map(|spot| spot.x))
    .bind(to.map(|spot| spot.z))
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

pub async fn account_of(pool: &PgPool, character: Uuid) -> sqlx::Result<Option<Uuid>> {
    sqlx::query_scalar("SELECT account_id FROM characters WHERE id = $1")
        .bind(character)
        .fetch_optional(pool)
        .await
}

/// Hands a character from one core to another and puts it on another map, all
/// in one statement (and so in one transaction). Returns the new epoch, or
/// `None` if the owner is not exactly (`from_core`, `epoch`).
pub async fn transfer(
    pool: &PgPool,
    character: Uuid,
    from_core: &str,
    epoch: i64,
    to_core: &str,
    to: &Spot,
) -> sqlx::Result<Option<i64>> {
    sqlx::query_scalar(
        "UPDATE characters SET owner_core = $4, owner_epoch = owner_epoch + 1, \
         map_id = $5, pos_x = $6, pos_z = $7 \
         WHERE id = $1 AND owner_core = $2 AND owner_epoch = $3 RETURNING owner_epoch",
    )
    .bind(character)
    .bind(from_core)
    .bind(epoch)
    .bind(to_core)
    .bind(i32::from(to.map))
    .bind(to.x)
    .bind(to.z)
    .fetch_optional(pool)
    .await
}

/// Hands a character from the core of one area to that of another on the same
/// map. Returns the new epoch, or `None` if the owner is not exactly
/// (`from_core`, `epoch`).
pub async fn hand_over(
    pool: &PgPool,
    character: Uuid,
    from_core: &str,
    epoch: i64,
    to_core: &str,
    [x, z]: [f32; 2],
) -> sqlx::Result<Option<i64>> {
    sqlx::query_scalar(
        "UPDATE characters SET owner_core = $4, owner_epoch = owner_epoch + 1, \
         pos_x = $5, pos_z = $6 \
         WHERE id = $1 AND owner_core = $2 AND owner_epoch = $3 RETURNING owner_epoch",
    )
    .bind(character)
    .bind(from_core)
    .bind(epoch)
    .bind(to_core)
    .bind(x)
    .bind(z)
    .fetch_optional(pool)
    .await
}

/// The wall-clock time of tick 0: `now`, unless it has been chosen before.
pub async fn tick_zero(pool: &PgPool, now: i64) -> sqlx::Result<i64> {
    sqlx::query("INSERT INTO world_clock (tick_zero_unix_ms) VALUES ($1) ON CONFLICT DO NOTHING")
        .bind(now)
        .execute(pool)
        .await?;
    sqlx::query_scalar("SELECT tick_zero_unix_ms FROM world_clock")
        .fetch_one(pool)
        .await
}

/// Undoes a [`transfer`] whose destination `core` did not take the character:
/// back where it was, without an owner. If the destination restarted in the
/// meantime its registration has already cleared the owner, which is one
/// epoch further. Returns false if anything else has happened.
pub async fn put_back(
    pool: &PgPool,
    character: Uuid,
    core: &str,
    epoch: i64,
    to: &Spot,
) -> sqlx::Result<bool> {
    let done = sqlx::query(
        "UPDATE characters SET owner_core = NULL, owner_epoch = owner_epoch + 1, \
         map_id = $4, pos_x = $5, pos_z = $6 \
         WHERE id = $1 AND ((owner_core = $2 AND owner_epoch = $3) \
         OR (owner_core IS NULL AND owner_epoch = $3 + 1))",
    )
    .bind(character)
    .bind(core)
    .bind(epoch)
    .bind(i32::from(to.map))
    .bind(to.x)
    .bind(to.z)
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
