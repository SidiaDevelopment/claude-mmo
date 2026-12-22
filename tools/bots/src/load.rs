//! `bots load`: many bots do everything there is to do on both maps for a
//! while; both cores must keep their tick time.

use std::time::Duration;

use anyhow::{bail, ensure, Result};
use tokio::time::{interval, Instant, MissedTickBehavior};

use crate::audit;
use crate::backend::Backend;
use crate::crew::{Crew, Log};
use crate::docker::{CoreStats, CORES, SERVICES};
use crate::fighter::Style;

const TICK_LIMIT_MICROS: u32 = 50_000;
/// A bot that neither moves nor hits nor loots for this long is stuck.
const STUCK: Duration = Duration::from_secs(60);
/// A bot that hears nothing for this long is as good as disconnected.
const SILENCE: Duration = Duration::from_secs(3);
const SAMPLE_EVERY: Duration = Duration::from_secs(10);
/// The cooldowns, the walk and the wait of one trip to town take this long at
/// most; shorter runs cannot be expected to show everything.
const LONG_ENOUGH_FOR_EVERYTHING: Duration = Duration::from_secs(420);

struct Sample {
    /// In the order of `CORES`.
    cores: Vec<(CoreStats, u64)>,
}

impl Sample {
    fn players(&self) -> usize {
        self.cores.iter().map(|(s, _)| s.players as usize).sum()
    }
}

const PLAY: Style = Style {
    hoard: false,
    keep_items: false,
    churn: 0,
    peaceful: false,
    roam: true,
    errands: true,
    hurry: false,
    brisk: false,
};

pub async fn run(backend: &'static Backend, bots: usize, length: Duration) -> Result<String> {
    ensure!(bots > 0, "no bots, no load");
    let docker = &backend.docker;
    let run_before = docker.runs(&SERVICES).await?;
    let ramp = Instant::now();
    let mut crew = Crew::assemble(backend, bots, PLAY).await?;
    println!(
        "{bots} bots entered the world and walked to the hunting grounds in {} s",
        ramp.elapsed().as_secs()
    );
    tokio::time::sleep(Duration::from_secs(5)).await;
    crew.reset_silence();
    let before = Totals::of(&crew.logs());
    for core in CORES {
        docker.core_stats(core, true).await?;
    }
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
        let mut sample = Sample { cores: Vec::new() };
        for core in CORES {
            let stats = docker.core_stats(core, false).await?;
            sample.cores.push((stats, docker.memory(core).await?));
        }
        rtts.extend(crew.logs().iter().map(|l| l.rtt));
        if samples.len() % 3 == 0 {
            println!("{:4} s:{}", start.elapsed().as_secs(), describe(&sample));
        }
        crew.ensure_alive().await?;
        // A few are between the maps, and the cores are asked one by one.
        ensure!(
            sample.players() + 2 + bots / 20 >= bots,
            "the cores together have only {} of {bots} players",
            sample.players()
        );
        samples.push((start.elapsed(), sample));
    }
    let logs = crew.logs();
    judge_bots(backend, &crew, &logs, length)?;
    docker.ensure_undisturbed(&run_before).await?;
    let summary = report(bots, &samples, rtts, &before, &Totals::of(&logs), length)?;
    // Requests under way may finish before the books are checked.
    crew.order(|o| {
        o.style = Style {
            keep_items: true,
            hoard: true,
            errands: false,
            ..o.style
        }
    });
    tokio::time::sleep(Duration::from_secs(3)).await;
    for bot in crew.dismiss().await? {
        bot.disconnect().await;
    }
    audit::check(&backend.database()?, &backend.data).await?;
    Ok(summary)
}

fn describe(sample: &Sample) -> String {
    let core = |(name, (s, _)): (&str, &(CoreStats, u64))| {
        format!(
            " {name}: {} players, {} monsters, tick median {} p99 {} max {} us, {} MiB;",
            s.players,
            s.monsters,
            s.tick_p50_micros,
            s.tick_p99_micros,
            s.tick_max_micros,
            mib(s.memory_rss_bytes)
        )
    };
    CORES.into_iter().zip(&sample.cores).map(core).collect()
}

#[derive(Debug, Default)]
struct Totals {
    kills: u32,
    hits: u32,
    looted: u32,
    deaths: u32,
    operations: u32,
    shop_deals: u32,
    trades: u32,
    portals: u32,
    chats: u32,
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
            shop_deals: sum(|l| l.counters.shop_deals),
            trades: sum(|l| l.counters.trades_completed),
            portals: sum(|l| l.counters.map_changes),
            chats: sum(|l| l.counters.chats_heard),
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
        let trips: u32 = logs.iter().map(|l| l.errands_done).sum();
        println!("{trips} trips to town finished");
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
    bots: usize,
    samples: &[(Duration, Sample)],
    mut rtts: Vec<Duration>,
    before: &Totals,
    after: &Totals,
    length: Duration,
) -> Result<String> {
    let (Some((_, first)), Some((elapsed, last))) = (samples.first(), samples.last()) else {
        bail!("no samples were taken")
    };
    let minutes = elapsed.as_secs_f32() / 60.0;
    let expected = elapsed.as_secs_f32() * protocol::TICK_HZ as f32;
    let mut cores = Vec::new();
    for (index, core) in CORES.into_iter().enumerate() {
        let of = |sample: &Sample| sample.cores.get(index).cloned();
        let (Some((start, docker_start)), Some((stats, docker_end))) = (of(first), of(last)) else {
            bail!("no samples of {core}")
        };
        let all: Vec<_> = samples.iter().filter_map(|(_, s)| of(s)).collect();
        let peak = all.iter().map(|(s, _)| s.memory_rss_bytes).max();
        let docker_peak = all.iter().map(|(_, memory)| *memory).max();
        let jobs = all.iter().map(|(s, _)| s.pending_db_jobs).max();
        let players = all.iter().map(|(s, _)| s.players).max();
        println!(
            "{core}: {} ticks in {} s, median {} us, p99 {} us, max {} us, {} over 50 ms; up to {} players",
            stats.ticks,
            elapsed.as_secs(),
            stats.tick_p50_micros,
            stats.tick_p99_micros,
            stats.tick_max_micros,
            stats.overrun_ticks,
            players.unwrap_or(0)
        );
        println!(
            "{core} memory start/peak/end: {}/{}/{} MiB resident, {}/{}/{} MiB by docker stats; at most {} \
             database jobs waiting",
            mib(start.memory_rss_bytes),
            mib(peak.unwrap_or(0)),
            mib(stats.memory_rss_bytes),
            mib(docker_start),
            mib(docker_peak.unwrap_or(0)),
            mib(docker_end),
            jobs.unwrap_or(0)
        );
        cores.push(format!(
            "{core} tick median {} p99 {} max {} us, {} MiB",
            stats.tick_p50_micros,
            stats.tick_p99_micros,
            stats.tick_max_micros,
            mib(peak.unwrap_or(0))
        ));
    }
    let done = |of: fn(&Totals) -> u32| of(after) - of(before);
    let (kills, looted) = (done(|t| t.kills), done(|t| t.looted));
    let (deals, trades) = (done(|t| t.shop_deals), done(|t| t.trades));
    let (portals, chats) = (done(|t| t.portals), done(|t| t.chats));
    println!(
        "in {minutes:.1} min: {kills} kills, {looted} units looted, {} hits, {} deaths, {} item operations, \
         {deals} shop deals, {} trades, {portals} portals taken, {chats} chat messages received, {:.0} m walked",
        done(|t| t.hits),
        done(|t| t.deaths),
        done(|t| t.operations),
        trades / 2,
        after.walked - before.walked
    );
    rtts.sort();
    let rtt = |percent: usize| {
        rtts.get(rtts.len() * percent / 100)
            .copied()
            .unwrap_or_default()
            .as_secs_f32()
            * 1000.0
    };
    println!(
        "round trip to the gateway: median {:.1} ms, p99 {:.1} ms",
        rtt(50),
        rtt(99)
    );

    for (index, core) in CORES.into_iter().enumerate() {
        let Some((stats, _)) = last.cores.get(index) else {
            bail!("no samples of {core}")
        };
        ensure!(
            stats.tick_p99_micros < TICK_LIMIT_MICROS,
            "the 99th percentile of the tick time of {core} is {} us, the limit is {TICK_LIMIT_MICROS}",
            stats.tick_p99_micros
        );
        // Falling behind shows as missing ticks. The time includes taking the
        // last sample (docker stats takes about two seconds per core).
        ensure!(
            stats.ticks as f32 > expected * 0.99 - 160.0,
            "only {} of about {expected:.0} ticks happened on {core}",
            stats.ticks
        );
    }
    ensure!(
        kills > 0 && looted > 0 && chats > 0,
        "nobody killed, looted or said anything"
    );
    if length >= LONG_ENOUGH_FOR_EVERYTHING {
        ensure!(
            deals > 0 && trades > 0 && portals > 0,
            "inconclusive: {deals} shop deals, {trades} trades and {portals} portals are not everything"
        );
    }
    Ok(format!(
        "{bots} bots, {minutes:.1} min: {}; {kills} kills, {looted} units looted, {deals} shop deals, {} trades, \
         {portals} portals, {chats} chats",
        cores.join("; "),
        trades / 2
    ))
}

fn mib(bytes: u64) -> String {
    format!("{:.1}", bytes as f64 / 1024.0 / 1024.0)
}
