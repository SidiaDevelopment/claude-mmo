//! Runs a server on its own Tokio runtime so a test can kill it like a
//! process: all its tasks stop and all its sockets close at once.

use std::future::Future;
use std::net::SocketAddr;
use std::sync::{Arc, Barrier};
use std::time::Duration;

use sqlx::postgres::{PgConnectOptions, PgPool, PgPoolOptions};
use tokio::runtime::Runtime;
use tokio::sync::{Semaphore, SemaphorePermit};

/// How long a test waits for something that must happen. Only a limit: tests
/// go on as soon as it has happened, so a busy machine makes them slower, not
/// wrong.
pub const PATIENCE: Duration = Duration::from_secs(60);

/// After this long without a heartbeat world takes a core for dead. Like the
/// other limits in these tests it is the real one: with shorter ones a busy
/// machine would look like a broken service.
pub const HEARTBEAT_TIMEOUT: Duration = Duration::from_secs(6);

/// Each environment needs up to about ten database connections, and
/// PostgreSQL allows 100 for everybody who uses it.
static ENVIRONMENTS: Semaphore = Semaphore::const_new(6);

pub async fn environment_permit() -> SemaphorePermit<'static> {
    crate::database_trouble::explain_failures();
    ENVIRONMENTS.acquire().await.expect("never closed")
}

const WORKERS: usize = 2;

pub struct Isolated {
    runtime: Option<Runtime>,
}

impl Isolated {
    pub fn new() -> Self {
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(WORKERS)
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

    #[allow(dead_code)] // The gateway's tests share this file.
    /// Nothing on this runtime runs for a while, like in a paused container.
    pub async fn stall(&self, time: Duration) {
        let everyone = Arc::new(Barrier::new(WORKERS));
        let block = || {
            let everyone = everyone.clone();
            self.run(async move {
                everyone.wait();
                std::thread::sleep(time);
            })
        };
        // One for each of the WORKERS threads.
        tokio::join!(block(), block());
    }

    pub fn kill(&mut self) {
        if let Some(runtime) = self.runtime.take() {
            // Returns when everything is gone, so that the ports are free
            // again. On a thread, because this blocks.
            let stop = move || runtime.shutdown_timeout(Duration::from_secs(10));
            let _ = std::thread::spawn(stop).join();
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
        .idle_timeout(Duration::from_secs(1))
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
    #[allow(dead_code)] // Only the gateway's tests use it.
    pub async fn start(database: &PgConnectOptions) -> Self {
        let data = concat!(env!("CARGO_MANIFEST_DIR"), "/../../data");
        Self::start_with(database, data.into()).await
    }

    /// With other game data.
    pub async fn start_with(database: &PgConnectOptions, data_dir: std::path::PathBuf) -> Self {
        let config = world_service::Config {
            grpc_addr: SocketAddr::from(([127, 0, 0, 1], 0)),
            data_dir,
            internal_secret: SECRET.into(),
            heartbeat_timeout: HEARTBEAT_TIMEOUT,
            core_call_timeout: Duration::from_secs(5),
            evict_timeout: Duration::from_secs(12),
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

    #[allow(dead_code)] // The gateway's tests share this file.
    pub async fn stall(&self, time: Duration) {
        self.host.stall(time).await;
    }

    /// From the next restart on.
    #[allow(dead_code)] // The gateway's tests share this file.
    pub fn set_heartbeat_timeout(&mut self, timeout: Duration) {
        self.config.heartbeat_timeout = timeout;
    }

    pub async fn restart(&mut self) {
        self.kill();
        self.launch().await;
    }
}
