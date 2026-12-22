//! `bots check core-kill-loot`: the core is killed again and again while a
//! group picks up, equips, moves and destroys items. No item is lost,
//! doubled, or in another place than the players were told.

use std::time::Duration;

use anyhow::{bail, ensure, Context, Result};
use protocol::{ItemView, LeaveReason};
use rand::RngExt;
use sqlx::PgPool;
use tokio::time::Instant;

use crate::audit;
use crate::backend::Backend;
use crate::bot::Interruption;
use crate::crew::Crew;
use crate::docker::{all_but, CORE_MEADOW};
use crate::fighter::Style;

const PLAYERS: usize = 12;
const KILLS: usize = 4;
/// More kills if too little was going on during the first ones.
const MAX_KILLS: usize = 12;
const PICK_UPS_WANTED: usize = 2;
const OPERATIONS_WANTED: usize = 10;
/// Loot to collect on the ground before each harvest.
const LOOT_WANTED: usize = 10;

const FIGHT: Style = Style {
    hoard: true,
    keep_items: false,
    churn: 2,
    peaceful: false,
    roam: false,
    errands: false,
    hurry: false,
    brisk: false,
};

/// What was going on at the kills.
#[derive(Debug, Default)]
struct Tally {
    kills: usize,
    pick_ups: usize,
    pick_ups_committed: usize,
    operations: usize,
    operations_committed: usize,
    items_compared: usize,
}

pub async fn run(backend: &'static Backend) -> Result<String> {
    ensure!(!backend.movement_only, "this check needs fighting and loot");
    backend.docker.ensure_ready_to_break().await?;
    let mut crew = Crew::assemble(backend, PLAYERS, FIGHT).await?;
    let result = scenario(backend, &mut crew).await;
    backend.docker.restore().await?;
    let tally = result?;

    // Let the last requests finish, then compare once more.
    crew.order(|o| {
        o.style = Style {
            keep_items: true,
            ..FIGHT
        }
    });
    tokio::time::sleep(Duration::from_secs(3)).await;
    let pool = backend.database()?;
    let (looted, done) = (
        crew.total(|l| l.counters.items_looted),
        crew.total(|l| l.counters.operations_done),
    );
    for bot in crew.dismiss().await? {
        let stored = audit::items_of(&pool, bot.character_id()?).await?;
        let told: Vec<ItemView> = bot.belongings.items.values().cloned().collect();
        ensure!(
            bot.belongings.pending.is_empty(),
            "{}: never answered: {:?}",
            bot.name,
            bot.belongings.pending
        );
        ensure!(
            stored == told,
            "{}: told {told:?} but the database has {stored:?}",
            bot.name
        );
        bot.disconnect().await;
    }
    audit::check(&pool, &backend.data).await?;
    println!(
        "{} kills of the core; under way at that moment: {} pick-ups ({} of them committed, answer lost) and {} item \
         operations ({} committed); {} stored items compared, none lost, doubled or misplaced",
        tally.kills,
        tally.pick_ups,
        tally.pick_ups_committed,
        tally.operations,
        tally.operations_committed,
        tally.items_compared
    );
    Ok(format!(
        "{} core kills, {} pick-ups and {} item operations in flight, {looted} items looted, {done} operations done",
        tally.kills, tally.pick_ups, tally.operations
    ))
}

async fn scenario(backend: &'static Backend, crew: &mut Crew) -> Result<Tally> {
    let pool = backend.database()?;
    let others = backend.docker.runs(&all_but(&[CORE_MEADOW])).await?;
    let mut tally = Tally::default();
    while tally.kills < KILLS
        || tally.pick_ups < PICK_UPS_WANTED
        || tally.operations < OPERATIONS_WANTED
    {
        ensure!(
            tally.kills < MAX_KILLS,
            "inconclusive: only {} pick-ups and {} item operations were under way at {MAX_KILLS} kills",
            tally.pick_ups,
            tally.operations
        );
        kill_once(backend, crew, &pool, &mut tally)
            .await
            .with_context(|| format!("kill {}", tally.kills + 1))?;
        tally.kills += 1;
    }
    backend.docker.ensure_undisturbed(&others).await?;
    Ok(tally)
}

async fn kill_once(
    backend: &'static Backend,
    crew: &mut Crew,
    pool: &PgPool,
    tally: &mut Tally,
) -> Result<()> {
    // Fight until there is loot on the ground, then everybody takes it.
    let deadline = Instant::now() + Duration::from_secs(120);
    loop {
        crew.ensure_alive().await?;
        let waiting: usize = crew.members.iter().map(|m| m.log().loot_waiting).sum();
        if waiting >= LOOT_WANTED {
            break;
        }
        ensure!(
            Instant::now() < deadline,
            "only {waiting} loot drops after two minutes of fighting"
        );
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    let interrupted = crew
        .members
        .iter()
        .map(|m| m.log().incidents.len())
        .max()
        .unwrap_or(0)
        + 1;
    crew.order(|o| {
        o.style = Style {
            hoard: false,
            ..FIGHT
        };
        o.may_return = false;
    });
    // Most pick-ups happen at once, so every other kill comes early; `docker
    // kill` itself takes a moment too.
    let latest = if tally.kills.is_multiple_of(2) {
        60
    } else {
        600
    };
    let delay = rand::rng().random_range(0..latest);
    tokio::time::sleep(Duration::from_millis(delay)).await;
    backend.docker.kill(CORE_MEADOW).await?;
    crew.wait_all(
        "noticing that the core is gone",
        Duration::from_secs(15),
        |l| l.incidents.len() >= interrupted,
    )
    .await?;
    // The core is dead, but PostgreSQL may still be finishing a commit.
    tokio::time::sleep(Duration::from_millis(500)).await;

    let (mut pick_ups, mut operations, mut committed_pick_ups, mut committed_operations) =
        (0, 0, 0, 0);
    let mut stored_items = Vec::new();
    let mut gold_untold = 0;
    for member in &crew.members {
        let Some(incident) = member.log().incidents.last().cloned() else {
            bail!("nothing recorded")
        };
        ensure!(
            matches!(
                incident.why,
                Interruption::LeftWorld(LeaveReason::CoreUnavailable)
            ) && incident.still_connected,
            "{} should be back at character selection, but: {}",
            member.name,
            incident.why
        );
        let stored = audit::items_of(pool, member.character).await?;
        let explained = incident.belongings.explain(&stored, &backend.data);
        let explained = explained.map_err(|e| anyhow::anyhow!("{}: {e}", member.name))?;
        committed_pick_ups += explained.committed_pick_ups;
        committed_operations += explained.committed_unanswered - explained.committed_pick_ups;
        pick_ups += incident.belongings.pending_pick_ups();
        operations += incident.belongings.pending.len() - incident.belongings.pending_pick_ups();
        tally.items_compared += stored.len();
        let untold = audit::explain_gold(pool, member.character, incident.gold)
            .await
            .with_context(|| member.name.clone())?;
        gold_untold += untold;
        stored_items.push(stored);
    }
    audit::run(pool, &backend.data).await?.ensure_clean()?;

    backend.docker.start(CORE_MEADOW).await?;
    crew.order(|o| {
        o.style = FIGHT;
        o.may_return = true;
    });
    let back = crew
        .wait_all(
            "getting back into the world",
            Duration::from_secs(60),
            |l| l.returns.len() >= interrupted,
        )
        .await?;
    for (member, stored) in crew.members.iter().zip(&stored_items) {
        let Some(mut seen) = member.log().returns.last().map(|r| r.items.clone()) else {
            bail!("nothing recorded")
        };
        seen.sort_by_key(|i| i.id);
        ensure!(
            seen == *stored,
            "{}: sees {seen:?} after the crash, but the database had {stored:?}",
            member.name
        );
    }
    println!(
        "core killed {delay} ms into the harvest: {pick_ups} pick-ups ({committed_pick_ups} committed) and {operations} \
         item operations ({committed_operations} committed) under way, {gold_untold} gold drops stored but not told; \
         all {PLAYERS} bots back after {:.1} s with exactly the stored items",
        back.as_secs_f32()
    );
    tally.pick_ups += pick_ups;
    tally.pick_ups_committed += committed_pick_ups;
    tally.operations += operations;
    tally.operations_committed += committed_operations;
    Ok(())
}
