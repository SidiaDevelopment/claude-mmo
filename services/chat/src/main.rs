//! Chat service: global, map, party, guild and whisper channels.

use chat_service::{Chat, Config};

#[tokio::main]
async fn run() -> anyhow::Result<()> {
    svc_common::init_tracing();
    let chat = Chat::bind(Config::from_env()?).await?;
    chat.run(svc_common::shutdown_signal()).await
}

fn main() -> anyhow::Result<()> {
    svc_common::maybe_run_healthcheck(chat_service::grpc_port());
    run()
}
