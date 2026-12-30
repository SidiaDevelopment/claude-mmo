//! The containers of the backend, through the `docker` command.

use std::process::Stdio;
use std::time::Duration;

use anyhow::{bail, ensure, Context, Result};
use serde::Deserialize;
use tokio::process::Command;
use tokio::time::Instant;

pub const LOGIN: &str = "login";
pub const GATEWAY: &str = "gateway";
pub const WORLD: &str = "world";
/// One for each area of the large map, in the order of the areas.
pub const CORES: [&str; 9] = [
    "core-a0", "core-a1", "core-a2", "core-a3", "core-a4", "core-a5", "core-a6", "core-a7",
    "core-a8",
];
/// Hosts the area with the town.
pub const CORE_TOWN: &str = "core-a6";
/// Hosts the first wolves before the gate, where all the fighting is: the same.
pub const CORE_MEADOW: &str = CORE_TOWN;
/// The only one that writes items and gold.
pub const KEEPER: &str = "keeper";
pub const SOCIAL: &str = "social";
pub const CHAT: &str = "chat";
pub const POSTGRES: &str = "postgres";
/// In the order in which they are started.
pub const SERVICES: [&str; 16] = [
    POSTGRES, LOGIN, WORLD, KEEPER, "core-a0", "core-a1", "core-a2", "core-a3", "core-a4",
    "core-a5", "core-a6", "core-a7", "core-a8", SOCIAL, CHAT, GATEWAY,
];

/// All services except these.
pub fn all_but(excluded: &[&str]) -> Vec<&'static str> {
    SERVICES
        .into_iter()
        .filter(|s| !excluded.contains(s))
        .collect()
}

/// The core's own statistics (`CoreStats` in proto/core.proto).
#[derive(Debug, Clone, Deserialize)]
pub struct CoreStats {
    pub ticks: u64,
    pub tick_p50_micros: u32,
    pub tick_p99_micros: u32,
    pub tick_max_micros: u32,
    pub overrun_ticks: u32,
    pub players: u32,
    pub monsters: u32,
    pub memory_rss_bytes: u64,
    pub pending_db_jobs: u32,
}

/// Which run of a container this is. Changes whenever it (re)starts, whether
/// by itself or by somebody.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Run {
    pub service: &'static str,
    pub started_at: String,
    pub restarts: String,
}

pub struct Docker {
    project: String,
}

impl Docker {
    pub fn new(project: String) -> Self {
        Self { project }
    }

    fn container(&self, service: &str) -> String {
        format!("{}-{service}-1", self.project)
    }

    async fn run(&self, args: &[&str]) -> Result<String> {
        let command = Command::new("docker")
            .args(args)
            .stdin(Stdio::null())
            .kill_on_drop(true)
            .output();
        let what = args.join(" ");
        let output = tokio::time::timeout(Duration::from_secs(90), command)
            .await
            .with_context(|| format!("docker {what}: no result in 90 s"))?
            .context("cannot run the docker command")?;
        let error = String::from_utf8_lossy(&output.stderr);
        ensure!(output.status.success(), "docker {what}: {}", error.trim());
        // Services log to either stream; only `logs` cares about both.
        let mut text = String::from_utf8_lossy(&output.stdout).into_owned();
        if args.first() == Some(&"logs") {
            text.push_str(&error);
        }
        Ok(text)
    }

    /// Stopping services is only ever allowed on a test backend.
    pub fn ensure_test(&self) -> Result<()> {
        ensure!(
            self.project.ends_with("-test") || self.project == "mmo-p2",
            "this check stops services, so it only runs against a test backend (use --test or --p2)"
        );
        Ok(())
    }

    /// Fails unless this is a test backend and all its containers are fine.
    pub async fn ensure_ready_to_break(&self) -> Result<()> {
        self.ensure_test()?;
        self.wait_healthy(&SERVICES).await.map(drop)
    }

    /// Ends a container at once, like a crash or a power cut.
    pub async fn kill(&self, service: &str) -> Result<()> {
        self.ensure_test()?;
        self.run(&["kill", &self.container(service)])
            .await
            .map(drop)
    }

    /// Asks the service to stop and waits until it has.
    pub async fn stop(&self, service: &str) -> Result<()> {
        self.ensure_test()?;
        self.run(&["stop", "--time", "60", &self.container(service)])
            .await
            .map(drop)
    }

    pub async fn start(&self, service: &str) -> Result<()> {
        self.ensure_test()?;
        self.run(&["start", &self.container(service)])
            .await
            .map(drop)
    }

    /// Freezes a container: it does nothing, but its connections stay open
    /// and what is sent to it waits.
    pub async fn pause(&self, service: &str) -> Result<()> {
        self.ensure_test()?;
        self.run(&["pause", &self.container(service)])
            .await
            .map(drop)
    }

    pub async fn unpause(&self, service: &str) -> Result<()> {
        self.ensure_test()?;
        self.run(&["unpause", &self.container(service)])
            .await
            .map(drop)
    }

    /// The lines a service has logged since `since` that contain `needle`.
    pub async fn log_lines(&self, service: &str, since: &str, needle: &str) -> Result<Vec<String>> {
        let log = self
            .run(&["logs", "--since", since, &self.container(service)])
            .await?;
        Ok(log
            .lines()
            .filter(|l| l.contains(needle))
            .map(str::to_owned)
            .collect())
    }

    /// Starts everything that is not running, whatever happened before.
    pub async fn restore(&self) -> Result<()> {
        self.ensure_test()?;
        for service in SERVICES {
            let state = [
                "inspect",
                "-f",
                "{{.State.Status}}",
                &self.container(service),
            ];
            if self.run(&state).await?.trim() == "paused" {
                self.unpause(service).await?;
            }
            self.start(service).await?;
            if service == POSTGRES {
                self.wait_healthy(&[POSTGRES]).await?;
            }
        }
        self.wait_healthy(&SERVICES).await.map(drop)
    }

    /// Waits until the containers run and their health checks pass; returns
    /// how long that took.
    pub async fn wait_healthy(&self, services: &[&str]) -> Result<Duration> {
        let start = Instant::now();
        for service in services {
            loop {
                let format =
                    "{{.State.Status}} {{if .State.Health}}{{.State.Health.Status}}{{end}}";
                let state = self
                    .run(&["inspect", "-f", format, &self.container(service)])
                    .await?;
                if state.trim() == "running healthy" {
                    break;
                }
                if start.elapsed() > Duration::from_secs(60) {
                    bail!("{service} is not healthy after 60 s but: {}", state.trim());
                }
                tokio::time::sleep(Duration::from_millis(250)).await;
            }
        }
        Ok(start.elapsed())
    }

    pub async fn runs(&self, services: &[&'static str]) -> Result<Vec<Run>> {
        let mut runs = Vec::new();
        for service in services {
            let format = "{{.State.StartedAt}} {{.RestartCount}}";
            let text = self
                .run(&["inspect", "-f", format, &self.container(service)])
                .await?;
            let (started_at, restarts) = text
                .trim()
                .split_once(' ')
                .context("docker inspect: unexpected output")?;
            runs.push(Run {
                service,
                started_at: started_at.into(),
                restarts: restarts.into(),
            });
        }
        Ok(runs)
    }

    /// Fails if any of these containers has restarted since, is not healthy,
    /// or has logged a panic.
    pub async fn ensure_undisturbed(&self, before: &[Run]) -> Result<()> {
        let services: Vec<&'static str> = before.iter().map(|r| r.service).collect();
        let now = self.runs(&services).await?;
        for (old, new) in before.iter().zip(&now) {
            ensure!(
                old == new,
                "the {} container restarted: {old:?} became {new:?}",
                old.service
            );
        }
        self.wait_healthy(&services).await?;
        for run in before {
            let panics = self.panics(run.service, &run.started_at).await?;
            ensure!(
                panics.is_empty(),
                "{} panicked: {}",
                run.service,
                panics.join(" | ")
            );
        }
        Ok(())
    }

    async fn panics(&self, service: &str, since: &str) -> Result<Vec<String>> {
        self.log_lines(service, since, "panicked at").await
    }

    pub async fn core_stats(&self, core: &str, reset: bool) -> Result<CoreStats> {
        let container = self.container(core);
        let mut args = vec!["exec", &container, "/app/core", "stats"];
        if reset {
            args.push("--reset");
        }
        let json = self.run(&args).await?;
        serde_json::from_str(&json).with_context(|| format!("unexpected core statistics: {json}"))
    }

    /// Memory of a container as Docker counts it, in bytes.
    pub async fn memory(&self, service: &str) -> Result<u64> {
        let container = self.container(service);
        let usage = self
            .run(&[
                "stats",
                "--no-stream",
                "--format",
                "{{.MemUsage}}",
                &container,
            ])
            .await?;
        parse_memory(&usage).with_context(|| format!("unexpected docker stats: {usage}"))
    }
}

/// Parses "4.824MiB / 31.3GiB".
fn parse_memory(usage: &str) -> Option<u64> {
    let used = usage.split('/').next()?.trim();
    let digits = used.find(|c: char| !c.is_ascii_digit() && c != '.')?;
    let (number, unit) = used.split_at_checked(digits)?;
    let factor = match unit {
        "B" => 1.0,
        "KiB" => 1024.0,
        "MiB" => 1024.0 * 1024.0,
        "GiB" => 1024.0 * 1024.0 * 1024.0,
        _ => return None,
    };
    Some((number.parse::<f64>().ok()? * factor) as u64)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn memory_is_parsed() {
        assert_eq!(parse_memory("4.5MiB / 31.3GiB\n"), Some(4_718_592));
        assert_eq!(parse_memory("512B / 1GiB"), Some(512));
        assert_eq!(parse_memory("nothing"), None);
    }

    #[tokio::test]
    async fn only_test_backends_are_ever_stopped() {
        let docker = Docker::new("mmo".into());
        for result in [
            docker.kill(CORE_TOWN).await,
            docker.stop(CORE_TOWN).await,
            docker.start(CORE_TOWN).await,
            docker.pause(CORE_TOWN).await,
        ] {
            assert!(result.unwrap_err().to_string().contains("--test"));
        }
        assert!(docker.restore().await.is_err());
    }
}
