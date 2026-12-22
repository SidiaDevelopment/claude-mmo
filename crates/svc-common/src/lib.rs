//! Small helpers shared by every backend service: logging, configuration
//! from environment variables, the internal shared-secret check, health
//! checks and shutdown signals. Owned by the lead.

use std::str::FromStr;
use std::time::Duration;

use anyhow::{anyhow, Context};
use subtle::ConstantTimeEq;
use tonic::metadata::MetadataValue;
use tonic::service::Interceptor;
use tonic::transport::{Channel, Endpoint};
use tonic::{Request, Status};

pub use tonic_health;

/// Starts logging to stdout. Level comes from `LOG_LEVEL` (default `info`),
/// using the usual `tracing` filter syntax.
pub fn init_tracing() {
    let filter = std::env::var("LOG_LEVEL").unwrap_or_else(|_| "info".into());
    let _ = tracing_subscriber::fmt()
        .with_env_filter(tracing_subscriber::EnvFilter::new(filter))
        .with_ansi(false)
        .try_init();
}

/// Reads a required environment variable.
pub fn env_required(key: &str) -> anyhow::Result<String> {
    match std::env::var(key) {
        Ok(v) if !v.trim().is_empty() => Ok(v),
        _ => Err(anyhow!("environment variable {key} is required")),
    }
}

/// Reads an optional environment variable.
pub fn env_or(key: &str, default: &str) -> String {
    match std::env::var(key) {
        Ok(v) if !v.trim().is_empty() => v,
        _ => default.to_owned(),
    }
}

/// Reads and parses an optional environment variable.
pub fn env_parse<T: FromStr>(key: &str, default: T) -> anyhow::Result<T>
where
    T::Err: std::fmt::Display,
{
    match std::env::var(key) {
        Ok(v) if !v.trim().is_empty() => v
            .trim()
            .parse()
            .map_err(|e| anyhow!("{key}={v:?} is invalid: {e}")),
        _ => Ok(default),
    }
}

/// The shared secret every internal gRPC call must carry (`INTERNAL_SECRET`).
/// Refuses secrets shorter than 16 characters.
pub fn internal_secret() -> anyhow::Result<String> {
    let s = env_required("INTERNAL_SECRET")?;
    if s.len() < 16 {
        return Err(anyhow!("INTERNAL_SECRET must be at least 16 characters"));
    }
    Ok(s)
}

/// Server side: rejects calls that do not carry the shared secret.
///
/// ```ignore
/// let svc = WorldSessionsServer::with_interceptor(imp, RequireSecret::new(&secret));
/// ```
#[derive(Clone)]
pub struct RequireSecret {
    secret: std::sync::Arc<[u8]>,
}

impl RequireSecret {
    pub fn new(secret: &str) -> Self {
        Self {
            secret: secret.as_bytes().into(),
        }
    }
}

impl Interceptor for RequireSecret {
    fn call(&mut self, request: Request<()>) -> Result<Request<()>, Status> {
        let ok = request
            .metadata()
            .get(rpc::SECRET_HEADER)
            .map(|v| bool::from(v.as_bytes().ct_eq(&self.secret)))
            .unwrap_or(false);
        if ok {
            Ok(request)
        } else {
            Err(Status::unauthenticated("missing or wrong internal secret"))
        }
    }
}

/// Client side: adds the shared secret to every call.
///
/// ```ignore
/// let client = WorldSessionsClient::with_interceptor(channel, AttachSecret::new(&secret)?);
/// ```
#[derive(Clone)]
pub struct AttachSecret {
    value: MetadataValue<tonic::metadata::Ascii>,
}

impl AttachSecret {
    pub fn new(secret: &str) -> anyhow::Result<Self> {
        let mut value: MetadataValue<_> = secret
            .parse()
            .context("INTERNAL_SECRET must be printable ASCII")?;
        value.set_sensitive(true);
        Ok(Self { value })
    }
}

impl Interceptor for AttachSecret {
    fn call(&mut self, mut request: Request<()>) -> Result<Request<()>, Status> {
        request
            .metadata_mut()
            .insert(rpc::SECRET_HEADER, self.value.clone());
        Ok(request)
    }
}

/// A channel that connects on first use and reconnects by itself after the
/// peer restarts. `uri` looks like `http://world:50052`.
pub fn lazy_channel(uri: &str) -> anyhow::Result<Channel> {
    let endpoint = Endpoint::from_shared(uri.to_owned())
        .with_context(|| format!("invalid service address {uri:?}"))?
        .connect_timeout(Duration::from_secs(3))
        .tcp_keepalive(Some(Duration::from_secs(20)))
        .http2_keep_alive_interval(Duration::from_secs(10))
        .keep_alive_timeout(Duration::from_secs(5))
        .keep_alive_while_idle(true);
    Ok(endpoint.connect_lazy())
}

/// Resolves when the process is asked to stop (Ctrl+C, or SIGTERM as sent by
/// `docker stop`).
pub async fn shutdown_signal() {
    #[cfg(unix)]
    {
        use tokio::signal::unix::{signal, SignalKind};
        let mut term = signal(SignalKind::terminate()).expect("install SIGTERM handler");
        tokio::select! {
            _ = tokio::signal::ctrl_c() => {}
            _ = term.recv() => {}
        }
    }
    #[cfg(not(unix))]
    {
        let _ = tokio::signal::ctrl_c().await;
    }
}

/// Container health check. Every service registers the standard gRPC health
/// service (from [`tonic_health`]) on its internal gRPC port and starts with:
///
/// ```ignore
/// svc_common::maybe_run_healthcheck(grpc_port);
/// ```
///
/// When the binary is started with the single argument `healthcheck`, this
/// asks the health service on `127.0.0.1:<port>` and exits with 0 (serving)
/// or 1. Otherwise it returns immediately.
pub fn maybe_run_healthcheck(grpc_port: u16) {
    if std::env::args().nth(1).as_deref() != Some("healthcheck") {
        return;
    }
    let healthy = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map(|rt| rt.block_on(check_health(&format!("http://127.0.0.1:{grpc_port}"))))
        .unwrap_or(false);
    std::process::exit(if healthy { 0 } else { 1 });
}

/// Asks a service's gRPC health endpoint whether it is serving.
pub async fn check_health(uri: &str) -> bool {
    use tonic_health::pb::health_check_response::ServingStatus;
    use tonic_health::pb::health_client::HealthClient;
    use tonic_health::pb::HealthCheckRequest;

    let Ok(endpoint) = Endpoint::from_shared(uri.to_owned()) else {
        return false;
    };
    let attempt = async {
        let channel = endpoint
            .connect_timeout(Duration::from_secs(2))
            .connect()
            .await
            .ok()?;
        let reply = HealthClient::new(channel)
            .check(HealthCheckRequest {
                service: String::new(),
            })
            .await
            .ok()?;
        Some(reply.into_inner().status == ServingStatus::Serving as i32)
    };
    matches!(
        tokio::time::timeout(Duration::from_secs(3), attempt).await,
        Ok(Some(true))
    )
}
