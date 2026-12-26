//! `bots check quests`: one bot begins with nothing, fetches flour for the
//! baker, hunts wolves for the guard, and gets each reward exactly once.
//!
//! The people keep their hours, and the watchman is up when the guard sleeps.
//! So this takes about a day of the world (`day_minutes` of the game data),
//! which is why it is not part of the suite.

use std::time::Duration;

use anyhow::{ensure, Context, Result};
use protocol::{QuestPhase, StoryId};
use sqlx::PgPool;
use tokio::time::Instant;
use uuid::Uuid;

use crate::audit;
use crate::backend::Backend;
use crate::bot::Bot;
use crate::crew::HUNTING_MAP;
use crate::fighter::{play_frame, Fighter, Style};
use crate::playthrough::ensure_stored;
use crate::talker::{go_to_spot, quest_reaches, story_id, talk_with};

const FLOUR: &str = "flour_for_the_baker";
const WOLVES: &str = "wolves_at_the_gate";
/// Stages of the two stories, by the numbers of their nodes.
const FETCH: u16 = 6;
const DELIVER: u16 = 8;
const ASK_IVO: u16 = 8;
const HUNT: u16 = 10;
const REPORT: u16 = 12;
const FLOUR_PAY: i64 = 40;
/// Less, or more for those who hunted by night: the more by night, the more.
const WOLF_PAY: [i64; 4] = [60, 120, 140, 160];
const HUNTING: Duration = Duration::from_secs(900);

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

    // What is finished stays finished.
    bot.leave_world().await?;
    bot.view.quests.clear();
    bot.enter_world().await?;
    for story in [flour, wolves] {
        quest_reaches(&mut bot, story, QuestPhase::Done, None).await?;
    }
    ensure_stored(&bot).await?;
    let pool = backend.database()?;
    let pay = rewards(&pool, bot.character_id()?).await?;
    bot.leave_world().await?;
    bot.disconnect().await;
    audit::check(&pool, &backend.data).await?;
    Ok(format!(
        "both quests done with {kills} wolves; paid {pay:?} gold, each once; {} s",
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

    bot.travel("town").await?;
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

/// The gold that stories gave, which must be one payment for each quest.
async fn rewards(pool: &PgPool, character: Uuid) -> Result<Vec<i64>> {
    let paid: Vec<i64> = sqlx::query_scalar(
        "SELECT delta FROM gold_audit WHERE character_id = $1 AND reason = 'story' ORDER BY seq",
    )
    .bind(character)
    .fetch_all(pool)
    .await?;
    ensure!(
        matches!(paid[..], [flour, wolves] if flour == FLOUR_PAY && WOLF_PAY.contains(&wolves)),
        "the gold audit has these payments for quests: {paid:?}"
    );
    Ok(paid)
}
