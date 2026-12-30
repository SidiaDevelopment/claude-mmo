//! `bots check edge-kill`: chat and social crash again and again while bots
//! fight. Nobody who fights may notice, parties go on sharing experience, and
//! both services come back by themselves.

use std::time::Duration;

use anyhow::{bail, ensure, Context, Result};
use protocol::{ChatChannel, ChatError, SocialError, SocialRequest};
use tokio::time::Instant;

use super::social::{hunt, introduce, join_party, shares};
use crate::audit;
use crate::backend::Backend;
use crate::bot::{random_name, Bot};
use crate::crew::Crew;
use crate::docker::{all_but, CHAT, SOCIAL};
use crate::fighter::Style;
use crate::places::{NEAR_THE_WOLVES, WORLD};
use crate::seed::{newcomer_with, Seed};

const PLAYERS: usize = 8;
/// Each service dies twice: alone, and together with the other.
const PLAN: [&[&str]; 3] = [&[CHAT], &[SOCIAL], &[CHAT, SOCIAL]];
const OUTAGE: Duration = Duration::from_secs(10);
/// Longest pause without news from the server that counts as undisturbed.
const PAUSE: Duration = Duration::from_secs(1);
const RECOVERY: Duration = Duration::from_secs(30);

pub async fn run(backend: &'static Backend) -> Result<String> {
    ensure!(!backend.movement_only, "this check needs fighting");
    backend.docker.ensure_ready_to_break().await?;
    let mut crew = Crew::assemble_elsewhere(backend, PLAYERS, Style::default()).await?;
    let result = scenario(backend, &mut crew).await;
    backend.docker.restore().await?;
    let summary = result?;
    for bot in crew.dismiss().await? {
        bot.disconnect().await;
    }
    audit::check(&backend.database()?, &backend.data).await?;
    Ok(summary)
}

async fn scenario(backend: &'static Backend, crew: &mut Crew) -> Result<String> {
    let place = Some((WORLD, NEAR_THE_WOLVES));
    let armed = Seed {
        items: &[("bandit_saber", 1)],
        place,
        ..Seed::default()
    };
    let watching = Seed {
        place,
        ..Seed::default()
    };
    let mut hunter = newcomer_with(backend, armed).await?;
    let mut friend = newcomer_with(backend, watching).await?;
    introduce(&mut hunter).await?;
    introduce(&mut friend).await?;
    join_party(&mut hunter, &mut friend).await?;
    works_again(&mut hunter, &mut friend).await?;

    let docker = &backend.docker;
    let others = docker.runs(&all_but(&[CHAT, SOCIAL])).await?;
    let mut longest = Duration::ZERO;
    let (mut kills, mut looted, mut shared) = (0, 0, 0);
    for victims in PLAN {
        let names = victims.join(" and ");
        let outage = outage(backend, crew, victims, &mut hunter, &mut friend);
        let done = outage.await.with_context(|| format!("{names} killed"))?;
        println!(
            "{names} killed for {} s: {} kills and {} units looted meanwhile, longest pause \
                 {} ms; {} kills shared with the party; working again {} ms after the start",
            done.lasted.as_secs(),
            done.kills,
            done.looted,
            done.silence.as_millis(),
            done.shared,
            done.back.as_millis()
        );
        longest = longest.max(done.silence);
        kills += done.kills;
        looted += done.looted;
        shared += done.shared;
    }
    docker.ensure_undisturbed(&others).await?;
    ensure!(looted > 0, "inconclusive: nobody looted during any outage");
    hunter.disconnect().await;
    friend.disconnect().await;
    Ok(format!(
        "chat and social killed twice each: {kills} kills and {looted} units looted meanwhile, longest pause between \
         movement updates {} ms, party experience right for {shared} kills",
        longest.as_millis()
    ))
}

struct Outage {
    lasted: Duration,
    kills: u32,
    looted: u32,
    silence: Duration,
    /// Kills of the hunter shared with its party.
    shared: usize,
    back: Duration,
}

async fn outage(
    backend: &'static Backend,
    crew: &mut Crew,
    victims: &[&str],
    hunter: &mut Bot,
    friend: &mut Bot,
) -> Result<Outage> {
    let docker = &backend.docker;
    crew.reset_silence();
    tokio::time::sleep(Duration::from_millis(500)).await;
    let incidents = crew.logs().iter().map(|l| l.incidents.len()).max();
    for bot in [&mut *hunter, &mut *friend] {
        bot.idle(Duration::from_millis(300)).await?;
    }
    let seen = [hunter.view.rewards.len(), friend.view.rewards.len()];
    let start = Instant::now();
    for victim in victims {
        docker.kill(victim).await?;
    }
    let killed = crew.total(|l| l.counters.kills);
    let looted = crew.total(|l| l.counters.items_looted);

    // The outage is real: the players are told so.
    for victim in victims {
        unavailable(hunter, victim).await?;
    }
    if !victims.contains(&CHAT) {
        chat_without_social(hunter, friend).await?;
    }
    hunt(hunter, 2).await?;
    friend.idle(Duration::from_millis(500)).await?;
    let [hers, his] = [(&*hunter, seen[0]), (&*friend, seen[1])]
        .map(|(b, seen)| b.view.rewards.get(seen..).unwrap_or_default());
    let right = shares(backend, 2);
    ensure!(
        hers == his && hers.len() >= 2 && hers.iter().all(|xp| right.contains(xp)),
        "the two of the party got {hers:?} and {his:?} experience for their kills; it must be the same, each one of {right:?}"
    );
    let shared = hers.len();
    tokio::time::sleep_until(start + OUTAGE).await;

    // Nobody noticed, before the services come back, ...
    crew.ensure_alive().await?;
    crew.ensure_undisturbed(incidents.unwrap_or(0), PAUSE)?;
    let killed = crew.total(|l| l.counters.kills) - killed;
    let looted = crew.total(|l| l.counters.items_looted) - looted;
    ensure!(
        killed > 0,
        "{PLAYERS} fighting bots killed nothing during the outage"
    );
    let lasted = start.elapsed();
    for victim in victims {
        docker.start(victim).await?;
    }
    let restarted = Instant::now();
    works_again(hunter, friend).await?;
    let back = restarted.elapsed();
    // ... nor when they do.
    docker.wait_healthy(victims).await?;
    crew.ensure_alive().await?;
    let silence = crew.ensure_undisturbed(incidents.unwrap_or(0), PAUSE)?;
    Ok(Outage {
        lasted,
        kills: killed,
        looted,
        silence,
        shared,
        back,
    })
}

/// Requests to a service that is down are answered with `Unavailable`. The
/// gateway may need a moment to notice.
pub async fn unavailable(bot: &mut Bot, service: &str) -> Result<()> {
    let deadline = Instant::now() + Duration::from_secs(8);
    loop {
        let view = &bot.view.social;
        let (chats, failures) = (view.chat_refusals.len(), view.failures.len());
        if service == CHAT {
            bot.social(&SocialRequest::Chat {
                channel: ChatChannel::Map,
                text: "anybody?".into(),
            })?;
        } else {
            bot.social(&SocialRequest::Refresh)?;
        }
        bot.idle(Duration::from_millis(1200)).await?;
        let view = &bot.view.social;
        let told = if service == CHAT {
            view.chat_refusals
                .get(chats..)
                .unwrap_or_default()
                .contains(&ChatError::Unavailable)
        } else {
            view.failures
                .get(failures..)
                .unwrap_or_default()
                .contains(&SocialError::Unavailable)
        };
        if told {
            return Ok(());
        }
        ensure!(
            Instant::now() < deadline,
            "{service} is down, but players are not told so"
        );
    }
}

/// While only social is down, nobody can be sure who may read a private
/// message, so those are refused; global and map chat go on. Two members of
/// one party on one map.
pub async fn chat_without_social(speaker: &mut Bot, listener: &mut Bot) -> Result<()> {
    let whisper = ChatChannel::Whisper {
        to: listener.name.clone(),
    };
    for channel in [ChatChannel::Party, whisper] {
        // Chat may need a moment to notice, and until then it delivers.
        let deadline = Instant::now() + Duration::from_secs(8);
        loop {
            let seen = speaker.view.social.chat_refusals.len();
            let heard = say(speaker, listener, &channel).await?;
            let refusals = &speaker.view.social.chat_refusals;
            if refusals.get(seen..) == Some(&[ChatError::Unavailable]) {
                ensure!(!heard, "a message on {channel:?} was refused, but heard");
                break;
            }
            ensure!(
                Instant::now() < deadline,
                "social is down, but a message on {channel:?} was not refused with Unavailable (heard: {heard}, \
                 refusals: {:?})",
                refusals.get(seen..)
            );
        }
    }
    for channel in [ChatChannel::Global, ChatChannel::Map] {
        let seen = speaker.view.social.chat_refusals.len();
        let heard = say(speaker, listener, &channel).await?;
        let refusals = speaker.view.social.chat_refusals.get(seen..);
        ensure!(
            heard && refusals == Some(&[]),
            "social is down, and a message on {channel:?} was {}; refusals: {refusals:?}",
            if heard { "heard" } else { "not heard" }
        );
    }
    println!("without social: party chat and whispers are refused, global and map chat are heard");
    Ok(())
}

/// Whether the listener hears it within a second.
async fn say(speaker: &mut Bot, listener: &mut Bot, channel: &ChatChannel) -> Result<bool> {
    let text = format!("said {}", random_name());
    speaker.social(&SocialRequest::Chat {
        channel: channel.clone(),
        text: text.clone(),
    })?;
    // Not more than one message per second is allowed for long.
    speaker.idle(Duration::from_millis(1100)).await?;
    listener.idle(Duration::from_millis(50)).await?;
    Ok(listener.view.social.chats.iter().any(|c| c.text == text))
}

/// Waits until party chat, which needs both services, and the party itself
/// are there again.
pub async fn works_again(speaker: &mut Bot, listener: &mut Bot) -> Result<()> {
    let start = Instant::now();
    loop {
        let states = speaker.view.social.states;
        let text = format!("again {}", random_name());
        speaker.social(&SocialRequest::Chat {
            channel: ChatChannel::Party,
            text: text.clone(),
        })?;
        speaker.social(&SocialRequest::Refresh)?;
        speaker.idle(Duration::from_millis(1100)).await?;
        listener.idle(Duration::from_millis(50)).await?;
        let heard = listener.view.social.chats.iter().any(|c| c.text == text);
        let social = &speaker.view.social;
        let party = social.state.as_ref().and_then(|s| s.party.as_ref());
        if heard && social.states > states && party.is_some_and(|p| p.members.len() == 2) {
            return Ok(());
        }
        if start.elapsed() > RECOVERY {
            bail!(
                "chat and social are back, but {} s later the message was {}, and the state is {:?}",
                RECOVERY.as_secs(),
                if heard { "heard" } else { "not heard" },
                social.state
            );
        }
    }
}
