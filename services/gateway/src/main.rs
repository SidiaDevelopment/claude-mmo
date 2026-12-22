//! Gateway service: the clients' QUIC endpoint.

use gateway_service::{Config, Gateway};

#[tokio::main]
async fn run() -> anyhow::Result<()> {
    svc_common::init_tracing();
    let gateway = Gateway::bind(Config::from_env()?).await?;
    gateway.run(svc_common::shutdown_signal()).await
}

fn main() -> anyhow::Result<()> {
    svc_common::maybe_run_healthcheck(gateway_service::grpc_port());
    run()
}
