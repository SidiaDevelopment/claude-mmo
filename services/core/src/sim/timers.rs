//! What limits how fast a character acts (cooldowns, the swing timer, the
//! movement bank), when it comes to a map.
//!
//! None of it is stored, but leaving and entering again, or walking through a
//! portal and back, must gain nothing. The core a character has left knows
//! its timers and keeps them for a while. Another core only knows when the
//! character was saved last, which every core does before it gives it away.
//! So it assumes the worst: that everything was used at that very moment.

use gamedata::GameData;

use super::combat::{Fighter, OUT_OF_COMBAT_TICKS};
use super::input::{InputQueue, MAX_BURST};
use super::map::ticks;

/// The timers of a character when it left.
pub struct Timers {
    pub(super) fighter: Fighter,
    pub(super) input: InputQueue,
    pub(super) left: u32,
}

/// What is known about a character that enters a map.
pub enum Arrival {
    /// It has never played before.
    New,
    /// It left this core a moment ago and has not been elsewhere since.
    Back(Timers),
    /// It may have done anything until so many ticks ago.
    Unknown { ticks: u32 },
}

impl Arrival {
    pub(super) fn timers(self, tick: u32, data: &GameData) -> (Fighter, InputQueue) {
        match self {
            Arrival::New => (Fighter::new(tick), InputQueue::default()),
            Arrival::Back(timers) => {
                let away = tick.saturating_sub(timers.left);
                let fighter = if tick >= timers.fighter.settled_at() {
                    Fighter::new(tick)
                } else {
                    timers.fighter
                };
                (fighter, timers.input.resume(away))
            }
            Arrival::Unknown { ticks } => (
                Fighter::after_absence(tick, ticks, data),
                InputQueue::after_absence(ticks),
            ),
        }
    }
}

/// After this many ticks without acting, no timer can still be running.
pub fn longest(data: &GameData) -> u32 {
    let cooldowns = data.skills.values().map(|s| s.cooldown_ms);
    cooldowns
        .chain([
            data.game.economy.potion_cooldown_ms,
            data.game.player.attack_interval_ms,
        ])
        .map(ticks)
        .chain([
            OUT_OF_COMBAT_TICKS,
            MAX_BURST,
            u32::from(data.game.logout.combat_seconds) * protocol::TICK_HZ,
        ])
        .max()
        .unwrap_or(0)
}
