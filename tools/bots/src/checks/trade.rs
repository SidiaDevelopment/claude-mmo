//! `bots check trade`: trades exchange exactly what was agreed, all ways to
//! end one leave everything as it was, and a trade that is broken off at any
//! stage happens completely or not at all.
//!
//! How a stage is hit: a second database connection holds a lock which the
//! core's transaction needs at that point (see [`Hold`]). PostgreSQL then
//! names the process that waits and its statement; only then something is
//! broken, and the process must still be waiting afterwards.

use std::collections::BTreeMap;
use std::time::Duration;

use anyhow::{bail, ensure, Context, Result};
use protocol::{ItemId, LeaveReason, TradeClosed, TradeError, TradeRequest, Vec3};
use sqlx::PgPool;
use tokio::time::Instant;
use uuid::Uuid;

use crate::audit::{self, Holdings};
use crate::backend::Backend;
use crate::bot::{ground, Bot, Interruption};
use crate::crew::HUNTING_MAP;
use crate::docker::{CORE_TOWN, GATEWAY};
use crate::hold::{self, CommitHold, Hold, Point, Waiting};
use crate::pair;
use crate::playthrough::ensure_stored;
use crate::seed::{newcomer_with, Seed};

const RECOVERY: Duration = Duration::from_secs(60);
const MEETING: Vec3 = Vec3 {
    x: 0.0,
    y: 0.0,
    z: -12.0,
};
const GOODS_A: [(&str, u16); 5] = [
    ("iron_sword", 1),
    ("wolf_pelt", 17),
    ("leather_cap", 1),
    ("boar_tusk", 5),
    ("copper_ring", 1),
];
const GOODS_B: [(&str, u16); 5] = [
    ("ruby_ring", 1),
    ("health_potion", 7),
    ("chain_mail", 1),
    ("stolen_coin_purse", 3),
    ("iron_helm", 1),
];

/// Where a trade is when it is broken off.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Stage {
    OneConfirmed,
    BothConfirmed,
    WritingItems,
    WritingGold,
    AnswerLost,
    NotYetTold,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Break {
    CoreKilled,
    DatabaseCut,
    GatewayKilled,
    GatewayAndCoreKilled,
}

const PLAN: [(Stage, Break); 11] = [
    (Stage::OneConfirmed, Break::CoreKilled),
    (Stage::BothConfirmed, Break::CoreKilled),
    (Stage::BothConfirmed, Break::DatabaseCut),
    (Stage::WritingItems, Break::CoreKilled),
    (Stage::WritingItems, Break::DatabaseCut),
    (Stage::WritingGold, Break::CoreKilled),
    (Stage::WritingGold, Break::DatabaseCut),
    (Stage::AnswerLost, Break::CoreKilled),
    (Stage::AnswerLost, Break::DatabaseCut),
    (Stage::NotYetTold, Break::GatewayKilled),
    (Stage::NotYetTold, Break::GatewayAndCoreKilled),
];

impl Stage {
    fn exchanges(self) -> bool {
        matches!(self, Self::AnswerLost | Self::NotYetTold)
    }
}

pub async fn run(backend: &'static Backend) -> Result<String> {
    ensure!(!backend.movement_only, "this check needs items");
    backend.docker.ensure_ready_to_break().await?;
    let result = scenario(backend).await;
    hold::clear(&backend.database()?).await?;
    backend.docker.restore().await?;
    let summary = result?;
    audit::check(&backend.database()?, &backend.data).await?;
    Ok(summary)
}

async fn scenario(backend: &'static Backend) -> Result<String> {
    let at = |x| Vec3 { x, ..MEETING };
    let a = Seed {
        items: &GOODS_A,
        gold: 500,
        place: Some(("town", at(0.0))),
    };
    let b = Seed {
        items: &GOODS_B,
        gold: 300,
        place: Some(("town", at(1.5))),
    };
    let mut both = Pair {
        a: newcomer_with(backend, a).await?,
        b: newcomer_with(backend, b).await?,
        pool: backend.database()?,
    };
    happy(&mut both).await.context("a trade")?;
    let endings = endings(&mut both).await?;
    both.in_town().await?;
    for (stage, way) in PLAN {
        let what = format!("{stage:?}, {way:?}");
        let text = broken(backend, &mut both, stage, way)
            .await
            .with_context(|| what.clone())?;
        println!("{what}: {text}");
    }
    both.a.disconnect().await;
    both.b.disconnect().await;
    Ok(format!(
        "{endings} endings without any change; {} trades broken off (every stage and way once, \
         each proven by the database), each completed or undone entirely",
        PLAN.len()
    ))
}

struct Pair {
    a: Bot,
    b: Bot,
    pool: PgPool,
}

/// What one side gives.
#[derive(Debug, Clone)]
struct Offer {
    items: Vec<Uuid>,
    units: BTreeMap<ItemId, u32>,
    gold: u64,
}

impl Offer {
    /// Its first two things in the bag.
    fn of(bot: &Bot, gold: u64) -> Result<Self> {
        let mut bag: Vec<_> = bot.belongings.bag().cloned().collect();
        bag.sort_by_key(|i| i.slot);
        bag.truncate(2);
        ensure!(
            bag.len() == 2 && bot.me()?.stats.gold >= gold,
            "{} has too little left to trade: {bag:?}",
            bot.name
        );
        let mut units = BTreeMap::new();
        for item in &bag {
            *units.entry(item.template).or_default() += u32::from(item.quantity);
        }
        Ok(Self {
            items: bag.iter().map(|i| i.id).collect(),
            units,
            gold,
        })
    }
}

/// What somebody has after giving one and getting the other.
fn after(before: &Holdings, gives: &Offer, gets: &Offer) -> Result<(BTreeMap<ItemId, u32>, i64)> {
    let mut units = before.units();
    for (template, count) in &gives.units {
        let left = units
            .get(template)
            .and_then(|had| had.checked_sub(*count))
            .context("an offer of more than there is")?;
        if left == 0 {
            units.remove(template);
        } else {
            units.insert(*template, left);
        }
    }
    for (template, count) in &gets.units {
        *units.entry(*template).or_default() += count;
    }
    let gold = before.gold - i64::try_from(gives.gold)? + i64::try_from(gets.gold)?;
    Ok((units, gold))
}

impl Pair {
    async fn stored(&self) -> Result<[Holdings; 2]> {
        audit::holdings(&self.pool, [self.a.character_id()?, self.b.character_id()?]).await
    }

    async fn owners(&self) -> Result<[Option<String>; 2]> {
        let mut owners = [None, None];
        for (bot, owner) in [&self.a, &self.b].into_iter().zip(&mut owners) {
            let query = sqlx::query_scalar("SELECT owner_core FROM characters WHERE id = $1");
            *owner = query
                .bind(bot.character_id()?)
                .fetch_one(&self.pool)
                .await?;
        }
        Ok(owners)
    }

    /// Opens a trade in which both offer things and gold.
    async fn agree(&mut self) -> Result<[Offer; 2]> {
        pair::open(&mut self.a, &mut self.b).await?;
        let from_a = Offer::of(&self.a, 70)?;
        let from_b = Offer::of(&self.b, 45)?;
        pair::offer(&mut self.a, &mut self.b, &from_a.items, from_a.gold).await?;
        pair::offer(&mut self.b, &mut self.a, &from_b.items, from_b.gold).await?;
        Ok([from_a, from_b])
    }

    /// Fails unless the database has the one or the other state, completely.
    async fn ensure_state(
        &self,
        before: &[Holdings; 2],
        offers: Option<&[Offer; 2]>,
    ) -> Result<()> {
        let now = self.stored().await?;
        let [was_a, was_b] = before;
        let [is_a, is_b] = &now;
        let Some([from_a, from_b]) = offers else {
            let same = |was: &Holdings, is: &Holdings| was.items == is.items && was.gold == is.gold;
            ensure!(
                same(was_a, is_a) && same(was_b, is_b),
                "nothing should have changed, but {before:?} became {now:?}"
            );
            return Ok(());
        };
        ensure!(
            (is_a.units(), is_a.gold) == after(was_a, from_a, from_b)?
                && (is_b.units(), is_b.gold) == after(was_b, from_b, from_a)?,
            "not exactly what was agreed ({from_a:?} for {from_b:?}): {before:?} became {now:?}"
        );
        Ok(())
    }

    /// Fails unless both bots have been told exactly what is stored.
    async fn ensure_told(&mut self) -> Result<()> {
        for bot in [&mut self.a, &mut self.b] {
            bot.idle(Duration::from_millis(200)).await?;
            ensure_stored(bot).await?;
        }
        Ok(())
    }

    async fn in_town(&mut self) -> Result<()> {
        for bot in [&mut self.a, &mut self.b] {
            bot.travel("town").await?;
            bot.go_to(MEETING, 2.0).await?;
        }
        Ok(())
    }

    fn endings(&self) -> [usize; 2] {
        [&self.a, &self.b].map(|bot| bot.view.trading.closed.len())
    }

    /// Both must be told that it ended, and how.
    async fn ensure_closed(&mut self, seen: [usize; 2], reasons: [TradeClosed; 2]) -> Result<()> {
        let [seen_a, seen_b] = seen;
        let told = [
            pair::closed(&mut self.a, seen_a).await?,
            pair::closed(&mut self.b, seen_b).await?,
        ];
        ensure!(told == reasons, "told {told:?} instead of {reasons:?}");
        Ok(())
    }
}

// ------------------------------------------------------------------- happy

async fn happy(both: &mut Pair) -> Result<()> {
    let before = both.stored().await?;
    let seen = both.endings();
    let offers = both.agree().await?;

    // A changed offer takes both confirmations back; `pair::offer` checks it.
    let old = pair::state(&both.a)?.version;
    pair::confirm_first(&mut both.a, &mut both.b).await?;
    let [from_a, from_b] = &offers;
    pair::offer(&mut both.b, &mut both.a, &from_b.items, from_b.gold + 1).await?;
    let refused = both.a.view.trading.refused.len();
    both.a
        .trade_request(TradeRequest::Confirm { version: old })?;
    let error = both
        .a
        .wait_until("the refusal of an old confirmation", |view| {
            view.trading.refused.get(refused).copied()
        })
        .await?;
    ensure!(error == TradeError::StaleVersion, "refused with {error:?}");
    pair::confirm_first(&mut both.b, &mut both.a).await?;
    pair::offer(&mut both.a, &mut both.b, &from_a.items, from_a.gold).await?;
    pair::offer(&mut both.b, &mut both.a, &from_b.items, from_b.gold).await?;
    both.ensure_state(&before, None).await?;

    pair::confirm_first(&mut both.a, &mut both.b).await?;
    pair::confirm(&mut both.b)?;
    both.ensure_closed(seen, [TradeClosed::Completed; 2])
        .await?;
    both.ensure_state(&before, Some(&offers)).await?;
    both.ensure_told().await?;
    println!(
        "traded {:?} and {} gold for {:?} and {} gold; every changed offer took back the confirmations",
        from_a.units, from_a.gold, from_b.units, from_b.gold
    );
    Ok(())
}

// ----------------------------------------------------------- over a border

/// Two players on different cores trade, and once more while both walk over the border and are
/// handed over. Part of `bots check borders`.
pub(super) async fn over_a_border(
    backend: &'static Backend,
    map: &'static str,
    [here, there, beyond]: [Vec3; 3],
) -> Result<String> {
    let a = Seed {
        items: &GOODS_A,
        gold: 500,
        place: Some((map, here)),
    };
    let b = Seed {
        items: &GOODS_B,
        gold: 300,
        place: Some((map, there)),
    };
    let mut both = Pair {
        a: newcomer_with(backend, a).await?,
        b: newcomer_with(backend, b).await?,
        pool: backend.database()?,
    };
    let first = both.owners().await?;
    ensure!(first[0] != first[1], "both are on {first:?}");
    happy(&mut both)
        .await
        .context("a trade between two cores")?;

    let (before, seen) = (both.stored().await?, both.endings());
    let offers = both.agree().await?;
    pair::confirm_first(&mut both.a, &mut both.b).await?;
    // One walks a little behind the other.
    let behind = Vec3 {
        x: beyond.x - 1.5,
        ..beyond
    };
    tokio::try_join!(both.a.go_to(behind, 0.5), both.b.go_to(beyond, 0.5))?;
    tokio::try_join!(
        both.a.idle(Duration::from_secs(1)),
        both.b.idle(Duration::from_secs(1))
    )?;
    let last = both.owners().await?;
    ensure!(
        last[0] != first[0] && last[0] == last[1],
        "from {first:?} to {last:?}"
    );
    ensure!(both.endings() == seen, "the trade ended on the way");
    pair::confirm(&mut both.b)?;
    both.ensure_closed(seen, [TradeClosed::Completed; 2])
        .await?;
    both.ensure_state(&before, Some(&offers)).await?;
    both.ensure_told().await?;
    both.a.disconnect().await;
    both.b.disconnect().await;
    let summary = format!(
        "a trade between {first:?}, and one that went on while they walked to {:?}",
        last[0]
    );
    println!("{summary}");
    Ok(summary)
}

// ----------------------------------------------------------------- endings

async fn endings(both: &mut Pair) -> Result<usize> {
    let mut names = Vec::new();
    macro_rules! ending {
        ($name:expr, $how:expr) => {
            let before = both.stored().await?;
            let seen = both.endings();
            $how(&mut *both, seen).await.context($name)?;
            both.ensure_state(&before, None).await.context($name)?;
            both.ensure_told().await.context($name)?;
            names.push($name);
        };
    }
    ending!("declined", declined);
    ending!("cancelled", cancelled);
    ending!("too far apart", too_far);
    ending!("disconnected", disconnected);
    ending!("left the world", left);
    ending!("took a portal", took_portal);
    ending!("invitation expired", expired);
    ending!("died", died);
    println!("ended without any change: {}", names.join(", "));
    Ok(names.len())
}

/// A trade with offers and one confirmation, about to end otherwise.
async fn half_done(both: &mut Pair) -> Result<()> {
    both.agree().await?;
    pair::confirm_first(&mut both.b, &mut both.a).await
}

async fn declined(both: &mut Pair, seen: [usize; 2]) -> Result<()> {
    pair::meet(&mut both.a, &mut both.b).await?;
    pair::invite(&mut both.a, &both.b).await?;
    let from = invitation(&mut both.b).await?;
    both.b.trade_request(TradeRequest::Decline { from })?;
    let told = pair::closed(&mut both.a, seen[0]).await?;
    ensure!(told == TradeClosed::Declined, "told {told:?}");
    Ok(())
}

async fn invitation(bot: &mut Bot) -> Result<protocol::EntityId> {
    bot.wait_until("an invitation to trade", |view| {
        view.trading.invitations.first().map(|(id, _)| *id)
    })
    .await
}

async fn cancelled(both: &mut Pair, seen: [usize; 2]) -> Result<()> {
    half_done(both).await?;
    both.a.trade_request(TradeRequest::Cancel)?;
    both.ensure_closed(seen, [TradeClosed::Cancelled; 2]).await
}

async fn too_far(both: &mut Pair, seen: [usize; 2]) -> Result<()> {
    half_done(both).await?;
    let goal = Vec3 {
        z: MEETING.z + 14.0,
        ..both.a.me()?.position
    };
    both.b.go_to(goal, 1.0).await?;
    both.ensure_closed(seen, [TradeClosed::TooFar; 2]).await
}

async fn disconnected(both: &mut Pair, seen: [usize; 2]) -> Result<()> {
    half_done(both).await?;
    let again = Bot::login(both.b.backend(), both.b.account.clone()).await?;
    let character = both.b.character.clone();
    std::mem::replace(&mut both.b, again).disconnect().await;
    let told = pair::closed(&mut both.a, seen[0]).await?;
    ensure!(told == TradeClosed::PartnerLeft, "told {told:?}");
    both.b.character = character;
    both.b.enter_world().await
}

async fn left(both: &mut Pair, seen: [usize; 2]) -> Result<()> {
    half_done(both).await?;
    both.b.leave_world().await?;
    let told = pair::closed(&mut both.a, seen[0]).await?;
    ensure!(told == TradeClosed::PartnerLeft, "told {told:?}");
    both.b.enter_world().await
}

async fn took_portal(both: &mut Pair, seen: [usize; 2]) -> Result<()> {
    let portal = both.a.portal_to(HUNTING_MAP)?;
    let beside = Vec3 {
        z: portal.z + 5.0,
        ..portal
    };
    both.a.go_to(beside, 1.0).await?;
    half_done(both).await?;
    both.b.travel(HUNTING_MAP).await?;
    let reasons = [TradeClosed::PartnerLeft, TradeClosed::Cancelled];
    both.ensure_closed(seen, reasons).await
}

async fn expired(both: &mut Pair, seen: [usize; 2]) -> Result<()> {
    both.in_town().await?;
    pair::meet(&mut both.a, &mut both.b).await?;
    pair::invite(&mut both.a, &both.b).await?;
    let start = Instant::now();
    invitation(&mut both.b).await?;
    both.a.idle(Duration::from_secs(25)).await?;
    ensure!(
        both.endings() == seen,
        "the invitation ended after less than 25 s"
    );
    both.ensure_closed(seen, [TradeClosed::Expired; 2]).await?;
    let lasted = start.elapsed().as_secs_f32();
    ensure!(
        (28.0..34.0).contains(&lasted),
        "the invitation lasted {lasted:.1} s instead of 30"
    );
    Ok(())
}

async fn died(both: &mut Pair, seen: [usize; 2]) -> Result<()> {
    let backend = both.a.backend();
    let map = backend.data.maps.by_key(HUNTING_MAP).context("no meadow")?;
    let bandit = backend.data.monsters.id_of("bandit");
    let bandits = map.spawner.iter().find(|s| Some(s.monster) == bandit);
    let bandits = ground(bandits.context("no bandits in the meadow")?.center);
    // They start out of sight of the bandits.
    let quiet = Vec3 {
        z: bandits.z + 26.0,
        ..bandits
    };
    both.a.travel(HUNTING_MAP).await?;
    both.a.go_to(quiet, 1.0).await?;
    half_done(both).await?;
    let deadline = Instant::now() + Duration::from_secs(90);
    while both.endings() == seen {
        ensure!(
            Instant::now() < deadline,
            "the bandits killed nobody in 90 s"
        );
        let (a, b) = tokio::join!(
            both.a.frame_toward(bandits, 0.5),
            both.b.frame_toward(bandits, 0.5)
        );
        a?;
        b?;
    }
    ensure!(
        both.a.me()?.dead || both.b.me()?.dead,
        "the trade ended before anybody died: {:?}",
        both.a.view.trading.closed.last()
    );
    both.ensure_closed(seen, [TradeClosed::Died; 2]).await?;
    both.in_town().await
}

// ------------------------------------------------------------------ broken

async fn broken(
    backend: &'static Backend,
    both: &mut Pair,
    stage: Stage,
    way: Break,
) -> Result<String> {
    let docker = &backend.docker;
    let before = both.stored().await?;
    let seen = both.endings();
    let offers = both.agree().await?;
    pair::confirm_first(&mut both.a, &mut both.b).await?;

    let character = both.a.character_id()?;
    let evidence = match stage {
        Stage::OneConfirmed => {
            docker.kill(CORE_TOWN).await?;
            "one side had confirmed, the other not".to_owned()
        }
        Stage::BothConfirmed => {
            during(
                backend,
                both,
                way,
                Point::Character(character),
                "SELECT 1 FROM characters",
            )
            .await?
        }
        Stage::WritingItems => {
            during(
                backend,
                both,
                way,
                Point::ItemAudit,
                "INSERT INTO item_audit",
            )
            .await?
        }
        Stage::WritingGold => {
            during(
                backend,
                both,
                way,
                Point::GoldAudit,
                "INSERT INTO gold_audit",
            )
            .await?
        }
        Stage::AnswerLost => answer_lost(backend, both, way, character).await?,
        Stage::NotYetTold => not_yet_told(backend, both, way, character, &before, &offers).await?,
    };

    let expected = stage.exchanges().then_some(&offers);
    if way == Break::DatabaseCut {
        // The core lives on, so both are told what became of it.
        let told = if stage.exchanges() {
            TradeClosed::Completed
        } else {
            TradeClosed::Failed
        };
        both.ensure_closed(seen, [told; 2]).await?;
    } else {
        for bot in [&mut both.a, &mut both.b] {
            let why = bot.wait_thrown_out(Duration::from_secs(20)).await?;
            let fits = match way {
                Break::CoreKilled => why == Interruption::LeftWorld(LeaveReason::CoreUnavailable),
                _ => matches!(why, Interruption::Closed(_)),
            };
            ensure!(fits, "{} was interrupted by: {why}", bot.name);
        }
        ensure!(
            both.endings() == seen,
            "inconclusive: the bots were told how the trade ended"
        );
        docker.restore().await?;
        for bot in [&mut both.a, &mut both.b] {
            bot.recover(RECOVERY).await?;
        }
    }
    both.ensure_state(&before, expected).await?;
    both.ensure_told().await?;
    audit::run(&both.pool, &backend.data)
        .await?
        .ensure_clean()?;
    let result = if expected.is_some() {
        "everything exchanged"
    } else {
        "nothing changed"
    };
    Ok(format!("{evidence}; {result}"))
}

/// The second confirmation, held up at `point`, where the trade is broken.
async fn during(
    backend: &'static Backend,
    both: &mut Pair,
    way: Break,
    point: Point,
    statement: &str,
) -> Result<String> {
    let hold = Hold::at(backend, point).await?;
    pair::confirm(&mut both.b)?;
    let waiting = hold.caught(statement).await?;
    strike(backend, &both.pool, way, &waiting, Some(&hold)).await?;
    hold.release().await?;
    Ok(format!("hit while the core was at {statement:?}"))
}

async fn strike(
    backend: &'static Backend,
    pool: &PgPool,
    way: Break,
    waiting: &Waiting,
    hold: Option<&Hold>,
) -> Result<()> {
    match way {
        Break::DatabaseCut => {
            if let Some(hold) = hold {
                hold.ensure_still_waiting(waiting).await?;
            }
            hold::cut(pool, waiting).await
        }
        Break::CoreKilled => {
            backend.docker.kill(CORE_TOWN).await?;
            if let Some(hold) = hold {
                hold.ensure_still_waiting(waiting).await?;
            }
            Ok(())
        }
        other => bail!("{other:?} does not fit this stage"),
    }
}

/// The transaction is on disk, but the core never gets the answer.
async fn answer_lost(
    backend: &'static Backend,
    both: &mut Pair,
    way: Break,
    character: Uuid,
) -> Result<String> {
    // The first lock is only for learning which process it is.
    let hold = Hold::at(backend, Point::Character(character)).await?;
    pair::confirm(&mut both.b)?;
    let waiting = hold.caught("SELECT 1 FROM characters").await?;
    let commit = CommitHold::start(backend).await?;
    let struck = async {
        hold.release().await?;
        commit.caught(waiting.pid).await?;
        strike(backend, &both.pool, way, &waiting, None).await
    }
    .await;
    commit.release().await?;
    struck?;
    Ok("hit while the core waited for the answer to COMMIT".into())
}

/// The trade is stored while the way to the players is gone.
async fn not_yet_told(
    backend: &'static Backend,
    both: &mut Pair,
    way: Break,
    character: Uuid,
    before: &[Holdings; 2],
    offers: &[Offer; 2],
) -> Result<String> {
    let hold = Hold::at(backend, Point::Character(character)).await?;
    pair::confirm(&mut both.b)?;
    let waiting = hold.caught("SELECT 1 FROM characters").await?;
    backend.docker.kill(GATEWAY).await?;
    hold.ensure_still_waiting(&waiting).await?;
    hold.release().await?;
    let deadline = Instant::now() + Duration::from_secs(8);
    while let Err(error) = both.ensure_state(before, Some(offers)).await {
        if Instant::now() > deadline {
            return Err(error.context("the confirmed trade was not stored without its players"));
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    if way == Break::GatewayAndCoreKilled {
        backend.docker.kill(CORE_TOWN).await?;
    }
    Ok("stored after the gateway was gone, before anybody was told".into())
}

#[cfg(test)]
mod tests {
    use super::*;
    use protocol::{ItemLocation, ItemView, MapId};

    const PELT: ItemId = ItemId(1);
    const SWORD: ItemId = ItemId(2);
    const RING: ItemId = ItemId(3);

    fn holdings(items: &[(ItemId, u16)], gold: i64) -> Holdings {
        let item = |(slot, (template, quantity)): (usize, &(ItemId, u16))| ItemView {
            id: Uuid::from_u128(slot as u128),
            template: *template,
            location: ItemLocation::Bag,
            slot: slot as u16,
            quantity: *quantity,
        };
        Holdings {
            items: items.iter().enumerate().map(item).collect(),
            gold,
            map: MapId(1),
            owner_core: None,
            owner_epoch: 1,
        }
    }

    fn offer(units: &[(ItemId, u32)], gold: u64) -> Offer {
        Offer {
            items: vec![],
            units: units.iter().copied().collect(),
            gold,
        }
    }

    #[test]
    fn what_is_agreed_is_added_and_taken_away() {
        let before = holdings(&[(PELT, 7), (SWORD, 1), (PELT, 20)], 100);
        let (units, gold) = after(
            &before,
            &offer(&[(PELT, 20), (SWORD, 1)], 30),
            &offer(&[(RING, 1), (PELT, 2)], 5),
        )
        .unwrap();
        assert_eq!(units, BTreeMap::from([(PELT, 9), (RING, 1)]));
        assert_eq!(gold, 75);
        assert!(after(&before, &offer(&[(SWORD, 2)], 0), &offer(&[], 0)).is_err());
    }
}
