//! Social service: friends, ignore lists, parties, guilds and presence.
//! See docs/architecture.md section 16.
//!
//! Lists and groups live in the database; its constraints guarantee one
//! party and one guild per character. Presence and invitations live in
//! memory: after a restart the gateways announce who is online, and open
//! invitations are gone.
//!
//! * [`desk`]: reacts to the gateways; one worker task per online character.
//! * [`worker`]: carries out a character's requests, one after the other,
//!   and sends it its `SocialState`.
//! * [`announcer`]: tells others about presence changes.
//! * [`directory`]: the read side for cores and chat.
//! * [`groups`], [`lists`], [`view`], [`names`]: the database.

mod announcer;
mod config;
mod desk;
mod directory;
mod failure;
mod groups;
mod invites;
mod lists;
mod names;
mod view;
mod worker;

use std::future::Future;
use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Duration;

use anyhow::Context;
use edge_link::{Hub, LinkStream};
use rpc::edge::GatewayToEdge;
use rpc::social::social_directory_server::SocialDirectoryServer;
use rpc::social::social_link_server::{SocialLink, SocialLinkServer};
use sqlx::postgres::{PgConnectOptions, PgPool, PgPoolOptions};
use svc_common::{tonic_health, RequireSecret};
use tokio::net::TcpListener;
use tokio::sync::watch;
use tonic::transport::server::TcpIncoming;
use tonic::{Request, Response, Status, Streaming};

pub use config::{grpc_port, Config};
use desk::Desk;

/// State shared by all tasks.
struct App {
    pool: PgPool,
    invites: invites::Invites,
    directory: directory::Directory,
}

/// A pool that connects on first use, so the service starts (and answers
/// with errors) while PostgreSQL is down.
pub fn connect_pool(url: &str) -> anyhow::Result<PgPool> {
    let options: PgConnectOptions = url.parse().context("DATABASE_URL is invalid")?;
    Ok(PgPoolOptions::new()
        .max_connections(16)
        .acquire_timeout(Duration::from_secs(4))
        .connect_lazy_with(options.options([("statement_timeout", "5000")])))
}

struct LinkApi {
    hub: Hub<Desk>,
}

#[tonic::async_trait]
impl SocialLink for LinkApi {
    type LinkStream = LinkStream;

    async fn link(
        &self,
        request: Request<Streaming<GatewayToEdge>>,
    ) -> Result<Response<LinkStream>, Status> {
        Ok(Response::new(self.hub.serve(request.into_inner())))
    }
}

/// The service with its socket bound, ready to run.
pub struct Social {
    config: Config,
    pool: PgPool,
    listener: TcpListener,
}

impl Social {
    pub async fn bind(config: Config, pool: PgPool) -> anyhow::Result<Self> {
        let listener = TcpListener::bind(config.grpc_addr)
            .await
            .with_context(|| format!("cannot listen on {}", config.grpc_addr))?;
        Ok(Self {
            config,
            pool,
            listener,
        })
    }

    pub fn grpc_addr(&self) -> std::io::Result<SocketAddr> {
        self.listener.local_addr()
    }

    /// Serves until `shutdown` resolves, then finishes the calls in progress
    /// (bounded) and returns.
    pub async fn run(self, shutdown: impl Future<Output = ()>) -> anyhow::Result<()> {
        tracing::info!(grpc = %self.grpc_addr()?, "social is running");
        let config = self.config;
        let (directory, publisher) = directory::Directory::start(self.pool.clone());
        let app = Arc::new(App {
            pool: self.pool.clone(),
            invites: invites::Invites::new(config.invite_lifetime, config.invite_repeat),
            directory: directory.clone(),
        });
        let (announcements, queue) = tokio::sync::mpsc::unbounded_channel();
        let hub = Hub::new(Desk::new(app.clone(), announcements), config.grace);
        let announcer = tokio::spawn(announcer::run(self.pool.clone(), hub.clone(), queue));

        let secret = RequireSecret::new(&config.internal_secret);
        let (stop_tx, mut stop_rx) = watch::channel(false);
        let (_health, health_service) = tonic_health::server::health_reporter();
        let mut server = tokio::spawn(
            tonic::transport::Server::builder()
                // Notices peers that vanished without closing their stream.
                .http2_keepalive_interval(Some(Duration::from_secs(10)))
                .http2_keepalive_timeout(Some(Duration::from_secs(5)))
                .add_service(health_service)
                .add_service(SocialLinkServer::with_interceptor(
                    LinkApi { hub: hub.clone() },
                    secret.clone(),
                ))
                .add_service(SocialDirectoryServer::with_interceptor(directory, secret))
                .serve_with_incoming_shutdown(
                    TcpIncoming::from(self.listener).with_nodelay(Some(true)),
                    async move {
                        let _ = stop_rx.wait_for(|stop| *stop).await;
                    },
                ),
        );
        tokio::select! {
            () = shutdown => tracing::info!("social is stopping"),
            r = &mut server => anyhow::bail!("gRPC server ended unexpectedly: {r:?}"),
        }
        let _ = stop_tx.send(true);
        // These streams never end by themselves.
        hub.close();
        publisher.abort();
        announcer.abort();
        app.directory.close();
        if tokio::time::timeout(Duration::from_secs(8), &mut server)
            .await
            .is_err()
        {
            tracing::warn!("some calls did not finish in time");
            server.abort();
        }
        self.pool.close().await;
        Ok(())
    }
}
