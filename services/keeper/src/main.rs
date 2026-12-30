//! The keeper service. `keeper` runs it, `keeper healthcheck` asks a running one
//! whether it is healthy, `keeper stats` prints its counters as one line of JSON.

use std::net::SocketAddr;

use anyhow::Context;
use keeper_service::service::{self, Config};
use rpc::keeper::keeper_client::KeeperClient;
use rpc::keeper::GetStatsRequest;
use tokio::net::TcpListener;

#[tokio::main]
async fn start(address: SocketAddr) -> anyhow::Result<()> {
    svc_common::init_tracing();
    let config = Config::from_env()?;
    let listener = TcpListener::bind(address)
        .await
        .with_context(|| format!("cannot listen on {address}"))?;
    service::run(config, listener, svc_common::shutdown_signal()).await
}

#[tokio::main]
async fn print_stats(port: u16) -> anyhow::Result<()> {
    let channel = svc_common::lazy_channel(&format!("http://127.0.0.1:{port}"))?;
    let secret = svc_common::AttachSecret::new(&svc_common::internal_secret()?)?;
    let stats = KeeperClient::with_interceptor(channel, secret)
        .get_stats(GetStatsRequest {})
        .await
        .context("the keeper did not answer")?
        .into_inner();
    println!(
        "{{\"requests\":{},\"repeated\":{},\"refused\":{},\"transactions\":{},\"written\":{},\
         \"fallbacks\":{},\"characters\":{},\"trades\":{},\"write_micros\":{}}}",
        stats.requests,
        stats.repeated,
        stats.refused,
        stats.transactions,
        stats.written,
        stats.fallbacks,
        stats.characters,
        stats.trades,
        stats.write_micros
    );
    Ok(())
}

fn main() -> anyhow::Result<()> {
    let address =
        svc_common::env_parse("KEEPER_GRPC_ADDR", SocketAddr::from(([0, 0, 0, 0], 50057)))?;
    svc_common::maybe_run_healthcheck(address.port());
    match std::env::args().nth(1).as_deref() {
        None => start(address),
        Some("stats") => print_stats(address.port()),
        Some(_) => anyhow::bail!("usage: keeper [healthcheck | stats]"),
    }
}
