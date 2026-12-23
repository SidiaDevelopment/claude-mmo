//! `bots check double-login`: an account that logs in again takes over from
//! its older session. One session survives, one character exists. Also: how
//! characters leave the world.

use std::sync::Arc;
use std::time::Duration;

use anyhow::{bail, ensure, Context, Result};
use collision::distance;
use netclient::{CloseReason, ConnectError, Ticket};
use protocol::{CharacterSummary, KickReason, Vec3};
use sqlx::PgPool;
use tokio::sync::Barrier;
use tokio::task::JoinSet;
use tokio::time::{sleep_until, Instant};
use uuid::Uuid;

use crate::audit;
use crate::backend::Backend;
use crate::bot::{Account, Bot, Interruption};
use crate::crew::Crew;
use crate::fighter::Style;

const SEQUENTIAL: usize = 5;
const SIMULTANEOUS: usize = 10;
const AT_ONCE: usize = 4;
const RACE: Duration = Duration::from_secs(4);
/// Movement still on its way when the new session takes over.
const TOLERANCE_METRES: f32 = 1.0;

pub async fn run(backend: &'static Backend) -> Result<String> {
    let pool = backend.database()?;
    // Stays around the spawn point of the town, sees everybody, and notices a
    // character that exists twice.
    let mut witness = Crew::new(Style {
        peaceful: true,
        ..Style::default()
    });
    let bot = Bot::newcomer(backend).await?;
    // New characters start at the spawn point.
    let spawn = bot.me()?.position;
    witness.add_at(bot, spawn)?;

    sequential(backend, &pool).await?;
    let mut overlapped = 0;
    for round in 1..=SIMULTANEOUS {
        overlapped += usize::from(
            simultaneous(backend, &pool)
                .await
                .with_context(|| format!("round {round}"))?,
        );
    }
    println!(
        "{SIMULTANEOUS} rounds of {AT_ONCE} simultaneous logins: one survivor each, all others told; \
         truly overlapping in {overlapped} rounds"
    );
    ensure!(
        overlapped >= SIMULTANEOUS / 2,
        "inconclusive: only {overlapped} of {SIMULTANEOUS} rounds had logins that really overlapped"
    );

    witness.ensure_alive().await?;
    witness.ensure_undisturbed(0, Duration::from_secs(1))?;
    let seen = witness.logs()[0].counters.clone();
    println!(
        "a witness saw characters appear {} times, never one twice at once",
        seen.players_appeared
    );
    ensure!(
        seen.duplicate_players == 0,
        "a witness saw the same character twice {} times",
        seen.duplicate_players
    );
    ensure!(
        seen.players_appeared as usize >= SEQUENTIAL + SIMULTANEOUS,
        "inconclusive: the witness saw characters appear only {} times",
        seen.players_appeared
    );
    println!(
        "it also saw townspeople appear {} times and begin something else {} times",
        seen.townsfolk_appeared, seen.townsfolk_changes
    );
    // At night most are at home, but the cat is always about.
    ensure!(
        seen.townsfolk_appeared > 0,
        "a witness in the town saw nobody who lives there"
    );
    for bot in witness.dismiss().await? {
        bot.disconnect().await;
    }
    let leaving = if backend.movement_only {
        "leaving in combat NOT checked".to_owned()
    } else {
        super::leaving::run(backend)
            .await
            .context("leaving the world")?
    };
    Ok(format!(
        "{SEQUENTIAL} takeovers, {SIMULTANEOUS} rounds of {AT_ONCE} at once ({overlapped} overlapping), {} appearances witnessed; {leaving}",
        seen.players_appeared
    ))
}

async fn epoch(pool: &PgPool, character: Uuid) -> Result<i64> {
    let epoch =
        sqlx::query_scalar("SELECT owner_epoch FROM characters WHERE id = $1").bind(character);
    Ok(epoch.fetch_one(pool).await?)
}

fn ensure_told(reason: &CloseReason) -> Result<()> {
    match reason {
        CloseReason::Kicked {
            reason: KickReason::LoggedInElsewhere,
            server_closed: true,
        } => Ok(()),
        other => bail!("the older session was not told LoggedInElsewhere but: {other}"),
    }
}

/// Walks somewhere, so that there is a state to lose. Returns the position.
async fn walk_away(bot: &mut Bot) -> Result<Vec3> {
    let angle: f32 = rand::random::<f32>() * std::f32::consts::TAU;
    let from = bot.position()?;
    bot.walk([angle.sin(), angle.cos()], 30).await?;
    let to = bot.me()?.position;
    ensure!(distance(from, to) > 0.0, "{} could not move", bot.name);
    Ok(to)
}

async fn ensure_same_state(bot: &Bot, position: Vec3, pool: &PgPool) -> Result<()> {
    let moved = distance(bot.me()?.position, position);
    ensure!(
        moved <= TOLERANCE_METRES,
        "{}: the character is {moved:.2} m from where it was",
        bot.name
    );
    let stored = audit::items_of(pool, bot.character_id()?).await?;
    let told: Vec<_> = bot.belongings.items.values().cloned().collect();
    ensure!(
        stored == told,
        "{}: told items {told:?} but the database has {stored:?}",
        bot.name
    );
    Ok(())
}

async fn sequential(backend: &'static Backend, pool: &PgPool) -> Result<()> {
    let mut bot = Bot::newcomer(backend).await?;
    let mut slowest = Duration::ZERO;
    for _ in 0..SEQUENTIAL {
        let position = walk_away(&mut bot).await?;
        let before = epoch(pool, bot.character_id()?).await?;
        let start = Instant::now();
        let mut next = Bot::login(backend, bot.account.clone()).await?;
        next.character.clone_from(&bot.character);
        next.enter_world().await?;
        ensure_told(&bot.wait_closed(Duration::from_secs(5)).await?)?;
        slowest = slowest.max(start.elapsed());
        ensure_same_state(&next, position, pool).await?;
        let after = epoch(pool, bot.character_id()?).await?;
        ensure!(
            after > before,
            "the ownership epoch did not rise ({before} to {after})"
        );
        bot = next;
    }
    bot.walk([0.0, 1.0], 5).await?;
    bot.disconnect().await;
    println!(
        "{SEQUENTIAL} logins, each while the character was in the world: older session told, position kept, \
         takeover within {} ms",
        slowest.as_millis()
    );
    Ok(())
}

/// What became of one of several simultaneous logins.
struct Contestant {
    connecting: Instant,
    /// When it was accepted, refused or thrown out.
    settled: Instant,
    /// `None` if it lost.
    bot: Option<Bot>,
}

/// Logs in at the same moment as the others and stays for `RACE`.
async fn compete(
    backend: &'static Backend,
    account: Account,
    character: CharacterSummary,
    ticket: Ticket,
    barrier: Arc<Barrier>,
) -> Result<Contestant> {
    barrier.wait().await;
    let connecting = Instant::now();
    let until = connecting + RACE;
    let lost = |why: &CloseReason| {
        ensure_told(why)?;
        Ok(Contestant {
            connecting,
            settled: Instant::now(),
            bot: None,
        })
    };
    let session = match account.connect_with(backend, &ticket).await {
        Ok(session) => session,
        Err(error) => match error.downcast_ref() {
            Some(ConnectError::Closed(why)) => return lost(why),
            _ => return Err(error),
        },
    };
    let mut bot = Bot::with_session(backend, account, session);
    bot.character = Some(character);
    let mut settled = None;
    // Taken over while entering or later: told so, and nothing else.
    while Instant::now() < until {
        let step = if bot.view.me.is_some() {
            bot.idle(until.saturating_duration_since(Instant::now()))
                .await
        } else {
            let entered = bot.enter_world().await;
            settled.get_or_insert_with(Instant::now);
            entered
        };
        if let Err(error) = step {
            match error.downcast_ref::<Interruption>() {
                Some(Interruption::Closed(why)) => return lost(why),
                // An older session of the same account may still be on its
                // way out; the client tries again.
                Some(Interruption::Refused(_) | Interruption::LeftWorld(_)) => {
                    tokio::time::sleep(Duration::from_millis(100)).await;
                }
                None => return Err(error),
            }
        }
    }
    sleep_until(until).await;
    Ok(Contestant {
        connecting,
        settled: settled.unwrap_or(until),
        bot: Some(bot),
    })
}

/// Several logins at once while the character is in the world. Returns
/// whether they really overlapped.
async fn simultaneous(backend: &'static Backend, pool: &PgPool) -> Result<bool> {
    let mut older = Bot::newcomer(backend).await?;
    let position = walk_away(&mut older).await?;
    let character = older.character.clone().context("no character")?;
    let mut tickets = Vec::new();
    for _ in 0..AT_ONCE {
        tickets.push(older.account.ticket(backend).await?);
    }
    let barrier = Arc::new(Barrier::new(AT_ONCE));
    let mut running = JoinSet::new();
    for ticket in tickets {
        running.spawn(compete(
            backend,
            older.account.clone(),
            character.clone(),
            ticket,
            barrier.clone(),
        ));
    }
    ensure_told(&older.wait_closed(Duration::from_secs(10)).await?)?;

    let mut contestants = Vec::new();
    while let Some(contestant) = running.join_next().await {
        contestants.push(contestant.context("a bot crashed")??);
    }
    let last_start = contestants.iter().map(|c| c.connecting).max();
    let first_settled = contestants.iter().map(|c| c.settled).min();
    let overlapped = last_start < first_settled;
    let mut survivors: Vec<Bot> = contestants.into_iter().filter_map(|c| c.bot).collect();
    ensure!(
        survivors.len() == 1,
        "{} of {AT_ONCE} sessions of one account survived",
        survivors.len()
    );
    let mut survivor = survivors.remove(0);
    ensure_same_state(&survivor, position, pool).await?;
    walk_away(&mut survivor)
        .await
        .context("the survivor cannot play")?;
    survivor.disconnect().await;
    Ok(overlapped)
}
