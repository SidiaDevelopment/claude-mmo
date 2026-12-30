use std::net::SocketAddr;
use std::path::PathBuf;
use std::time::Duration;

use svc_common::{env_or, env_parse, internal_secret};

const DEFAULT_GRPC_ADDR: &str = "0.0.0.0:50051";

/// Everything the service needs to run, apart from the database.
#[derive(Clone)]
pub struct Config {
    pub https_addr: SocketAddr,
    pub grpc_addr: SocketAddr,
    pub tls_cert_path: PathBuf,
    pub tls_key_path: PathBuf,
    /// Handed to clients together with their ticket.
    pub public_gateway_addr: String,
    pub internal_secret: String,
    pub ticket_lifetime: Duration,
    /// A player stays logged in for so long after the last login.
    pub key_lifetime: Duration,
    /// How often expired tickets and login keys are deleted.
    pub ticket_cleanup_interval: Duration,
    /// Requests per minute (and burst) for one client address.
    pub requests_per_ip_per_minute: u32,
    /// Registration requests per minute (and burst) for one username,
    /// whoever sends them.
    pub registrations_per_username_per_minute: u32,
    /// Wrong passwords per minute (and burst) for one username from one
    /// client address. See the `login_limits` module for the reasoning.
    pub failed_logins_per_source_per_minute: u32,
    /// Wrong passwords per minute (and burst) for one username from all
    /// addresses together, except those it has logged in from before.
    pub failed_logins_per_username_per_minute: u32,
    /// Bound on memory: entries in each of the five tables behind the limits
    /// (about 15 MB per table at the default of 100 000).
    pub max_tracked_keys: usize,
}

impl Config {
    pub fn from_env() -> anyhow::Result<Self> {
        let per_username = env_parse("LOGIN_RATE_PER_USERNAME_PER_MINUTE", 10u32)?;
        let total = env_parse("LOGIN_RATE_PER_USERNAME_TOTAL_PER_MINUTE", 100u32)?;
        // With a smaller total, a single address could use it up and lock
        // the owner out everywhere.
        let total = total.max(per_username.saturating_mul(2));
        Ok(Self {
            https_addr: env_parse("LOGIN_HTTPS_ADDR", SocketAddr::from(([0, 0, 0, 0], 8443)))?,
            grpc_addr: env_parse("LOGIN_GRPC_ADDR", DEFAULT_GRPC_ADDR.parse()?)?,
            tls_cert_path: env_or("TLS_CERT_PATH", "certs/server.pem").into(),
            tls_key_path: env_or("TLS_KEY_PATH", "certs/server.key").into(),
            public_gateway_addr: env_or("PUBLIC_GATEWAY_ADDR", "localhost:4433"),
            internal_secret: internal_secret()?,
            ticket_lifetime: Duration::from_secs(30),
            key_lifetime: Duration::from_secs(30 * 24 * 60 * 60),
            ticket_cleanup_interval: Duration::from_secs(30),
            requests_per_ip_per_minute: env_parse("LOGIN_RATE_PER_IP_PER_MINUTE", 60)?,
            registrations_per_username_per_minute: per_username,
            failed_logins_per_source_per_minute: per_username,
            failed_logins_per_username_per_minute: total,
            max_tracked_keys: 100_000,
        })
    }
}

/// Port of the internal gRPC listener, for the container health check.
pub fn grpc_port() -> u16 {
    let addr = env_or("LOGIN_GRPC_ADDR", DEFAULT_GRPC_ADDR);
    addr.parse::<SocketAddr>().map_or(50051, |a| a.port())
}
