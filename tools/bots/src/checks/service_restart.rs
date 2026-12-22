//! `bots check service-restart`: login, social, chat, world and gateway go
//! down one at a time while bots play. Players are affected exactly as
//! docs/architecture.md, section 1 "Failure behaviour" says.

use std::time::Duration;

use anyhow::{bail, ensure, Context, Result};
use collision::distance;
use netclient::{CloseReason, LoginError};
use protocol::{KickReason, WorldError};
use tokio::time::Instant;

use super::edge_kill::{chat_without_social, unavailable, works_again};
use super::social::{introduce, join_party};
use crate::audit;
use crate::backend::Backend;
use crate::bot::{Account, Bot, Interruption};
use crate::crew::Crew;
use crate::docker::{all_but, CHAT, GATEWAY, LOGIN, SOCIAL, WORLD};
use crate::fighter::Style;

const PLAYERS: usize = 6;
const OUTAGE: Duration = Duration::from_secs(3);
/// Cores and gateways have registered again this long after world started, or
/// it has given up on them (docs/architecture.md: 6 s).
const REGISTERED: Duration = Duration::from_secs(9);
/// Longest pause without news from the server that counts as undisturbed.
const PAUSE: Duration = Duration::from_secs(1);
const RECOVERY: Duration = Duration::from_secs(60);

pub async fn run(backend: &'static Backend) -> Result<String> {
    backend.docker.ensure_ready_to_break().await?;
    let mut crew = Crew::assemble(backend, PLAYERS, Style::default()).await?;
    let result = scenario(backend, &mut crew).await;
    // Whatever happened, leave everything running.
    backend.docker.restore().await?;
    let summary = result?;
    for bot in crew.dismiss().await? {
        bot.disconnect().await;
    }
    audit::check(&backend.database()?, &backend.data).await?;
    Ok(summary)
}

async fn scenario(backend: &'static Backend, crew: &mut Crew) -> Result<String> {
    login_down(backend, crew)
        .await
        .context("while login was down")?;
    edges_down(backend, crew).await?;
    let world = world_down(backend, crew)
        .await
        .context("while world was down")?;
    let stopped = gateway_down(backend, crew, false)
        .await
        .context("after a stop of the gateway")?;
    let killed = gateway_down(backend, crew, true)
        .await
        .context("after a crash of the gateway")?;
    Ok(format!(
        "{PLAYERS} bots; login, social, chat and world outages unnoticed; back after world {} ms, gateway stop {:.1} s, gateway crash {:.1} s",
        world.as_millis(),
        stopped.as_secs_f32(),
        killed.as_secs_f32()
    ))
}

/// Forgets earlier interruptions of the crew and lets it play a little.
struct Watch {
    incidents: usize,
    walked: Vec<f32>,
}

impl Watch {
    async fn start(crew: &mut Crew) -> Result<Self> {
        crew.reset_silence();
        tokio::time::sleep(Duration::from_millis(500)).await;
        crew.ensure_alive().await?;
        let logs = crew.logs();
        let incidents = logs.iter().map(|l| l.incidents.len()).max().unwrap_or(0);
        ensure!(
            logs.iter().all(|l| l.incidents.len() == incidents),
            "the bots were not interrupted equally often"
        );
        Ok(Self {
            incidents,
            walked: logs.iter().map(|l| l.walked).collect(),
        })
    }

    /// Fails unless the whole crew has played on without noticing anything.
    async fn ensure_unnoticed(&self, crew: &mut Crew) -> Result<String> {
        crew.ensure_alive().await?;
        let silence = crew.ensure_undisturbed(self.incidents, PAUSE)?;
        let walked: Vec<f32> = crew
            .logs()
            .iter()
            .zip(&self.walked)
            .map(|(l, before)| l.walked - before)
            .collect();
        let least = walked.iter().copied().fold(f32::INFINITY, f32::min);
        // Fighting bots stand still at times, but not all of them.
        ensure!(
            walked.iter().sum::<f32>() > 5.0,
            "the bots hardly moved, so nothing was tested"
        );
        Ok(format!(
            "{} bots played on ({:.0} m walked, least {least:.1} m; longest pause between updates {} ms)",
            walked.len(),
            walked.iter().sum::<f32>(),
            silence.as_millis()
        ))
    }
}

async fn login_down(backend: &'static Backend, crew: &mut Crew) -> Result<()> {
    let docker = &backend.docker;
    let account = Account::register(backend).await?;
    let others = docker.runs(&all_but(&[LOGIN])).await?;
    let watch = Watch::start(crew).await?;
    docker.stop(LOGIN).await?;
    match account.ticket(backend).await {
        Err(LoginError::Unreachable(_) | LoginError::Timeout | LoginError::Tls(_)) => {}
        other => bail!("login is stopped, but logging in gave {other:?}"),
    }
    tokio::time::sleep(OUTAGE).await;
    println!(
        "login stopped: nobody can log in; {}",
        watch.ensure_unnoticed(crew).await?
    );
    docker.start(LOGIN).await?;
    docker.wait_healthy(&[LOGIN]).await?;
    account
        .connect(backend)
        .await
        .context("login is back, but logging in fails")?
        .close()
        .await;
    docker.ensure_undisturbed(&others).await
}

/// Social and chat stop and start in an orderly way; `edge-kill` is about
/// their crashes.
async fn edges_down(backend: &'static Backend, crew: &mut Crew) -> Result<()> {
    let docker = &backend.docker;
    let mut speaker = Bot::newcomer(backend).await?;
    let mut listener = Bot::newcomer(backend).await?;
    introduce(&mut speaker).await?;
    introduce(&mut listener).await?;
    join_party(&mut speaker, &mut listener).await?;
    works_again(&mut speaker, &mut listener).await?;
    for service in [SOCIAL, CHAT] {
        let others = docker.runs(&all_but(&[service])).await?;
        let watch = Watch::start(crew).await?;
        docker.stop(service).await?;
        unavailable(&mut speaker, service).await?;
        if service == SOCIAL {
            chat_without_social(&mut speaker, &mut listener).await?;
        }
        tokio::time::sleep(OUTAGE).await;
        let unnoticed = watch
            .ensure_unnoticed(crew)
            .await
            .with_context(|| format!("while {service} was down"))?;
        docker.start(service).await?;
        let start = Instant::now();
        works_again(&mut speaker, &mut listener)
            .await
            .with_context(|| format!("after a restart of {service}"))?;
        println!(
            "{service} stopped: players are told Unavailable; {unnoticed}; back {} ms after its start",
            start.elapsed().as_millis()
        );
        watch.ensure_unnoticed(crew).await?;
        docker.wait_healthy(&[service]).await?;
        docker.ensure_undisturbed(&others).await?;
    }
    speaker.disconnect().await;
    listener.disconnect().await;
    Ok(())
}

/// Returns how long after its restart world was usable again.
async fn world_down(backend: &'static Backend, crew: &mut Crew) -> Result<Duration> {
    let docker = &backend.docker;
    // One bot at character selection, one in the world to be replaced later.
    let mut waiting = Bot::join(backend).await?;
    waiting.create_character().await?;
    let mut veteran = Bot::newcomer(backend).await?;
    let others = docker.runs(&all_but(&[WORLD])).await?;
    let watch = Watch::start(crew).await?;

    docker.kill(WORLD).await?;
    ensure_unavailable("list characters", waiting.list_characters().await)?;
    ensure_unavailable("create a character", waiting.create_character().await)?;
    ensure_unavailable("enter the world", waiting.enter_world().await)?;
    waiting
        .ping()
        .await
        .context("the connection of a bot at character selection")?;
    veteran.idle(OUTAGE).await.context("a bot in the world")?;
    println!(
        "world crashed: selection screen answers Unavailable; {}",
        watch.ensure_unnoticed(crew).await?
    );

    docker.start(WORLD).await?;
    let start = Instant::now();
    waiting
        .recover(RECOVERY)
        .await
        .context("entering the world on the old connection")?;
    let back = start.elapsed();
    let rest = REGISTERED.saturating_sub(start.elapsed());
    veteran
        .idle(rest.max(Duration::from_secs(1)))
        .await
        .context("a bot in the world, after world came back")?;
    watch.ensure_unnoticed(crew).await?;

    // World has learned again who is online.
    let position = veteran.me()?.position;
    let mut newer = Bot::login(backend, veteran.account.clone()).await?;
    newer.character.clone_from(&veteran.character);
    newer.enter_world().await?;
    match veteran.wait_closed(Duration::from_secs(5)).await? {
        CloseReason::Kicked {
            reason: KickReason::LoggedInElsewhere,
            ..
        } => {}
        other => {
            bail!("after a restart of world, a second login did not replace the first: {other}")
        }
    }
    let moved = distance(position, newer.me()?.position);
    ensure!(
        moved < 0.5,
        "the character moved {moved:.2} m by being taken over"
    );
    println!("world back after {} ms without anyone reconnecting; a second login still replaces the first", back.as_millis());
    newer.disconnect().await;
    waiting.disconnect().await;
    docker.wait_healthy(&[WORLD]).await?;
    docker.ensure_undisturbed(&others).await?;
    Ok(back)
}

fn ensure_unavailable<T>(what: &str, result: Result<T>) -> Result<()> {
    let Err(error) = result else {
        bail!("world is down, but a bot could {what}")
    };
    match error.downcast_ref() {
        Some(Interruption::Refused(WorldError::Unavailable)) => Ok(()),
        _ => Err(error.context(format!("world is down; tried to {what}"))),
    }
}

/// Returns how long after the restart of the gateway everybody was back.
async fn gateway_down(backend: &'static Backend, crew: &mut Crew, crash: bool) -> Result<Duration> {
    let docker = &backend.docker;
    let others = docker.runs(&all_but(&[GATEWAY])).await?;
    let watch = Watch::start(crew).await?;
    let interrupted = watch.incidents + 1;
    if crash {
        docker.kill(GATEWAY).await?;
    } else {
        docker.stop(GATEWAY).await?;
    }
    let noticed = crew
        .wait_all(
            "noticing that the gateway is gone",
            Duration::from_secs(20),
            |l| l.incidents.len() >= interrupted,
        )
        .await?;
    docker.start(GATEWAY).await?;
    let start = Instant::now();
    crew.wait_all("getting back into the world", RECOVERY, |l| {
        l.returns.len() >= interrupted
    })
    .await?;
    let back = start.elapsed();

    let mut farthest = 0.0_f32;
    let mut late = 0;
    for member in &crew.members {
        let log = member.log().clone();
        ensure!(
            log.incidents.len() == interrupted,
            "{} was interrupted more than once",
            member.name
        );
        let (Some(incident), Some(back)) = (log.incidents.last(), log.returns.last()) else {
            bail!("{}: nothing recorded", member.name);
        };
        let expected = match &incident.why {
            Interruption::Closed(CloseReason::Kicked {
                reason: KickReason::ServerShutdown,
                ..
            }) => !crash,
            Interruption::Closed(CloseReason::TimedOut | CloseReason::Lost(_)) => crash,
            _ => false,
        };
        ensure!(
            expected,
            "{}: unexpected end of the session: {}",
            member.name,
            incident.why
        );
        // Fighting bots spend nothing, and only the gateway was gone.
        ensure!(
            back.gold >= incident.gold && back.xp >= incident.xp,
            "{} had {} gold and level and experience {:?}, and came back with {} and {:?}",
            member.name,
            incident.gold,
            incident.xp,
            back.gold,
            back.xp
        );
        farthest = farthest.max(distance(incident.position, back.position));
        // The gateway's crash may swallow answers, but nothing the player
        // was told may be lost.
        let explained = incident.belongings.explain(&back.items, &backend.data);
        late += explained
            .map_err(|e| anyhow::anyhow!("{}: items lost or changed: {e}", member.name))?
            .committed_unanswered;
    }
    // Inputs already sent may still be applied after the last answer.
    ensure!(
        farthest < 2.0,
        "a character came back {farthest:.2} m from where it was"
    );
    println!(
        "gateway {}: every bot was told or noticed within {:.1} s, was back {:.1} s after the restart, \
         at most {farthest:.2} m from where it was; items intact ({late} done but unanswered)",
        if crash { "crashed" } else { "stopped" },
        noticed.as_secs_f32(),
        back.as_secs_f32()
    );
    docker.wait_healthy(&[GATEWAY]).await?;
    docker.ensure_undisturbed(&others).await?;
    Ok(back)
}
