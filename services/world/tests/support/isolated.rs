//! Runs a server on its own Tokio runtime so a test can kill it like a
//! process: all its tasks stop and all its sockets close at once.

use std::future::Future;
use std::net::SocketAddr;

use sqlx::postgres::{PgConnectOptions, PgPool, PgPoolOptions};
use tokio::runtime::Runtime;

pub struct Isolated {
    runtime: Option<Runtime>,
}

impl Isolated {
    pub fn new() -> Self {
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .build()
            .unwrap();
        Self {
            runtime: Some(runtime),
        }
    }

    pub async fn run<T: Send + 'static>(
        &self,
        work: impl Future<Output = T> + Send + 'static,
    ) -> T {
        self.runtime
            .as_ref()
            .expect("still running")
            .spawn(work)
            .await
            .unwrap()
    }

    pub fn spawn(&self, work: impl Future<Output = ()> + Send + 'static) {
        self.runtime.as_ref().expect("still running").spawn(work);
    }

    pub fn kill(&mut self) {
        if let Some(runtime) = self.runtime.take() {
            runtime.shutdown_background();
        }
    }
}

impl Drop for Isolated {
    fn drop(&mut self) {
        self.kill();
    }
}

/// A small pool: many tests share one PostgreSQL with 100 connections.
pub fn small_pool(options: &PgConnectOptions) -> PgPool {
    PgPoolOptions::new()
        .max_connections(3)
        .connect_lazy_with(options.clone())
}

pub const SECRET: &str = "test-secret-0123456789";

/// A world service that can be killed and started again on the same port.
pub struct WorldProcess {
    pub addr: SocketAddr,
    host: Isolated,
    config: world_service::Config,
    database: PgConnectOptions,
}

impl WorldProcess {
    pub async fn start(database: &PgConnectOptions) -> Self {
        let config = world_service::Config {
            grpc_addr: SocketAddr::from(([127, 0, 0, 1], 0)),
            data_dir: concat!(env!("CARGO_MANIFEST_DIR"), "/../../data").into(),
            internal_secret: SECRET.into(),
            heartbeat_timeout: std::time::Duration::from_secs(1),
            core_call_timeout: std::time::Duration::from_secs(2),
        };
        let mut world = Self {
            addr: config.grpc_addr,
            host: Isolated::new(),
            config,
            database: database.clone(),
        };
        world.launch().await;
        world
    }

    async fn launch(&mut self) {
        let (config, database) = (self.config.clone(), self.database.clone());
        self.host = Isolated::new();
        let world = self
            .host
            .run(async move {
                world_service::World::bind(config, small_pool(&database))
                    .await
                    .unwrap()
            })
            .await;
        self.addr = world.grpc_addr().unwrap();
        self.config.grpc_addr = self.addr;
        self.host
            .spawn(async move { world.run(std::future::pending()).await.unwrap() });
    }

    pub fn url(&self) -> String {
        format!("http://{}", self.addr)
    }

    pub fn kill(&mut self) {
        self.host.kill();
    }

    pub async fn restart(&mut self) {
        self.kill();
        self.launch().await;
    }
}
