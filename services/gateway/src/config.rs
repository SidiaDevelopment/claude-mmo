use std::net::SocketAddr;
use std::path::PathBuf;
use std::time::Duration;

use svc_common::{env_or, env_parse, internal_secret};

const DEFAULT_GRPC_ADDR: &str = "0.0.0.0:50054";

#[derive(Clone)]
pub struct Config {
    pub gateway_id: String,
    pub quic_addr: SocketAddr,
    pub grpc_addr: SocketAddr,
    pub login_grpc_url: String,
    pub world_grpc_url: String,
    pub chat_grpc_url: String,
    pub social_grpc_url: String,
    pub tls_cert_path: PathBuf,
    pub tls_key_path: PathBuf,
    pub internal_secret: String,
    /// Time a new connection has to send its `Hello`.
    pub hello_timeout: Duration,
    /// Time a core has to answer an `Attach`.
    pub attach_timeout: Duration,
    /// Further connections are refused.
    pub max_connections: usize,
}

impl Config {
    pub fn from_env() -> anyhow::Result<Self> {
        Ok(Self {
            gateway_id: env_or("GATEWAY_ID", "gateway-1"),
            quic_addr: env_parse("GATEWAY_QUIC_ADDR", SocketAddr::from(([0, 0, 0, 0], 4433)))?,
            grpc_addr: env_parse("GATEWAY_GRPC_ADDR", DEFAULT_GRPC_ADDR.parse()?)?,
            login_grpc_url: env_or("LOGIN_GRPC_URL", "http://127.0.0.1:50051"),
            world_grpc_url: env_or("WORLD_GRPC_URL", "http://127.0.0.1:50052"),
            chat_grpc_url: env_or("CHAT_GRPC_URL", "http://127.0.0.1:50056"),
            social_grpc_url: env_or("SOCIAL_GRPC_URL", "http://127.0.0.1:50055"),
            tls_cert_path: env_or("TLS_CERT_PATH", "certs/server.pem").into(),
            tls_key_path: env_or("TLS_KEY_PATH", "certs/server.key").into(),
            internal_secret: internal_secret()?,
            hello_timeout: Duration::from_secs(5),
            attach_timeout: Duration::from_secs(10),
            max_connections: 10_000,
        })
    }
}

/// Port of the gRPC (health) listener, for the container health check.
pub fn grpc_port() -> u16 {
    let addr = env_or("GATEWAY_GRPC_ADDR", DEFAULT_GRPC_ADDR);
    addr.parse::<SocketAddr>().map_or(50054, |a| a.port())
}
