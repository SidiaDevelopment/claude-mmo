//! Chat service: global, map, party, guild and whisper channels.
//! See docs/architecture.md section 16. Nothing is stored.
//!
//! * [`room`]: who hears what. Works on memory only and never waits.
//! * [`contexts`]: keeps what the room knows about parties, guilds and
//!   ignore lists up to date with the social service. While social is
//!   away, only global and map chat go on, with the last known ignore lists.
//! * [`limiter`]: the rate limit per character.

mod config;
mod contexts;
mod limiter;
mod room;

use std::future::Future;
use std::net::SocketAddr;
use std::time::Duration;

use anyhow::Context;
use edge_link::{Hub, LinkStream};
use rpc::chat::chat_link_server::{ChatLink, ChatLinkServer};
use rpc::edge::GatewayToEdge;
use svc_common::{tonic_health, AttachSecret, RequireSecret};
use tokio::net::TcpListener;
use tokio::sync::watch;
use tonic::transport::server::TcpIncoming;
use tonic::{Request, Response, Status, Streaming};

pub use config::{grpc_port, Config};
use room::Room;

struct LinkApi {
    hub: Hub<Room>,
}

#[tonic::async_trait]
impl ChatLink for LinkApi {
    type LinkStream = LinkStream;

    async fn link(
        &self,
        request: Request<Streaming<GatewayToEdge>>,
    ) -> Result<Response<LinkStream>, Status> {
        Ok(Response::new(self.hub.serve(request.into_inner())))
    }
}

/// The service with its socket bound, ready to run.
pub struct Chat {
    config: Config,
    listener: TcpListener,
}

impl Chat {
    pub async fn bind(config: Config) -> anyhow::Result<Self> {
        let listener = TcpListener::bind(config.grpc_addr)
            .await
            .with_context(|| format!("cannot listen on {}", config.grpc_addr))?;
        Ok(Self { config, listener })
    }

    pub fn grpc_addr(&self) -> std::io::Result<SocketAddr> {
        self.listener.local_addr()
    }

    /// Serves until `shutdown` resolves, then finishes the calls in progress
    /// (bounded) and returns.
    pub async fn run(self, shutdown: impl Future<Output = ()>) -> anyhow::Result<()> {
        let config = self.config;
        tracing::info!(grpc = %self.listener.local_addr()?, "chat is running");
        let room = Room::default();
        let changed = room.changed();
        let hub = Hub::new(room, config.grace);
        let social = contexts::connect(
            &config.social_url,
            AttachSecret::new(&config.internal_secret)?,
        )?;
        let refresher = tokio::spawn(contexts::refresh(social.clone(), hub.clone(), changed));
        let watcher = tokio::spawn(contexts::watch(social, hub.clone()));

        let (stop_tx, mut stop_rx) = watch::channel(false);
        let (_health, health_service) = tonic_health::server::health_reporter();
        let mut server = tokio::spawn(
            tonic::transport::Server::builder()
                // Notices gateways that vanished without closing their stream.
                .http2_keepalive_interval(Some(Duration::from_secs(10)))
                .http2_keepalive_timeout(Some(Duration::from_secs(5)))
                .add_service(health_service)
                .add_service(ChatLinkServer::with_interceptor(
                    LinkApi { hub: hub.clone() },
                    RequireSecret::new(&config.internal_secret),
                ))
                .serve_with_incoming_shutdown(
                    TcpIncoming::from(self.listener).with_nodelay(Some(true)),
                    async move {
                        let _ = stop_rx.wait_for(|stop| *stop).await;
                    },
                ),
        );
        tokio::select! {
            () = shutdown => tracing::info!("chat is stopping"),
            r = &mut server => anyhow::bail!("gRPC server ended unexpectedly: {r:?}"),
        }
        let _ = stop_tx.send(true);
        hub.close();
        refresher.abort();
        watcher.abort();
        if tokio::time::timeout(Duration::from_secs(8), &mut server)
            .await
            .is_err()
        {
            tracing::warn!("some calls did not finish in time");
            server.abort();
        }
        Ok(())
    }
}
