//! Conversations and quests: how a bot finds the people of a map, talks to
//! them, and sees how its quests stand.

use std::time::Duration;

use anyhow::{bail, Context, Result};
use collision::distance;
use gamedata::{Person, Spot, Stay};
use protocol::{EntityId, EntityKind, GameRequest, QuestPhase, StoryId, TALK_RANGE};
use tokio::time::Instant;

use crate::bot::{Bot, FRAME};
use crate::view::{Quest, Said};

/// An answer takes less than this. Requests that do not fit get none.
const PATIENCE: Duration = Duration::from_secs(3);
/// How long to look around at a place where somebody should be.
const LOOK: Duration = Duration::from_secs(6);
/// Ends a conversation that goes round in circles.
const MAX_ANSWERS: usize = 40;

/// Talks to one of the people of this map until the conversation is over.
/// `picks` are parts of the options to choose, in this order. Topics that
/// are not offered, because there is only one, are skipped. Returns all that
/// was said; how the quest stands afterwards shows whether it went well.
pub async fn talk_with(bot: &mut Bot, person: &str, picks: &[&str]) -> Result<Vec<String>> {
    let mut answer = begin(bot, person).await?;
    let mut picks = picks.iter();
    let mut lines = Vec::new();
    for _ in 0..MAX_ANSWERS {
        let request = match answer {
            Said::Line(text) => {
                lines.push(text);
                GameRequest::TalkContinue
            }
            Said::Options(options) => {
                let chosen = picks
                    .by_ref()
                    .find_map(|pick| options.iter().position(|o| o.contains(pick)));
                let chosen = chosen
                    .with_context(|| format!("{person} offers only {options:?} after {lines:?}"))?;
                let option = u8::try_from(chosen)?;
                GameRequest::TalkChoose { option }
            }
            Said::Ended => return Ok(lines),
        };
        let heard = bot.view.said.len();
        bot.request(request)?;
        answer = next_answer(bot, heard)
            .await?
            .with_context(|| format!("{person} fell silent after {lines:?}"))?;
    }
    bail!("{person} never stops talking: {lines:?}")
}

/// Goes to somebody and speaks to them, again if they walked away meanwhile.
async fn begin(bot: &mut Bot, person: &str) -> Result<Said> {
    for _ in 0..5 {
        let target = find(bot, person).await?;
        let heard = bot.view.said.len();
        bot.request(GameRequest::Talk { target })?;
        if let Some(answer) = next_answer(bot, heard).await? {
            return Ok(answer);
        }
    }
    bail!("{person} does not answer")
}

/// What was said after the first `heard` answers.
async fn next_answer(bot: &mut Bot, heard: usize) -> Result<Option<Said>> {
    let deadline = Instant::now() + PATIENCE;
    while Instant::now() < deadline {
        if let Some(answer) = bot.view.said.get(heard) {
            return Ok(Some(answer.clone()));
        }
        bot.frame([0.0, 0.0]).await?;
    }
    Ok(None)
}

fn in_view(bot: &Bot, person: &Person) -> Option<EntityId> {
    let is_it = |kind: &EntityKind| matches!(kind, EntityKind::Townsperson { person: p, .. } if *p == person.id);
    let mut all = bot.view.entities.iter();
    all.find(|(_, e)| is_it(&e.kind)).map(|(id, _)| *id)
}

fn hour(bot: &Bot) -> f64 {
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH);
    let seconds = now.map(|d| d.as_secs_f64()).unwrap_or_default();
    // Close enough: the check runs on the PC of the server, or near it.
    worldclock::hour(seconds, bot.backend().data.game.world.day_minutes)
}

/// Walks up to somebody. They sleep at home at some hours, where nobody can
/// speak to them: then it waits, for up to a day of the world.
async fn find(bot: &mut Bot, key: &str) -> Result<EntityId> {
    let data = &bot.backend().data;
    let map = bot.me()?.map;
    let people = data.people.get(map).context("nobody lives on this map")?;
    let person = people.persons.by_key(key);
    let person = person.with_context(|| format!("nobody is called {key}"))?;
    let day = Duration::from_secs(u64::from(data.game.world.day_minutes) * 60);
    let start = Instant::now();
    let mut looking_since = None;
    let mut in_the_rain = false;
    let mut waits = false;
    while start.elapsed() < day + Duration::from_secs(120) {
        if let Some(id) = in_view(bot, person) {
            let at = bot.view.entities.get(&id).map(|e| e.position);
            let at = at.context("somebody disappeared while being looked at")?;
            if distance(at, bot.position()?) < TALK_RANGE * 0.7 {
                bot.settle().await?;
                return Ok(id);
            }
            bot.frame_toward(at, 1.0).await?;
            continue;
        }
        let hour = hour(bot);
        let now = person.at(hour).map(|e| e.spot);
        if now == Some(Stay::Home) && !waits {
            waits = true;
            println!("it is {hour:.1} o'clock; waiting for {key} to get up");
        }
        // Who is at home comes out for the first thing of the day.
        let next = person.day.iter().map(|e| e.spot);
        let dry = person.rain.filter(|_| in_the_rain);
        let mut places = dry.into_iter().chain(now).chain(next);
        let spot = places.find_map(Stay::spot);
        let spot = spot.and_then(|id| people.spots.get(id));
        let goal = place(spot.with_context(|| format!("{key} is always at home"))?);
        if distance(goal, bot.position()?) > 1.0 {
            looking_since = None;
            bot.frame_toward(goal, 0.5).await?;
        } else {
            let since: &mut Instant = looking_since.get_or_insert_with(Instant::now);
            if since.elapsed() > LOOK {
                in_the_rain = !in_the_rain;
                looking_since = None;
            }
            bot.idle(FRAME).await?;
        }
    }
    bail!("{key} did not appear for a whole day of the world")
}

fn place(spot: &Spot) -> protocol::Vec3 {
    let [x, z] = spot.step;
    protocol::Vec3 { x, y: 0.0, z }
}

/// Walks to a spot of this map.
pub async fn go_to_spot(bot: &mut Bot, key: &str) -> Result<()> {
    let map = bot.me()?.map;
    let people = bot.backend().data.people.get(map);
    let spot = people.and_then(|p| p.spots.by_key(key));
    let goal = place(spot.with_context(|| format!("there is no spot {key} here"))?);
    bot.go_to(goal, 1.0).await
}

pub fn story_id(bot: &Bot, key: &str) -> Result<StoryId> {
    let story = bot.backend().data.stories.by_key(key);
    Ok(story
        .with_context(|| format!("there is no story {key}"))?
        .id)
}

/// Waits until the server has told that a quest is in this phase and stage.
pub async fn quest_reaches(
    bot: &mut Bot,
    story: StoryId,
    phase: QuestPhase,
    stage: Option<u16>,
) -> Result<Quest> {
    let what = format!("quest {story} to be {phase:?} in stage {stage:?}");
    bot.wait_until(&what, |view| {
        let quest = view.quests.get(&story)?;
        (quest.phase == phase && quest.stage == stage).then(|| quest.clone())
    })
    .await
}
