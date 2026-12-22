//! Social service: friends, ignore lists, parties, guilds, presence.

use social_service::{Config, Social};

#[tokio::main]
async fn run() -> anyhow::Result<()> {
    svc_common::init_tracing();
    let config = Config::from_env()?;
    let pool = social_service::connect_pool(&svc_common::env_required("DATABASE_URL")?)?;
    let social = Social::bind(config, pool).await?;
    social.run(svc_common::shutdown_signal()).await
}

fn main() -> anyhow::Result<()> {
    svc_common::maybe_run_healthcheck(social_service::grpc_port());
    run()
}
