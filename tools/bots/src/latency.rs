//! `bots latency`: the game over a bad connection: 50 ms each way, 10 ms
//! jitter, 2 % of all packets lost in each direction.

use std::net::{Ipv4Addr, SocketAddr};
use std::time::Duration;

use anyhow::{bail, ensure, Context, Result};
use collision::distance;
use protocol::GameRequest;
use tokio::time::Instant;

use crate::audit;
use crate::backend::Backend;
use crate::bot::{Account, Bot};
use crate::crew::{Crew, HUNTING_MAP};
use crate::fighter::{play_frame, Fighter, Style};
use crate::nav::Motion;
use crate::netsim::{Config, Relay};
use crate::playthrough;

const GROUP: usize = 5;
/// In each direction.
const LOST_WANTED: u64 = 200;
/// Portals the group has to take, besides those of the loop.
const PORTALS_WANTED: u32 = 12;
const AT_LEAST: Duration = Duration::from_secs(60);
const AT_MOST: Duration = Duration::from_secs(400);
/// One step of walking, which the server skips if its input came too late.
const USUAL_ERROR: f32 = 0.31;
const WORST_ERROR: f32 = 3.0;

pub async fn run(direct: &'static Backend) -> Result<String> {
    let gateway = match &direct.gateway {
        Some(gateway) => gateway.clone(),
        None => {
            Account::register(direct)
                .await?
                .ticket(direct)
                .await?
                .gateway_addr
        }
    };
    let (host, _) = gateway
        .rsplit_once(':')
        .context("the gateway address has no port")?;
    let addrs = tokio::net::lookup_host(&gateway).await?;
    let upstream = addrs
        .min_by_key(SocketAddr::is_ipv6)
        .context("the gateway host has no address")?;
    // The certificate is for the gateway's host name, so the relay must be
    // reachable under that name.
    ensure!(
        upstream.ip().is_loopback(),
        "this check needs a gateway on this computer, not on {host}"
    );
    let relay = Relay::start(Config {
        listen: (Ipv4Addr::LOCALHOST, 0).into(),
        upstream,
        delay: Duration::from_millis(50),
        jitter: Duration::from_millis(10),
        loss: 0.02,
    })?;
    let backend = direct.via(format!("{host}:{}", relay.local_addr().port()))?;

    let (mut settled, steps_taken_back) = if backend.movement_only {
        (0.0, 0)
    } else {
        die_walking(backend).await.context("dying while walking")?
    };
    // They also go to town, shop, trade and chat.
    let style = Style {
        errands: true,
        hurry: true,
        ..Style::default()
    };
    let mut crew = Crew::assemble(backend, GROUP, style).await?;
    let start = Instant::now();
    let playing = playthrough::play(backend);
    tokio::pin!(playing);
    let mut played = None;
    loop {
        match &mut played {
            None => {
                tokio::select! {
                    result = &mut playing => played = Some(result.context("the loop over a bad connection")?),
                    _ = tokio::time::sleep(Duration::from_millis(500)) => {}
                }
            }
            // The bot stays connected while the group plays on.
            Some((bot, _)) => bot.idle(Duration::from_millis(500)).await?,
        }
        crew.ensure_alive().await?;
        let (up, down) = relay.counters().lost();
        let portals = crew.total(|l| l.counters.map_changes);
        if played.is_some()
            && start.elapsed() >= AT_LEAST
            && up.min(down) >= LOST_WANTED
            && portals >= PORTALS_WANTED
        {
            break;
        }
        ensure!(
            start.elapsed() < AT_MOST,
            "inconclusive: only {up} and {down} packets lost and {portals} portals taken in {} s",
            start.elapsed().as_secs()
        );
    }
    let (mut bot, story) = played.context("the loop did not finish")?;
    let longest = crew.ensure_undisturbed(0, Duration::from_secs(2))?;
    let logs = crew.logs();
    for (member, log) in crew.members.iter().zip(&logs) {
        let idle = log.longest_idle;
        ensure!(
            idle < Duration::from_secs(60),
            "{} made no progress for {} s",
            member.name,
            idle.as_secs()
        );
    }
    let (kills, looted) = (
        crew.total(|l| l.counters.kills),
        crew.total(|l| l.counters.items_looted),
    );
    ensure!(
        backend.movement_only || (kills > 0 && looted > 0),
        "the group killed {kills} and looted {looted}"
    );
    let rtt = logs.iter().map(|l| l.rtt).min().unwrap_or_default();
    ensure!(
        rtt >= Duration::from_millis(90),
        "a round trip takes only {} ms: the relay was bypassed",
        rtt.as_millis()
    );

    let portals = crew.total(|l| l.counters.map_changes) + bot.view.counters.map_changes;
    let stale = crew.total(|l| l.counters.stale_updates) + bot.view.counters.stale_updates;
    let mut errors = bot.prediction_errors();
    settled = settled.max(settled_error(&mut bot).await?);
    bot.disconnect().await;
    for mut bot in crew.dismiss().await? {
        errors.extend(bot.prediction_errors());
        settled = settled.max(settled_error(&mut bot).await?);
        bot.disconnect().await;
    }
    let (up, down) = relay.counters().lost();
    println!(
        "{} s through the relay: {up} packets lost on the way to the server and {down} on the way back, \
         round trip at least {} ms, longest pause between updates {} ms",
        start.elapsed().as_secs(),
        rtt.as_millis(),
        longest.as_millis()
    );
    println!(
        "the group: {kills} kills, {looted} units looted, nobody disconnected or stuck; {portals} portals taken, \
         {stale} late movement updates of the map before recognised"
    );
    let errors = Errors::of(errors);
    println!(
        "prediction: {} steps of walking confirmed, {:.2} % off by more than 1 cm, p99 {:.3} m, worst {:.3} m; \
         after standing still off by {settled:.4} m \
         (also after dying with {steps_taken_back} steps under way)",
        errors.count,
        errors.share_wrong * 100.0,
        errors.p99,
        errors.worst
    );
    ensure!(
        errors.count > 1000,
        "inconclusive: only {} predictions were compared",
        errors.count
    );
    ensure!(
        errors.p99 <= USUAL_ERROR,
        "predictions are often wrong: p99 {:.2} m",
        errors.p99
    );
    ensure!(
        errors.worst <= WORST_ERROR,
        "a prediction was off by {:.2} m",
        errors.worst
    );
    audit::check(&backend.database()?, &backend.data).await?;
    Ok(format!(
        "loop ({story}) and {GROUP} bots with {up} + {down} packets lost and {portals} portals taken; prediction p99 {:.3} m, worst {:.2} m",
        errors.p99, errors.worst
    ))
}

/// Dies while walking: the last steps are still on their way then, and the
/// server ignores them. Returns the largest distance between belief and
/// truth, and how many steps were under way.
async fn die_walking(backend: &'static Backend) -> Result<(f32, usize)> {
    let mut bot = Bot::newcomer(backend).await?;
    bot.travel(HUNTING_MAP).await?;
    let start = Instant::now();
    let mut worst = 0.0_f32;
    // Several bites at once can kill it before it starts to walk.
    for _ in 0..5 {
        get_killed(&mut bot).await?;
        let steps = bot.steps_at_death;
        let dead = settled_error(&mut bot).await?;
        bot.request(GameRequest::Respawn)?;
        bot.wait_until("the respawn", |view| {
            view.me.as_ref().filter(|me| !me.dead).map(drop)
        })
        .await?;
        bot.walk([0.0, 1.0], 10).await?;
        worst = worst.max(dead).max(settled_error(&mut bot).await?);
        if steps > 0 {
            println!(
                "died after {} s with {steps} steps of walking under way; then {dead:.4} m from where the server has it",
                start.elapsed().as_secs()
            );
            bot.disconnect().await;
            return Ok((worst, steps));
        }
    }
    bail!("inconclusive: the bot died five times, but always standing still")
}

/// Lets monsters bite it, and walks to and fro at the end until it dies.
async fn get_killed(bot: &mut Bot) -> Result<()> {
    let style = Style {
        peaceful: true,
        ..Style::default()
    };
    let mut wandering = Fighter::at_spawner(&bot.backend().data, 0, style);
    let deadline = Instant::now() + Duration::from_secs(240);
    let mut frames = 0_u32;
    while !bot.me()?.dead {
        ensure!(
            Instant::now() < deadline,
            "no monster killed the bot in four minutes"
        );
        let at = bot.position()?;
        let nearest = bot.nearest(|e| e.living_monster().is_some());
        match nearest {
            None => play_frame(bot, &mut wandering).await?,
            Some(monster) if distance(at, monster) > 1.6 => {
                bot.frame_toward(monster, 1.0).await?;
            }
            // Standing still gets it bitten soonest.
            Some(_) if bot.me()?.stats.hp > 25 => {
                bot.frame([0.0, 0.0]).await?;
            }
            Some(_) => {
                frames += 1;
                let side = if (frames / 3).is_multiple_of(2) {
                    1.0
                } else {
                    -1.0
                };
                bot.frame([side, 0.0]).await?;
            }
        }
    }
    Ok(())
}

/// The distance between belief and truth once everything has arrived. They
/// have to be the same.
async fn settled_error(bot: &mut Bot) -> Result<f32> {
    bot.idle(Duration::from_millis(500)).await?;
    bot.settle().await?;
    let (believed, me) = (bot.position()?, bot.me()?);
    let apart = distance(believed, me.position);
    let sent = bot
        .motion
        .as_ref()
        .map(Motion::last_seq)
        .unwrap_or_default();
    ensure!(
        apart < 0.01,
        "standing still, {} believes to be {apart:.2} m from where the server has it: believed {:.2}/{:.2}, \
         server {:.2}/{:.2}, dead {}, input {sent} sent, {} acknowledged",
        bot.name,
        believed.x,
        believed.z,
        me.position.x,
        me.position.z,
        me.dead,
        me.acked_seq
    );
    Ok(apart)
}

struct Errors {
    count: usize,
    share_wrong: f32,
    p99: f32,
    worst: f32,
}

impl Errors {
    fn of(mut errors: Vec<f32>) -> Self {
        errors.sort_by(f32::total_cmp);
        let count = errors.len();
        let wrong = errors.iter().filter(|e| **e > 0.01).count();
        Self {
            count,
            share_wrong: wrong as f32 / count.max(1) as f32,
            p99: errors.get(count * 99 / 100).copied().unwrap_or(0.0),
            worst: errors.last().copied().unwrap_or(0.0),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn errors_are_summed_up() {
        let mut all = vec![0.0; 198];
        all.extend([0.5, 0.3]);
        let errors = Errors::of(all);
        assert_eq!((errors.count, errors.worst), (200, 0.5));
        assert!((errors.share_wrong - 0.01).abs() < 1e-6 && errors.p99 == 0.3);
        assert_eq!(Errors::of(vec![]).worst, 0.0);
    }
}
