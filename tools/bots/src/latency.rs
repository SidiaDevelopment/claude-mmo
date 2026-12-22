//! `bots latency`: the game over a bad connection: 50 ms each way, 10 ms
//! jitter, 2 % of all packets lost in each direction.

use std::net::{Ipv4Addr, SocketAddr};
use std::time::Duration;

use anyhow::{ensure, Context, Result};
use collision::distance;
use tokio::time::Instant;

use crate::audit;
use crate::backend::Backend;
use crate::bot::{Account, Bot};
use crate::crew::Crew;
use crate::fighter::Style;
use crate::netsim::{Config, Relay};
use crate::playthrough;

const GROUP: usize = 5;
/// In each direction.
const LOST_WANTED: u64 = 200;
const AT_LEAST: Duration = Duration::from_secs(60);
const AT_MOST: Duration = Duration::from_secs(1200);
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

    let mut crew = Crew::assemble(backend, GROUP, Style::default()).await?;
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
        if played.is_some() && start.elapsed() >= AT_LEAST && up.min(down) >= LOST_WANTED {
            break;
        }
        ensure!(
            start.elapsed() < AT_MOST,
            "inconclusive: only {up} and {down} packets lost in {} s",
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

    let mut errors = bot.prediction_errors();
    let mut settled = settled_error(&mut bot).await?;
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
    println!("the group: {kills} kills, {looted} items looted, nobody disconnected or stuck");
    let errors = Errors::of(errors);
    println!(
        "prediction: {} steps of walking confirmed, {:.2} % off by more than 1 cm, p99 {:.3} m, worst {:.3} m; \
         after standing still off by {settled:.4} m",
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
    ensure!(
        settled < 0.01,
        "standing still, a bot believes to be {settled:.2} m from where the server has it"
    );
    audit::check(&backend.database()?, &backend.data).await?;
    Ok(format!(
        "loop ({story}) and {GROUP} bots with {up} + {down} packets lost; prediction p99 {:.3} m, worst {:.2} m",
        errors.p99, errors.worst
    ))
}

/// The distance between belief and truth once everything has arrived.
async fn settled_error(bot: &mut Bot) -> Result<f32> {
    bot.idle(Duration::from_millis(500)).await?;
    bot.settle().await?;
    Ok(distance(bot.position()?, bot.me()?.position))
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
