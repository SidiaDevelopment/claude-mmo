//! Several bots playing in the background while a check does something to the
//! backend. Each keeps a public log of what happened to it.

use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, SystemTime};

use anyhow::{anyhow, bail, ensure, Context, Result};
use collision::distance;
use protocol::{ItemView, Vec3};
use tokio::sync::watch;
use tokio::task::{JoinHandle, JoinSet};
use tokio::time::Instant;

use crate::backend::Backend;
use crate::belongings::Belongings;
use crate::bot::{is_closed, is_temporary, Bot, Interruption};
use crate::fighter::{play_frame, Fighter, Style};
use crate::view::Counters;

/// How many accounts log in at the same time: hashing passwords is meant to
/// be slow, and the login service refuses work beyond its capacity.
const LOGINS_AT_ONCE: usize = 4;

/// The instructions for a crew. Members look at them every frame.
#[derive(Debug, Clone, Copy)]
pub struct Orders {
    pub style: Style,
    /// Whether interrupted members may go back into the world now.
    pub may_return: bool,
    pub stop: bool,
}

/// What a member was thrown out by, and what it knew then.
#[derive(Debug, Clone)]
pub struct Incident {
    pub why: Interruption,
    /// Whether the connection to the gateway survived.
    pub still_connected: bool,
    pub belongings: Belongings,
    pub position: Vec3,
}

/// What a member found when it entered the world again.
#[derive(Debug, Clone)]
pub struct Return {
    pub items: Vec<ItemView>,
    pub position: Vec3,
}

#[derive(Debug, Default, Clone)]
pub struct Log {
    pub incidents: Vec<Incident>,
    pub returns: Vec<Return>,
    pub counters: Counters,
    pub times_stuck: u32,
    pub rtt: Duration,
    pub connection: String,
    /// Longest time between two frames of the bot itself. If this is as long
    /// as a silence, the bot may have been held up, not the server.
    pub longest_frame: Duration,
    /// Metres walked according to the server.
    pub walked: f32,
    /// Since when it has neither moved a metre nor hit, looted or respawned.
    pub idle_since: Option<Instant>,
    pub longest_idle: Duration,
    /// Own loot on the ground, in view.
    pub loot_waiting: usize,
}

pub struct Member {
    pub name: String,
    pub character: uuid::Uuid,
    log: Arc<Mutex<Log>>,
    task: JoinHandle<Result<Bot>>,
}

impl Member {
    pub fn log(&self) -> MutexGuard<'_, Log> {
        self.log.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// Otherwise the bots of a failed check would play on during the next ones.
impl Drop for Member {
    fn drop(&mut self) {
        self.task.abort();
    }
}

pub struct Crew {
    pub members: Vec<Member>,
    orders: watch::Sender<Orders>,
}

impl Crew {
    pub fn new(style: Style) -> Self {
        let orders = Orders {
            style,
            may_return: true,
            stop: false,
        };
        Self {
            members: Vec::new(),
            orders: watch::Sender::new(orders),
        }
    }

    /// `count` new players spread over the spawners of the map.
    pub async fn assemble(backend: &'static Backend, count: usize, style: Style) -> Result<Self> {
        let mut crew = Self::new(Style {
            peaceful: style.peaceful || backend.movement_only,
            ..style
        });
        let mut joining = JoinSet::new();
        for started in 0..count {
            if started >= LOGINS_AT_ONCE {
                if let Some(joined) = joining.join_next().await {
                    // Plays at once, while the others are still on their way.
                    crew.add(joined.context("a bot crashed")??)?;
                }
            }
            joining.spawn(Bot::newcomer(backend));
        }
        while let Some(joined) = joining.join_next().await {
            crew.add(joined.context("a bot crashed")??)?;
        }
        Ok(crew)
    }

    /// Takes over a bot that is in the world.
    pub fn add(&mut self, bot: Bot) -> Result<()> {
        let style = self.orders.borrow().style;
        let number = self.members.len();
        let fighter = Fighter::at_spawner(&bot.backend().data, &bot.me()?.map, number, style);
        self.employ(bot, fighter)
    }

    /// Takes over a bot that shall stay around `home`.
    pub fn add_at(&mut self, bot: Bot, home: Vec3) -> Result<()> {
        let style = self.orders.borrow().style;
        self.employ(bot, Fighter::new(home, style))
    }

    fn employ(&mut self, bot: Bot, fighter: Fighter) -> Result<()> {
        let log = Arc::new(Mutex::new(Log::default()));
        let (name, character) = (bot.name.clone(), bot.character_id()?);
        let task = tokio::spawn(live(bot, fighter, self.orders.subscribe(), log.clone()));
        self.members.push(Member {
            name,
            character,
            log,
            task,
        });
        Ok(())
    }

    pub fn order(&self, change: impl FnOnce(&mut Orders)) {
        self.orders.send_modify(change);
    }

    pub fn logs(&self) -> Vec<Log> {
        self.members.iter().map(|m| m.log().clone()).collect()
    }

    pub fn total(&self, count: impl Fn(&Log) -> u32) -> u32 {
        self.members.iter().map(|m| count(&m.log())).sum()
    }

    /// Fails if a member has given up for good.
    pub async fn ensure_alive(&mut self) -> Result<()> {
        for member in &mut self.members {
            if member.task.is_finished() {
                let result = (&mut member.task).await.context("a bot crashed")?;
                return Err(match result {
                    Ok(_) => anyhow!("{} stopped early", member.name),
                    Err(error) => error,
                });
            }
        }
        Ok(())
    }

    /// Waits until `check` holds for every member.
    pub async fn wait_all(
        &mut self,
        what: &str,
        limit: Duration,
        check: impl Fn(&Log) -> bool,
    ) -> Result<Duration> {
        let start = Instant::now();
        loop {
            self.ensure_alive().await?;
            let waiting: Vec<&str> = self
                .members
                .iter()
                .filter(|m| !check(&m.log()))
                .map(|m| m.name.as_str())
                .collect();
            if waiting.is_empty() {
                return Ok(start.elapsed());
            }
            if start.elapsed() > limit {
                let total = self.members.len();
                bail!(
                    "{} of {total} bots did not manage in {} s: {what}",
                    waiting.len(),
                    limit.as_secs()
                );
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    }

    pub fn reset_silence(&self) {
        for member in &self.members {
            // The member copies its own counters every frame, so it has to
            // reset them itself; the mark tells it to.
            member.log().counters.longest_silence = Duration::MAX;
        }
    }

    /// Fails if a member was interrupted, or did not hear from the server for
    /// longer than `limit`.
    pub fn ensure_undisturbed(&self, incidents_before: usize, limit: Duration) -> Result<Duration> {
        let mut longest = Duration::ZERO;
        let mut silent = Vec::new();
        for member in &self.members {
            let log = member.log();
            if let Some(incident) = log.incidents.get(incidents_before) {
                bail!("{} was disturbed: {}", member.name, incident.why);
            }
            let silence = log.counters.longest_silence;
            if silence != Duration::MAX {
                longest = longest.max(silence);
                if silence > limit {
                    silent.push(format!(
                        "  {}: {} ms until {}; its own longest frame {} ms; {}",
                        member.name,
                        silence.as_millis(),
                        time_of_day(log.counters.silence_ended),
                        log.longest_frame.as_millis(),
                        log.connection
                    ));
                }
            }
        }
        ensure!(
            silent.is_empty(),
            "a bot heard nothing from the server for {} ms; {} of {} bots were silent too long:\n{}",
            longest.as_millis(),
            silent.len(),
            self.members.len(),
            silent.join("\n")
        );
        Ok(longest)
    }

    /// Stops playing and returns the bots, still connected.
    pub async fn dismiss(mut self) -> Result<Vec<Bot>> {
        self.order(|o| o.stop = true);
        let mut bots = Vec::new();
        for mut member in std::mem::take(&mut self.members) {
            bots.push((&mut member.task).await.context("a bot crashed")??);
        }
        Ok(bots)
    }
}

/// Hours, minutes and seconds in UTC, as in the logs of the services.
fn time_of_day(at: Option<SystemTime>) -> String {
    let Some(since) = at.and_then(|t| t.duration_since(SystemTime::UNIX_EPOCH).ok()) else {
        return "?".into();
    };
    let s = since.as_secs() % 86400;
    format!(
        "{:02}:{:02}:{:02}.{:03}",
        s / 3600,
        s / 60 % 60,
        s % 60,
        since.subsec_millis()
    )
}

/// The life of one member. Ends with an error only for things that must not
/// happen; interruptions are logged and followed by a return to the world.
async fn live(
    mut bot: Bot,
    mut fighter: Fighter,
    mut orders: watch::Receiver<Orders>,
    log: Arc<Mutex<Log>>,
) -> Result<Bot> {
    let log = || log.lock().unwrap_or_else(PoisonError::into_inner);
    let mut last_position = bot.position()?;
    let mut last_deeds = 0;
    let mut anchor = last_position;
    log().idle_since = Some(Instant::now());
    loop {
        let now = *orders.borrow();
        if now.stop {
            return Ok(bot);
        }
        fighter.style = now.style;
        // Kept because an interruption clears them.
        let position = bot.me()?.position;
        let frame = Instant::now();
        let result = play_frame(&mut bot, &mut fighter).await;
        let frame = frame.elapsed();
        if let Err(error) = result {
            let why = match error.downcast_ref::<Interruption>() {
                Some(why) if is_temporary(&error) => why.clone(),
                // The connection can end between two events. Sending may
                // even notice before the reason is known.
                None if bot.session.close_reason().is_some() || is_closed(&error) => {
                    Interruption::Closed(bot.wait_closed(Duration::from_secs(5)).await?)
                }
                _ => return Err(error),
            };
            {
                let still_connected = bot.session.close_reason().is_none();
                let belongings = bot.belongings.clone();
                let mut log = log();
                log.incidents.push(Incident {
                    why,
                    still_connected,
                    belongings,
                    position,
                });
            }
            while !orders.borrow_and_update().may_return {
                if orders.changed().await.is_err() {
                    return Ok(bot);
                }
            }
            bot.recover(Duration::from_secs(90)).await?;
            fighter.entered_world();
            last_position = bot.position()?;
            let mut log = log();
            let items = bot.belongings.items.values().cloned().collect();
            log.returns.push(Return {
                items,
                position: last_position,
            });
            continue;
        }

        let mut log = log();
        if log.counters.longest_silence == Duration::MAX {
            bot.view.counters.longest_silence = Duration::ZERO;
            log.longest_frame = Duration::ZERO;
        }
        let Some(me) = &bot.view.me else { continue };
        let moved = distance(last_position, me.position);
        if moved < 3.0 {
            log.walked += moved; // Longer jumps are respawns.
        }
        last_position = me.position;
        let c = &bot.view.counters;
        let deeds = c.hits_dealt + c.items_looted + c.respawns + c.hits_taken;
        let idle = log
            .idle_since
            .map(|since| since.elapsed())
            .unwrap_or_default();
        log.longest_idle = log.longest_idle.max(idle);
        if deeds != last_deeds || distance(anchor, me.position) > 1.0 {
            last_deeds = deeds;
            anchor = me.position;
            log.idle_since = Some(Instant::now());
        }
        log.counters = c.clone();
        log.times_stuck = fighter.times_stuck;
        log.rtt = bot.rtt();
        log.connection = bot.connection_state();
        log.longest_frame = log.longest_frame.max(frame);
        log.loot_waiting = bot.loot_in_view();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn a_crew_nobody_needs_any_more_stops_playing() {
        let mut crew = Crew::new(Style::default());
        let (playing, stopped) = tokio::sync::oneshot::channel::<()>();
        crew.members.push(Member {
            name: "a".into(),
            character: uuid::Uuid::nil(),
            log: Arc::default(),
            task: tokio::spawn(async move {
                let _playing = playing;
                std::future::pending().await
            }),
        });
        drop(crew);
        let ended = tokio::time::timeout(Duration::from_secs(5), stopped).await;
        assert!(ended.expect("still playing").is_err());
    }
}
