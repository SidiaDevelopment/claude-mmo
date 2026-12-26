//! Leaving the world takes time (docs/architecture.md, "Leaving the world").
//! Part of `bots check double-login`.

use std::time::Duration;

use anyhow::{bail, ensure, Context, Result};
use collision::distance;
use protocol::{ClientMsg, EntityId, GameEvent, GameRequest, LogoutCancel, LogoutEvent};
use tokio::time::Instant;

use super::social::NEAR_THE_WOLVES;
use crate::backend::Backend;
use crate::bot::Bot;
use crate::crew::HUNTING_MAP;
use crate::seed::{newcomer_with, Seed};

const BOLT: &str = "fire_bolt";
/// Farther than wolves see, and closer than the bolt reaches.
const SHOOTING_RANGE: f32 = 11.0;
/// Chance decides whether a monster bites in the short time that counts.
const ATTEMPTS: usize = 4;
/// Hits this soon after the end of the connection may be older than it.
const GRACE: Duration = Duration::from_millis(200);

pub async fn run(backend: &'static Backend) -> Result<String> {
    let seed = || Seed {
        place: Some((HUNTING_MAP, NEAR_THE_WOLVES)),
        ..Seed::default()
    };
    let mut witness = newcomer_with(backend, seed()).await?;
    let mut bot = newcomer_with(backend, seed()).await?;

    // Without a countdown there is nothing to cancel, and no answer.
    bot.request(GameRequest::CancelLogout)?;
    let seconds = match ask(&mut bot).await? {
        LogoutEvent::Started { seconds } => seconds,
        other => bail!("a logout out of combat was answered with {other:?}"),
    };
    let seen = bot.view.logouts.len();
    bot.request(GameRequest::CancelLogout)?;
    let told = answer(&mut bot, seen).await?;
    let requested = LogoutEvent::Cancelled {
        reason: LogoutCancel::Requested,
    };
    ensure!(told == requested, "CancelLogout was answered with {told:?}");
    bot.idle(Duration::from_secs(u64::from(seconds)) + Duration::from_millis(500))
        .await?;
    ensure!(
        bot.view.me.is_some(),
        "the bot left the world although its logout was cancelled"
    );

    hit_cancels(&mut bot)
        .await
        .context("a hit in a countdown")?;
    // That hit was a moment ago.
    let limit = backend.data.game.logout.combat_seconds;
    match ask(&mut bot).await? {
        LogoutEvent::InCombat { seconds_left } if (1..=limit).contains(&seconds_left) => {}
        other => bail!("a logout in combat was answered with {other:?}"),
    }
    println!(
        "logout: a countdown of {seconds} s, cancelled on request and by a hit; refused in combat"
    );

    let (mut bot, stayed) = lingers(bot, &mut witness, seconds)
        .await
        .context("a lost connection")?;
    // Out of a fight, which takes getting away first.
    bot.leave_world().await.context("leaving during a fight")?;
    bot.disconnect().await;
    witness.leave_world().await?;
    witness.disconnect().await;
    Ok(format!(
        "logout refused in combat and cancelled by a hit; a disconnected character stayed {:.1} s and was bitten",
        stayed.as_secs_f32()
    ))
}

async fn ask(bot: &mut Bot) -> Result<LogoutEvent> {
    let seen = bot.view.logouts.len();
    bot.request(GameRequest::Logout)?;
    answer(bot, seen).await
}

/// The first answer about logging out after `seen` others.
async fn answer(bot: &mut Bot, seen: usize) -> Result<LogoutEvent> {
    bot.wait_until("an answer about the logout", |view| {
        view.logouts.get(seen).cloned()
    })
    .await
}

fn nearest_monster(bot: &Bot) -> Result<(EntityId, f32)> {
    let at = bot.position()?;
    let monsters = bot.view.entities.iter();
    monsters
        .filter(|(_, e)| e.living_monster().is_some())
        .map(|(id, e)| (*id, distance(at, e.position)))
        .min_by(|a, b| a.1.total_cmp(&b.1))
        .context("no monster in view")
}

/// Shoots at a wolf during the countdown, which has to end it.
async fn hit_cancels(bot: &mut Bot) -> Result<()> {
    for _ in 0..ATTEMPTS {
        let deadline = Instant::now() + Duration::from_secs(30);
        while nearest_monster(bot)?.1 > SHOOTING_RANGE {
            ensure!(Instant::now() < deadline, "got near no wolf in 30 s");
            walk_to_monster(bot).await?;
        }
        bot.settle().await?;
        if !matches!(ask(bot).await?, LogoutEvent::Started { .. }) {
            // A wolf was faster.
            bot.go_to(NEAR_THE_WOLVES, 1.0).await?;
            let combat = bot.backend().data.game.logout.combat_seconds;
            bot.idle(Duration::from_secs(u64::from(combat) + 1)).await?;
            continue;
        }
        let bolt = bot.backend().skill_id(BOLT)?;
        let (seen, hits) = (bot.view.logouts.len(), combat_hits(bot));
        let (target, _) = nearest_monster(bot)?;
        bot.request(GameRequest::UseSkill {
            skill: bolt,
            target: Some(target),
        })?;
        while bot.view.me.is_some() {
            bot.frame([0.0, 0.0]).await?;
            let Some(told) = bot.view.logouts.get(seen) else {
                continue;
            };
            let combat = LogoutEvent::Cancelled {
                reason: LogoutCancel::Combat,
            };
            ensure!(*told == combat, "the countdown ended with {told:?}");
            return Ok(());
        }
        ensure!(
            combat_hits(bot) == hits,
            "there was a hit during the countdown, but the bot left the world"
        );
        bot.enter_world().await?;
    }
    bail!("inconclusive: no hit during {ATTEMPTS} countdowns")
}

fn combat_hits(bot: &Bot) -> u32 {
    bot.view.counters.hits_dealt + bot.view.counters.hits_taken
}

async fn walk_to_monster(bot: &mut Bot) -> Result<()> {
    let goal = bot
        .nearest(|e| e.living_monster().is_some())
        .context("no monster in view")?;
    bot.frame_toward(goal, 1.0).await.map(drop)
}

/// The bot loses its connection between two bites. The witness must go on
/// seeing it, and see it bitten, until its time is up. Returns the bot, back
/// in the world, and how long its character stayed.
async fn lingers(mut bot: Bot, witness: &mut Bot, seconds: u8) -> Result<(Bot, Duration)> {
    let backend = bot.backend();
    let wolf = backend.data.monsters.by_key("wolf").context("no wolves")?;
    // The next bite then comes well after the end of the connection.
    let pause = Duration::from_millis(u64::from(wolf.attack_interval_ms) * 6 / 10);
    let expected = Duration::from_secs(u64::from(seconds));
    for _ in 0..ATTEMPTS {
        wait_for_bite(&mut bot).await?;
        bot.idle(pause).await?;
        let (name, account) = (bot.name.clone(), bot.account.clone());
        let character = bot.character.clone();
        let before = bot.me()?.clone();
        // What the witness has not read yet is old.
        witness.frame([0.0, 0.0]).await?;
        let id = witness.view.entities.iter().find(
            |(_, e)| matches!(&e.kind, protocol::EntityKind::Player { name: n, .. } if *n == name),
        );
        let (id, _) = id.context("the witness does not see the bot")?;
        let id = *id;
        let start = Instant::now();
        bot.disconnect().await;

        let mut bites = 0;
        let stayed = loop {
            let events = witness.frame([0.0, 0.0]).await?;
            let elapsed = start.elapsed();
            let bitten =
                |e: &&GameEvent| matches!(e, GameEvent::Attack { target, .. } if *target == id);
            if elapsed > GRACE {
                bites += events.iter().filter(bitten).count();
            }
            if !witness.view.entities.contains_key(&id) {
                break elapsed;
            }
            ensure!(
                elapsed < expected + Duration::from_secs(4),
                "the character is still there {} s after the end of its connection",
                elapsed.as_secs()
            );
        };
        ensure!(
            stayed >= expected.mul_f32(0.8),
            "the character was gone {} ms after the end of its connection instead of {seconds} s",
            stayed.as_millis()
        );

        bot = Bot::login(backend, account).await?;
        bot.character = character;
        bot.enter_world().await?;
        if bites == 0 || before.dead {
            continue;
        }
        let after = bot.me()?;
        let moved = distance(before.position, after.position);
        ensure!(
            moved < 0.5 && after.stats.hp < before.stats.hp,
            "bitten {bites} times without a connection, the character came back {moved:.2} m away with {} health, \
             before it had {}",
            after.stats.hp,
            before.stats.hp
        );
        println!(
            "disconnected in a fight: seen for {} ms more, bitten {bites} times; back in the same place with {} \
             instead of {} health",
            stayed.as_millis(),
            after.stats.hp,
            before.stats.hp
        );
        return Ok((bot, stayed));
    }
    bail!("the character was not bitten in any of {ATTEMPTS} times it stayed without a connection")
}

/// Goes to the monsters and lets them bite.
async fn wait_for_bite(bot: &mut Bot) -> Result<()> {
    let deadline = Instant::now() + Duration::from_secs(60);
    let mut bites = bot.view.counters.hits_taken;
    loop {
        ensure!(Instant::now() < deadline, "no wolf bit the bot in 60 s");
        if bot.me()?.dead {
            bot.send(&ClientMsg::Game(GameRequest::Respawn))?;
            bot.idle(Duration::from_secs(1)).await?;
            bites = bot.view.counters.hits_taken;
            continue;
        }
        if bot.view.counters.hits_taken > bites {
            return Ok(());
        }
        walk_to_monster(bot).await?;
    }
}
