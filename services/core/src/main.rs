//! The core service. `core` runs it, `core healthcheck` asks a running one
//! whether it is healthy, `core stats [--reset]` prints its statistics as one
//! line of JSON (and clears the tick-time window).

use std::sync::Arc;

use anyhow::Context;
use core_service::config::{grpc_addr, Config, Timings};
use core_service::service;
use core_service::store::PgStore;
use rpc::core::core_control_client::CoreControlClient;
use rpc::core::GetStatsRequest;
use tokio::net::TcpListener;

fn main() -> anyhow::Result<()> {
    let address = grpc_addr()?;
    svc_common::maybe_run_healthcheck(address.port());

    let args: Vec<String> = std::env::args().skip(1).collect();
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    let runtime = tokio::runtime::Runtime::new()?;
    match args[..] {
        [] => runtime.block_on(async {
            svc_common::init_tracing();
            let config = Config::from_env()?;
            let store = PgStore::connect_lazy(&config.database_url, &config.core_id)
                .context("DATABASE_URL")?;
            let listener = TcpListener::bind(address)
                .await
                .with_context(|| format!("cannot listen on {address}"))?;
            service::run(
                config,
                Timings::default(),
                Arc::new(store),
                listener,
                svc_common::shutdown_signal(),
            )
            .await
        }),
        ["stats"] => runtime.block_on(print_stats(address.port(), false)),
        ["stats", "--reset"] => runtime.block_on(print_stats(address.port(), true)),
        _ => anyhow::bail!("usage: core [healthcheck | stats [--reset]]"),
    }
}

async fn print_stats(port: u16, reset: bool) -> anyhow::Result<()> {
    let channel = svc_common::lazy_channel(&format!("http://127.0.0.1:{port}"))?;
    let secret = svc_common::AttachSecret::new(&svc_common::internal_secret()?)?;
    let stats = CoreControlClient::with_interceptor(channel, secret)
        .get_stats(GetStatsRequest { reset })
        .await
        .context("the core did not answer")?
        .into_inner();
    println!(
        "{}",
        serde_json::json!({
            "core_id": stats.core_id,
            "uptime_secs": stats.uptime_secs,
            "ticks": stats.ticks,
            "tick_p50_micros": stats.tick_p50_micros,
            "tick_p99_micros": stats.tick_p99_micros,
            "tick_max_micros": stats.tick_max_micros,
            "overrun_ticks": stats.overrun_ticks,
            "players": stats.players,
            "monsters": stats.monsters,
            "memory_rss_bytes": stats.memory_rss_bytes,
            "pending_db_jobs": stats.pending_db_jobs,
        })
    );
    Ok(())
}
