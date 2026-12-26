//! `bots check social`: chat reaches exactly those it is meant for, and
//! friends, ignoring, parties and guilds do what they should. What a party
//! shares is checked by the numbers.

use std::time::Duration;

use anyhow::{ensure, Context, Result};
use protocol::{
    ChatChannel, ChatError, ChatScope, GameRequest, GroupView, MapId, SocialError, SocialNotice,
    SocialRequest, SocialState, Vec3,
};
use tokio::time::Instant;

use crate::audit;
use crate::backend::Backend;
use crate::bot::{random_name, Bot};
use crate::crew::HUNTING_MAP;
use crate::fighter::{play_frame, Fighter, Style};
use crate::seed::{newcomer_with, Seed};
use crate::view::WorldView;

/// Enough for a message to arrive that should not have been sent at all.
const STRAGGLERS: Duration = Duration::from_millis(300);
/// Each player may say 5 things in 5 s.
const BREATH: Duration = Duration::from_millis(1100);
/// Within 40 m of the first wolves, but out of their sight.
pub const NEAR_THE_WOLVES: Vec3 = Vec3 {
    x: 9.0,
    y: 0.0,
    z: 8.0,
};
/// More than 40 m from all of them, and out of sight of all others.
const FAR_FROM_THE_WOLVES: Vec3 = Vec3 {
    x: -30.0,
    y: 0.0,
    z: 2.0,
};
const KILLS: usize = 2;

const ANNA: usize = 0;
const BEN: usize = 1;
const CARA: usize = 2;
const DAN: usize = 3;
/// Belongs to nobody, and calls out after each message.
const EVE: usize = 4;
const ALL: [usize; 5] = [ANNA, BEN, CARA, DAN, EVE];

pub async fn run(backend: &'static Backend) -> Result<String> {
    ensure!(!backend.movement_only, "this check needs fighting");
    let mut bots = Vec::new();
    for number in ALL {
        // Cara and Dan are on the other map, on the other core.
        let away = (HUNTING_MAP, NEAR_THE_WOLVES);
        let seed = Seed {
            items: if number == ANNA {
                &[("bandit_saber", 1)]
            } else {
                &[]
            },
            place: [CARA, DAN].contains(&number).then_some(away),
            ..Seed::default()
        };
        let mut bot = newcomer_with(backend, seed).await?;
        introduce(&mut bot).await?;
        bots.push(bot);
    }
    let mut messages = 0;
    friends(&mut bots).await.context("friends")?;
    party(&mut bots).await.context("parties")?;
    let guild = guild(&mut bots).await.context("guilds")?;
    messages += channels(&mut bots, "town").await.context("chat")?;
    ignoring(&mut bots, &mut messages)
        .await
        .context("ignoring")?;
    refusals(&mut bots)
        .await
        .context("chat that must be refused")?;
    let shared = shared_experience(&mut bots)
        .await
        .context("experience of a party")?;
    // Everybody is on the hunting map now.
    let map = ChatChannel::Map;
    messages += say(&mut bots, BEN, map, ChatScope::Map, &ALL).await?;
    comes_back(&mut bots, &guild)
        .await
        .context("logging in again")?;
    goodbye(&mut bots).await.context("leaving")?;
    for bot in bots {
        bot.disconnect().await;
    }
    audit::check(&backend.database()?, &backend.data).await?;
    Ok(format!(
        "{messages} messages on 5 channels, each heard by exactly the right ones of 5 bots on 2 maps; {shared}"
    ))
}

/// The first request opens the social stream; its answer shows it works.
pub async fn introduce(bot: &mut Bot) -> Result<()> {
    let seen = bot.view.social.states;
    bot.social(&SocialRequest::Refresh)?;
    bot.wait_until("the first social state", |v| {
        (v.social.states > seen).then_some(())
    })
    .await
}

async fn until_state(
    bot: &mut Bot,
    what: &str,
    check: impl Fn(&SocialState) -> bool,
) -> Result<()> {
    let found = bot
        .wait_until(what, |view| {
            view.social.state.as_ref().filter(|s| check(s)).map(drop)
        })
        .await;
    let state = &bot.view.social.state;
    found.with_context(|| format!("the last state was {state:?}"))
}

/// Waits for a notice newer than `seen`.
async fn noticed(bot: &mut Bot, seen: usize, wanted: SocialNotice) -> Result<()> {
    bot.wait_until(&format!("the notice {wanted:?}"), |view| {
        let mut new = view.social.notices.iter().skip(seen);
        new.any(|n| *n == wanted).then_some(())
    })
    .await
}

/// The request must be refused with exactly this error.
async fn refused(bot: &mut Bot, request: SocialRequest, expected: SocialError) -> Result<()> {
    let seen = bot.view.social.failures.len();
    bot.social(&request)?;
    let error = bot
        .wait_until(&format!("the refusal of {request:?}"), |view| {
            view.social.failures.get(seen).copied()
        })
        .await?;
    ensure!(
        error == expected,
        "{request:?} was refused with {error:?} instead of {expected:?}"
    );
    Ok(())
}

fn members(group: &Option<GroupView>) -> Vec<&str> {
    let group = group.iter().flat_map(|g| &g.members);
    group.map(|m| m.name.as_str()).collect()
}

fn names(bots: &[Bot]) -> Vec<String> {
    bots.iter().map(|b| b.name.clone()).collect()
}

/// Two different bots at once.
fn two(bots: &mut [Bot], a: usize, b: usize) -> Result<(&mut Bot, &mut Bot)> {
    let [a, b] = bots.get_disjoint_mut([a, b])?;
    Ok((a, b))
}

// -------------------------------------------------------------------- chat

fn times_heard(view: &WorldView, wanted: &str) -> usize {
    view.social
        .chats
        .iter()
        .filter(|c| c.text == wanted)
        .count()
}

/// One bot says something new; exactly `hearers` must hear it, once, with
/// this scope. Returns 1 for counting.
async fn say(
    bots: &mut [Bot],
    from: usize,
    channel: ChatChannel,
    scope: ChatScope,
    hearers: &[usize],
) -> Result<usize> {
    let text = format!("said {}", random_name());
    let speaker = names(bots).swap_remove(from);
    let what = format!("{speaker} on {channel:?}");
    if let Some(bot) = bots.get(from) {
        bot.social(&SocialRequest::Chat {
            channel,
            text: text.clone(),
        })?;
    }
    for hearer in hearers {
        let bot = bots.get_mut(*hearer).context("no such bot")?;
        let heard = bot
            .wait_until(&what, |view| {
                view.social.chats.iter().find(|c| c.text == text).cloned()
            })
            .await?;
        // A whisper confirms itself to its sender with another scope.
        let confirmed = matches!(heard.scope, ChatScope::WhisperTo { .. }) && *hearer == from;
        ensure!(
            heard.from == speaker && (heard.scope == scope || confirmed),
            "{what}: arrived as {heard:?}"
        );
    }
    // Whoever else gets it has it before the next call of Eve.
    tokio::time::sleep(STRAGGLERS).await;
    let call = format!("called {}", random_name());
    if let Some(eve) = bots.get(EVE) {
        eve.social(&SocialRequest::Chat {
            channel: ChatChannel::Global,
            text: call.clone(),
        })?;
    }
    for (number, bot) in bots.iter_mut().enumerate() {
        bot.wait_until("a global message", |v| {
            (times_heard(v, &call) > 0).then_some(())
        })
        .await?;
        let times = times_heard(&bot.view, &text);
        let expected = usize::from(hearers.contains(&number));
        ensure!(
            times == expected,
            "{what}: bot {number} heard it {times} times instead of {expected}"
        );
    }
    tokio::time::sleep(BREATH).await;
    Ok(1)
}

/// Anna and Ben are in town with Eve, Cara and Dan are not. Anna and Cara
/// are a party; Anna, Ben and Dan are a guild.
async fn channels(bots: &mut [Bot], map: &str) -> Result<usize> {
    for number in [ANNA, BEN, EVE] {
        let bot = bots.get(number).context("no such bot")?;
        let at = bot.map()?.key.as_str();
        ensure!(at == map, "bot {number} is on {at}");
    }
    let to = names(bots).swap_remove(CARA);
    let whisper = ChatChannel::Whisper { to };
    let mut said = 0;
    said += say(bots, ANNA, ChatChannel::Global, ChatScope::Global, &ALL).await?;
    said += say(bots, DAN, ChatChannel::Global, ChatScope::Global, &ALL).await?;
    said += say(
        bots,
        ANNA,
        ChatChannel::Map,
        ChatScope::Map,
        &[ANNA, BEN, EVE],
    )
    .await?;
    said += say(bots, CARA, ChatChannel::Map, ChatScope::Map, &[CARA, DAN]).await?;
    said += say(
        bots,
        ANNA,
        ChatChannel::Party,
        ChatScope::Party,
        &[ANNA, CARA],
    )
    .await?;
    said += say(
        bots,
        CARA,
        ChatChannel::Party,
        ChatScope::Party,
        &[ANNA, CARA],
    )
    .await?;
    said += say(
        bots,
        DAN,
        ChatChannel::Guild,
        ChatScope::Guild,
        &[ANNA, BEN, DAN],
    )
    .await?;
    said += say(bots, BEN, whisper, ChatScope::Whisper, &[BEN, CARA]).await?;
    println!(
        "global, map, party, guild and whisper: {said} messages reached exactly the right bots"
    );
    Ok(said)
}

pub async fn chat_refused(
    bot: &mut Bot,
    channel: ChatChannel,
    text: &str,
    expected: ChatError,
) -> Result<()> {
    let seen = bot.view.social.chat_refusals.len();
    let what = format!("{channel:?}");
    bot.social(&SocialRequest::Chat {
        channel,
        text: text.into(),
    })?;
    let error = bot
        .wait_until("the refusal of a chat message", |view| {
            view.social.chat_refusals.get(seen).copied()
        })
        .await?;
    ensure!(
        error == expected,
        "{text:?} on {what} was refused with {error:?} instead of {expected:?}"
    );
    tokio::time::sleep(BREATH).await;
    Ok(())
}

async fn refusals(bots: &mut [Bot]) -> Result<()> {
    let nobody = ChatChannel::Whisper { to: random_name() };
    let (eve, dan) = two(bots, EVE, DAN)?;
    chat_refused(eve, ChatChannel::Party, "hello", ChatError::NotInParty).await?;
    chat_refused(eve, ChatChannel::Guild, "hello", ChatError::NotInGuild).await?;
    chat_refused(eve, nobody, "hello", ChatError::NoSuchPlayer).await?;
    chat_refused(eve, ChatChannel::Global, "", ChatError::InvalidText).await?;
    chat_refused(eve, ChatChannel::Global, "a\nb", ChatError::InvalidText).await?;
    let long = "x".repeat(protocol::MAX_CHAT_LEN + 1);
    chat_refused(eve, ChatChannel::Global, &long, ChatError::InvalidText).await?;

    tokio::time::sleep(Duration::from_secs(5)).await;
    let seen = eve.view.social.chat_refusals.len();
    let burst = format!("burst {}", random_name());
    for _ in 0..8 {
        eve.social(&SocialRequest::Chat {
            channel: ChatChannel::Global,
            text: burst.clone(),
        })?;
    }
    eve.wait_until("three of eight messages at once to be refused", |view| {
        (view.social.chat_refusals.len() >= seen + 3).then_some(())
    })
    .await?;
    dan.wait_until("the rest of them", |v| {
        (times_heard(v, &burst) >= 5).then_some(())
    })
    .await?;
    tokio::time::sleep(STRAGGLERS).await;
    dan.ping().await?;
    let refusals = eve
        .view
        .social
        .chat_refusals
        .get(seen..)
        .unwrap_or_default();
    ensure!(
        times_heard(&dan.view, &burst) == 5
            && refusals.iter().all(|r| *r == ChatError::RateLimited),
        "of 8 messages at once, {} arrived and these were refused: {refusals:?}",
        times_heard(&dan.view, &burst)
    );
    println!("wrong channels, unknown players, bad texts and the 6th message in 5 s are refused");
    Ok(())
}

async fn ignoring(bots: &mut [Bot], messages: &mut usize) -> Result<()> {
    let name = names(bots);
    let (anna, ben) = two(bots, ANNA, BEN)?;
    ben.social(&SocialRequest::IgnoreAdd {
        name: anna.name.clone(),
    })?;
    until_state(ben, "Anna on the ignore list", |s| {
        s.ignores == [anna.name.clone()]
    })
    .await?;
    let to = ben.name.clone();
    chat_refused(
        anna,
        ChatChannel::Whisper { to },
        "psst",
        ChatError::NoSuchPlayer,
    )
    .await?;
    *messages += say(
        bots,
        ANNA,
        ChatChannel::Global,
        ChatScope::Global,
        &[ANNA, CARA, DAN, EVE],
    )
    .await?;
    *messages += say(bots, ANNA, ChatChannel::Map, ChatScope::Map, &[ANNA, EVE]).await?;
    *messages += say(
        bots,
        ANNA,
        ChatChannel::Guild,
        ChatScope::Guild,
        &[ANNA, DAN],
    )
    .await?;
    // The other way round still works.
    *messages += say(bots, BEN, ChatChannel::Global, ChatScope::Global, &ALL).await?;
    let ben = bots.get_mut(BEN).context("no such bot")?;
    let anna = name.into_iter().next().unwrap_or_default();
    ben.social(&SocialRequest::IgnoreRemove { name: anna })?;
    until_state(ben, "an empty ignore list", |s| s.ignores.is_empty()).await?;
    // Global chat does not wait for those whose ignore list has just changed:
    // until chat has read it again, they miss messages.
    tokio::time::sleep(STRAGGLERS).await;
    *messages += say(bots, ANNA, ChatChannel::Global, ChatScope::Global, &ALL).await?;
    println!("an ignored player is not heard on any channel, and heard again afterwards");
    Ok(())
}

// ----------------------------------------------------------------- friends

async fn friends(bots: &mut [Bot]) -> Result<()> {
    let (anna, ben) = two(bots, ANNA, BEN)?;
    let backend = anna.backend();
    let (town, hunting_map) = (backend.map_id("town")?, backend.map_id(HUNTING_MAP)?);
    let name = ben.name.clone();
    let shows = |online: bool, map: Option<MapId>| {
        let name = name.clone();
        move |s: &SocialState| {
            let [friend] = s.friends.as_slice() else {
                return false;
            };
            friend.name == name && friend.online == online && friend.map == map
        }
    };
    anna.social(&SocialRequest::FriendAdd { name: name.clone() })?;
    until_state(anna, "a friend in town", shows(true, Some(town))).await?;
    let again = SocialRequest::FriendAdd { name: name.clone() };
    refused(anna, again, SocialError::AlreadyListed).await?;
    let own = SocialRequest::FriendAdd {
        name: anna.name.clone(),
    };
    refused(anna, own, SocialError::SelfTarget).await?;
    let unknown = SocialRequest::FriendAdd {
        name: random_name(),
    };
    refused(anna, unknown, SocialError::NoSuchPlayer).await?;

    ben.travel(HUNTING_MAP).await?;
    until_state(
        anna,
        "the friend on the other map",
        shows(true, Some(hunting_map)),
    )
    .await?;
    let seen = anna.view.social.notices.len();
    ben.leave_world().await?;
    noticed(
        anna,
        seen,
        SocialNotice::FriendOffline { name: name.clone() },
    )
    .await?;
    until_state(anna, "the friend offline", shows(false, None)).await?;
    let seen = anna.view.social.notices.len();
    ben.enter_world().await?;
    noticed(
        anna,
        seen,
        SocialNotice::FriendOnline { name: name.clone() },
    )
    .await?;
    until_state(anna, "the friend back", shows(true, Some(hunting_map))).await?;
    ben.travel("town").await?;
    until_state(anna, "the friend back in town", shows(true, Some(town))).await?;
    anna.social(&SocialRequest::FriendRemove { name: name.clone() })?;
    until_state(anna, "no friends", |s| s.friends.is_empty()).await?;
    println!("friends: added, seen changing maps, leaving and coming back, removed");
    Ok(())
}

// ----------------------------------------------------------------- parties

/// One bot invites another, who accepts; both see the party.
pub async fn join_party(leader: &mut Bot, other: &mut Bot) -> Result<()> {
    let seen = other.view.social.party_invites.len();
    let (from, name) = (leader.name.clone(), other.name.clone());
    leader.social(&SocialRequest::PartyInvite { name: name.clone() })?;
    let inviter = other
        .wait_until("an invitation to a party", |view| {
            view.social.party_invites.get(seen).cloned()
        })
        .await?;
    ensure!(inviter == from, "{inviter} invited instead of {from}");
    other.social(&SocialRequest::PartyAccept { from: from.clone() })?;
    for bot in [leader, other] {
        until_state(bot, "the party", |s| {
            let members = members(&s.party);
            members.contains(&from.as_str()) && members.contains(&name.as_str())
        })
        .await?;
    }
    Ok(())
}

async fn party(bots: &mut [Bot]) -> Result<()> {
    let (anna, dan) = two(bots, ANNA, DAN)?;
    let seen = anna.view.social.notices.len();
    anna.social(&SocialRequest::PartyInvite {
        name: dan.name.clone(),
    })?;
    dan.wait_until("an invitation to a party", |v| {
        v.social.party_invites.first().map(drop)
    })
    .await?;
    dan.social(&SocialRequest::PartyDecline {
        from: anna.name.clone(),
    })?;
    let declined = SocialNotice::PartyInviteDeclined {
        name: dan.name.clone(),
    };
    noticed(anna, seen, declined).await?;

    let (anna, cara) = two(bots, ANNA, CARA)?;
    let seen = anna.view.social.notices.len();
    join_party(anna, cara).await?;
    noticed(
        anna,
        seen,
        SocialNotice::PartyJoined {
            name: cara.name.clone(),
        },
    )
    .await?;
    // Both know where the other is, across the maps.
    let place = |s: &SocialState, name: &str| {
        let members = s.party.iter().flat_map(|p| &p.members);
        members
            .into_iter()
            .find(|m| m.name == name)
            .and_then(|m| m.map)
    };
    let backend = anna.backend();
    let (town, hunting_map) = (backend.map_id("town")?, backend.map_id(HUNTING_MAP)?);
    let (a, c) = (anna.name.clone(), cara.name.clone());
    until_state(cara, "Anna in town", |s| place(s, &a) == Some(town)).await?;
    until_state(anna, "Cara on the other map", |s| {
        place(s, &c) == Some(hunting_map)
    })
    .await?;

    let (anna, eve) = two(bots, ANNA, EVE)?;
    join_party(anna, eve).await?;
    let (anna, eve_name) = (anna.name.clone(), eve.name.clone());
    let (cara, eve) = two(bots, CARA, EVE)?;
    until_state(cara, "a party of three", |s| members(&s.party).len() == 3).await?;
    let kick = |name: &str| SocialRequest::PartyKick { name: name.into() };
    refused(cara, kick(&eve.name), SocialError::NotLeader).await?;
    let seen = eve.view.social.notices.len();
    let leader = bots.get(ANNA).context("no such bot")?;
    leader.social(&kick(&eve_name))?;
    let (cara, eve) = two(bots, CARA, EVE)?;
    noticed(eve, seen, SocialNotice::PartyKicked { name: eve_name }).await?;
    until_state(eve, "no party", |s| s.party.is_none()).await?;
    until_state(cara, "a party of two", |s| {
        members(&s.party).len() == 2 && s.party.as_ref().is_some_and(|p| p.leader == anna)
    })
    .await?;
    refused(eve, SocialRequest::PartyLeave, SocialError::NotInParty).await?;
    println!("parties: declined, joined, only the leader kicks, kicked");
    Ok(())
}

/// Hunts wolves, and whatever attacks it, until there have been `count` more rewards. Nobody else hunts
/// with the bot, but they may stand around.
pub async fn hunt(hunter: &mut Bot, count: usize) -> Result<()> {
    let style = Style {
        keep_items: true,
        ..Style::default()
    };
    let mut fighter = Fighter::at_spawner(&hunter.backend().data, 0, style);
    let goal = hunter.view.rewards.len() + count;
    let deadline = Instant::now() + Duration::from_secs(180);
    while hunter.view.rewards.len() < goal {
        ensure!(
            Instant::now() < deadline,
            "{} was not rewarded for {count} kills in three minutes, only for {}; stuck {} times, now {:?}; {:?}",
            hunter.name,
            hunter.view.rewards.len() + count - goal,
            fighter.times_stuck,
            hunter.me()?,
            hunter.view.counters
        );
        play_frame(hunter, &mut fighter).await?;
    }
    hunter.request(GameRequest::StopAttack)
}

/// What each member gets for each type of monster, by the rules in the data.
/// The numbers for parties of one, two and three have none in common, so an
/// amount tells how many shared.
pub fn shares(backend: &Backend, members: u32) -> Vec<u32> {
    // docs/core-behaviour.md: 10 % more for each further member, then split.
    let share = |xp: u32| (xp * (9 + members) / 10 / members).max(1);
    let monsters = backend.data.monsters.iter();
    monsters.map(|m| share(m.xp)).collect()
}

async fn shared_experience(bots: &mut [Bot]) -> Result<String> {
    let backend = bots.first().context("no bots")?.backend();
    for bot in bots.iter_mut() {
        bot.travel(HUNTING_MAP).await?;
        bot.go_to(NEAR_THE_WOLVES, 3.0).await?;
    }
    let mut found = Vec::new();
    let mut hunt = async |bots: &mut [Bot], what: &str, sharing: &[usize]| {
        let before: Vec<usize> = bots.iter().map(|b| b.view.rewards.len()).collect();
        hunt(bots.get_mut(ANNA).context("no such bot")?, KILLS).await?;
        for bot in bots.iter_mut() {
            bot.idle(STRAGGLERS).await?;
        }
        let new = bots.iter().zip(before);
        let new: Vec<&[u32]> = new
            .map(|(b, seen)| b.view.rewards.get(seen..).unwrap_or_default())
            .collect();
        let hers = new.first().copied().unwrap_or_default();
        let right = shares(backend, u32::try_from(sharing.len())?);
        ensure!(
            hers.len() >= KILLS && hers.iter().all(|xp| right.contains(xp)),
            "{what}: Anna got {hers:?} for her kills, but each must be one of {right:?}"
        );
        for (number, got) in new.iter().enumerate() {
            let expected: &[u32] = if sharing.contains(&number) { hers } else { &[] };
            ensure!(
                *got == expected,
                "{what}: bot {number} got {got:?} instead of {expected:?}"
            );
        }
        found.push(format!("{what} {hers:?}"));
        Ok::<_, anyhow::Error>(())
    };
    hunt(bots, "two near", &[ANNA, CARA]).await?;
    let (anna, eve) = two(bots, ANNA, EVE)?;
    join_party(anna, eve).await?;
    hunt(bots, "three near", &[ANNA, CARA, EVE]).await?;
    let cara = bots.get_mut(CARA).context("no such bot")?;
    cara.go_to(FAR_FROM_THE_WOLVES, 1.0).await?;
    hunt(bots, "one of three too far away", &[ANNA, EVE]).await?;
    let eve = bots.get_mut(EVE).context("no such bot")?;
    eve.travel("town").await?;
    hunt(bots, "another on the other map", &[ANNA]).await?;
    let eve = bots.get_mut(EVE).context("no such bot")?;
    eve.social(&SocialRequest::PartyLeave)?;
    until_state(eve, "no party", |s| s.party.is_none()).await?;
    eve.travel(HUNTING_MAP).await?;
    let found = format!(
        "experience for each kill, the same for all who share: {}",
        found.join("; ")
    );
    println!("{found}");
    Ok(found)
}

// ------------------------------------------------------------------ guilds

async fn guild(bots: &mut [Bot]) -> Result<String> {
    let guild = random_name();
    let create = SocialRequest::GuildCreate {
        name: guild.clone(),
    };
    let (anna, eve) = two(bots, ANNA, EVE)?;
    let founder = anna.name.clone();
    let seen = anna.view.social.notices.len();
    refused(
        anna,
        SocialRequest::GuildCreate { name: "x".into() },
        SocialError::InvalidName,
    )
    .await?;
    anna.social(&create)?;
    noticed(
        anna,
        seen,
        SocialNotice::GuildJoined {
            name: anna.name.clone(),
        },
    )
    .await?;
    until_state(anna, "the new guild", |s| {
        s.guild
            .as_ref()
            .is_some_and(|g| g.name == guild && g.leader == founder)
    })
    .await?;
    refused(
        anna,
        SocialRequest::GuildCreate {
            name: random_name(),
        },
        SocialError::AlreadyInGuild,
    )
    .await?;
    refused(eve, create, SocialError::NameTaken).await?;
    for (number, joins) in [(EVE, false), (BEN, true), (DAN, true), (CARA, true)] {
        let (anna, other) = two(bots, ANNA, number)?;
        let seen = anna.view.social.notices.len();
        anna.social(&SocialRequest::GuildInvite {
            name: other.name.clone(),
        })?;
        let invite = other
            .wait_until("an invitation to a guild", |v| {
                v.social.guild_invites.first().cloned()
            })
            .await?;
        ensure!(
            invite == (guild.clone(), anna.name.clone()),
            "the invitation says {invite:?}"
        );
        let (name, guild) = (other.name.clone(), guild.clone());
        let news = if joins {
            other.social(&SocialRequest::GuildAccept { guild })?;
            until_state(other, "the guild", |s| {
                members(&s.guild).contains(&name.as_str())
            })
            .await?;
            SocialNotice::GuildJoined { name }
        } else {
            other.social(&SocialRequest::GuildDecline { guild })?;
            SocialNotice::GuildInviteDeclined { name }
        };
        noticed(anna, seen, news).await?;
    }
    let (ben, cara) = two(bots, BEN, CARA)?;
    let name = cara.name.clone();
    let kick = SocialRequest::GuildKick { name: name.clone() };
    refused(ben, kick.clone(), SocialError::NotLeader).await?;
    let seen = ben.view.social.notices.len();
    bots.get(ANNA).context("no such bot")?.social(&kick)?;
    let (ben, cara) = two(bots, BEN, CARA)?;
    noticed(ben, seen, SocialNotice::GuildKicked { name }).await?;
    until_state(cara, "no guild", |s| s.guild.is_none()).await?;
    until_state(ben, "a guild of three", |s| members(&s.guild).len() == 3).await?;
    println!("guilds: created, declined, joined, only the leader kicks, kicked");
    Ok(guild)
}

/// Guild and party last while a member is away.
async fn comes_back(bots: &mut [Bot], guild: &str) -> Result<()> {
    let (anna, ben) = two(bots, ANNA, BEN)?;
    let (a, b) = (anna.name.clone(), ben.name.clone());
    let online = |s: &SocialState, group: fn(&SocialState) -> &Option<GroupView>, name: &str| {
        let members = group(s).iter().flat_map(|g| &g.members);
        members
            .into_iter()
            .find(|m| m.name == name)
            .map(|m| m.online)
    };
    anna.leave_world().await?;
    until_state(ben, "Anna away, but in the guild", |s| {
        online(s, |s| &s.guild, &a) == Some(false)
    })
    .await?;
    anna.enter_world().await?;
    introduce(anna).await?;
    until_state(anna, "guild and party as before", |s| {
        s.guild.as_ref().is_some_and(|g| g.name == guild)
            && online(s, |s| &s.guild, &b) == Some(true)
            && members(&s.party).len() == 2
    })
    .await?;
    until_state(ben, "Anna back", |s| {
        online(s, |s| &s.guild, &a) == Some(true)
    })
    .await?;
    println!("party and guild are still there after logging in again");
    Ok(())
}

async fn goodbye(bots: &mut [Bot]) -> Result<()> {
    let (anna, cara) = two(bots, ANNA, CARA)?;
    let name = anna.name.clone();
    let seen = cara.view.social.notices.len();
    anna.social(&SocialRequest::PartyLeave)?;
    noticed(cara, seen, SocialNotice::PartyLeft { name: name.clone() }).await?;
    noticed(cara, seen, SocialNotice::PartyDisbanded).await?;
    for bot in [&mut *anna, cara] {
        until_state(bot, "no party", |s| s.party.is_none()).await?;
    }
    anna.social(&SocialRequest::GuildLeave)?;
    until_state(anna, "no guild", |s| s.guild.is_none()).await?;
    let (ben, dan) = two(bots, BEN, DAN)?;
    noticed(ben, 0, SocialNotice::GuildLeft { name: name.clone() }).await?;
    until_state(ben, "a guild with a new leader", |s| {
        s.guild
            .as_ref()
            .is_some_and(|g| g.leader != name && g.members.len() == 2)
    })
    .await?;
    for bot in [dan, ben] {
        bot.social(&SocialRequest::GuildLeave)?;
        until_state(bot, "no guild", |s| s.guild.is_none()).await?;
    }
    println!("leaving: the party dissolves, the guild gets a new leader, then ends");
    Ok(())
}
