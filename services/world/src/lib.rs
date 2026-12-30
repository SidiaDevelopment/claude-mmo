//! World service: characters, the registry of cores and the maps they host,
//! character ownership, and the one-session-per-account rule.
//! See docs/architecture.md sections 3 and 4.
//!
//! Sessions and the registry live in memory and are rebuilt after a restart
//! (gateways call `SyncSessions`, cores call `RegisterCore`). Ownership lives
//! in the database. There is exactly one world process.

mod account_locks;
mod config;
mod db;
mod hand_over;
mod ownership;
mod registry;
mod registry_api;
mod sessions;
mod sessions_api;
mod transfer;

use std::future::Future;
use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Duration;

use anyhow::Context;
use gamedata::{MapDef, Registry};
use rpc::world::world_registry_server::WorldRegistryServer;
use rpc::world::world_sessions_server::WorldSessionsServer;
use sqlx::postgres::{PgPool, PgPoolOptions};
use svc_common::{tonic_health, AttachSecret, RequireSecret};
use tokio::net::TcpListener;
use tokio::sync::watch;
use tonic::transport::server::TcpIncoming;

pub use config::{grpc_port, Config};

/// State shared by both gRPC services.
struct Shared {
    pool: PgPool,
    registry: registry::Registry,
    sessions: sessions::Sessions,
    locks: account_locks::AccountLocks,
    new_character: db::NewCharacter,
    /// The time of tick 0, once it has been read.
    tick_zero: tokio::sync::OnceCell<u64>,
    /// All maps in the game data.
    maps: Registry<MapDef>,
    core_call_timeout: Duration,
    evict_timeout: Duration,
}

/// A pool that connects on first use, so the service starts (and answers
/// with errors) while PostgreSQL is down.
pub fn connect_pool(url: &str) -> anyhow::Result<PgPool> {
    PgPoolOptions::new()
        .max_connections(16)
        .acquire_timeout(Duration::from_secs(4))
        .connect_lazy(url)
        .context("DATABASE_URL is invalid")
}

/// The service with its socket bound, ready to run.
pub struct World {
    shared: Arc<Shared>,
    listener: TcpListener,
    secret: RequireSecret,
}

impl World {
    pub async fn bind(config: Config, pool: PgPool) -> anyhow::Result<Self> {
        let data = gamedata::GameData::load(&config.data_dir)?;
        let new_character = db::NewCharacter::from_data(&data)?;
        let listener = TcpListener::bind(config.grpc_addr)
            .await
            .with_context(|| format!("cannot listen on {}", config.grpc_addr))?;
        let shared = Arc::new(Shared {
            pool,
            registry: registry::Registry::new(
                config.heartbeat_timeout,
                AttachSecret::new(&config.internal_secret)?,
            ),
            sessions: sessions::Sessions::default(),
            locks: account_locks::AccountLocks::default(),
            new_character,
            tick_zero: tokio::sync::OnceCell::new(),
            maps: data.maps,
            core_call_timeout: config.core_call_timeout,
            evict_timeout: config.evict_timeout,
        });
        Ok(Self {
            shared,
            listener,
            secret: RequireSecret::new(&config.internal_secret),
        })
    }

    pub fn grpc_addr(&self) -> std::io::Result<SocketAddr> {
        self.listener.local_addr()
    }

    /// Serves until `shutdown` resolves, then finishes the calls in progress
    /// (bounded) and returns.
    pub async fn run(self, shutdown: impl Future<Output = ()>) -> anyhow::Result<()> {
        tracing::info!(grpc = %self.grpc_addr()?, "world is running");
        let (stop_tx, mut stop_rx) = watch::channel(false);
        let (_health, health_service) = tonic_health::server::health_reporter();
        let registry_api = registry_api::RegistryApi::new(self.shared.clone());
        let sessions_api = sessions_api::SessionsApi::new(self.shared.clone());
        let mut server = tokio::spawn(
            tonic::transport::Server::builder()
                // Notices gateways that vanished without closing their stream.
                .http2_keepalive_interval(Some(Duration::from_secs(10)))
                .http2_keepalive_timeout(Some(Duration::from_secs(5)))
                .add_service(health_service)
                .add_service(WorldRegistryServer::with_interceptor(
                    registry_api,
                    self.secret.clone(),
                ))
                .add_service(WorldSessionsServer::with_interceptor(
                    sessions_api,
                    self.secret,
                ))
                .serve_with_incoming_shutdown(
                    TcpIncoming::from(self.listener).with_nodelay(Some(true)),
                    async move {
                        let _ = stop_rx.wait_for(|stop| *stop).await;
                    },
                ),
        );
        let registry = &self.shared.registry;
        tokio::select! {
            () = registry.keep_pulse() => unreachable!("never ends"),
            () = shutdown => tracing::info!("world is stopping"),
            r = &mut server => anyhow::bail!("gRPC server ended unexpectedly: {r:?}"),
        }
        let _ = stop_tx.send(true);
        // The gateways' event streams never end by themselves.
        self.shared.sessions.close_watchers();
        if tokio::time::timeout(Duration::from_secs(8), &mut server)
            .await
            .is_err()
        {
            tracing::warn!("some calls did not finish in time");
            server.abort();
        }
        self.shared.pool.close().await;
        Ok(())
    }
}
