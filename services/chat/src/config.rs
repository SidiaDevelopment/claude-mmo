use std::net::SocketAddr;
use std::time::Duration;

use svc_common::{env_or, env_parse, internal_secret};

const DEFAULT_GRPC_ADDR: &str = "0.0.0.0:50056";
const DEFAULT_SOCIAL_URL: &str = "http://127.0.0.1:50055";

/// Everything the service needs to run.
#[derive(Clone)]
pub struct Config {
    pub grpc_addr: SocketAddr,
    pub social_url: String,
    pub internal_secret: String,
    /// How long sessions of a broken gateway link stay online.
    pub grace: Duration,
}

impl Config {
    pub fn new(grpc_addr: SocketAddr, social_url: String, internal_secret: String) -> Self {
        Self {
            grpc_addr,
            social_url,
            internal_secret,
            grace: edge_link::GRACE,
        }
    }

    pub fn from_env() -> anyhow::Result<Self> {
        Ok(Self::new(
            env_parse("CHAT_GRPC_ADDR", DEFAULT_GRPC_ADDR.parse()?)?,
            env_or("SOCIAL_GRPC_URL", DEFAULT_SOCIAL_URL),
            internal_secret()?,
        ))
    }
}

/// Port of the gRPC listener, for the container health check.
pub fn grpc_port() -> u16 {
    let addr = env_or("CHAT_GRPC_ADDR", DEFAULT_GRPC_ADDR);
    addr.parse::<SocketAddr>().map_or(50056, |a| a.port())
}
