//! Configuration of a core (docs/architecture.md, section 10).

use protocol::MapId;
use std::net::SocketAddr;
use std::path::PathBuf;
use std::time::Duration;

use anyhow::Context;
use gamedata::areas::AreaGrid;
use gamedata::GameData;

pub struct Config {
    pub core_id: String,
    /// Keys of the maps this core hosts; see [`Config::map_ids`].
    pub maps: Vec<String>,
    /// Runs only this area of its one map; see [`AreaGrid`].
    pub area: Option<u8>,
    /// How world and the gateways reach this core.
    pub advertise_url: String,
    pub world_url: String,
    pub social_url: String,
    pub keeper_url: String,
    pub database_url: String,
    pub secret: String,
    pub data_dir: PathBuf,
    /// Replaces `[logout] seconds` of the game data.
    pub logout_seconds: Option<u8>,
    /// Whether to read the stories again when their files change; see
    /// [`crate::reload`].
    pub story_reload: bool,
}

impl Config {
    pub fn from_env() -> anyhow::Result<Self> {
        Ok(Self {
            core_id: svc_common::env_or("CORE_ID", "core-1"),
            maps: parse_maps(&svc_common::env_or("CORE_MAPS", "meadow")),
            area: parse_area(&svc_common::env_or("CORE_AREA", ""))?,
            advertise_url: svc_common::env_or("CORE_ADVERTISE_URL", "http://127.0.0.1:50053"),
            world_url: svc_common::env_or("WORLD_GRPC_URL", "http://127.0.0.1:50052"),
            social_url: svc_common::env_or("SOCIAL_GRPC_URL", "http://127.0.0.1:50055"),
            keeper_url: svc_common::env_or("KEEPER_GRPC_URL", "http://127.0.0.1:50057"),
            database_url: svc_common::env_required("DATABASE_URL")?,
            secret: svc_common::internal_secret()?,
            data_dir: GameData::locate_dir()
                .context("the data directory was not found; set MMO_DATA_DIR")?,
            logout_seconds: parse_logout_seconds(&svc_common::env_or("LOGOUT_SECONDS", ""))?,
            story_reload: svc_common::env_or("STORY_RELOAD", "").trim() == "1",
        })
    }
}

/// Address the gRPC server listens on. Separate from [`Config`] because the
/// `healthcheck` and `stats` commands need nothing else.
pub fn grpc_addr() -> anyhow::Result<SocketAddr> {
    svc_common::env_parse("CORE_GRPC_ADDR", SocketAddr::from(([0, 0, 0, 0], 50053)))
}

impl Config {
    /// The maps this core hosts. Fails if one of them does not exist.
    pub fn map_ids(&self, data: &GameData) -> anyhow::Result<Vec<MapId>> {
        let maps = self.maps.iter().map(|key| {
            let map = data.maps.id_of(key);
            map.with_context(|| format!("CORE_MAPS: map {key:?} does not exist"))
        });
        let maps: Vec<MapId> = maps.collect::<anyhow::Result<_>>()?;
        if let Some(area) = self.area {
            let [map] = maps[..] else {
                anyhow::bail!("CORE_AREA needs exactly one map in CORE_MAPS");
            };
            let areas = areas_of(data, map);
            anyhow::ensure!(
                area < areas,
                "CORE_AREA={area}: this map has {areas} areas (0: it is not cut)"
            );
        }
        Ok(maps)
    }
}

/// Into how many areas a map is cut; 0 if it is one piece.
pub fn areas_of(data: &GameData, map: MapId) -> u8 {
    let grid = data.maps.get(map).and_then(AreaGrid::of);
    grid.map_or(0, |grid| grid.count())
}

fn parse_area(text: &str) -> anyhow::Result<Option<u8>> {
    if text.trim().is_empty() {
        return Ok(None);
    }
    let area = text.trim().parse();
    area.map(Some)
        .with_context(|| format!("CORE_AREA={text:?} is not the number of an area"))
}

fn parse_logout_seconds(text: &str) -> anyhow::Result<Option<u8>> {
    if text.is_empty() {
        return Ok(None);
    }
    let seconds = text.trim().parse();
    seconds
        .map(Some)
        .with_context(|| format!("LOGOUT_SECONDS={text:?} is not a number from 0 to 255"))
}

fn parse_maps(list: &str) -> Vec<String> {
    let mut maps: Vec<String> = Vec::new();
    for key in list.split(',').map(str::trim).filter(|k| !k.is_empty()) {
        if !maps.iter().any(|m| m == key) {
            maps.push(key.to_owned());
        }
    }
    maps
}

/// Durations that the contracts fix. Tests shorten them.
#[derive(Debug, Clone)]
pub struct Timings {
    /// An admitted character no gateway attached to is unloaded after this.
    pub attach_timeout: Duration,
    /// Characters attached through a broken link stay at least this long,
    /// so that the gateway can come back even if a logout takes less.
    pub link_grace: Duration,
    /// Time between two periodic saves of one character.
    pub save_interval: Duration,
    /// Longest wait for a character to be saved before an eviction is
    /// answered with an error (the save itself keeps being retried).
    pub evict_timeout: Duration,
    /// Longest time spent saving characters after a stop signal. Together
    /// with the rest of the shutdown it must stay below the 60 seconds
    /// Compose allows.
    pub shutdown_save_limit: Duration,
    pub heartbeat_interval: Duration,
    /// Longest wait for world to answer a transfer. World itself may need
    /// some seconds if the other core does not answer.
    pub transfer_timeout: Duration,
    /// A transfer is given up if the character's pending operations are not
    /// written after this time.
    pub transfer_patience: Duration,
    /// Longest wait for world to move the ownership of a character to the core
    /// of another area. The character goes on playing meanwhile.
    pub hand_over_timeout: Duration,
}

impl Default for Timings {
    fn default() -> Self {
        Self {
            attach_timeout: Duration::from_secs(15),
            link_grace: Duration::from_secs(5),
            save_interval: Duration::from_secs(15),
            evict_timeout: Duration::from_secs(10),
            shutdown_save_limit: Duration::from_secs(40),
            heartbeat_interval: Duration::from_secs(2),
            transfer_timeout: Duration::from_secs(12),
            transfer_patience: Duration::from_secs(10),
            hand_over_timeout: Duration::from_secs(3),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn map_list_is_trimmed_and_deduplicated() {
        assert_eq!(parse_maps(" meadow, forest ,,meadow"), ["meadow", "forest"]);
        assert!(parse_maps(" , ").is_empty());
    }

    #[test]
    fn an_area_is_a_number_or_nothing() {
        assert_eq!(parse_area(" ").unwrap(), None);
        assert_eq!(parse_area("8").unwrap(), Some(8));
        assert!(parse_area("a1").is_err() && parse_area("-1").is_err());
    }

    #[test]
    fn logout_seconds_may_be_left_out_but_not_be_nonsense() {
        assert_eq!(parse_logout_seconds("").unwrap(), None);
        assert_eq!(parse_logout_seconds(" 1 ").unwrap(), Some(1));
        for wrong in ["-1", "256", "1.5", "soon"] {
            assert!(parse_logout_seconds(wrong).is_err(), "{wrong}");
        }
    }
}
