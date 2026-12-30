//! Login service: registration and login over HTTPS, single-use session
//! tickets, and the internal gRPC call with which gateways redeem them.
//! See docs/architecture.md sections 3 and 9.

mod config;
mod grpc;
mod http;
mod keys;
mod login_limits;
mod password;
mod rate_limit;
mod secrets;
mod tickets;
mod tls;

use std::future::Future;
use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Duration;

use anyhow::Context;
use rpc::login::login_internal_server::LoginInternalServer;
use sqlx::postgres::{PgPool, PgPoolOptions};
use svc_common::{tonic_health, RequireSecret};
use tokio::net::TcpListener;
use tokio::sync::watch;
use tonic::transport::server::TcpIncoming;

pub use config::{grpc_port, Config};

/// A pool that connects on first use, so the service starts (and answers
/// with errors) while PostgreSQL is down.
pub fn connect_pool(url: &str) -> anyhow::Result<PgPool> {
    PgPoolOptions::new()
        .max_connections(16)
        .acquire_timeout(Duration::from_secs(5))
        .connect_lazy(url)
        .context("DATABASE_URL is invalid")
}

/// The service with its sockets bound, ready to run.
pub struct Login {
    config: Config,
    pool: PgPool,
    https: TcpListener,
    grpc: TcpListener,
    tls: Arc<rustls::ServerConfig>,
    passwords: password::Passwords,
}

impl Login {
    pub async fn bind(config: Config, pool: PgPool) -> anyhow::Result<Self> {
        let tls = tls::server_config(&config.tls_cert_path, &config.tls_key_path)?;
        let https = TcpListener::bind(config.https_addr)
            .await
            .with_context(|| format!("cannot listen on {}", config.https_addr))?;
        let grpc = TcpListener::bind(config.grpc_addr)
            .await
            .with_context(|| format!("cannot listen on {}", config.grpc_addr))?;
        let passwords = password::Passwords::new().await?;
        Ok(Self {
            config,
            pool,
            https,
            grpc,
            tls,
            passwords,
        })
    }

    pub fn https_addr(&self) -> std::io::Result<SocketAddr> {
        self.https.local_addr()
    }

    pub fn grpc_addr(&self) -> std::io::Result<SocketAddr> {
        self.grpc.local_addr()
    }

    /// Serves until `shutdown` resolves, then finishes the requests in
    /// progress (bounded) and returns.
    pub async fn run(self, shutdown: impl Future<Output = ()>) -> anyhow::Result<()> {
        let (stop_tx, stop_rx) = watch::channel(false);
        tracing::info!(https = %self.https_addr()?, grpc = %self.grpc_addr()?, "login is running");

        let cleanup = tokio::spawn(tickets::cleanup_loop(
            self.pool.clone(),
            self.config.ticket_cleanup_interval,
        ));

        let (_health, health_service) = tonic_health::server::health_reporter();
        let internal = LoginInternalServer::with_interceptor(
            grpc::Internal::new(self.pool.clone()),
            RequireSecret::new(&self.config.internal_secret),
        );
        let mut grpc = tokio::spawn(
            tonic::transport::Server::builder()
                .add_service(health_service)
                .add_service(internal)
                .serve_with_incoming_shutdown(
                    TcpIncoming::from(self.grpc).with_nodelay(Some(true)),
                    stopped(stop_rx.clone()),
                ),
        );

        let app = http::router(http::App::new(
            &self.config,
            self.pool.clone(),
            self.passwords,
        ));
        let mut https = tokio::spawn(tls::serve(self.https, self.tls, app, stopped(stop_rx)));

        tokio::select! {
            () = shutdown => tracing::info!("login is stopping"),
            r = &mut grpc => anyhow::bail!("gRPC server ended unexpectedly: {r:?}"),
            r = &mut https => anyhow::bail!("HTTPS server ended unexpectedly: {r:?}"),
        }
        let _ = stop_tx.send(true);
        let finish = async {
            let _ = (&mut grpc).await;
            let _ = (&mut https).await;
        };
        if tokio::time::timeout(Duration::from_secs(8), finish)
            .await
            .is_err()
        {
            tracing::warn!("some requests did not finish in time");
            grpc.abort();
            https.abort();
        }
        cleanup.abort();
        self.pool.close().await;
        Ok(())
    }
}

/// Resolves once a stop has been requested (or the sender is gone).
async fn stopped(mut rx: watch::Receiver<bool>) {
    let _ = rx.wait_for(|stop| *stop).await;
}
