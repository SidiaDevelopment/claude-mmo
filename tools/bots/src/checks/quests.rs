//! `bots check quests`: one bot begins with nothing, fetches flour for the
//! baker, hunts wolves for the guard, finds out about their scars, and beats
//! the men behind them: it finds their camp, scatters the wood of the signal
//! fire in time and brings the clerk to the quay. It gets each reward exactly
//! once, and what a player cannot do is refused on the way.
//!
//! The people keep their hours, and the watchman is up when the guard sleeps.
//! So this takes one or two days of the world (`day_minutes` of the game data),
//! which is why it is not part of the suite.

use std::time::Duration;

use anyhow::{bail, ensure, Context, Result};
use collision::distance;
use protocol::{GameRequest, ObjectId, QuestPhase, StoryId, Vec3, USE_RANGE};
use sqlx::PgPool;
use tokio::time::Instant;
use uuid::Uuid;

use crate::audit;
use crate::backend::Backend;
use crate::bot::{ground, Bot};
use crate::fighter::{play_frame, Fighter, Style};
use crate::places::{HUNTING_MAP, TOWN, WORLD};
use crate::playthrough::ensure_stored;
use crate::talker::{go_to_spot, quest_reaches, story_id, talk_with};

const FLOUR: &str = "flour_for_the_baker";
const WOLVES: &str = "wolves_at_the_gate";
const PELT: &str = "the_scarred_pelt";
const MEN: &str = "the_men_behind_the_wolves";
/// Stages of the two stories, by the numbers of their nodes.
const FETCH: u16 = 6;
const DELIVER: u16 = 8;
const ASK_IVO: u16 = 8;
const HUNT: u16 = 10;
const REPORT: u16 = 12;
const SHOW_PELT: u16 = 7;
const ASK_HAKE: u16 = 15;
const SHOW_TRAP: u16 = 26;
const FIND_CAMP: u16 = 59;
const SCATTER: u16 = 61;
const FIGHT: u16 = 8;
const PURSES: u16 = 10;
const ESCORT: u16 = 67;
const TELL: u16 = 21;
const FLOUR_PAY: i64 = 40;
/// Less, or more for those who hunted by night: the more by night, the more.
const WOLF_PAY: [i64; 4] = [60, 120, 140, 160];
/// For the pelt itself, and for what it led to.
const PELT_PAY: std::ops::RangeInclusive<i64> = 6..=9;
const TRAP_PAY: i64 = 50;
/// Ten for each of the crew, and more if Greyfang died too.
const MEN_PAY: std::ops::RangeInclusive<i64> = 150..=250;
const HUNTING: Duration = Duration::from_secs(900);
/// Getting strong enough for the crew, and beating it.
const TRAINING: Duration = Duration::from_secs(3600);
const CREW: Duration = Duration::from_secs(1800);
/// The way to the fire, with the bandits against it.
const RAID: Duration = Duration::from_secs(900);
/// On the quay, and off the ways of its people.
const QUAY: [f32; 2] = [140.0, 1495.0];

pub async fn run(backend: &'static Backend) -> Result<String> {
    ensure!(!backend.movement_only, "this check needs fighting");
    let start = Instant::now();
    let mut bot = Bot::newcomer(backend).await?;
    ensure!(bot.view.quests.is_empty(), "a new character has quests");
    let (flour, wolves) = (story_id(&bot, FLOUR)?, story_id(&bot, WOLVES)?);

    fetch_flour(&mut bot, flour)
        .await
        .context("the flour quest")?;
    let kills = hunt_wolves(&mut bot, wolves)
        .await
        .context("the wolf quest")?;

    let (pelt, men) = (story_id(&bot, PELT)?, story_id(&bot, MEN)?);
    follow_the_scars(&mut bot, pelt)
        .await
        .context("the quest of the pelt")?;
    beat_the_crew(&mut bot, men)
        .await
        .context("the quest of the crew")?;

    // What is finished stays finished.
    bot.leave_world().await?;
    bot.view.quests.clear();
    bot.enter_world().await?;
    for story in [flour, wolves, pelt, men] {
        quest_reaches(&mut bot, story, QuestPhase::Done, None).await?;
    }
    ensure_stored(&bot).await?;
    let pool = backend.database()?;
    let pay = rewards(&pool, bot.character_id()?).await?;
    bot.leave_world().await?;
    bot.disconnect().await;
    audit::check(&pool, &backend.data).await?;
    Ok(format!(
        "all quests done with {kills} wolves; paid {pay:?} gold, each once; {} s",
        start.elapsed().as_secs()
    ))
}

async fn fetch_flour(bot: &mut Bot, story: StoryId) -> Result<()> {
    let sack = bot.backend().item_id("flour_sack")?;
    let potion = bot.backend().item_id("health_potion")?;
    let hand = ["Do you need a hand?", "I will fetch them."];
    talk_with(bot, "baker", &hand).await?;
    quest_reaches(bot, story, QuestPhase::Active, Some(FETCH)).await?;

    talk_with(bot, "miller", &["Osric sends me for his flour."]).await?;
    quest_reaches(bot, story, QuestPhase::Active, Some(DELIVER)).await?;
    ensure!(
        bot.belongings.units_of(sack) == 2,
        "the miller gave no two sacks"
    );

    let (gold, potions) = (bot.me()?.stats.gold, bot.belongings.units_of(potion));
    talk_with(bot, "baker", &["I have your flour."]).await?;
    quest_reaches(bot, story, QuestPhase::Done, None).await?;
    let paid = bot.me()?.stats.gold - gold;
    ensure!(
        paid == FLOUR_PAY as u64
            && bot.belongings.units_of(sack) == 0
            && bot.belongings.units_of(potion) == potions + 3,
        "the baker paid {paid} gold, and the bag has {:?}",
        bot.belongings.items
    );
    println!("the flour is delivered and paid");
    ensure_stored(bot).await
}

/// Returns how many wolves the bot killed.
async fn hunt_wolves(bot: &mut Bot, story: StoryId) -> Result<u32> {
    let work = ["Is there any work for me?", "I will hunt them."];
    talk_with(bot, "guard", &work).await?;
    quest_reaches(bot, story, QuestPhase::Active, Some(ASK_IVO)).await?;
    talk_with(bot, "watchman", &[]).await?;
    quest_reaches(bot, story, QuestPhase::Active, Some(HUNT)).await?;

    bot.travel(HUNTING_MAP).await?;
    let before = bot.view.counters.kills;
    let mut fighter = Fighter::at_spawner(&bot.backend().data, 0, Style::default());
    let deadline = Instant::now() + HUNTING;
    while bot.view.quests.get(&story).and_then(|q| q.stage) == Some(HUNT) {
        ensure!(
            Instant::now() < deadline,
            "after {} s the hunt is at {:?}",
            HUNTING.as_secs(),
            bot.view.quests.get(&story)
        );
        play_frame(bot, &mut fighter).await?;
    }
    let kills = bot.view.counters.kills - before;
    ensure!(kills >= 8, "the quest went on after only {kills} kills");
    println!("{kills} wolves are dead: {:?}", bot.view.quests.get(&story));

    bot.travel(TOWN).await?;
    go_to_spot(bot, "gate_post").await?;
    let quest = quest_reaches(bot, story, QuestPhase::Active, Some(REPORT)).await?;
    ensure!(
        quest.counts == [1],
        "being at the gate did not count: {quest:?}"
    );
    let gold = bot.me()?.stats.gold;
    // The last one is asked for after a hunt by night without a pelt.
    let picks = ["The wolves are dead.", "Then pay me what you pay by day."];
    talk_with(bot, "guard", &picks).await?;
    quest_reaches(bot, story, QuestPhase::Done, None).await?;
    let paid = i64::try_from(bot.me()?.stats.gold - gold)?;
    ensure!(WOLF_PAY.contains(&paid), "the guard paid {paid} gold");
    println!("the guard paid {paid} gold");
    Ok(kills)
}

async fn follow_the_scars(bot: &mut Bot, story: StoryId) -> Result<()> {
    talk_with(
        bot,
        "guard",
        &["What about those scars?", "I will ask him."],
    )
    .await?;
    let quest = quest_reaches(bot, story, QuestPhase::Active, Some(SHOW_PELT)).await?;
    if quest.counts != [1] {
        println!("no pelt is left; back to the wolves");
        bot.travel(HUNTING_MAP).await?;
        let mut fighter = Fighter::at_spawner(&bot.backend().data, 0, Style::default());
        let has_pelt = |bot: &Bot| {
            let quest = bot.view.quests.get(&story);
            quest.is_some_and(|quest| quest.counts == [1])
        };
        fight(bot, &mut fighter, HUNTING, has_pelt).await?;
        bot.travel(TOWN).await?;
    }
    let picks = ["Can you read the scar", "Why would anybody do that?"];
    talk_with(bot, "tanner", &picks).await?;
    quest_reaches(bot, story, QuestPhase::Active, Some(ASK_HAKE)).await?;
    let picks = ["Have you seen any iron traps?", "Berta Pike sends me."];
    talk_with(bot, "woodcutter", &picks).await?;
    quest_reaches(bot, story, QuestPhase::Active, Some(SHOW_TRAP)).await?;
    talk_with(bot, "guard", &["Look at this trap."]).await?;
    quest_reaches(bot, story, QuestPhase::Done, None).await?;
    println!("the guard has seen the trap");
    ensure_stored(bot).await
}

async fn beat_the_crew(bot: &mut Bot, story: StoryId) -> Result<()> {
    let data = &bot.backend().data;
    let info = data.stories.get(story).and_then(|s| s.quest.as_ref());
    let level = info.context("this is no quest")?.level;
    train(bot, level).await?;

    let accept = true;
    let mut refused = vec![GameRequest::AnswerQuest { story, accept }];
    let world = bot.backend().map_id(WORLD)?;
    let map = data.maps.get(world).context("there is no such map")?;
    let fire = map.object.iter().find(|o| o.key == "signal_fire");
    let fire = fire.context("there is no signal fire")?;
    for object in [ObjectId(u16::MAX), fire.id] {
        refused.push(GameRequest::Use { object });
    }
    // Nobody has offered it, there is no such object, and it is elsewhere.
    is_refused(bot, story, &refused).await?;

    let picks = ["Do you know this mark?", "I will put an end to it."];
    talk_with(bot, "captain", &picks).await?;
    quest_reaches(bot, story, QuestPhase::Active, Some(FIND_CAMP)).await?;

    bot.travel(HUNTING_MAP).await?;
    // Nearer, but still far away and too early.
    is_refused(bot, story, &refused).await?;
    scatter(bot, story, fire.id, ground(fire.position)).await?;

    let style = Style {
        roam: true,
        brisk: true,
        ..Style::default()
    };
    let mut fighter = Fighter::new(world, ground(fire.position), style);
    let stage = |bot: &Bot| bot.view.quests.get(&story).and_then(|q| q.stage);
    fight(bot, &mut fighter, CREW, |bot| stage(bot) != Some(FIGHT)).await?;
    quest_reaches(bot, story, QuestPhase::Active, Some(PURSES)).await?;
    println!("the crew is beaten");

    bot.travel(TOWN).await?;
    talk_with(bot, "clerk", &["I have brought back two purses."]).await?;
    quest_reaches(bot, story, QuestPhase::Active, Some(ESCORT)).await?;
    bot.go_to(ground(QUAY), 1.0).await?;
    // He is a few steps behind.
    quest_reaches(bot, story, QuestPhase::Active, Some(TELL)).await?;
    println!("the clerk is at the quay");
    ensure_stored(bot).await?;

    let gold = bot.me()?.stats.gold;
    talk_with(bot, "captain", &["It is over, Captain."]).await?;
    quest_reaches(bot, story, QuestPhase::Done, None).await?;
    let paid = i64::try_from(bot.me()?.stats.gold)? - i64::try_from(gold)?;
    ensure!(MEN_PAY.contains(&paid), "the captain paid {paid} gold");
    println!("the captain paid {paid} gold");
    Ok(())
}

/// Hunts and shops until the bot is as strong as the quest asks for.
async fn train(bot: &mut Bot, level: u32) -> Result<()> {
    println!("training for level {level}");
    let style = Style {
        errands: true,
        brisk: true,
        ..Style::default()
    };
    let mut fighter = Fighter::at_spawner(&bot.backend().data, 0, style);
    let is_ready = |bot: &Bot| bot.me().is_ok_and(|me| u32::from(me.stats.level) >= level);
    fight(bot, &mut fighter, TRAINING, is_ready).await?;
    // Something to drink for the fight.
    let trips = fighter.errands_done;
    fighter.go_to_town();
    let start = Instant::now();
    while fighter.errands_done == trips {
        ensure!(start.elapsed() < HUNTING, "the bot did not get to the shop");
        play_frame(bot, &mut fighter).await?;
    }
    bot.travel(TOWN).await
}

async fn fight(
    bot: &mut Bot,
    fighter: &mut Fighter,
    limit: Duration,
    is_done: impl Fn(&Bot) -> bool,
) -> Result<()> {
    let deadline = Instant::now() + limit;
    while !is_done(bot) || bot.me()?.dead {
        ensure!(
            Instant::now() < deadline,
            "after {} s of fighting the quests are at {:?}",
            limit.as_secs(),
            bot.view.quests
        );
        play_frame(bot, fighter).await?;
    }
    Ok(())
}

/// Runs into the camp and to the fire, again if the bandits win.
async fn scatter(bot: &mut Bot, story: StoryId, fire: ObjectId, at: Vec3) -> Result<()> {
    let start = Instant::now();
    let mut asked: Option<Instant> = None;
    // Since when the time runs, and how much there is.
    let mut running: Option<(Instant, u32)> = None;
    loop {
        ensure!(start.elapsed() < RAID, "the fire was not reached");
        let quest = bot.view.quests.get(&story).context("the quest is gone")?;
        match quest.stage {
            Some(FIND_CAMP) => {}
            Some(SCATTER) => {
                let left = quest.time_left.context("the fire has no time limit")?;
                running.get_or_insert((Instant::now(), left));
            }
            Some(FIGHT) => break,
            other => bail!("the quest went to stage {other:?}"),
        }
        let is_due = asked.is_none_or(|at| at.elapsed() > Duration::from_secs(1));
        if bot.me()?.dead {
            if is_due {
                asked = Some(Instant::now());
                bot.request(GameRequest::Respawn)?;
            }
        } else if is_due
            && bot.view.useful.contains(&fire)
            && distance(bot.position()?, at) < USE_RANGE * 0.8
        {
            asked = Some(Instant::now());
            bot.request(GameRequest::Use { object: fire })?;
        }
        bot.frame_toward(at, 1.5).await?;
    }
    let (since, left) = running.context("the time for the fire never ran")?;
    let took = since.elapsed();
    ensure!(
        took + Duration::from_secs(1) < Duration::from_secs(left.into()),
        "the fire burned: {} s were not enough",
        took.as_secs()
    );
    println!("the fire is scattered after {} s", took.as_secs());
    Ok(())
}

/// Sends what the server has to ignore, and sees that it did.
async fn is_refused(bot: &mut Bot, story: StoryId, requests: &[GameRequest]) -> Result<()> {
    let before = bot.view.quests.get(&story).cloned();
    for request in requests {
        bot.request(request.clone())?;
        bot.idle(Duration::from_millis(700)).await?;
        let now = bot.view.quests.get(&story);
        ensure!(
            now == before.as_ref(),
            "{request:?} changed {before:?} to {now:?}"
        );
    }
    // It has not thrown the bot out either.
    bot.ping().await
}

/// The gold that stories gave, which must be one payment for each quest.
async fn rewards(pool: &PgPool, character: Uuid) -> Result<Vec<i64>> {
    let paid: Vec<i64> = sqlx::query_scalar(
        "SELECT delta FROM gold_audit WHERE character_id = $1 AND reason = 'story' ORDER BY seq",
    )
    .bind(character)
    .fetch_all(pool)
    .await?;
    ensure!(
        matches!(paid[..], [flour, wolves, pelt, trap, men] if flour == FLOUR_PAY
            && WOLF_PAY.contains(&wolves)
            && PELT_PAY.contains(&pelt)
            && trap == TRAP_PAY
            && MEN_PAY.contains(&men)),
        "the gold audit has these payments for quests: {paid:?}"
    );
    Ok(paid)
}
