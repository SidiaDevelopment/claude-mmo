//! Gateway service: holds the clients' QUIC connections, checks their
//! tickets, enforces limits, and relays between each client and the core
//! that simulates its character. See docs/architecture.md sections 3 and 7.
//!
//! * `client`: one task per connection, owns that player's state.
//! * `core_link`: one task per core, owns the stream shared by all players
//!   of this gateway on that core.
//! * `edge_link`: two tasks that own the streams to chat and social.
//! * `world_events`: one task that listens for kicks and reports sessions.

mod backend;
mod backoff;
mod client;
mod config;
mod core_link;
mod edge_link;
mod flood;
mod frames;
mod input_gate;
mod outbox;
mod quic;
mod sessions;
mod social_stream;
mod split;
mod world_events;

use std::future::Future;
use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Duration;

use anyhow::Context;
use svc_common::{tonic_health, AttachSecret};
use tokio::net::TcpListener;
use tokio_util::sync::CancellationToken;
use tokio_util::task::TaskTracker;
use tonic::transport::server::TcpIncoming;

pub use config::{grpc_port, Config};

/// State shared by all tasks.
struct Shared {
    config: Config,
    backend: backend::Backend,
    sessions: sessions::Sessions,
    links: core_link::CoreLinks,
    edges: edge_link::EdgeLinks,
    /// Cancelled when the service is asked to stop.
    stop: CancellationToken,
    /// Client tasks and the calls that clean up after them.
    tasks: TaskTracker,
}

/// The service with its sockets bound, ready to run.
pub struct Gateway {
    shared: Arc<Shared>,
    endpoint: quinn::Endpoint,
    grpc: TcpListener,
}

impl Gateway {
    pub async fn bind(config: Config) -> anyhow::Result<Self> {
        let server = quic::server_config(&config.tls_cert_path, &config.tls_key_path)?;
        let endpoint = quinn::Endpoint::server(server, config.quic_addr)
            .with_context(|| format!("cannot listen on UDP {}", config.quic_addr))?;
        let grpc = TcpListener::bind(config.grpc_addr)
            .await
            .with_context(|| format!("cannot listen on {}", config.grpc_addr))?;
        let secret = AttachSecret::new(&config.internal_secret)?;
        let shared = Arc::new(Shared {
            backend: backend::Backend::new(&config, secret.clone())?,
            sessions: sessions::Sessions::default(),
            links: core_link::CoreLinks::new(config.gateway_id.clone(), secret.clone()),
            edges: edge_link::EdgeLinks::start(&config, secret)?,
            stop: CancellationToken::new(),
            tasks: TaskTracker::new(),
            config,
        });
        Ok(Self {
            shared,
            endpoint,
            grpc,
        })
    }

    pub fn quic_addr(&self) -> std::io::Result<SocketAddr> {
        self.endpoint.local_addr()
    }

    pub fn grpc_addr(&self) -> std::io::Result<SocketAddr> {
        self.grpc.local_addr()
    }

    /// Serves until `shutdown` resolves, then says goodbye to every client,
    /// detaches their characters and returns (bounded, about 8 s at worst).
    pub async fn run(self, shutdown: impl Future<Output = ()>) -> anyhow::Result<()> {
        let Self {
            shared,
            endpoint,
            grpc,
        } = self;
        tracing::info!(quic = %endpoint.local_addr()?, grpc = %grpc.local_addr()?, "gateway is running");

        let (_health, health_service) = tonic_health::server::health_reporter();
        let stop = shared.stop.clone();
        let mut health = tokio::spawn(
            tonic::transport::Server::builder()
                .add_service(health_service)
                .serve_with_incoming_shutdown(TcpIncoming::from(grpc), stop.cancelled_owned()),
        );
        let world_events = tokio::spawn(world_events::run(shared.clone()));

        tokio::pin!(shutdown);
        loop {
            tokio::select! {
                () = &mut shutdown => break,
                r = &mut health => anyhow::bail!("gRPC server ended unexpectedly: {r:?}"),
                incoming = endpoint.accept() => match incoming {
                    Some(incoming) => accept(&shared, &endpoint, incoming),
                    None => anyhow::bail!("the QUIC endpoint closed unexpectedly"),
                },
            }
        }

        tracing::info!("gateway is stopping");
        endpoint.set_server_config(None);
        shared.stop.cancel();
        shared.tasks.close();
        if tokio::time::timeout(Duration::from_secs(5), shared.tasks.wait())
            .await
            .is_err()
        {
            tracing::warn!("some clients could not be disconnected cleanly");
        }
        // Only now, so that every Detach and Offline has been queued.
        let limit = Duration::from_secs(2);
        tokio::join!(shared.links.shutdown(limit), shared.edges.shutdown(limit));
        world_events.abort();
        endpoint.close(client::close_code::BYE, b"shutdown");
        let _ = tokio::time::timeout(Duration::from_millis(500), endpoint.wait_idle()).await;
        let _ = tokio::time::timeout(Duration::from_millis(500), health).await;
        Ok(())
    }
}

fn accept(shared: &Arc<Shared>, endpoint: &quinn::Endpoint, incoming: quinn::Incoming) {
    let open = endpoint.open_connections();
    if open >= shared.config.max_connections {
        tracing::warn!(open, "too many connections, refusing one");
        incoming.refuse();
    } else if open >= shared.config.max_connections / 2 && !incoming.remote_address_validated() {
        // Under pressure, clients first prove that they own their address,
        // which defeats floods with forged ones.
        let _ = incoming.retry();
    } else {
        shared.tasks.spawn(client::serve(shared.clone(), incoming));
    }
}
