//! Headless clients that check a running backend, and a network simulator to
//! put between clients and the gateway. See `bots --help`.

mod audit;
mod backend;
mod belongings;
mod bot;
mod chatter;
mod checks;
mod crew;
mod dealer;
mod docker;
mod fighter;
mod hold;
mod hostile;
mod latency;
mod load;
mod nav;
mod netsim;
mod pair;
mod places;
mod playthrough;
mod seed;
mod suite;
mod talker;
mod thin;
mod view;

use std::net::SocketAddr;
use std::process::ExitCode;
use std::time::Duration;

use anyhow::Context;
use clap::{Args, Parser, Subcommand, ValueEnum};

use crate::backend::{Backend, BackendArgs};

#[derive(Parser)]
#[command(about = "Headless bots and a network simulator")]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Two bots log in, enter the world, see each other, and one walks.
    /// Exit code 0 only if everything worked.
    Thin(BackendArgs),
    /// Relays UDP between clients and the gateway, adding delay and loss.
    /// Route a client through it by giving it the listen address as gateway.
    Netsim(NetsimArgs),
    /// Checks that every item in the database has one owner, one place and an
    /// unbroken history.
    Audit(BackendArgs),
    /// One bot plays the whole game loop, logs in again and finds everything
    /// as it was, also after a restart of the whole (test) backend.
    Loop(BackendArgs),
    /// Many bots play; the cores must keep their tick time and nobody may drop.
    Load {
        #[command(flatten)]
        backend: BackendArgs,
        #[command(flatten)]
        load: LoadArgs,
    },
    /// The loop and a group fight over a slow, lossy connection.
    Latency(BackendArgs),
    /// Everything, one after the other, with a table at the end.
    Suite {
        #[command(flatten)]
        backend: BackendArgs,
        #[command(flatten)]
        load: LoadArgs,
    },
    /// Runs one check against a backend.
    Check {
        name: Check,
        #[command(flatten)]
        backend: BackendArgs,
        /// Repeats the random input of an earlier run of `malformed`.
        #[arg(long)]
        seed: Option<u64>,
    },
}

#[derive(Args)]
struct LoadArgs {
    #[arg(long, default_value_t = 200)]
    bots: usize,
    /// How long all bots play together.
    #[arg(long, default_value_t = 10.0, value_parser = minutes)]
    minutes: f32,
}

fn minutes(text: &str) -> Result<f32, String> {
    match text.parse::<f32>() {
        Ok(minutes) if (0.1..=1440.0).contains(&minutes) => Ok(minutes),
        _ => Err("must be a number from 0.1 to 1440".into()),
    }
}

impl LoadArgs {
    fn length(&self) -> Duration {
        Duration::from_secs_f32(self.minutes * 60.0)
    }
}

#[derive(Clone, Copy, ValueEnum)]
enum Check {
    /// A login ticket works once, even if used twice at the same moment.
    ReusedTicket,
    /// A second login takes over from the first; one character, one session.
    DoubleLogin,
    /// Nonsense and floods harm nobody but their sender.
    Malformed,
    /// The core is killed while a group loots; no item is lost or doubled.
    CoreKillLoot,
    /// Login, world, gateway, social and chat go down one at a time and come
    /// back.
    ServiceRestart,
    /// One bot starts with nothing and earns levels, equipment and gold.
    Play2,
    /// Chat, friends, ignoring, parties with shared experience, guilds.
    Social,
    /// Trades, all ways to end one, and one broken off at every stage.
    Trade,
    /// Map changes broken off at every stage.
    Transfer,
    /// One bot does all quests, up to the men behind the wolves. Takes one or
    /// two days of the world, 60 minutes each by default; not in the suite.
    Quests,
    /// Chat and social are killed again and again while bots fight.
    EdgeKill,
    /// Walking and fighting over the borders between the cores of the large map.
    /// Not in the suite.
    Borders,
}

#[derive(Args)]
struct NetsimArgs {
    /// UDP address clients connect to.
    #[arg(long, default_value = "127.0.0.1:14433")]
    listen: SocketAddr,
    /// The real gateway (host:port).
    #[arg(long, default_value = "127.0.0.1:4433")]
    upstream: String,
    /// One-way delay. The round trip gets twice this: use 50 for 100 ms.
    #[arg(long, default_value_t = 50)]
    delay_ms: u64,
    /// Each packet's delay varies randomly by up to this much, both ways.
    #[arg(long, default_value_t = 0)]
    jitter_ms: u64,
    /// Fraction of packets lost in each direction, 0 to 1 (0.02 is 2 %).
    #[arg(long, default_value_t = 0.0)]
    loss: f64,
    /// Seconds between two lines of counters.
    #[arg(long, default_value_t = 5, value_parser = clap::value_parser!(u64).range(1..))]
    report_secs: u64,
}

#[tokio::main]
async fn main() -> ExitCode {
    let filter =
        tracing_subscriber::EnvFilter::try_from_default_env().unwrap_or_else(|_| "warn".into());
    tracing_subscriber::fmt()
        .with_env_filter(filter)
        .with_writer(std::io::stderr)
        .init();

    let result = match Cli::parse().command {
        Command::Thin(args) => run_thin(&args).await,
        Command::Audit(args) => run_audit(&args).await,
        Command::Loop(args) => run_loop(&args).await,
        Command::Load { backend, load } => run_load(&backend, &load).await,
        Command::Latency(args) => run_latency(&args).await,
        Command::Suite { backend, load } => run_suite(&backend, &load).await,
        Command::Check {
            name,
            backend,
            seed,
        } => run_check(name, &backend, seed).await,
        Command::Netsim(args) => run_netsim(args).await,
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("FAILED: {error:#}");
            ExitCode::FAILURE
        }
    }
}

async fn run_thin(args: &BackendArgs) -> anyhow::Result<()> {
    thin::run(Backend::load(args)?).await
}

async fn run_audit(args: &BackendArgs) -> anyhow::Result<()> {
    let backend = Backend::load(args)?;
    audit::check(&backend.database()?, &backend.data).await?;
    Ok(())
}

fn passed(summary: &str) {
    println!("PASSED: {summary}");
}

async fn run_loop(args: &BackendArgs) -> anyhow::Result<()> {
    passed(&playthrough::run(Backend::load(args)?).await?);
    Ok(())
}

async fn run_load(args: &BackendArgs, load: &LoadArgs) -> anyhow::Result<()> {
    passed(&load::run(Backend::load(args)?, load.bots, load.length()).await?);
    Ok(())
}

async fn run_latency(args: &BackendArgs) -> anyhow::Result<()> {
    passed(&latency::run(Backend::load(args)?).await?);
    Ok(())
}

async fn run_suite(args: &BackendArgs, load: &LoadArgs) -> anyhow::Result<()> {
    suite::run(Backend::load(args)?, load.bots, load.length()).await
}

async fn run_check(name: Check, args: &BackendArgs, seed: Option<u64>) -> anyhow::Result<()> {
    let backend = Backend::load(args)?;
    let summary = match name {
        Check::ReusedTicket => checks::reused_ticket(backend).await,
        Check::DoubleLogin => checks::double_login(backend).await,
        Check::Malformed => checks::malformed(backend, seed).await,
        Check::CoreKillLoot => checks::core_kill_loot(backend).await,
        Check::ServiceRestart => checks::service_restart(backend).await,
        Check::Play2 => playthrough::play2(backend).await,
        Check::Social => checks::social(backend).await,
        Check::Trade => checks::trade(backend).await,
        Check::Transfer => checks::transfer(backend).await,
        Check::Quests => checks::quests(backend).await,
        Check::EdgeKill => checks::edge_kill(backend).await,
        Check::Borders => checks::borders(backend).await,
    }?;
    passed(&summary);
    Ok(())
}

async fn run_netsim(args: NetsimArgs) -> anyhow::Result<()> {
    let upstream = tokio::net::lookup_host(&args.upstream)
        .await
        .with_context(|| format!("cannot resolve {}", args.upstream))?
        .min_by_key(SocketAddr::is_ipv6)
        .with_context(|| format!("{} has no address", args.upstream))?;
    let relay = netsim::Relay::start(netsim::Config {
        listen: args.listen,
        upstream,
        delay: Duration::from_millis(args.delay_ms),
        jitter: Duration::from_millis(args.jitter_ms),
        loss: args.loss,
    })?;
    println!(
        "relaying {} -> {upstream}: {} ms each way, jitter {} ms, loss {:.1} %",
        relay.local_addr(),
        args.delay_ms,
        args.jitter_ms,
        args.loss * 100.0
    );
    let mut report = tokio::time::interval(Duration::from_secs(args.report_secs));
    report.tick().await; // The first tick is immediate.
    loop {
        tokio::select! {
            _ = report.tick() => println!("{}", relay.counters()),
            _ = tokio::signal::ctrl_c() => break,
        }
    }
    println!("{}", relay.counters());
    Ok(())
}
