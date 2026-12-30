//! How much the keeper and its database can do: cores played by this program ask a
//! real keeper process at rising rates. Needs `DATABASE_URL`, whose database name
//! has to begin with `mmo_test_`: it is dropped and created again.
//!
//! `cargo build --release -p keeper-service -p keeperload`, then
//! `target/release/keeperload`. See docs/notes/keeper.md for results.

mod players;

use std::process::{Child, Command, Stdio};
use std::sync::Arc;
use std::time::{Duration, Instant};

use anyhow::{bail, ensure, Context, Result};
use clap::Parser;
use gamedata::GameData;
use keeping::{FromKeeper, ToKeeper};
use players::{Goods, Players, Tally};
use rpc::keeper::core_frame::Msg;
use rpc::keeper::keeper_client::KeeperClient;
use rpc::keeper::{CoreFrame, GetStatsRequest, Hello, KeeperStats};
use sqlx::migrate::MigrateDatabase;
use sqlx::{PgPool, Postgres};
use svc_common::AttachSecret;
use sysinfo::{Pid, ProcessRefreshKind, ProcessesToUpdate, System};
use tokio::sync::mpsc;
use tokio_stream::wrappers::ReceiverStream;
use tonic::service::interceptor::InterceptedService;
use tonic::transport::Channel;
use uuid::Uuid;

static MIGRATOR: sqlx::migrate::Migrator = sqlx::migrate!("../../migrations");
const SECRET: &str = "only-for-the-load-measurement";
/// A core speaks once in a tick.
const TICK: Duration = Duration::from_millis(50);

#[derive(Parser)]
struct Options {
    /// Requests per second, of all cores together.
    #[arg(long, value_delimiter = ',', default_value = "100,1000,5000,20000")]
    rates: Vec<u32>,
    #[arg(long, default_value_t = 20)]
    seconds: u32,
    /// How the keeper groups: its window in milliseconds and the most requests in
    /// one transaction, such as 20:500. 0:1 is without grouping.
    #[arg(long, value_delimiter = ',', default_value = "20:500,0:1")]
    groupings: Vec<String>,
    #[arg(long, default_value_t = 9)]
    cores: usize,
    #[arg(long, default_value_t = 5000)]
    characters: usize,
    #[arg(long, default_value = "127.0.0.1:23057")]
    address: String,
}

type Client = KeeperClient<InterceptedService<Channel, AttachSecret>>;

fn client(address: &str) -> Result<Client> {
    let channel = svc_common::lazy_channel(&format!("http://{address}"))?;
    Ok(KeeperClient::with_interceptor(
        channel,
        AttachSecret::new(SECRET)?,
    ))
}

struct Keeper(Child);

impl Drop for Keeper {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn start_keeper(options: &Options, grouping: &str) -> Result<Keeper> {
    let (window, most) = grouping.split_once(':').context("a grouping like 20:500")?;
    let program =
        std::env::current_exe()?.with_file_name(format!("keeper{}", std::env::consts::EXE_SUFFIX));
    let child = Command::new(program)
        .env("KEEPER_GRPC_ADDR", &options.address)
        .env("KEEPER_WINDOW_MS", window)
        .env("KEEPER_MAX_BATCH", most)
        .env("INTERNAL_SECRET", SECRET)
        .env("LOG_LEVEL", "warn")
        .stdout(Stdio::inherit())
        .spawn()
        .context("starting the keeper: build it with the same profile")?;
    Ok(Keeper(child))
}

fn core_name(core: usize) -> String {
    format!("load-{core}")
}

async fn create_characters(pool: &PgPool, options: &Options) -> Result<Vec<Vec<Uuid>>> {
    let mut all = Vec::new();
    for core in 0..options.cores {
        let count = i32::try_from(options.characters / options.cores)?;
        let ids = sqlx::query_scalar(
            "WITH account AS (
                 INSERT INTO accounts (username, password_hash)
                 SELECT $1 || '-' || n, 'x' FROM generate_series(1, $2) n RETURNING id, username)
             INSERT INTO characters (account_id, name, owner_core, owner_epoch, map_id, pos_x, pos_y,
                 pos_z, yaw, hp, gold)
             SELECT id, username, $1, 1, 1, 0, 0, 0, 0, 80, 1000 FROM account RETURNING id",
        )
        .bind(core_name(core))
        .bind(count)
        .fetch_all(pool)
        .await?;
        all.push(ids);
    }
    sqlx::query(
        "INSERT INTO gold_audit (character_id, delta, balance_after, reason, op_id, core_id, owner_epoch)
         SELECT id, 1000, 1000, 'loot', gen_random_uuid(), 'load', 0 FROM characters",
    )
    .execute(pool)
    .await?;
    Ok(all)
}

struct Core {
    out: mpsc::Sender<CoreFrame>,
    replies: tonic::Streaming<rpc::keeper::KeeperFrame>,
    players: Players,
}

impl Core {
    async fn enter(mut client: Client, name: String, ids: &[Uuid]) -> Result<Self> {
        let (out, frames) = mpsc::channel(1024);
        let hello = Msg::Hello(Hello { core_id: name });
        out.send(CoreFrame { msg: Some(hello) }).await?;
        let replies = client.line(ReceiverStream::new(frames)).await?;
        let mut core = Self {
            out,
            replies: replies.into_inner(),
            players: Players::new(ids),
        };
        let enter = |id: &Uuid| ToKeeper::Enter {
            character: *id,
            epoch: 1,
            fresh: true,
        };
        core.say(ids.iter().map(enter).collect()).await?;
        let mut there = 0;
        while there < ids.len() {
            for reply in core.hear().await? {
                if let FromKeeper::Entered { result, .. } = reply {
                    ensure!(result.is_ok(), "{result:?}");
                    there += 1;
                }
            }
        }
        Ok(core)
    }

    async fn say(&self, messages: Vec<ToKeeper>) -> Result<()> {
        if !messages.is_empty() {
            let payload = Msg::Payload(protocol::encode(&messages)?);
            self.out.send(CoreFrame { msg: Some(payload) }).await?;
        }
        Ok(())
    }

    async fn hear(&mut self) -> Result<Vec<FromKeeper>> {
        let frame = self.replies.message().await?;
        Ok(protocol::decode(
            &frame.context("the keeper has hung up")?.payload,
        )?)
    }

    /// Asks at this rate, and then waits for the last answers. Returns how many it
    /// could not ask because everybody was waiting.
    async fn play(mut self, goods: &Goods, rate: f64, time: Duration) -> Result<(Self, u64)> {
        let begun = tokio::time::Instant::now();
        // As if the cores had started at different moments.
        let mut tick = tokio::time::interval_at(begun + TICK.mul_f64(fastrand::f64()), TICK);
        let (mut due, mut missed) = (0.0, 0);
        loop {
            let playing = begun.elapsed() < time;
            if !playing && self.players.waiting() == 0 {
                return Ok((self, missed));
            }
            ensure!(
                begun.elapsed() < time + Duration::from_secs(60),
                "{} requests are not answered",
                self.players.waiting()
            );
            tokio::select! {
                _ = tick.tick() => {
                    if !playing { continue }
                    due += rate * TICK.as_secs_f64();
                    let mut asks = Vec::new();
                    while due >= 1.0 {
                        due -= 1.0;
                        match self.players.request(goods) {
                            Some(ask) => asks.push(ask),
                            None => missed += 1,
                        }
                    }
                    self.say(asks).await?;
                }
                replies = self.hear() => {
                    let next = self.players.heard(replies?);
                    self.say(next).await?;
                }
            }
        }
    }
}

/// Counters of the keeper are published now and then.
async fn stats(client: &mut Client) -> Result<KeeperStats> {
    tokio::time::sleep(Duration::from_millis(600)).await;
    Ok(client.get_stats(GetStatsRequest {}).await?.into_inner())
}

/// Processor time that a process has used, in milliseconds.
fn processor_time(system: &mut System, process: Pid) -> u64 {
    let kind = ProcessRefreshKind::nothing().with_cpu();
    system.refresh_processes_specifics(ProcessesToUpdate::Some(&[process]), false, kind);
    system
        .process(process)
        .map_or(0, |p| p.accumulated_cpu_time())
}

/// WAL written so far and commits, by the database itself.
async fn database_counters(pool: &PgPool) -> Result<(i64, i64)> {
    // Backends report their counters with a delay.
    Ok(sqlx::query_as(
        "SELECT pg_wal_lsn_diff(pg_current_wal_lsn(), '0/0')::BIGINT,
                (SELECT xact_commit FROM pg_stat_database WHERE datname = current_database())",
    )
    .fetch_one(pool)
    .await?)
}

#[tokio::main]
async fn main() -> Result<()> {
    let options = Options::parse();
    let url = svc_common::env_required("DATABASE_URL")?;
    let name = url.rsplit('/').next().unwrap_or_default();
    ensure!(
        name.starts_with("mmo_test_"),
        "this empties the database, so its name must begin with mmo_test_"
    );
    let data = GameData::load(GameData::locate_dir().context("no game data")?)?;
    let id = |key: &str| {
        let item = data.items.by_key(key);
        Ok::<_, anyhow::Error>(item.with_context(|| format!("no item {key}"))?.id)
    };
    let goods = Arc::new(Goods {
        loot: vec![id("wolf_pelt")?, id("health_potion")?, id("iron_sword")?],
        potion: id("mana_potion")?,
    });
    println!(
        "| grouping | asked/s | answered/s | transactions/s | median ms | 99 % ms | worst ms | \
         keeper CPU % | writing % of the time | WAL MB/s | failed | not asked |"
    );
    println!("|---|---|---|---|---|---|---|---|---|---|---|---|");
    for grouping in &options.groupings {
        if Postgres::database_exists(&url).await? {
            Postgres::force_drop_database(&url).await?;
        }
        Postgres::create_database(&url).await?;
        let pool = PgPool::connect(&url).await?;
        MIGRATOR.run(&pool).await?;
        let characters = create_characters(&pool, &options).await?;
        let mut keeper = start_keeper(&options, grouping)?;
        measure(&options, grouping, &goods, &pool, &characters, &mut keeper).await?;
        drop(keeper);
        check(&pool).await?;
        pool.close().await;
        Postgres::force_drop_database(&url).await?;
    }
    Ok(())
}

async fn measure(
    options: &Options,
    grouping: &str,
    goods: &Arc<Goods>,
    pool: &PgPool,
    characters: &[Vec<Uuid>],
    keeper: &mut Keeper,
) -> Result<()> {
    let mut asker = client(&options.address)?;
    let begun = Instant::now();
    while asker.get_stats(GetStatsRequest {}).await.is_err() {
        if let Some(status) = keeper.0.try_wait()? {
            bail!("the keeper has stopped: {status}");
        }
        ensure!(begun.elapsed() < Duration::from_secs(30), "no keeper");
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    let mut cores = Vec::new();
    for (n, ids) in characters.iter().enumerate() {
        cores.push(Core::enter(client(&options.address)?, core_name(n), ids).await?);
    }
    let (mut system, process) = (System::new(), Pid::from_u32(keeper.0.id()));
    let time = Duration::from_secs(options.seconds.into());
    for rate in &options.rates {
        let before = stats(&mut asker).await?;
        let wal = database_counters(pool).await?.0;
        let busy = processor_time(&mut system, process);
        let begun = Instant::now();
        let each = f64::from(*rate) / cores.len() as f64;
        let playing = cores.into_iter().map(|core| {
            let goods = goods.clone();
            tokio::spawn(async move { core.play(&goods, each, time).await })
        });
        let playing: Vec<_> = playing.collect();
        let mut done = Vec::new();
        let mut missed = 0;
        for played in playing {
            let (core, not_asked) = played.await??;
            missed += not_asked;
            done.push(core);
        }
        cores = done;
        let seconds = begun.elapsed().as_secs_f64();
        let busy = processor_time(&mut system, process) - busy;
        let wal = database_counters(pool).await?.0 - wal;
        let after = stats(&mut asker).await?;
        let mut all = Tally::default();
        for core in &mut cores {
            let tally = std::mem::take(&mut core.players.tally);
            all.times.extend(tally.times);
            all.failed += tally.failed;
            all.refused += tally.refused;
            all.trades += tally.trades;
        }
        all.times.sort_unstable();
        let at = |part: f64| {
            let n = (all.times.len() as f64 * part) as usize;
            f64::from(all.times[n.min(all.times.len() - 1)]) / 1000.0
        };
        ensure!(!all.times.is_empty(), "nothing was answered");
        let per_second = |count: u64| count as f64 / seconds;
        println!(
            "| {grouping} | {rate} | {:.0} | {:.0} | {:.1} | {:.1} | {:.0} | {:.0} | {:.0} | {:.1} | {} | {missed} |",
            per_second(all.times.len() as u64),
            per_second(after.transactions - before.transactions),
            at(0.5),
            at(0.99),
            at(1.0),
            busy as f64 / seconds / 10.0,
            (after.write_micros - before.write_micros) as f64 / seconds / 10_000.0,
            wal as f64 / seconds / 1e6,
            all.failed,
        );
        eprintln!(
            "  {} refused, {} trades, {:.1} s, {} split batches",
            all.refused,
            all.trades,
            seconds,
            after.fallbacks - before.fallbacks
        );
    }
    Ok(())
}

/// Everything that was written has to add up.
async fn check(pool: &PgPool) -> Result<()> {
    let wrong: (i64, i64, i64, i64) = sqlx::query_as(
        "SELECT (SELECT count(*) FROM item_audit_mismatches), (SELECT count(*) FROM item_audit_chain_breaks),
                (SELECT count(*) FROM gold_audit_mismatches), (SELECT count(*) FROM gold_audit_unbalanced_trades)",
    )
    .fetch_one(pool)
    .await?;
    ensure!(
        wrong == (0, 0, 0, 0),
        "the audit does not add up: {wrong:?}"
    );
    Ok(())
}
