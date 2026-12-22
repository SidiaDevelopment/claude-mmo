use std::net::SocketAddr;
use std::time::Duration;

use svc_common::{env_or, env_parse, internal_secret};

const DEFAULT_GRPC_ADDR: &str = "0.0.0.0:50055";

/// Everything the service needs to run, apart from the database.
#[derive(Clone)]
pub struct Config {
    pub grpc_addr: SocketAddr,
    pub internal_secret: String,
    /// How long sessions of a broken gateway link stay online.
    pub grace: Duration,
    /// How long an invitation can be answered.
    pub invite_lifetime: Duration,
    /// Inviting someone again who has not answered yet notifies them again
    /// (and renews the invitation) at most this often.
    pub invite_repeat: Duration,
}

impl Config {
    pub fn new(grpc_addr: SocketAddr, internal_secret: String) -> Self {
        Self {
            grpc_addr,
            internal_secret,
            grace: edge_link::GRACE,
            invite_lifetime: Duration::from_secs(60),
            invite_repeat: Duration::from_secs(10),
        }
    }

    pub fn from_env() -> anyhow::Result<Self> {
        let addr = env_parse("SOCIAL_GRPC_ADDR", DEFAULT_GRPC_ADDR.parse()?)?;
        Ok(Self::new(addr, internal_secret()?))
    }
}

/// Port of the gRPC listener, for the container health check.
pub fn grpc_port() -> u16 {
    let addr = env_or("SOCIAL_GRPC_ADDR", DEFAULT_GRPC_ADDR);
    addr.parse::<SocketAddr>().map_or(50055, |a| a.port())
}
