//! `bots check borders`: the areas of the large map, each run by a core of its own. Somebody
//! walks to and fro over a border under the eyes of another, and a group fights around camps
//! that lie on both sides of one. Nobody may notice, and nothing may be lost. Within the overlap
//! zone nobody may change the core.

use std::collections::BTreeSet;
use std::time::Duration;

use anyhow::{ensure, Context, Result};
use collision::distance;
use gamedata::areas::{AreaGrid, KEEP};
use gamedata::MapDef;
use protocol::Vec3;
use sqlx::PgPool;
use tokio::task::JoinSet;
use tokio::time::Instant;
use uuid::Uuid;

use crate::audit;
use crate::backend::Backend;
use crate::bot::ground;
use crate::fighter::{play_frame, Fighter, Style};
use crate::seed::{newcomer_with, Seed};

const MAP: &str = "world";
/// How far to each side the walker goes: first within the overlap zone, then beyond it.
const NEAR: f32 = 12.0;
const APART: f32 = KEEP + 6.0;
const WIGGLES: u32 = 6;
const WALKS: u32 = 4;
/// The same for somebody who goes round the corner of four areas, and how often.
const CORNER: f32 = 9.0;
const WIDE_CORNER: f32 = KEEP + 8.0;
const ROUNDS: u32 = 3;
/// No monster notices the walkers from so far away.
const QUIET: f32 = 30.0;
const HUNTERS: usize = 6;
const HUNT: Duration = Duration::from_secs(90);
/// Longest pause without news from the server that nobody notices.
const PAUSE: Duration = Duration::from_millis(500);

pub async fn run(backend: &'static Backend) -> Result<String> {
    let id = backend.map_id(MAP)?;
    let map = backend.data.maps.get(id).context("no such map")?;
    let grid = AreaGrid::of(map).with_context(|| format!("{MAP} is not cut into areas"))?;
    let walked = walk(backend, map, &grid).await?;
    let circled = circle(backend, map, &grid).await?;
    let fought = fight(backend, map, &grid).await?;
    audit::check(&backend.database()?, &backend.data).await?;
    Ok(format!("{walked}; {circled}; {fought}"))
}

/// The core that owns a character, by the database.
async fn owner(database: &PgPool, character: Uuid) -> Result<Option<String>> {
    let query = sqlx::query_scalar("SELECT owner_core FROM characters WHERE id = $1");
    Ok(query.bind(character).fetch_one(database).await?)
}

/// Two places on both sides of a border with nothing between them and no monsters around.
fn crossing(backend: &Backend, map: &MapDef, grid: &AreaGrid) -> Option<[Vec3; 2]> {
    let solids = backend.solids.get(&map.id)?;
    let (min, _) = grid.rect(0);
    let step = grid.rect(0).1[0] - min[0];
    let borders = (1..3u8).map(|n| min[0] + step * f32::from(n));
    let places = borders.flat_map(|x| (0..190u16).map(move |n| (x, 8.0 + f32::from(n) * 8.0)));
    places
        .map(|(x, z)| [ground([x - APART, z]), ground([x + APART, z])])
        .find(|[from, to]| {
            let quiet = map.spawner.iter().all(|s| {
                let at = ground(s.center);
                distance(at, *from).min(distance(at, *to)) > QUIET
            });
            let open = [-2.0, 0.0, 2.0].iter().all(|side| {
                let [from, to] = [from, to].map(|at| Vec3::new(at.x, 0.0, at.z + side));
                solids.is_path_free(from, to, 0.6) && solids.is_path_free(to, from, 0.6)
            });
            quiet && open
        })
}

async fn walk(backend: &'static Backend, map: &MapDef, grid: &AreaGrid) -> Result<String> {
    let [from, to] = crossing(backend, map, grid).context("no open place at any border")?;
    let at = |place| Seed {
        place: Some((MAP, place)),
        ..Seed::default()
    };
    let mut watcher = newcomer_with(backend, at(to)).await?;
    let mut walker = newcomer_with(backend, at(from)).await?;
    watcher.idle(Duration::from_secs(1)).await?;
    let me = walker.me()?.id;
    let (name, character) = (walker.name.clone(), walker.character_id()?);
    let database = backend.database()?;
    let mut owners = BTreeSet::new();
    let watching = tokio::spawn(async move {
        watcher.view.counters.longest_silence = Duration::ZERO;
        let appeared = watcher.view.counters.players_appeared;
        watcher
            .idle(Duration::from_secs(WALKS as u64 * 10 + 30))
            .await?;
        let counters = &watcher.view.counters;
        ensure!(
            counters.players_appeared == appeared && watcher.view.player(&name).is_some(),
            "the walker vanished for the watcher"
        );
        let silence = counters.longest_silence;
        watcher.disconnect().await;
        Ok(silence)
    });
    // Nobody has listened for it while the watcher got ready.
    walker.idle(Duration::from_millis(500)).await?;
    walker.view.counters.longest_silence = Duration::ZERO;
    let middle = (from.x + to.x) / 2.0;
    let near = [NEAR, -NEAR].map(|side| ground([middle + side, from.z]));
    let first = owner(&database, character).await?;
    for n in 0..WIGGLES {
        walker.go_to(near[n as usize % 2], 0.8).await?;
        let now = owner(&database, character).await?;
        ensure!(
            now == first,
            "went from {first:?} to {now:?} in the overlap zone"
        );
    }
    for n in 0..WALKS {
        let goal = if n % 2 == 0 { to } else { from };
        walker.go_to(goal, 0.8).await?;
        walker.idle(Duration::from_millis(500)).await?;
        owners.extend(owner(&database, character).await?);
        ensure!(walker.me()?.id == me, "the walker is somebody else now");
    }
    let watched: Duration = watching.await??;
    let errors = walker.prediction_errors();
    let worst = errors.iter().copied().fold(0.0, f32::max);
    let silence = walker.view.counters.longest_silence;
    ensure!(
        owners.len() == 2,
        "owned by {owners:?}; it must be two cores"
    );
    ensure!(
        silence < PAUSE && watched < PAUSE,
        "no news for {} ms for the walker, {} ms for the watcher",
        silence.as_millis(),
        watched.as_millis()
    );
    ensure!(worst < 0.1, "the walker was put {worst} m back");
    walker.disconnect().await;
    let summary = format!(
        "{WIGGLES} times over the border at {from:?} within the overlap zone: the same core; \
         {WALKS} times to beyond it: owned by {owners:?} in turn, longest pause {} ms, \
         {} ms for the one who watched, prediction off by {worst:.3} m at most",
        silence.as_millis(),
        watched.as_millis()
    );
    println!("{summary}");
    Ok(summary)
}

/// Round the quietest of the places where four areas meet: close to it nothing happens, farther
/// out it is on all four cores in turn.
async fn circle(backend: &'static Backend, map: &MapDef, grid: &AreaGrid) -> Result<String> {
    let solids = backend.solids.get(&map.id).context("no such map")?;
    let ([min_x, min_z], [max_x, max_z]) = grid.rect(0);
    let (step_x, step_z) = (max_x - min_x, max_z - min_z);
    let corners = [(1.0, 1.0), (2.0, 1.0), (1.0, 2.0), (2.0, 2.0)];
    let corners = corners.map(|(x, z)| ground([min_x + step_x * x, min_z + step_z * z]));
    let around = |corner: Vec3, far: f32| {
        [(-1.0, -1.0), (1.0, -1.0), (1.0, 1.0), (-1.0, 1.0)].map(|(x, z)| {
            let at = Vec3::new(corner.x + x * far, 0.0, corner.z + z * far);
            let at = solids.nearest_free(at, 0.6).unwrap_or(at);
            solids.ground_at([at.x, at.z])
        })
    };
    // Nothing in the way of the wide circle, and no camp near it.
    let rank = |corner: &Vec3| {
        let wide = around(*corner, WIDE_CORNER);
        let ways = wide.iter().zip(wide.iter().cycle().skip(1));
        let free = ways.filter(|(a, b)| solids.is_path_free(**a, **b, 0.8));
        let camps = map.spawner.iter().map(|s| (s.radius, ground(s.center)));
        let away =
            camps.flat_map(|(r, camp)| wide.map(|at| distance(ground([at.x, at.z]), camp) - r));
        (free.count(), away.fold(f32::MAX, f32::min))
    };
    let corner = corners
        .into_iter()
        .map(|corner| (rank(&corner), corner))
        .max_by(|(a, _), (b, _)| a.0.cmp(&b.0).then(a.1.total_cmp(&b.1)));
    let ((free, camp), corner) = corner.context("no corners")?;
    println!("round {corner:?}: {free} of 4 ways are free, the next camp is {camp:.0} m away");
    let [around, wide] = [CORNER, WIDE_CORNER].map(|far| around(corner, far));
    let seed = Seed {
        place: Some((MAP, around[0])),
        ..Seed::default()
    };
    let mut bot = newcomer_with(backend, seed).await?;
    let (me, character, database) = (bot.me()?.id, bot.character_id()?, backend.database()?);
    let mut owners = BTreeSet::new();
    for _ in 0..ROUNDS {
        for goal in around {
            bot.go_to(goal, 1.0).await?;
            owners.extend(owner(&database, character).await?);
            ensure!(bot.me()?.id == me, "somebody else after a corner");
        }
    }
    let close = owners.len();
    for goal in wide.into_iter().chain([wide[0]]) {
        bot.go_to(goal, 1.0).await?;
        bot.idle(Duration::from_millis(500)).await?;
        owners.extend(owner(&database, character).await?);
        ensure!(bot.me()?.id == me, "somebody else after a corner");
    }
    let worst = bot.prediction_errors().into_iter().fold(0.0, f32::max);
    let silence = bot.view.counters.longest_silence;
    let alive = bot.view.counters.deaths == 0;
    bot.disconnect().await;
    let summary = format!(
        "{ROUNDS} times round the corner {corner:?} at {CORNER} m: {close} core; once at \
         {WIDE_CORNER} m: owned by {owners:?}, longest pause {} ms, \
         prediction off by {worst:.3} m at most",
        silence.as_millis()
    );
    println!("{summary}");
    ensure!(alive, "inconclusive, it died: {summary}");
    ensure!(close == 1, "in the overlap zone it must be one: {summary}");
    ensure!(owners.len() == 4, "it must be four cores: {summary}");
    ensure!(
        silence < PAUSE && worst < 0.1,
        "that was noticed: {summary}"
    );
    Ok(summary)
}

/// Between two camps, one on each side.
fn camps(map: &MapDef, grid: &AreaGrid) -> Option<Vec3> {
    let area = |at: [f32; 2]| grid.index_at(at[0], at[1]);
    let pairs = map.spawner.iter().flat_map(|one| {
        let others = map.spawner.iter();
        let others = others.filter(move |other| area(other.center) != area(one.center));
        others.map(move |other| (ground(one.center), ground(other.center)))
    });
    let (one, other) = pairs.min_by(|a, b| distance(a.0, a.1).total_cmp(&distance(b.0, b.1)))?;
    let middle = Vec3::new((one.x + other.x) / 2.0, 0.0, (one.z + other.z) / 2.0);
    (distance(one, other) < 30.0).then_some(middle)
}

struct Hunted {
    kills: u32,
    looted: u32,
    gold: u64,
    deaths: u32,
    hits: u32,
    silence: Duration,
    changes: u32,
    worst: f32,
}

async fn hunt(backend: &'static Backend, map: protocol::MapId, camp: Vec3) -> Result<Hunted> {
    let seed = Seed {
        items: &[
            ("bandit_saber", 1),
            ("health_potion", 10),
            ("health_potion", 10),
        ],
        place: Some((MAP, camp)),
        ..Seed::default()
    };
    let mut bot = newcomer_with(backend, seed).await?;
    let character = bot.character_id()?;
    let me = bot.me()?.id;
    let database = backend.database()?;
    let mut fighter = Fighter::new(map, camp, Style::default());
    let (mut last, mut changes, mut asked) = (None, 0, Instant::now());
    let end = Instant::now() + HUNT;
    while Instant::now() < end {
        play_frame(&mut bot, &mut fighter).await?;
        ensure!(bot.me()?.id == me, "{} is somebody else now", bot.name);
        if asked.elapsed() > Duration::from_millis(500) {
            asked = Instant::now();
            let owner = owner(&database, character).await?;
            changes += u32::from(last.is_some() && last != owner);
            last = owner;
        }
    }
    // What is still being written.
    bot.idle(Duration::from_secs(2)).await?;
    let gold: i64 = sqlx::query_scalar("SELECT gold FROM characters WHERE id = $1")
        .bind(character)
        .fetch_one(&database)
        .await?;
    let counters = bot.view.counters.clone();
    let worst = bot.prediction_errors().into_iter().fold(0.0, f32::max);
    let name = bot.name.clone();
    bot.disconnect().await;
    ensure!(
        counters.shop_deals > 0 || gold == i64::try_from(counters.gold_looted)?,
        "{name} was told of {} gold and has {gold}",
        counters.gold_looted
    );
    Ok(Hunted {
        kills: counters.kills,
        looted: counters.items_looted,
        gold: counters.gold_looted,
        deaths: counters.deaths,
        hits: counters.hits_taken,
        silence: counters.longest_silence,
        changes,
        worst,
    })
}

async fn fight(backend: &'static Backend, map: &MapDef, grid: &AreaGrid) -> Result<String> {
    let camp = camps(map, grid).context("no camps on both sides of a border")?;
    let mut hunters = JoinSet::new();
    for _ in 0..HUNTERS {
        hunters.spawn(hunt(backend, map.id, camp));
    }
    let mut all = Vec::new();
    while let Some(hunted) = hunters.join_next().await {
        all.push(hunted??);
    }
    let sum = |of: fn(&Hunted) -> u32| all.iter().map(of).sum::<u32>();
    let silence = all.iter().map(|h| h.silence).max().unwrap_or_default();
    let worst = all.iter().map(|h| h.worst).fold(0.0, f32::max);
    let gold: u64 = all.iter().map(|h| h.gold).sum();
    let (kills, changes) = (sum(|h| h.kills), sum(|h| h.changes));
    let summary = format!(
        "{HUNTERS} hunters at the camps around {camp:?} for {} s: {kills} kills, {} hits taken, {} units and \
         {gold} gold looted, {} deaths, {changes} changes of the core; longest pause {} ms, \
         prediction off by {worst:.3} m at most",
        HUNT.as_secs(),
        sum(|h| h.hits),
        sum(|h| h.looted),
        sum(|h| h.deaths),
        silence.as_millis(),
    );
    println!("{summary}");
    ensure!(kills > 0, "inconclusive: {summary}");
    // Whoever dies wakes up elsewhere and comes back.
    let most = HUNTERS as u32 + 2 * sum(|h| h.deaths);
    ensure!(
        changes <= most,
        "too many changes of the core for a fight at a border: {summary}"
    );
    ensure!(silence < PAUSE, "somebody noticed: {summary}");
    Ok(summary)
}
