//! Trades between two players. The keeper has them (`services/keeper`): offers,
//! confirmations, and the exchange itself. A core has a copy of those that its
//! players are part of, passes on what they want, tells them what comes of it, and
//! watches what only it can see: whether both are near, alive and connected. The
//! two may be on different cores, and go from one to another meanwhile.
//!
//! Requests of a player go through the queue of its belongings, so that they are
//! done in order. What ends a trade does not wait there.

use collision::distance;
use keeping::{Deal, Stage, ToKeeper};
use protocol::{
    EntityId, GameEvent, TradeClosed, TradeError, TradeEvent, TradeRequest, Vec3, TICK_HZ,
};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use super::belongings::Kind;
use super::map::MapState;

/// A partner who cannot be seen for so many ticks is gone. While one of the two
/// changes to another core, the other core may not know it for a moment.
const PATIENCE: u32 = TICK_HZ;

/// The invitation or open trade that a player is part of.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub(super) struct DealCopy {
    pub deal: Deal,
    /// The partner. None: it was not there when the deal began.
    pub entity: Option<EntityId>,
    /// The tick at which the partner was seen last.
    seen: u32,
}

/// What a player is told of its last trade was decided here, and the keeper may
/// not know it yet.
#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
pub(super) struct Ended {
    deal: u64,
    own: Option<TradeClosed>,
    others: TradeClosed,
}

impl MapState {
    pub(super) fn trade_request(
        &mut self,
        id: EntityId,
        request: TradeRequest,
    ) -> Result<(), TradeError> {
        let wrong = TradeError::WrongState;
        let copy = self.player(id).and_then(|p| p.deal.as_ref());
        let deal = copy.map(|copy| copy.deal.id);
        let open = copy.filter(|copy| matches!(copy.deal.stage, Stage::Open(_)));
        let open = open.map(|copy| copy.deal.id);
        let invited_by = |from: EntityId| {
            let copy = copy.filter(|copy| copy.entity == Some(from));
            let copy = copy.filter(|copy| matches!(copy.deal.stage, Stage::Invited));
            copy.map(|copy| copy.deal.id).ok_or(wrong)
        };
        let kind = match request {
            TradeRequest::Invite { target } => {
                let partner = self.check_invitation(id, target)?;
                Kind::Invite { partner }
            }
            TradeRequest::Accept { from } => {
                let deal = invited_by(from)?;
                let range = self.data.game.economy.trade_range;
                if self.distance_between(id, from).is_none_or(|d| d > range) {
                    return Err(TradeError::OutOfRange);
                }
                Kind::Accept { deal }
            }
            TradeRequest::Decline { from } => {
                invited_by(from)?;
                self.leave_deal(id, TradeClosed::Declined, Some(TradeClosed::Declined));
                return Ok(());
            }
            TradeRequest::SetOffer { items, gold } => {
                let deal = open.ok_or(wrong)?;
                Kind::Offer { deal, items, gold }
            }
            TradeRequest::Confirm { version } => {
                let deal = open.ok_or(wrong)?;
                Kind::Confirm { deal, version }
            }
            TradeRequest::Cancel => {
                deal.ok_or(wrong)?;
                self.leave_deal(id, TradeClosed::Cancelled, Some(TradeClosed::Cancelled));
                return Ok(());
            }
        };
        if self.enqueue(id, kind) {
            Ok(())
        } else {
            Err(TradeError::Busy)
        }
    }

    /// Where a player is, whoever owns it, if it can act.
    fn trader(&self, id: EntityId) -> Option<(Uuid, Vec3)> {
        if let Some(player) = self.player(id) {
            // Somebody whose connection is gone cannot answer.
            let present = player.is_active() && player.session.is_some();
            return present.then_some((player.character.id, player.character.position));
        }
        let ghost = self.ghosts.get(&id).filter(|ghost| ghost.is_prey())?;
        Some((ghost.character()?, ghost.position))
    }

    fn distance_between(&self, player: EntityId, other: EntityId) -> Option<f32> {
        let position = self.player(player)?.character.position;
        Some(distance(position, self.trader(other)?.1))
    }

    fn check_invitation(&self, id: EntityId, target: EntityId) -> Result<Uuid, TradeError> {
        let player = self
            .player(id)
            .filter(|p| p.is_active())
            .ok_or(TradeError::WrongState)?;
        let other = self.trader(target);
        let (partner, position) = other
            .filter(|_| target != id && player.sees(target))
            .ok_or(TradeError::InvalidTarget)?;
        if distance(player.character.position, position) > self.data.game.economy.trade_range {
            return Err(TradeError::OutOfRange);
        }
        if player.deal.is_some() {
            return Err(TradeError::Busy);
        }
        Ok(partner)
    }

    /// Whether a trade is open. An invitation is none: anybody could send one.
    pub(super) fn is_trading(&self, id: EntityId) -> bool {
        let deal = self.player(id).and_then(|p| p.deal.as_ref());
        deal.is_some_and(|copy| matches!(copy.deal.stage, Stage::Open(_)))
    }

    /// Something happened to a player that ends its deal, if it has one. The keeper
    /// says when it is over.
    pub(super) fn leave_deal(
        &mut self,
        id: EntityId,
        others: TradeClosed,
        own: Option<TradeClosed>,
    ) {
        let deal = self.player(id).and_then(|p| p.deal.as_ref());
        if let Some(deal) = deal.map(|copy| copy.deal.id) {
            self.end_deal(id, Ended { deal, own, others });
        }
    }

    fn end_deal(&mut self, id: EntityId, ended: Ended) {
        let Some(player) = self.players.get_mut(&id) else {
            return;
        };
        // The first reason counts.
        if player.ended.is_some_and(|before| before.deal >= ended.deal) {
            return;
        }
        player.ended = Some(ended);
        self.keeper.say(ToKeeper::End {
            character: player.character.id,
            epoch: player.epoch,
            deal: ended.deal,
            own: ended.own,
            others: ended.others,
        });
    }

    // -------------------------------------------------- what the keeper says

    /// The keeper has another state of the deal of a player, or a new one.
    pub(super) fn deal_is(&mut self, id: EntityId, deal: Deal) {
        let tick = self.tick;
        let Some(player) = self.players.get(&id) else {
            return;
        };
        let known = player.deal.as_ref().filter(|copy| copy.deal.id == deal.id);
        let entity = known
            .and_then(|copy| copy.entity)
            .or_else(|| self.entity_with(deal.partner));
        let present = player.is_active() && player.session.is_some();
        let before = known.map(|copy| copy.deal.stage.clone());
        // Without somebody to look at there is nobody to trade with.
        let seen = known.map_or(tick, |copy| copy.seen);
        let copy = DealCopy {
            entity,
            seen,
            deal: deal.clone(),
        };
        if let Some(player) = self.players.get_mut(&id) {
            player.deal = Some(copy);
        }
        let Some(entity) = entity.filter(|_| present) else {
            let gone = TradeClosed::PartnerLeft;
            return self.leave_deal(id, gone, None);
        };
        let tell = |event| self.send(id, GameEvent::Trade(event));
        match &deal.stage {
            Stage::Inviting => {}
            Stage::Invited => {
                if before.is_none() {
                    let name = deal.name;
                    tell(TradeEvent::Invited { from: entity, name });
                }
            }
            Stage::Open(view) => {
                let known = match &before {
                    Some(Stage::Open(known)) => Some(known),
                    _ => None,
                };
                if known.is_none() {
                    tell(TradeEvent::Opened {
                        with: entity,
                        name: deal.name,
                    });
                }
                if known != Some(view) {
                    tell(TradeEvent::Updated(view.clone()));
                }
            }
        }
    }

    pub(super) fn deal_closed(&mut self, id: EntityId, deal: u64, reason: Option<TradeClosed>) {
        let Some(player) = self.players.get_mut(&id) else {
            return;
        };
        if player.deal.take_if(|copy| copy.deal.id == deal).is_none() {
            return;
        }
        if let Some(reason) = reason {
            self.send(id, GameEvent::Trade(TradeEvent::Closed { reason }));
        }
    }

    /// The keeper has said everything about a player. Whatever is missing here was
    /// lost on the way.
    pub(super) fn sync_deal(
        &mut self,
        id: EntityId,
        deal: Option<Deal>,
        closed: Option<(u64, Option<TradeClosed>)>,
    ) {
        let Some(player) = self.players.get(&id) else {
            return;
        };
        let known = player.deal.as_ref().map(|copy| copy.deal.id);
        if let Some(known) = known.filter(|known| deal.as_ref().is_none_or(|d| d.id != *known)) {
            let how = closed.filter(|(id, _)| *id == known);
            let failed = Some(TradeClosed::Failed);
            self.deal_closed(id, known, how.map_or(failed, |(_, reason)| reason));
        }
        let Some(deal) = deal else { return };
        let number = deal.id;
        let ended = self.player(id).and_then(|p| p.ended);
        self.deal_is(id, deal);
        // It was over already, and the keeper has not heard it.
        if let Some(ended) = ended.filter(|ended| ended.deal == number) {
            if let Some(player) = self.players.get_mut(&id) {
                player.ended = None;
            }
            self.end_deal(id, ended);
        }
    }

    /// The entity of a character that is here or near.
    fn entity_with(&self, character: Uuid) -> Option<EntityId> {
        let mut players = self.players.iter();
        let here = players.find(|(_, p)| p.character.id == character);
        let near = || {
            let mut ghosts = self.ghosts.iter();
            ghosts.find(|(_, ghost)| ghost.character() == Some(character))
        };
        let here = here.map(|(id, _)| *id);
        here.or_else(|| near().map(|(id, _)| *id))
    }

    /// Ends trades of players who walked away from each other.
    pub(super) fn check_deals(&mut self) {
        let (tick, range) = (self.tick, self.data.game.economy.trade_break_range);
        let mut looks = Vec::new();
        for (id, player) in &self.players {
            let Some(copy) = &player.deal else { continue };
            if matches!(copy.deal.stage, Stage::Open(_)) {
                // Dead or without a client is a matter of its own core.
                let position = |id: EntityId| {
                    let here = self.player(id).map(|p| p.character.position);
                    here.or_else(|| Some(self.ghosts.get(&id)?.position))
                };
                let other = copy.entity.and_then(position);
                let apart = other.map(|at| distance(at, player.character.position));
                let is_over = match apart {
                    Some(apart) => apart > range,
                    None => tick.saturating_sub(copy.seen) > PATIENCE,
                };
                looks.push((*id, apart.is_some(), is_over));
            }
        }
        for (id, sees, is_over) in looks {
            if is_over {
                self.leave_deal(id, TradeClosed::TooFar, Some(TradeClosed::TooFar));
            } else if sees {
                let player = self.players.get_mut(&id);
                if let Some(copy) = player.and_then(|p| p.deal.as_mut()) {
                    copy.seen = tick;
                }
            }
        }
    }
}
