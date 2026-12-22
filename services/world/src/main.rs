//! World service: characters, core registry, placement, ownership, sessions.

use world_service::{Config, World};

#[tokio::main]
async fn run() -> anyhow::Result<()> {
    svc_common::init_tracing();
    let config = Config::from_env()?;
    let pool = world_service::connect_pool(&svc_common::env_required("DATABASE_URL")?)?;
    let world = World::bind(config, pool).await?;
    world.run(svc_common::shutdown_signal()).await
}

fn main() -> anyhow::Result<()> {
    svc_common::maybe_run_healthcheck(world_service::grpc_port());
    run()
}
