//! `bots check transfer`: a map change is broken off at every stage. After
//! that the character is on exactly one map, can enter it and play, and has
//! everything it had.
//!
//! The stages are told apart by what the database shows: the save, and the
//! change of the owner that world makes, are single statements on the row of
//! the character, which a second connection can hold up (see [`Hold`]). For
//! the time between them, world is frozen.

use std::collections::BTreeMap;
use std::time::Duration;

use anyhow::{bail, ensure, Context, Result};
use collision::distance;
use sqlx::PgPool;
use tokio::time::Instant;
use uuid::Uuid;

use crate::audit::{self, Holdings};
use crate::backend::Backend;
use crate::bot::{ground, is_temporary, Bot, Interruption};
use crate::crew::HUNTING_MAP;
use crate::docker::{CORES, CORE_MEADOW, CORE_TOWN, GATEWAY, WORLD};
use crate::hold::{self, Hold, Point, Waiting};
use crate::playthrough::ensure_stored;
use crate::seed::{newcomer_with, Seed};

const ROUNDS: usize = 2;
const TOWN: &str = "town";
const RECOVERY: Duration = Duration::from_secs(60);
const SAVE: &str = "UPDATE characters\n             SET map_key";
const CHANGE_OWNER: &str = "UPDATE characters SET owner_core";

/// What is broken, and when. The way is always from town to the meadow.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Stage {
    /// The source core dies while the frozen character is being saved.
    SourceWhileSaving,
    /// The source core dies when the save is done and world, which is
    /// frozen, has not taken up the request.
    SourceBeforeWorldActs,
    /// The source core dies while world changes the owner.
    SourceWhileWorldActs,
    /// The source core dies when the destination has the character, but the
    /// client is not there yet.
    SourceBeforeAttach,
    /// The same, but the destination dies.
    DestinationAfterAdmit,
    /// World dies while its change of the owner is under way; the change
    /// still takes effect, but nobody hears of it.
    WorldChangeStands,
    /// World dies and its change is undone.
    WorldChangeUndone,
    /// The gateway dies while world changes the owner.
    Gateway,
}

const PLAN: [Stage; 8] = [
    Stage::SourceWhileSaving,
    Stage::SourceBeforeWorldActs,
    Stage::SourceWhileWorldActs,
    Stage::SourceBeforeAttach,
    Stage::DestinationAfterAdmit,
    Stage::WorldChangeStands,
    Stage::WorldChangeUndone,
    Stage::Gateway,
];

pub async fn run(backend: &'static Backend) -> Result<String> {
    backend.docker.ensure_ready_to_break().await?;
    let result = scenario(backend).await;
    backend.docker.restore().await?;
    let summary = result?;
    audit::check(&backend.database()?, &backend.data).await?;
    Ok(summary)
}

async fn scenario(backend: &'static Backend) -> Result<String> {
    let pool = backend.database()?;
    let seed = Seed {
        items: &[
            ("iron_sword", 1),
            ("wolf_pelt", 13),
            ("health_potion", 4),
            ("ruby_ring", 1),
        ],
        gold: 777,
        ..Seed::default()
    };
    let mut bot = newcomer_with(backend, seed).await?;
    let mut hit: BTreeMap<Stage, usize> = BTreeMap::new();
    let mut ended: BTreeMap<String, usize> = BTreeMap::new();
    for round in 1..=ROUNDS {
        for stage in PLAN {
            let what = format!("round {round}: {stage:?}");
            let (evidence, map) = broken(backend, &pool, &mut bot, stage)
                .await
                .with_context(|| what.clone())?;
            println!("{what}: {evidence}; the character is in {map} with everything it had");
            *hit.entry(stage).or_default() += 1;
            *ended.entry(map).or_default() += 1;
        }
    }
    ensure!(
        PLAN.iter().all(|s| hit.get(s) == Some(&ROUNDS)),
        "not every stage was hit {ROUNDS} times: {hit:?}"
    );
    bot.disconnect().await;
    Ok(format!(
        "{} map changes broken off at {} stages, {ROUNDS} times each, every one proven by the database; the character \
         was then on exactly one map ({ended:?}) with the same items and gold",
        ROUNDS * PLAN.len(),
        PLAN.len()
    ))
}

async fn broken(
    backend: &'static Backend,
    pool: &PgPool,
    bot: &mut Bot,
    stage: Stage,
) -> Result<(String, String)> {
    let docker = &backend.docker;
    let character = bot.character_id()?;
    // To the edge of the portal in town.
    bot.travel(TOWN).await?;
    let portal = bot.portal_to(HUNTING_MAP)?;
    let beside = protocol::Vec3 {
        z: portal.z + 5.0,
        ..portal
    };
    bot.go_to(beside, 0.5).await?;
    let [before] = audit::holdings(pool, [character]).await?;
    ensure!(
        before.owner_core.as_deref() == Some(CORE_TOWN) && before.map == TOWN,
        "before the map change the character belongs to {:?} and is in {}",
        before.owner_core,
        before.map
    );

    let evidence = match stage {
        Stage::SourceWhileSaving => {
            let hold = Hold::at(backend, Point::Character(character)).await?;
            step_in(bot).await?;
            let waiting = hold.caught(SAVE).await?;
            ensure!(!is_saved_in_portal(pool, bot).await?, "it is saved already");
            docker.kill(CORE_TOWN).await?;
            hold.ensure_still_waiting(&waiting).await?;
            hold.release().await?;
            "in the portal, its save was still waiting when the source core died".to_owned()
        }
        Stage::SourceBeforeWorldActs => {
            docker.pause(WORLD).await?;
            step_in(bot).await?;
            wait_saved(pool, bot).await?;
            docker.kill(CORE_TOWN).await?;
            let [now] = audit::holdings(pool, [character]).await?;
            ensure!(
                now.owner_core == before.owner_core && now.owner_epoch == before.owner_epoch,
                "inconclusive: the owner has changed already: {now:?}"
            );
            docker.unpause(WORLD).await?;
            "saved in the portal, world had done nothing when the source core died".to_owned()
        }
        Stage::SourceWhileWorldActs => {
            let (hold, waiting) = until_world_acts(backend, pool, bot).await?;
            docker.kill(CORE_TOWN).await?;
            hold.ensure_still_waiting(&waiting).await?;
            hold.release().await?;
            "world was changing the owner when the source core died".to_owned()
        }
        Stage::SourceBeforeAttach | Stage::DestinationAfterAdmit => {
            let (hold, _) = until_world_acts(backend, pool, bot).await?;
            docker.pause(GATEWAY).await?;
            hold.release().await?;
            wait_admitted(backend, pool, &before, character).await?;
            let victim = if stage == Stage::SourceBeforeAttach {
                CORE_TOWN
            } else {
                CORE_MEADOW
            };
            docker.kill(victim).await?;
            docker.unpause(GATEWAY).await?;
            format!("the destination had admitted the character, the gateway did not know, when {victim} died")
        }
        Stage::WorldChangeStands => {
            let (hold, waiting) = until_world_acts(backend, pool, bot).await?;
            docker.kill(WORLD).await?;
            hold.ensure_still_waiting(&waiting).await?;
            hold.release().await?;
            wait_owner(pool, &before, character).await?;
            "world died during the change of the owner, which still took effect".to_owned()
        }
        Stage::WorldChangeUndone => {
            let (hold, waiting) = until_world_acts(backend, pool, bot).await?;
            docker.kill(WORLD).await?;
            hold.ensure_still_waiting(&waiting).await?;
            hold::cut(pool, &waiting).await?;
            hold.release().await?;
            let [now] = audit::holdings(pool, [character]).await?;
            ensure!(
                now.owner_epoch == before.owner_epoch,
                "inconclusive: the owner has changed: {now:?}"
            );
            "world died and its change of the owner was undone".to_owned()
        }
        Stage::Gateway => {
            let (hold, waiting) = until_world_acts(backend, pool, bot).await?;
            docker.kill(GATEWAY).await?;
            hold.ensure_still_waiting(&waiting).await?;
            hold.release().await?;
            wait_owner(pool, &before, character).await?;
            // A dead gateway says nothing; until the bot notices, it only
            // knows the old map.
            let why = bot.wait_thrown_out(Duration::from_secs(20)).await?;
            ensure!(
                matches!(why, Interruption::Closed(_)),
                "the gateway is dead, but the bot was told: {why}"
            );
            "world was changing the owner when the gateway died".to_owned()
        }
    };

    // What the player is told meanwhile varies; it must end well.
    docker.restore().await?;
    let found = first_map(bot).await?;
    step_out(bot).await?;
    ensure_whole(backend, pool, bot, &before).await?;
    let settled = bot.me()?.map.clone();
    // Once world has changed the owner and nothing undid it, the character
    // is on the new map from the start. Otherwise it may be on either; from
    // town it then takes the portal again, in which it still stands.
    let moved = matches!(
        stage,
        Stage::SourceBeforeAttach
            | Stage::DestinationAfterAdmit
            | Stage::WorldChangeStands
            | Stage::Gateway
    );
    ensure!(
        !moved || found == HUNTING_MAP,
        "the change of the map had been stored, but the character was in {found} afterwards"
    );
    let map = if found == settled {
        found
    } else {
        format!("{found}, then {settled}")
    };
    Ok((evidence, map))
}

/// Walks into the portal until the server says it is inside.
async fn step_in(bot: &mut Bot) -> Result<()> {
    let portal = bot.portal_to(HUNTING_MAP)?;
    let deadline = Instant::now() + Duration::from_secs(8);
    while !is_in_portal(bot, bot.me()?.position)? {
        ensure!(
            Instant::now() < deadline,
            "{} did not get into the portal, it is at {:?}",
            bot.name,
            bot.me()?.position
        );
        bot.frame_toward(portal, 0.3).await?;
    }
    Ok(())
}

fn is_in_portal(bot: &Bot, position: protocol::Vec3) -> Result<bool> {
    let mut portals = bot.map()?.portal.iter();
    Ok(portals.any(|p| distance(ground(p.center), position) <= p.radius))
}

async fn is_saved_in_portal(pool: &PgPool, bot: &Bot) -> Result<bool> {
    let (x, z): (f32, f32) = sqlx::query_as("SELECT pos_x, pos_z FROM characters WHERE id = $1")
        .bind(bot.character_id()?)
        .fetch_one(pool)
        .await?;
    is_in_portal(bot, ground([x, z]))
}

/// The core saves a character in a portal only for the map change, after
/// which it asks world.
async fn wait_saved(pool: &PgPool, bot: &Bot) -> Result<()> {
    let deadline = Instant::now() + Duration::from_secs(5);
    while !is_saved_in_portal(pool, bot).await? {
        ensure!(
            Instant::now() < deadline,
            "the character in the portal was not saved in 5 s"
        );
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    Ok(())
}

/// Brings the bot into the portal and world to the point of changing the
/// owner, where it is held up.
async fn until_world_acts(
    backend: &'static Backend,
    pool: &PgPool,
    bot: &mut Bot,
) -> Result<(Hold, Waiting)> {
    let docker = &backend.docker;
    docker.pause(WORLD).await?;
    step_in(bot).await?;
    wait_saved(pool, bot).await?;
    let hold = Hold::at(backend, Point::Character(bot.character_id()?)).await?;
    docker.unpause(WORLD).await?;
    let waiting = hold.caught(CHANGE_OWNER).await?;
    Ok((hold, waiting))
}

async fn wait_owner(pool: &PgPool, before: &Holdings, character: Uuid) -> Result<Holdings> {
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        let [now] = audit::holdings(pool, [character]).await?;
        if now.owner_epoch != before.owner_epoch {
            ensure!(
                now.owner_core.as_deref() == Some(CORE_MEADOW) && now.map == HUNTING_MAP,
                "the owner changed to {:?} on {}",
                now.owner_core,
                now.map
            );
            return Ok(now);
        }
        ensure!(
            Instant::now() < deadline,
            "world did not change the owner in 5 s"
        );
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
}

/// World writes a line when the destination has admitted a character; the
/// epoch in it makes sure that it is about this map change.
async fn wait_admitted(
    backend: &'static Backend,
    pool: &PgPool,
    before: &Holdings,
    character: Uuid,
) -> Result<()> {
    let now = wait_owner(pool, before, character).await?;
    let deadline = Instant::now() + Duration::from_secs(5);
    let (character, epoch) = (character.to_string(), now.owner_epoch.to_string());
    loop {
        let lines = backend
            .docker
            .log_lines(WORLD, "30s", "character transferred")
            .await?;
        if lines
            .iter()
            .any(|l| l.contains(&character) && l.contains(&epoch))
        {
            return Ok(());
        }
        ensure!(
            Instant::now() < deadline,
            "world has not logged that the destination admitted the character"
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

/// The map on which the character is as soon as it is in the world again, or
/// still.
async fn first_map(bot: &mut Bot) -> Result<String> {
    // Whatever happened to the session meanwhile has to be heard first.
    if let Err(error) = bot.idle(Duration::from_millis(300)).await {
        if crate::bot::is_closed(&error) {
            bot.wait_closed(Duration::from_secs(5)).await?;
        } else if error.downcast_ref::<Interruption>().is_none() {
            return Err(error);
        }
    }
    if bot.view.me.is_none() {
        bot.recover(RECOVERY).await?;
    }
    Ok(bot.me()?.map.clone())
}

/// Gets back into the world, and away from the portal the character may
/// stand in, on whichever map it is.
async fn step_out(bot: &mut Bot) -> Result<()> {
    let deadline = Instant::now() + RECOVERY;
    let mut calm_since = None;
    loop {
        if Instant::now() > deadline {
            bail!(
                "{} did not get back into the world and out of the portal in {} s",
                bot.name,
                RECOVERY.as_secs()
            );
        }
        match walk_off(bot).await {
            Ok(true) => {
                // Late news of the map change would come now.
                let since = calm_since.get_or_insert_with(Instant::now);
                if since.elapsed() > Duration::from_secs(1) {
                    return Ok(());
                }
            }
            Ok(false) => calm_since = None,
            Err(error) => {
                calm_since = None;
                if error.downcast_ref::<Interruption>().is_none()
                    && !is_temporary(&error)
                    && !crate::bot::is_closed(&error)
                {
                    return Err(error);
                }
                // The end of a closed connection may still be unread.
                if crate::bot::is_closed(&error) {
                    bot.wait_closed(Duration::from_secs(5)).await?;
                }
                bot.recover(RECOVERY).await?;
            }
        }
    }
}

/// One step away from all portals; whether the bot is well clear of them.
async fn walk_off(bot: &mut Bot) -> Result<bool> {
    if bot.view.me.is_none() {
        bot.recover(RECOVERY).await?;
    }
    let away = bot.map()?.portal.first().map(|p| ground(p.center));
    let away = away.context("a map without a portal")?;
    let goal = protocol::Vec3 {
        z: away.z * 0.5,
        ..away
    };
    bot.frame_toward(goal, 0.5).await?;
    Ok(distance(bot.me()?.position, away) > 4.0)
}

/// Exactly one core has the character, and it is all there.
async fn ensure_whole(
    backend: &'static Backend,
    pool: &PgPool,
    bot: &mut Bot,
    before: &Holdings,
) -> Result<()> {
    let [now] = audit::holdings(pool, [bot.character_id()?]).await?;
    ensure!(
        now.items == before.items && now.gold == before.gold,
        "items or gold changed: {before:?} became {now:?}"
    );
    let map = bot.me()?.map.clone();
    let host = if map == TOWN { CORE_TOWN } else { CORE_MEADOW };
    ensure!(
        now.map == map && now.owner_core.as_deref() == Some(host),
        "the bot is in {map}, but the database says {now:?}"
    );
    ensure_stored(bot).await?;
    // Nobody else plays, so a copy left behind would show here. A core may
    // need a moment to see that it is no longer the owner.
    let deadline = Instant::now() + Duration::from_secs(20);
    loop {
        let mut copies = Vec::new();
        for core in CORES {
            copies.push((core, backend.docker.core_stats(core, false).await?.players));
        }
        if copies
            .iter()
            .all(|(core, count)| *count == u32::from(*core == host))
        {
            break;
        }
        ensure!(
            Instant::now() < deadline,
            "the character is in {map}, but the cores have these numbers of players: {copies:?}"
        );
        bot.idle(Duration::from_millis(500)).await?;
    }
    // It obeys its player.
    let walk = bot.walk([1.0, 0.0], 6).await?;
    ensure!(
        distance(walk.from, walk.to) > 1.0,
        "the character does not walk: {:?} to {:?}",
        walk.from,
        walk.to
    );
    audit::run(pool, &backend.data).await?.ensure_clean()
}
