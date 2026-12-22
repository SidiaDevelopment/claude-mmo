//! Login service: accounts, passwords and session tickets.

use login_service::{Config, Login};

#[tokio::main]
async fn run() -> anyhow::Result<()> {
    svc_common::init_tracing();
    let config = Config::from_env()?;
    let pool = login_service::connect_pool(&svc_common::env_required("DATABASE_URL")?)?;
    let login = Login::bind(config, pool).await?;
    login.run(svc_common::shutdown_signal()).await
}

fn main() -> anyhow::Result<()> {
    svc_common::maybe_run_healthcheck(login_service::grpc_port());
    run()
}
