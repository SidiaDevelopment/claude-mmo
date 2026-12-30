//! Trades between two players. The rules (offers, confirmations, versions,
//! the exchange itself) are in the `rules` crate; here is who trades with
//! whom, what ends a trade, and writing a completed one.
//!
//! ```text
//!  Invite ─▶ Invited ─Accept─▶ Open ─both confirmed, nothing pending─▶ written ─▶ Closed
//!              └── declined, expired ──┴── cancelled, gone, dead, too far ───────────▲
//! ```
//!
//! A *deal* is an invitation or an open trade; a player is part of at most
//! one. Once a trade is being written it is no deal any more and cannot be
//! cancelled: it is the running operation of both players, so nothing else
//! can happen to their belongings until its outcome is known.

use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::Arc;

use collision::distance;
use protocol::{
    EntityId, GameEvent, ServerMsg, TradeClosed, TradeError, TradeEvent, TradeOffer, TradeRequest,
    TradeView,
};
use rules::{Party, Side, Trade};
use uuid::Uuid;

use super::belongings::{Assets, Kind, Request, Running};
use super::map::{item_view, ticks, MapState, Player};
use super::operations::template_rules;
use super::Sim;
use crate::persistence::Job;
use crate::store::{GoldChange, GoldReason, ItemChange, Write};

pub(super) struct Deal {
    /// Who invited and who was invited: sides A and B of the trade.
    players: [EntityId; 2],
    stage: Stage,
}

enum Stage {
    Invited { expires: u32 },
    Open(Trade),
}

impl Deal {
    fn side(&self, player: EntityId) -> Side {
        if self.players[0] == player {
            Side::A
        } else {
            Side::B
        }
    }
}

/// The highest offer version that any trade of this core has had, shared by
/// all its maps. Every trade starts above it. So whatever version a player
/// has seen in an earlier trade is stale in all later ones, and a `Confirm`
/// that was still on its way when a trade ended cannot fit the next.
#[derive(Clone, Default)]
pub(super) struct OfferVersions(Arc<AtomicU32>);

impl OfferVersions {
    /// The version a new trade starts at; `None` if they are used up.
    fn start(&self) -> Option<u32> {
        let next = |highest: u32| highest.checked_add(1);
        let before = self
            .0
            .try_update(Ordering::Relaxed, Ordering::Relaxed, next);
        before.ok().and_then(next)
    }

    fn reached(&self, version: u32) {
        self.0.fetch_max(version, Ordering::Relaxed);
    }
}

fn trade_error(error: rules::TradeError) -> TradeError {
    use rules::TradeError as E;
    match error {
        E::StaleVersion => TradeError::StaleVersion,
        E::InvalidItem => TradeError::InvalidItem,
        E::NotEnoughGold => TradeError::NotEnoughGold,
        E::Locked | E::TooManyChanges => TradeError::Busy,
        _ => TradeError::WrongState,
    }
}

impl Player {
    fn is_dealing(&self) -> bool {
        // Whoever is about to go to another core cannot begin to trade.
        self.deal.is_some() || self.crossing || self.character.belongings.is_trading()
    }
}

impl MapState {
    pub(super) fn trade_request(
        &mut self,
        id: EntityId,
        request: TradeRequest,
    ) -> Result<(), TradeError> {
        match request {
            TradeRequest::Invite { target } => self.invite(id, target),
            TradeRequest::Accept { from } => self.accept(id, from),
            TradeRequest::Decline { from } => {
                let deal = self.invitation(id, from)?;
                self.end_deal(deal, [Some(TradeClosed::Declined); 2]);
                Ok(())
            }
            TradeRequest::SetOffer { items, gold } => {
                let (deal, ..) = self.open_trade(id)?;
                self.wait(id, Kind::Offer { deal, items, gold })
            }
            TradeRequest::Confirm { version } => {
                let (deal, ..) = self.open_trade(id)?;
                self.wait(id, Kind::Confirm { deal, version })
            }
            TradeRequest::Cancel => {
                let deal = self.player(id).and_then(|p| p.deal);
                let deal = deal.ok_or(TradeError::WrongState)?;
                self.end_deal(deal, [Some(TradeClosed::Cancelled); 2]);
                Ok(())
            }
        }
    }

    fn wait(&mut self, id: EntityId, kind: Kind) -> Result<(), TradeError> {
        if self.enqueue(id, kind) {
            Ok(())
        } else {
            Err(TradeError::Busy)
        }
    }

    fn invite(&mut self, id: EntityId, target: EntityId) -> Result<(), TradeError> {
        let player = self
            .player(id)
            .filter(|p| p.is_active())
            .ok_or(TradeError::WrongState)?;
        if self.ghosts.get(&target).is_some_and(|g| g.is_prey()) {
            self.notice(
                id,
                "Stand closer together to trade: there is a border between you.",
            );
            return Err(TradeError::OutOfRange);
        }
        // Somebody whose connection is gone cannot answer.
        let other = self
            .player(target)
            .filter(|_| target != id && player.sees(target))
            .filter(|p| p.is_active() && p.session.is_some())
            .ok_or(TradeError::InvalidTarget)?;
        let economy = &self.data.game.economy;
        if distance(player.character.position, other.character.position) > economy.trade_range {
            return Err(TradeError::OutOfRange);
        }
        if player.is_dealing() || other.is_dealing() {
            return Err(TradeError::Busy);
        }
        let lifetime = ticks(economy.trade_invite_secs.saturating_mul(1000));
        let event = TradeEvent::Invited {
            from: id,
            name: player.character.name.clone(),
        };
        other.send(&ServerMsg::Game(GameEvent::Trade(event)));
        self.last_deal += 1;
        let deal = self.last_deal;
        for player in [id, target] {
            if let Some(player) = self.players.get_mut(&player) {
                player.deal = Some(deal);
            }
        }
        let stage = Stage::Invited {
            expires: self.tick.saturating_add(lifetime),
        };
        self.deals.insert(
            deal,
            Deal {
                players: [id, target],
                stage,
            },
        );
        Ok(())
    }

    /// The invitation that `from` has sent to a player.
    fn invitation(&self, id: EntityId, from: EntityId) -> Result<u64, TradeError> {
        let number = self.player(id).and_then(|p| p.deal);
        let number = number.ok_or(TradeError::WrongState)?;
        let deal = self.deals.get(&number).ok_or(TradeError::WrongState)?;
        let invited = matches!(deal.stage, Stage::Invited { .. });
        if invited && deal.players == [from, id] {
            Ok(number)
        } else {
            Err(TradeError::WrongState)
        }
    }

    fn accept(&mut self, id: EntityId, from: EntityId) -> Result<(), TradeError> {
        let number = self.invitation(id, from)?;
        let (Some(player), Some(other)) = (self.player(id), self.player(from)) else {
            return Err(TradeError::WrongState);
        };
        let range = self.data.game.economy.trade_range;
        if distance(player.character.position, other.character.position) > range {
            return Err(TradeError::OutOfRange);
        }
        let version = self.versions.start().ok_or(TradeError::Busy)?;
        for (one, partner, partner_id) in [(player, other, from), (other, player, id)] {
            let event = TradeEvent::Opened {
                with: partner_id,
                name: partner.character.name.clone(),
            };
            one.send(&ServerMsg::Game(GameEvent::Trade(event)));
        }
        if let Some(deal) = self.deals.get_mut(&number) {
            deal.stage = Stage::Open(Trade::starting_at(version));
        }
        self.show_trade(number);
        Ok(())
    }

    fn open_trade(&self, id: EntityId) -> Result<(u64, &Deal, &Trade), TradeError> {
        let number = self.player(id).and_then(|p| p.deal);
        let number = number.ok_or(TradeError::WrongState)?;
        let deal = self.deals.get(&number).ok_or(TradeError::WrongState)?;
        match &deal.stage {
            Stage::Open(trade) => Ok((number, deal, trade)),
            Stage::Invited { .. } => Err(TradeError::WrongState),
        }
    }

    /// Fails if this deal is not (or no longer) the open trade of the player.
    fn check_deal(&self, id: EntityId, deal: u64) -> Result<(), TradeError> {
        match self.open_trade(id)? {
            (number, ..) if number == deal => Ok(()),
            _ => Err(TradeError::WrongState),
        }
    }

    /// Whether a trade is open, or being written. An invitation is neither:
    /// anybody could send one.
    pub(super) fn is_trading(&self, id: EntityId) -> bool {
        let writes = |p: &Player| p.character.belongings.is_trading();
        self.open_trade(id).is_ok() || self.player(id).is_some_and(writes)
    }

    /// The gold a player offers in an open trade.
    pub(super) fn offered_gold(&self, id: EntityId) -> u64 {
        self.open_trade(id)
            .map_or(0, |(_, deal, trade)| trade.offer(deal.side(id)).gold)
    }

    pub(super) fn set_offer(
        &mut self,
        id: EntityId,
        number: u64,
        items: &[Uuid],
        gold: u64,
    ) -> Result<(), TradeError> {
        self.check_deal(id, number)?;
        let (Some(deal), Some(player)) = (self.deals.get_mut(&number), self.players.get_mut(&id))
        else {
            return Err(TradeError::WrongState);
        };
        let side = deal.side(id);
        let Stage::Open(trade) = &mut deal.stage else {
            return Err(TradeError::WrongState);
        };
        let assets = &mut player.character.belongings.assets;
        trade
            .set_offer(side, items, gold, &assets.inventory, assets.gold)
            .map_err(trade_error)?;
        self.versions.reached(trade.version());
        // They exist: they have just been offered.
        let _ = assets.inventory.set_locked(trade.offered_items(side));
        self.show_trade(number);
        Ok(())
    }

    pub(super) fn confirm(
        &mut self,
        id: EntityId,
        number: u64,
        version: u32,
    ) -> Result<(), TradeError> {
        self.check_deal(id, number)?;
        let deal = self.deals.get_mut(&number).ok_or(TradeError::WrongState)?;
        let side = deal.side(id);
        let Stage::Open(trade) = &mut deal.stage else {
            return Err(TradeError::WrongState);
        };
        trade.confirm(side, version).map_err(trade_error)?;
        self.show_trade(number);
        Ok(())
    }

    /// Sends both players the state of their trade.
    fn show_trade(&self, number: u64) {
        let Some(deal) = self.deals.get(&number) else {
            return;
        };
        let Stage::Open(trade) = &deal.stage else {
            return;
        };
        let offers = Side::BOTH.map(|side| {
            let offer = trade.offer(side);
            let owner = self.player(deal.players[side.index()]);
            let items = owner.into_iter().flat_map(|p| {
                let inventory = p.character.belongings.inventory();
                offer.items.iter().filter_map(|i| inventory.get(i.id))
            });
            TradeOffer {
                items: items.map(item_view).collect(),
                gold: offer.gold,
            }
        });
        for side in Side::BOTH {
            let view = TradeView {
                version: trade.version(),
                mine: offers[side.index()].clone(),
                theirs: offers[side.other().index()].clone(),
                my_confirmed: trade.has_confirmed(side),
                their_confirmed: trade.has_confirmed(side.other()),
            };
            let event = GameEvent::Trade(TradeEvent::Updated(view));
            self.send(deal.players[side.index()], event);
        }
    }

    /// Ends a deal without anything changing hands. `reasons` are what the
    /// inviting and the invited player are told, if anything.
    fn end_deal(&mut self, number: u64, reasons: [Option<TradeClosed>; 2]) {
        let Some(deal) = self.deals.remove(&number) else {
            return;
        };
        for (id, reason) in deal.players.into_iter().zip(reasons) {
            let Some(player) = self.players.get_mut(&id) else {
                continue;
            };
            player.deal = None;
            player.character.belongings.assets.inventory.unlock_all();
            if let Some(reason) = reason {
                let event = GameEvent::Trade(TradeEvent::Closed { reason });
                player.send(&ServerMsg::Game(event));
            }
        }
    }

    /// Something happened to a player that ends its deal, if it has one.
    pub(super) fn leave_deal(
        &mut self,
        id: EntityId,
        others: TradeClosed,
        own: Option<TradeClosed>,
    ) {
        let Some(number) = self.player(id).and_then(|p| p.deal) else {
            return;
        };
        let Some(deal) = self.deals.get(&number) else {
            return;
        };
        let mut reasons = [Some(others); 2];
        reasons[deal.side(id).index()] = own;
        self.end_deal(number, reasons);
    }

    /// Ends invitations nobody answered and trades of players who walked
    /// away from each other.
    pub(super) fn check_deals(&mut self) {
        let range = self.data.game.economy.trade_break_range;
        let mut ended = Vec::new();
        for (number, deal) in &self.deals {
            match &deal.stage {
                Stage::Invited { expires } => {
                    if self.tick >= *expires {
                        ended.push((*number, TradeClosed::Expired));
                    }
                }
                Stage::Open(_) => {
                    let [a, b] = deal
                        .players
                        .map(|id| self.player(id).map(|p| p.character.position));
                    if a.zip(b).is_none_or(|(a, b)| distance(a, b) > range) {
                        ended.push((*number, TradeClosed::TooFar));
                    }
                }
            }
        }
        for (number, reason) in ended {
            self.end_deal(number, [Some(reason); 2]);
        }
    }

    /// The two players whose trade can be completed now: both have confirmed
    /// it and neither has anything pending.
    fn ready_trade(&self, id: EntityId) -> Option<(u64, [EntityId; 2])> {
        let (number, deal, trade) = self.open_trade(id).ok()?;
        let idle = |id: &EntityId| {
            self.player(*id)
                .is_some_and(|p| p.character.belongings.is_idle())
        };
        (trade.is_ready() && deal.players.iter().all(idle)).then_some((number, deal.players))
    }
}

impl Sim {
    /// Completes the trade of a player if everything is ready for it.
    pub(super) fn try_trade(&mut self, map: usize, entity: EntityId) {
        let state = &mut self.maps[map];
        let Some((number, players)) = state.ready_trade(entity) else {
            return;
        };
        let data = state.data.clone();
        let [Some(a), Some(b)] = players.map(|id| state.players.get(&id)) else {
            return;
        };
        let characters = [a.character.id, b.character.id];
        let assets = [a, b].map(|p| &p.character.belongings.assets);
        let parties = assets.map(|a| Party {
            inventory: &a.inventory,
            gold: a.gold,
        });
        let Some(Deal {
            stage: Stage::Open(trade),
            ..
        }) = state.deals.get_mut(&number)
        else {
            return;
        };
        let op = Uuid::new_v4();
        let plan = match trade.complete(op, parties, |t| template_rules(&data, t)) {
            Ok(plan) => plan,
            Err(error) => {
                let reason = match error {
                    rules::TradeError::BagFull(_) => TradeClosed::BagFull,
                    _ => TradeClosed::Failed,
                };
                tracing::info!(?characters, %error, "a confirmed trade is not possible");
                state.end_deal(number, [Some(reason); 2]);
                return;
            }
        };
        let mut after: [Assets; 2] = assets.map(Assets::clone);
        for (assets, gold) in after.iter_mut().zip(&plan.gold) {
            assets.gold = gold.balance_after;
            assets.inventory.unlock_all();
        }
        let [after_a, after_b] = &mut after;
        let applied = plan.apply([&mut after_a.inventory, &mut after_b.inventory]);
        let owners = characters.map(|c| self.stay_id(c));
        let ([Some(a), Some(b)], Ok(())) = (owners, applied) else {
            self.maps[map].end_deal(number, [Some(TradeClosed::Failed); 2]);
            return;
        };

        // From here on the outcome is up to the database.
        let state = &mut self.maps[map];
        state.end_deal(number, [None; 2]);
        for (id, after) in players.into_iter().zip(after) {
            if let Some(player) = state.players.get_mut(&id) {
                player.character.belongings.running = Some(Running {
                    op,
                    request: Request::new(Kind::Trade),
                    after,
                    check: None,
                    repeated: false,
                    rev: None,
                });
            }
        }
        let owner = |side: Side| characters[side.index()];
        let gold = Side::BOTH.map(|side| {
            let change = plan.gold[side.index()];
            (change.delta != 0).then_some(GoldChange {
                character: owner(side),
                delta: change.delta,
                balance_after: i64::try_from(change.balance_after).unwrap_or(i64::MAX),
                reason: GoldReason::Trade,
                counterparty: Some(owner(side.other())),
            })
        });
        let items = plan.changes.into_iter().map(|c| ItemChange {
            owner: owner(c.owner),
            previous_owner: c.previous_owner.map(owner),
            change: c.change,
        });
        self.submit(Job::Write {
            stays: vec![a.0, b.0],
            write: Write {
                op,
                owners: vec![(characters[0], a.1), (characters[1], b.1)],
                items: items.collect(),
                gold: gold.into_iter().flatten().collect(),
                progress: None,
            },
            drop: None,
        });
    }
}
