//! Leaving the world takes time (docs/architecture.md, section 20). The
//! countdown of a player who asks to leave is here. A character whose client
//! is gone waits in [`super::Phase::Active`] instead: nothing stops that.

use protocol::{EntityId, GameEvent, LogoutCancel, LogoutEvent, TradeClosed, TICK_HZ};

use super::map::MapState;

fn seconds(seconds: u8) -> u32 {
    u32::from(seconds) * TICK_HZ
}

impl MapState {
    /// Starts the countdown of a player, dead or alive, unless it is in
    /// combat or counting already.
    pub(super) fn start_logout(&mut self, id: EntityId) {
        let tick = self.tick;
        let duration = self.data.game.logout.seconds;
        let Some(player) = self.players.get_mut(&id) else {
            return;
        };
        if player.logout.is_some() {
            return;
        }
        let combat = player.fighter.combat_until.saturating_sub(tick);
        let event = if combat > 0 {
            let seconds_left = u8::try_from(combat.div_ceil(TICK_HZ)).unwrap_or(u8::MAX);
            LogoutEvent::InCombat { seconds_left }
        } else {
            player.logout = Some(tick.saturating_add(seconds(duration)));
            LogoutEvent::Started { seconds: duration }
        };
        let starts = matches!(event, LogoutEvent::Started { .. });
        self.send(id, GameEvent::Logout(event));
        if starts {
            self.end_talk(id, None);
        }
    }

    /// Stops the countdown of a player, if one runs.
    pub(super) fn cancel_logout(&mut self, id: EntityId, reason: LogoutCancel) {
        let running = self.players.get_mut(&id).and_then(|p| p.logout.take());
        if running.is_some() {
            self.send(id, GameEvent::Logout(LogoutEvent::Cancelled { reason }));
        }
    }

    /// Whether the countdown of a player has run out.
    pub(super) fn is_logged_out(&self, id: EntityId) -> bool {
        let ends = self.player(id).and_then(|p| p.logout);
        ends.is_some_and(|ends| self.tick >= ends)
    }

    /// A player has dealt or received damage.
    pub(super) fn enter_combat(&mut self, id: EntityId) {
        let until = self.tick + seconds(self.data.game.logout.combat_seconds);
        if let Some(player) = self.players.get_mut(&id) {
            player.fighter.fought(self.tick, until);
        }
        self.cancel_logout(id, LogoutCancel::Combat);
    }

    /// The client of a player is gone. The character stays and stands still.
    pub(super) fn disconnect(&mut self, id: EntityId) {
        self.leave_deal(id, TradeClosed::PartnerLeft, None);
        self.end_talk(id, None);
        self.lose_followers(id);
        let Some(player) = self.players.get_mut(&id) else {
            return;
        };
        player.session = None;
        player.logout = None;
        player.fighter.target = None;
        player.input.clear_pending();
        // What is being written goes on; nobody wants the rest any more.
        for drop in player.character.belongings.start_session() {
            self.free_drop(drop);
        }
    }
}
