//! The simulation thread: a fixed 20 Hz loop around [`Sim`].

use std::sync::Arc;
use std::time::{Duration, Instant};

use tokio::sync::{mpsc, oneshot};

use super::{Control, FromLink, Sim};
use crate::area::unix_ms;
use crate::stats::Stats;

pub const TICK: Duration = Duration::from_millis(1000 / protocol::TICK_HZ as u64);

/// Bound on link messages handled in one tick, so that a flood cannot keep a
/// tick from ending. The rest waits in the (bounded) channel, which slows
/// the gateways down.
const MAX_LINK_MESSAGES_PER_TICK: usize = 50_000;

/// If the loop falls behind by more than this, the missed ticks are skipped
/// instead of being made up for.
const MAX_LAG: Duration = Duration::from_millis(250);

/// Starts the thread. The receiver resolves when the simulation has shut
/// down, or with an error if the thread died.
pub fn start(
    sim: Sim,
    control: mpsc::UnboundedReceiver<Control>,
    links: mpsc::Receiver<FromLink>,
    stats: Arc<Stats>,
) -> std::io::Result<oneshot::Receiver<()>> {
    let (done, finished) = oneshot::channel();
    std::thread::Builder::new()
        .name("simulation".into())
        .spawn(move || {
            run(sim, control, links, &stats);
            let _ = done.send(());
        })?;
    Ok(finished)
}

fn run(
    mut sim: Sim,
    mut control: mpsc::UnboundedReceiver<Control>,
    mut links: mpsc::Receiver<FromLink>,
    stats: &Stats,
) {
    let mut next = Instant::now();
    loop {
        let start = Instant::now();
        while let Ok(message) = control.try_recv() {
            sim.handle_control(message, start);
        }
        for _ in 0..MAX_LINK_MESSAGES_PER_TICK {
            let Ok(message) = links.try_recv() else { break };
            sim.handle_link(message, start);
        }
        let clock = sim.start.area.is_some();
        if clock {
            // The same tick as on the other cores of the map, whenever this one woke up.
            sim.skip_to(sim.start.tick_at(unix_ms()));
        }
        let running = sim.tick(start);
        stats.set_counts(sim.character_count(), sim.monster_count());
        // The work of the tick, without the sleep below.
        stats.record_tick(start.elapsed());
        if !running {
            return;
        }

        if clock {
            // Ticks that were missed are skipped: the others have not waited either.
            let due = u64::from(sim.current_tick()) + 1;
            let due = sim.start.tick_zero_unix_ms + due * TICK.as_millis() as u64;
            let now = unix_ms();
            if now > due + MAX_LAG.as_millis() as u64 {
                let behind_ms = now - due;
                tracing::warn!(behind_ms, "simulation fell behind; skipping ticks");
            }
            std::thread::sleep(Duration::from_millis(due.saturating_sub(now)));
            continue;
        }

        next += TICK;
        let now = Instant::now();
        if let Some(wait) = next.checked_duration_since(now) {
            std::thread::sleep(wait);
        } else if now - next > MAX_LAG {
            tracing::warn!(
                behind_ms = (now - next).as_millis() as u64,
                "simulation fell behind; skipping ticks"
            );
            next = now;
        }
    }
}
