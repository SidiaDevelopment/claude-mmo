//! Trades between two characters, wherever they are. The rules (offers,
//! confirmations, versions, the exchange itself) are in the `rules` crate; here
//! is who trades with whom, and what ends a trade.
//!
//! ```text
//!  Invite ─▶ Invited ─Accept─▶ Open ─second confirmation─▶ swapped, written ─▶ Closed
//!              └── expired ────────┴── a core says that it is over ──────────────▲
//! ```
//!
//! A *deal* is an invitation or an open trade; a character is part of at most
//! one. Whether two are close enough, alive and connected is for their cores to
//! watch.

use std::time::{Duration, Instant};

use keeping::{FromKeeper, Refusal, Stage, TradeNews};
use protocol::{ItemLocation, ItemView, TradeClosed, TradeError, TradeOffer, TradeView};
use rules::{Item, Party, Place, Side, Trade};
use uuid::Uuid;

use crate::book::Draft;
use crate::write::{GoldChange, GoldReason, ItemChange, Owner, Write};

#[derive(Debug, Clone)]
pub(crate) struct Deal {
    /// Who invited and who was invited: sides A and B of the trade.
    pub players: [Uuid; 2],
    stage: Now,
}

#[derive(Debug, Clone)]
enum Now {
    Invited { until: Instant },
    Open(Trade),
}

impl Deal {
    fn side(&self, character: Uuid) -> Side {
        if self.players[0] == character {
            Side::A
        } else {
            Side::B
        }
    }

    pub fn is_late(&self, now: Instant) -> bool {
        matches!(self.stage, Now::Invited { until } if now >= until)
    }

    /// The gold that a character offers.
    fn offered_gold(&self, character: Uuid) -> u64 {
        match &self.stage {
            Now::Open(trade) => trade.offer(self.side(character)).gold,
            Now::Invited { .. } => 0,
        }
    }

    /// As one of the two sees it.
    pub fn seen_by(&self, id: u64, character: Uuid, draft: &Draft<'_>) -> Option<keeping::Deal> {
        let side = self.side(character);
        let partner = self.players[side.other().index()];
        let stage = match &self.stage {
            Now::Invited { .. } if side == Side::A => Stage::Inviting,
            Now::Invited { .. } => Stage::Invited,
            Now::Open(trade) => Stage::Open(TradeView {
                version: trade.version(),
                mine: self.offer(trade, side, draft),
                theirs: self.offer(trade, side.other(), draft),
                my_confirmed: trade.has_confirmed(side),
                their_confirmed: trade.has_confirmed(side.other()),
            }),
        };
        Some(keeping::Deal {
            id,
            partner,
            name: draft.held(partner)?.name.clone(),
            stage,
        })
    }

    fn offer(&self, trade: &Trade, side: Side, draft: &Draft<'_>) -> TradeOffer {
        let offer = trade.offer(side);
        let owner = draft.held(self.players[side.index()]);
        let items = owner.into_iter().flat_map(|held| {
            let known = offer.items.iter();
            known.filter_map(|item| held.inventory.get(item.id))
        });
        TradeOffer {
            items: items.map(view).collect(),
            gold: offer.gold,
        }
    }
}

fn view(item: &Item) -> ItemView {
    let (location, slot) = match item.place {
        Place::Bag(slot) => (ItemLocation::Bag, slot),
        Place::Equipped(slot) => (ItemLocation::Equipped, slot),
    };
    ItemView {
        id: item.id,
        template: item.template,
        location,
        slot,
        quantity: item.quantity,
    }
}

fn refused(error: rules::TradeError) -> Refusal {
    use rules::TradeError as E;
    Refusal::Trade(match error {
        E::StaleVersion => TradeError::StaleVersion,
        E::InvalidItem => TradeError::InvalidItem,
        E::NotEnoughGold => TradeError::NotEnoughGold,
        E::Locked | E::TooManyChanges => TradeError::Busy,
        _ => TradeError::WrongState,
    })
}

const NO_DEAL: Refusal = Refusal::Trade(TradeError::WrongState);
const BUSY: Refusal = Refusal::Trade(TradeError::Busy);

impl Draft<'_> {
    pub(crate) fn offered_gold(&self, character: Uuid) -> u64 {
        let deal = self.held(character).and_then(|h| self.deal(h.deal?));
        deal.map_or(0, |deal| deal.offered_gold(character))
    }

    pub(crate) fn invite(&mut self, from: Uuid, to: Uuid) -> Result<(), Refusal> {
        let gone = Refusal::Trade(TradeError::InvalidTarget);
        let partner = self.held(to).filter(|h| from != to && h.owner.is_some());
        let partner = partner.ok_or(gone)?;
        let player = self.held(from).ok_or(NO_DEAL)?;
        if player.deal.is_some() || partner.deal.is_some() {
            return Err(BUSY);
        }
        let patience = self.data.game.economy.trade_invite_secs;
        let deal = Deal {
            players: [from, to],
            stage: Now::Invited {
                until: self.now + Duration::from_secs(patience.into()),
            },
        };
        self.made.last_deal += 1;
        let id = self.made.last_deal;
        for player in [from, to] {
            if let Some(held) = self.held_mut(player) {
                held.deal = Some(id);
            }
        }
        self.set_deal(id, Some(deal));
        self.show(id);
        Ok(())
    }

    pub(crate) fn accept(&mut self, id: u64, character: Uuid) -> Result<(), Refusal> {
        let mut deal = self.deal(id).cloned().ok_or(NO_DEAL)?;
        if deal.players[1] != character || !matches!(deal.stage, Now::Invited { .. }) {
            return Err(NO_DEAL);
        }
        // Every trade starts above all versions that there were. So whatever a
        // player has seen in an earlier one is stale in all later ones, and a
        // confirmation that was still on its way when a trade ended cannot fit
        // the next.
        let version = self.made.last_version.checked_add(1).ok_or(BUSY)?;
        self.made.last_version = version;
        deal.stage = Now::Open(Trade::starting_at(version));
        self.set_deal(id, Some(deal));
        self.show(id);
        Ok(())
    }

    fn open(&self, id: u64, character: Uuid) -> Result<(Deal, Trade), Refusal> {
        let deal = self.deal(id).filter(|d| d.players.contains(&character));
        let deal = deal.ok_or(NO_DEAL)?;
        match &deal.stage {
            Now::Open(trade) => Ok((deal.clone(), trade.clone())),
            Now::Invited { .. } => Err(NO_DEAL),
        }
    }

    pub(crate) fn offer(
        &mut self,
        id: u64,
        character: Uuid,
        items: &[Uuid],
        gold: u64,
    ) -> Result<(), Refusal> {
        let (mut deal, mut trade) = self.open(id, character)?;
        let side = deal.side(character);
        let held = self.held_mut(character).ok_or(NO_DEAL)?;
        trade
            .set_offer(side, items, gold, &held.inventory, held.gold)
            .map_err(refused)?;
        // They exist: they have just been offered.
        let _ = held.inventory.set_locked(trade.offered_items(side));
        self.made.last_version = self.made.last_version.max(trade.version());
        deal.stage = Now::Open(trade);
        self.set_deal(id, Some(deal));
        self.show(id);
        Ok(())
    }

    /// The second confirmation completes the trade. Returns what that writes.
    pub(crate) fn confirm(
        &mut self,
        op: Uuid,
        id: u64,
        character: Uuid,
        version: u32,
    ) -> Result<Option<Write>, Refusal> {
        let (mut deal, mut trade) = self.open(id, character)?;
        trade
            .confirm(deal.side(character), version)
            .map_err(refused)?;
        deal.stage = Now::Open(trade.clone());
        self.set_deal(id, Some(deal.clone()));
        self.show(id);
        if !trade.is_ready() {
            return Ok(None);
        }
        match self.swap(op, &deal, &mut trade) {
            Ok(write) => {
                self.made.swaps.push(id);
                self.end(id, [Some(TradeClosed::Completed); 2]);
                Ok(Some(write))
            }
            Err(reason) => {
                self.end(id, [Some(reason); 2]);
                Ok(None)
            }
        }
    }

    fn swap(&mut self, op: Uuid, deal: &Deal, trade: &mut Trade) -> Result<Write, TradeClosed> {
        const FAILED: TradeClosed = TradeClosed::Failed;
        let characters = deal.players;
        let [a, b] = characters.map(|c| self.held(c));
        let (a, b) = a.zip(b).ok_or(FAILED)?;
        let parties = [a, b].map(|held| Party {
            inventory: &held.inventory,
            gold: held.gold,
        });
        let plan = trade
            .complete(op, parties, self.rules())
            .map_err(|error| match error {
                rules::TradeError::BagFull(_) => TradeClosed::BagFull,
                error => {
                    tracing::info!(?characters, %error, "a confirmed trade is not possible");
                    FAILED
                }
            })?;
        let owner = |character, held: &crate::book::Held| {
            Some((character, held.owner.clone()?)) as Option<(Uuid, Owner)>
        };
        let owners = owner(characters[0], a).zip(owner(characters[1], b));
        let (one, other) = owners.ok_or(FAILED)?;
        let mut after = [a.inventory.clone(), b.inventory.clone()];
        after.iter_mut().for_each(|i| i.unlock_all());
        let [after_a, after_b] = &mut after;
        plan.apply([after_a, after_b]).map_err(|_| FAILED)?;
        for (side, inventory) in Side::BOTH.into_iter().zip(after) {
            let gold = plan.gold[side.index()].balance_after;
            self.replace(characters[side.index()], inventory, gold);
        }

        let who = |side: Side| characters[side.index()];
        let gold = Side::BOTH.map(|side| {
            let change = plan.gold[side.index()];
            (change.delta != 0).then_some(GoldChange {
                character: who(side),
                delta: change.delta,
                balance_after: i64::try_from(change.balance_after).unwrap_or(i64::MAX),
                reason: GoldReason::Trade,
                counterparty: Some(who(side.other())),
            })
        });
        let items = plan.changes.into_iter().map(|c| ItemChange {
            owner: who(c.owner),
            previous_owner: c.previous_owner.map(who),
            change: c.change,
        });
        Ok(Write {
            op,
            owners: vec![one, other],
            items: items.collect(),
            gold: gold.into_iter().flatten().collect(),
            progress: None,
        })
    }

    /// Tells both the state of their deal.
    fn show(&mut self, id: u64) {
        let Some(deal) = self.deal(id).cloned() else {
            return;
        };
        for character in deal.players {
            if let Some(seen) = deal.seen_by(id, character, self) {
                let news = TradeNews::Is(seen);
                self.tell(character, FromKeeper::Trade { character, news });
            }
        }
    }

    /// Something happened to one of the two that ends their deal.
    pub(crate) fn end_by(
        &mut self,
        id: u64,
        character: Uuid,
        own: Option<TradeClosed>,
        others: TradeClosed,
    ) {
        let Some(deal) = self.deal(id).filter(|d| d.players.contains(&character)) else {
            return;
        };
        let mut reasons = [Some(others); 2];
        reasons[deal.side(character).index()] = own;
        self.end(id, reasons);
    }

    /// Ends a deal. `reasons` are what the inviting and the invited one are told,
    /// if anything.
    pub(crate) fn end(&mut self, id: u64, reasons: [Option<TradeClosed>; 2]) {
        let Some(deal) = self.deal(id).cloned() else {
            return;
        };
        self.set_deal(id, None);
        for (character, reason) in deal.players.into_iter().zip(reasons) {
            let Some(held) = self.held_mut(character) else {
                continue;
            };
            held.deal = None;
            held.closed = Some((id, reason));
            held.inventory.unlock_all();
            let news = TradeNews::Closed { deal: id, reason };
            self.tell(character, FromKeeper::Trade { character, news });
        }
    }
}
