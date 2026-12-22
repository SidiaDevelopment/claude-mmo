//! Headless clients that check a running backend, and a network simulator to
//! put between clients and the gateway. See `bots --help`.

mod bot;
mod netsim;
mod thin;
mod view;

use std::net::SocketAddr;
use std::path::PathBuf;
use std::process::ExitCode;
use std::time::Duration;

use anyhow::Context;
use clap::{Args, Parser, Subcommand};
use gamedata::GameData;
use netclient::TrustedCa;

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
}

#[derive(Args)]
struct BackendArgs {
    /// Login server. The certificate must be valid for the host in it.
    #[arg(long, default_value = "https://localhost:8443")]
    login_url: String,
    /// The certificate authority to trust.
    #[arg(long, default_value = "certs/ca.pem")]
    ca: PathBuf,
    /// Connect to this gateway (host:port) instead of the one login returns,
    /// for example to go through netsim.
    #[arg(long)]
    gateway: Option<String>,
    /// Game data directory [default: found like the client does]
    #[arg(long)]
    data: Option<PathBuf>,
}

impl BackendArgs {
    fn load(self) -> anyhow::Result<bot::Backend> {
        let ca = TrustedCa::from_file(&self.ca)?;
        let dir = self
            .data
            .or_else(GameData::locate_dir)
            .context("no data directory found; use --data")?;
        let data = GameData::load(dir)?;
        Ok(bot::Backend {
            login_url: self.login_url,
            ca,
            gateway: self.gateway,
            data,
        })
    }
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
        Command::Thin(args) => run_thin(args).await,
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

async fn run_thin(args: BackendArgs) -> anyhow::Result<()> {
    thin::run(&args.load()?).await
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
