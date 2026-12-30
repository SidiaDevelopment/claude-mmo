//! `bots suite`: every check, one after the other, and a table at the end.

use std::future::Future;
use std::pin::Pin;
use std::time::Duration;

use anyhow::{bail, Result};
use tokio::time::Instant;

use crate::backend::Backend;
use crate::docker::SERVICES;
use crate::{audit, checks, hold, latency, load, playthrough};

type Check = (&'static str, Pin<Box<dyn Future<Output = Result<String>>>>);

pub async fn run(backend: &'static Backend, bots: usize, length: Duration) -> Result<()> {
    backend.docker.ensure_ready_to_break().await?;
    // Gentle ones first; load comes last, on a backend that has been through
    // a lot.
    let mut all: Vec<Check> = vec![
        ("audit before", Box::pin(books(backend))),
        ("reused-ticket", Box::pin(checks::reused_ticket(backend))),
        ("double-login", Box::pin(checks::double_login(backend))),
        ("social", Box::pin(checks::social(backend))),
        ("play2", Box::pin(playthrough::play2(backend))),
        ("loop", Box::pin(playthrough::run(backend))),
        ("malformed", Box::pin(checks::malformed(backend, None))),
        (
            "service-restart",
            Box::pin(checks::service_restart(backend)),
        ),
        ("core-kill-loot", Box::pin(checks::core_kill_loot(backend))),
        ("trade", Box::pin(checks::trade(backend))),
        ("transfer", Box::pin(checks::transfer(backend))),
        ("edge-kill", Box::pin(checks::edge_kill(backend))),
        ("latency", Box::pin(latency::run(backend))),
        ("load", Box::pin(load::run(backend, bots, length))),
        ("audit after", Box::pin(books(backend))),
    ];
    if backend.movement_only {
        let needs_items = ["core-kill-loot", "play2", "social", "trade", "edge-kill"];
        all.retain(|(name, _)| !needs_items.contains(name));
    }
    let start = backend.data.game.world.start_map;
    let portals = backend
        .data
        .maps
        .get(start)
        .map_or(0, |map| map.portal.len());
    if portals == 0 {
        println!("transfer is left out: it goes through a portal, and the start map has none");
        all.retain(|(name, _)| *name != "transfer");
    }
    let mut table = Vec::new();
    for (name, check) in all {
        println!("\n=== {name}");
        let start = Instant::now();
        let mut result = check.await;
        if let Err(error) = &result {
            println!("FAILED: {error:#}");
        }
        // One check must not spoil the next.
        if let Err(error) = hold::clear(&backend.database()?).await {
            println!("cannot reset the settings of PostgreSQL: {error:#}");
        }
        if let Err(error) = backend.docker.wait_healthy(&SERVICES).await {
            result = result.and(Err(error));
            if let Err(error) = backend.docker.restore().await {
                println!("cannot restore the test backend: {error:#}");
            }
        }
        let took = start.elapsed();
        println!("=== {name} took {}", minutes(took));
        table.push((name, took, result));
    }

    println!(
        "\n{:<16} {:<7} {:>6}  key numbers",
        "check", "result", "time"
    );
    let mut failed = 0;
    let total = table.iter().map(|(_, time, _)| *time).sum();
    for (name, time, result) in &table {
        let (word, text) = match result {
            Ok(summary) => ("passed", summary.clone()),
            Err(error) => {
                failed += 1;
                ("FAILED", format!("{error:#}"))
            }
        };
        println!("{name:<16} {word:<7} {:>4} s  {text}", time.as_secs());
    }
    println!(
        "{:<16} {:<7} {:>4} s  = {}",
        "total",
        "",
        Duration::as_secs(&total),
        minutes(total)
    );
    if backend.movement_only {
        println!("(movement only: fighting, loot and items were NOT checked)");
    }
    if failed > 0 {
        bail!("{failed} of {} checks failed", table.len());
    }
    Ok(())
}

fn minutes(time: Duration) -> String {
    let secs = time.as_secs();
    format!("{} min {:02} s", secs / 60, secs % 60)
}

async fn books(backend: &'static Backend) -> Result<String> {
    let audit = audit::check(&backend.database()?, &backend.data).await?;
    Ok(format!(
        "{} characters, {} items, {} audit entries, no problems",
        audit.characters, audit.items, audit.audit_entries
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn durations_are_readable() {
        assert_eq!(minutes(Duration::from_secs(2105)), "35 min 05 s");
        assert_eq!(minutes(Duration::from_millis(900)), "0 min 00 s");
    }
}
