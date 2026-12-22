//! `bots load`: many bots play for a while; the core must keep its tick time.

use std::time::Duration;

use anyhow::{bail, ensure, Result};
use tokio::time::{interval, Instant, MissedTickBehavior};

use crate::audit;
use crate::backend::Backend;
use crate::crew::{Crew, Log};
use crate::docker::{CoreStats, CORE};
use crate::fighter::Style;

const TICK_LIMIT_MICROS: u32 = 50_000;
/// A bot that neither moves nor hits nor loots for this long is stuck.
const STUCK: Duration = Duration::from_secs(60);
/// A bot that hears nothing for this long is as good as disconnected.
const SILENCE: Duration = Duration::from_secs(3);
const SAMPLE_EVERY: Duration = Duration::from_secs(10);

struct Sample {
    stats: CoreStats,
    docker_memory: u64,
}

pub async fn run(backend: &'static Backend, bots: usize, length: Duration) -> Result<String> {
    ensure!(bots > 0, "no bots, no load");
    let docker = &backend.docker;
    let run_before = docker.runs(&[CORE]).await?;
    let ramp = Instant::now();
    let mut crew = Crew::assemble(backend, bots, Style::default()).await?;
    println!(
        "{bots} bots entered the world in {} s",
        ramp.elapsed().as_secs()
    );
    tokio::time::sleep(Duration::from_secs(5)).await;
    crew.reset_silence();
    let before = Totals::of(&crew.logs());
    docker.core_stats(true).await?;
    let start = Instant::now();

    let mut samples = Vec::new();
    let mut rtts = Vec::new();
    let mut ticker = interval(SAMPLE_EVERY.min(length));
    ticker.set_missed_tick_behavior(MissedTickBehavior::Delay);
    ticker.tick().await;
    while start.elapsed() < length {
        // The last sample is taken at the end, not after it.
        tokio::select! {
            _ = ticker.tick() => {}
            _ = tokio::time::sleep_until(start + length) => {}
        }
        let sample = Sample {
            stats: docker.core_stats(false).await?,
            docker_memory: docker.memory(CORE).await?,
        };
        rtts.extend(crew.logs().iter().map(|l| l.rtt));
        if samples.len() % 3 == 0 {
            let s = &sample.stats;
            println!(
                "{:4} s: {} players, {} monsters, tick median {} p99 {} max {} us, core memory {} MiB",
                start.elapsed().as_secs(),
                s.players,
                s.monsters,
                s.tick_p50_micros,
                s.tick_p99_micros,
                s.tick_max_micros,
                mib(s.memory_rss_bytes)
            );
        }
        crew.ensure_alive().await?;
        ensure!(
            sample.stats.players as usize >= bots,
            "the core has only {} of {bots} players",
            sample.stats.players
        );
        samples.push((start.elapsed(), sample));
    }
    let logs = crew.logs();
    judge_bots(backend, &crew, &logs, length)?;
    docker.ensure_undisturbed(&run_before).await?;
    let summary = report(backend, bots, &samples, rtts, &before, &Totals::of(&logs))?;
    // Requests under way may finish before the books are checked.
    crew.order(|o| {
        o.style = Style {
            keep_items: true,
            hoard: true,
            ..o.style
        }
    });
    tokio::time::sleep(Duration::from_secs(2)).await;
    for bot in crew.dismiss().await? {
        bot.disconnect().await;
    }
    audit::check(&backend.database()?, &backend.data).await?;
    Ok(summary)
}

#[derive(Debug, Default)]
struct Totals {
    kills: u32,
    hits: u32,
    looted: u32,
    deaths: u32,
    operations: u32,
    walked: f32,
}

impl Totals {
    fn of(logs: &[Log]) -> Self {
        let sum = |count: fn(&Log) -> u32| logs.iter().map(count).sum();
        Self {
            kills: sum(|l| l.counters.kills),
            hits: sum(|l| l.counters.hits_dealt),
            looted: sum(|l| l.counters.items_looted),
            deaths: sum(|l| l.counters.deaths),
            operations: sum(|l| l.counters.operations_done),
            walked: logs.iter().map(|l| l.walked).sum(),
        }
    }
}

/// How many monsters the spawners can deliver in this time.
fn monsters_in(backend: &Backend, length: Duration) -> usize {
    let data = &backend.data;
    let spawners = data.maps.values().flat_map(|m| &m.spawner);
    let each = spawners.map(|s| {
        let respawn = data
            .monsters
            .get(&s.monster)
            .map_or(u32::MAX, |m| m.respawn_secs);
        s.count as usize * (1 + (length.as_secs() / u64::from(respawn.max(1))) as usize)
    });
    each.sum()
}

fn judge_bots(backend: &Backend, crew: &Crew, logs: &[Log], length: Duration) -> Result<()> {
    let longest = crew.ensure_undisturbed(0, SILENCE)?;
    for (member, log) in crew.members.iter().zip(logs) {
        let idle = log.longest_idle;
        ensure!(
            idle < STUCK,
            "{} made no progress for {} s",
            member.name,
            idle.as_secs()
        );
        ensure!(
            log.walked > 5.0,
            "{} walked only {:.1} m",
            member.name,
            log.walked
        );
    }
    let twice: u32 = logs.iter().map(|l| l.counters.duplicate_players).sum();
    ensure!(
        twice == 0,
        "characters were seen twice at once {twice} times"
    );
    if !backend.movement_only {
        let hitters = logs.iter().filter(|l| l.counters.hits_dealt > 0).count();
        // Many bots share few monsters, so not everybody can get one soon.
        let wanted = logs.len().min(monsters_in(backend, length)) / 2;
        println!("{hitters} of {} bots hit a monster", logs.len());
        ensure!(
            hitters > 0 && hitters >= wanted,
            "at least {wanted} bots should have hit a monster"
        );
    }
    let gave_up: u32 = logs.iter().map(|l| l.times_stuck).sum();
    println!(
        "bots: 0 disconnected, 0 stuck ({gave_up} times one gave up a target it could not reach), longest pause \
         between updates {} ms",
        longest.as_millis()
    );
    Ok(())
}

fn report(
    backend: &Backend,
    bots: usize,
    samples: &[(Duration, Sample)],
    mut rtts: Vec<Duration>,
    before: &Totals,
    after: &Totals,
) -> Result<String> {
    let (Some((_, first)), Some((elapsed, last))) = (samples.first(), samples.last()) else {
        bail!("no samples were taken")
    };
    let stats = &last.stats;
    let minutes = elapsed.as_secs_f32() / 60.0;
    let per_minute = |after: u32, before: u32| (after - before) as f32 / minutes;
    let peak = |of: fn(&Sample) -> u64| samples.iter().map(|(_, s)| of(s)).max().unwrap_or(0);
    rtts.sort();
    let rtt = |percent: usize| {
        rtts.get(rtts.len() * percent / 100)
            .copied()
            .unwrap_or_default()
            .as_secs_f32()
            * 1000.0
    };
    let expected = elapsed.as_secs_f32() * protocol::TICK_HZ as f32;

    println!(
        "core: {} ticks in {} s, median {} us, p99 {} us, max {} us, {} over 50 ms",
        stats.ticks,
        elapsed.as_secs(),
        stats.tick_p50_micros,
        stats.tick_p99_micros,
        stats.tick_max_micros,
        stats.overrun_ticks
    );
    println!(
        "core memory start/peak/end: {}/{}/{} MiB resident, {}/{}/{} MiB by docker stats; at most {} database jobs waiting",
        mib(first.stats.memory_rss_bytes),
        mib(peak(|s| s.stats.memory_rss_bytes)),
        mib(stats.memory_rss_bytes),
        mib(first.docker_memory),
        mib(peak(|s| s.docker_memory)),
        mib(last.docker_memory),
        peak(|s| u64::from(s.stats.pending_db_jobs))
    );
    let (kills, looted) = (
        per_minute(after.kills, before.kills),
        per_minute(after.looted, before.looted),
    );
    println!(
        "per minute: {kills:.1} kills, {looted:.1} items looted, {:.0} hits, {:.1} deaths, {:.0} item operations, {:.0} m walked",
        per_minute(after.hits, before.hits),
        per_minute(after.deaths, before.deaths),
        per_minute(after.operations, before.operations),
        (after.walked - before.walked) / minutes
    );
    println!(
        "round trip to the gateway: median {:.1} ms, p99 {:.1} ms",
        rtt(50),
        rtt(99)
    );

    ensure!(
        stats.tick_p99_micros < TICK_LIMIT_MICROS,
        "the 99th percentile of the tick time is {} us, the limit is {TICK_LIMIT_MICROS}",
        stats.tick_p99_micros
    );
    // Falling behind shows as missing ticks. The time includes taking the
    // last sample (docker stats takes about two seconds).
    ensure!(
        stats.ticks as f32 > expected * 0.99 - 80.0,
        "only {} of about {expected:.0} ticks happened",
        stats.ticks
    );
    ensure!(
        backend.movement_only || (kills > 0.0 && looted > 0.0),
        "nobody killed or looted anything"
    );
    Ok(format!(
        "{bots} bots, {minutes:.1} min: tick median {} p99 {} max {} us, {} over 50 ms; memory peak {} MiB; \
         {kills:.0} kills and {looted:.0} items per minute",
        stats.tick_p50_micros,
        stats.tick_p99_micros,
        stats.tick_max_micros,
        stats.overrun_ticks,
        mib(peak(|s| s.stats.memory_rss_bytes))
    ))
}

fn mib(bytes: u64) -> String {
    format!("{:.1}", bytes as f64 / 1024.0 / 1024.0)
}
