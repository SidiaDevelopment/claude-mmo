use std::net::SocketAddr;
use std::path::PathBuf;
use std::time::Duration;

use anyhow::Context;
use gamedata::GameData;
use svc_common::{env_or, env_parse, internal_secret};

const DEFAULT_GRPC_ADDR: &str = "0.0.0.0:50052";

/// Everything the service needs to run, apart from the database.
#[derive(Clone)]
pub struct Config {
    pub grpc_addr: SocketAddr,
    pub data_dir: PathBuf,
    pub internal_secret: String,
    /// A core that has not sent a heartbeat for this long is down.
    pub heartbeat_timeout: Duration,
    /// Limit for one `EvictCharacter` or `AdmitCharacter` call.
    pub core_call_timeout: Duration,
}

impl Config {
    pub fn from_env() -> anyhow::Result<Self> {
        Ok(Self {
            grpc_addr: env_parse("WORLD_GRPC_ADDR", DEFAULT_GRPC_ADDR.parse()?)?,
            data_dir: GameData::locate_dir().context("game data not found; set MMO_DATA_DIR")?,
            internal_secret: internal_secret()?,
            heartbeat_timeout: Duration::from_secs(6),
            core_call_timeout: Duration::from_secs(5),
        })
    }
}

/// Port of the gRPC listener, for the container health check.
pub fn grpc_port() -> u16 {
    let addr = env_or("WORLD_GRPC_ADDR", DEFAULT_GRPC_ADDR);
    addr.parse::<SocketAddr>().map_or(50052, |a| a.port())
}
