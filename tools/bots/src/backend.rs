//! Everything a check needs to know about the backend under test.

use protocol::ItemId;
use protocol::MapId;
use protocol::SkillId;
use std::collections::HashMap;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use clap::Args;
use collision::path::NavGrid;
use collision::CollisionWorld;
use gamedata::GameData;
use netclient::TrustedCa;
use sqlx::postgres::{PgConnectOptions, PgPool, PgPoolOptions};

use crate::docker::Docker;
use crate::nav::way_grid;

#[derive(Args, Clone)]
pub struct BackendArgs {
    /// Use the separate test backend (scripts\mmo.ps1 test-up) instead of the
    /// development one. Checks that stop services only run with this.
    #[arg(long, conflicts_with = "p2")]
    pub test: bool,
    /// Use the backend of the Compose project mmo-p2, which checks may stop
    /// like the test backend.
    #[arg(long)]
    pub p2: bool,
    /// Login server [default: https://localhost:8443, with --test :18443,
    /// with --p2 :28443].
    /// The certificate must be valid for the host in it.
    #[arg(long)]
    pub login_url: Option<String>,
    /// The certificate authority to trust.
    #[arg(long, default_value = "certs/ca.pem")]
    pub ca: PathBuf,
    /// Connect to this gateway (host:port) instead of the one login returns,
    /// for example to go through netsim.
    #[arg(long)]
    pub gateway: Option<String>,
    /// Game data directory [default: found like the client does]
    #[arg(long)]
    pub data: Option<PathBuf>,
    /// PostgreSQL URL [default: 127.0.0.1 with the password and port in the
    /// env file]
    #[arg(long)]
    pub database_url: Option<String>,
    /// Settings file of the backend [default: .env, with --test .env.test,
    /// with --p2 .env.p2]
    #[arg(long)]
    pub env_file: Option<PathBuf>,
    /// Docker Compose project [default: mmo, with --test mmo-test,
    /// with --p2 mmo-p2]
    #[arg(long)]
    pub project: Option<String>,
    /// Leave out fighting and items (for a backend that only has movement).
    #[arg(long)]
    pub movement_only: bool,
}

impl BackendArgs {
    /// Picks the setting of the development, test or phase 2 backend.
    fn choose<'a>(&self, [dev, test, p2]: [&'a str; 3]) -> &'a str {
        match (self.test, self.p2) {
            (true, _) => test,
            (_, true) => p2,
            _ => dev,
        }
    }
}

pub struct Backend {
    pub login_url: String,
    pub ca: TrustedCa,
    /// Overrides the gateway address that login returns.
    pub gateway: Option<String>,
    pub data: GameData,
    /// The solid parts of each map, for predicting movement.
    pub solids: HashMap<MapId, CollisionWorld>,
    /// Where a player can walk on each map, for finding the way.
    pub ways: HashMap<MapId, NavGrid>,
    pub movement_only: bool,
    pub docker: Docker,
    database: Option<PgConnectOptions>,
    args: BackendArgs,
}

impl Backend {
    /// Lives until the program ends, so that bots in any task can use it.
    pub fn load(args: &BackendArgs) -> Result<&'static Self> {
        Ok(Box::leak(Box::new(Self::new(args)?)))
    }

    /// The numbers of things that the checks and their scenarios name by key.
    pub fn map_id(&self, key: &str) -> Result<MapId> {
        let id = self.data.maps.id_of(key);
        id.with_context(|| format!("there is no map {key} in the data"))
    }

    pub fn item_id(&self, key: &str) -> Result<ItemId> {
        let id = self.data.items.id_of(key);
        id.with_context(|| format!("there is no item {key} in the data"))
    }

    pub fn skill_id(&self, key: &str) -> Result<SkillId> {
        let id = self.data.skills.id_of(key);
        id.with_context(|| format!("there is no skill {key} in the data"))
    }

    /// The same backend, reached through another gateway address.
    pub fn via(&self, gateway: String) -> Result<&'static Self> {
        Self::load(&BackendArgs {
            gateway: Some(gateway),
            ..self.args.clone()
        })
    }

    fn new(args: &BackendArgs) -> Result<Self> {
        let ca = TrustedCa::from_file(&args.ca)?;
        let dir = args.data.clone().or_else(GameData::locate_dir);
        let data = GameData::load(dir.context("no data directory found; use --data")?)?;
        let mut solids = HashMap::new();
        let mut ways = HashMap::new();
        for map in &data.maps {
            let world = CollisionWorld::new(map);
            ways.insert(map.id, way_grid(map, &world, &data.game.player));
            solids.insert(map.id, world);
        }
        let pick = |given: &Option<String>, choices: [&str; 3]| {
            given
                .clone()
                .unwrap_or_else(|| args.choose(choices).to_owned())
        };
        Ok(Self {
            login_url: pick(
                &args.login_url,
                [
                    "https://localhost:8443",
                    "https://localhost:18443",
                    "https://localhost:28443",
                ],
            ),
            ca,
            gateway: args.gateway.clone(),
            solids,
            ways,
            data,
            movement_only: args.movement_only,
            docker: Docker::new(pick(&args.project, ["mmo", "mmo-test", "mmo-p2"])),
            database: database_options(args)?,
            args: args.clone(),
        })
    }

    /// How to reach the database, for a connection of its own.
    pub fn database_options(&self) -> Result<PgConnectOptions> {
        self.database
            .clone()
            .context("no database: give --database-url, or an env file with POSTGRES_PASSWORD")
    }

    /// A pool that connects on use, so it survives restarts of PostgreSQL.
    pub fn database(&self) -> Result<PgPool> {
        let options = self.database_options()?;
        Ok(PgPoolOptions::new()
            .max_connections(4)
            .acquire_timeout(std::time::Duration::from_secs(10))
            .connect_lazy_with(options))
    }
}

fn database_options(args: &BackendArgs) -> Result<Option<PgConnectOptions>> {
    if let Some(url) = &args.database_url {
        // The URL holds a password, so it is not repeated in the error.
        let options = url
            .parse()
            .map_err(|_| anyhow::anyhow!("--database-url is not a PostgreSQL URL"))?;
        return Ok(Some(options));
    }
    let default = args.choose([".env", ".env.test", ".env.p2"]);
    let path = args.env_file.clone().unwrap_or_else(|| default.into());
    let Ok(text) = std::fs::read_to_string(&path) else {
        return Ok(None);
    };
    let env = parse_env(&text);
    let Some(password) = env.get("POSTGRES_PASSWORD") else {
        return Ok(None);
    };
    let port = env.get("POSTGRES_PORT").map_or(Ok(5432), |p| p.parse());
    let port = port.with_context(|| format!("POSTGRES_PORT in {}", Path::display(&path)))?;
    Ok(Some(
        PgConnectOptions::new_without_pgpass()
            .host("127.0.0.1")
            .port(port)
            .username("mmo")
            .password(password)
            .database("mmo"),
    ))
}

fn parse_env(text: &str) -> HashMap<&str, &str> {
    text.lines()
        .map(str::trim)
        .filter(|line| !line.starts_with('#'))
        .filter_map(|line| line.split_once('='))
        .map(|(key, value)| (key.trim(), value.trim()))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn env_files_are_understood() {
        let env = parse_env("# A=1\n\nB=x=y \r\n C = 3\nnonsense\n");
        assert_eq!(env.get("A"), None);
        assert_eq!((env["B"], env["C"]), ("x=y", "3"));
        assert_eq!(env.len(), 2);
    }
}
