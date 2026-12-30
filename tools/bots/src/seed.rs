//! Gives new characters of a test backend something to trade or to lose,
//! without hours of play. It is written like the core writes loot, with its
//! audit entries, while no core owns the character. The checks that prove
//! where items and gold come from (`play2`, `loop`) only get gold to begin
//! with.

use anyhow::{ensure, Context, Result};
use protocol::Vec3;
use uuid::Uuid;

use crate::backend::Backend;
use crate::bot::Bot;
use crate::places;

/// Recorded as the core that made the entries.
const AUTHOR: &str = "bots-seed";

#[derive(Debug, Clone, Default)]
pub struct Seed<'a> {
    /// Key of the item and units, one bag slot each.
    pub items: &'a [(&'a str, u16)],
    pub gold: i64,
    pub place: Option<(&'a str, Vec3)>,
}

/// A new player with these possessions, in the world.
pub async fn newcomer_with(backend: &'static Backend, seed: Seed<'_>) -> Result<Bot> {
    let mut bot = Bot::join(backend).await?;
    bot.create_character().await?;
    give(backend, bot.character_id()?, &seed)
        .await
        .with_context(|| format!("prepare {}", bot.name))?;
    bot.enter_world().await?;
    Ok(bot)
}

async fn give(backend: &'static Backend, character: Uuid, seed: &Seed<'_>) -> Result<()> {
    backend.docker.ensure_test()?;
    let mut tx = backend.database()?.begin().await?;
    let owner: Option<String> =
        sqlx::query_scalar("SELECT owner_core FROM characters WHERE id = $1 FOR UPDATE")
            .bind(character)
            .fetch_one(&mut *tx)
            .await?;
    ensure!(owner.is_none(), "the character is in the world already");
    for (slot, (template, units)) in seed.items.iter().enumerate() {
        let template = backend.item_id(template)?;
        let (item, slot) = (Uuid::new_v4(), i16::try_from(slot)?);
        sqlx::query(
            "INSERT INTO items (id, template_id, owner_character_id, location, slot, quantity, minted_from)
             VALUES ($1, $2, $3, 'bag', $4, $5, $1)",
        )
        .bind(item)
        .bind(i32::from(template))
        .bind(character)
        .bind(slot)
        .bind(i32::from(*units))
        .execute(&mut *tx)
        .await?;
        sqlx::query(
            "INSERT INTO item_audit (item_id, template_id, action, reason, character_id,
                 to_location, to_slot, core_id, owner_epoch, quantity, op_id)
             VALUES ($1, $2, 'mint', 'loot', $3, 'bag', $4, $5, 0, $6, $1)",
        )
        .bind(item)
        .bind(i32::from(template))
        .bind(character)
        .bind(slot)
        .bind(AUTHOR)
        .bind(i32::from(*units))
        .execute(&mut *tx)
        .await?;
    }
    if seed.gold > 0 {
        sqlx::query("UPDATE characters SET gold = $2 WHERE id = $1 AND gold = 0")
            .bind(character)
            .bind(seed.gold)
            .execute(&mut *tx)
            .await?;
        sqlx::query(
            "INSERT INTO gold_audit (character_id, delta, balance_after, reason, op_id, core_id, owner_epoch)
             VALUES ($1, $2, $2, 'loot', $3, $4, 0)",
        )
        .bind(character)
        .bind(seed.gold)
        .bind(Uuid::new_v4())
        .bind(AUTHOR)
        .execute(&mut *tx)
        .await?;
    }
    if let Some((map, at)) = seed.place {
        // Places in the town are counted from its middle.
        let (map, at) = match map {
            places::TOWN => {
                let [x, z] = places::in_town([at.x, at.z]);
                (places::WORLD, Vec3 { x, z, ..at })
            }
            places::HUNTING_MAP => (places::WORLD, at),
            map => (map, at),
        };
        sqlx::query("UPDATE characters SET map_id = $2, pos_x = $3, pos_z = $4 WHERE id = $1")
            .bind(character)
            .bind(i32::from(backend.map_id(map)?))
            .bind(at.x)
            .bind(at.z)
            .execute(&mut *tx)
            .await?;
    }
    tx.commit().await?;
    Ok(())
}
