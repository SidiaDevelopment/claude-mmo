//! The other player's half of a trade, by the rules of the real server.

use protocol::{
    EntityId, GameEvent, ItemId, ItemView, TradeClosed, TradeError, TradeEvent, TradeOffer,
    TradeRequest, TradeView,
};
use rules::{Inventory, Party, Place, Side, Trade};
use uuid::Uuid;

use super::bag::{filled, template_rules, view};
use super::{FakeServer, PARTNER};

const PARTNERS_GOLD: u64 = 500;

pub struct Deal {
    trade: Trade,
    /// What the partner has.
    stock: Inventory,
}

impl Deal {
    #[cfg(test)]
    pub fn version(&self) -> u32 {
        self.trade.version()
    }

    fn offer(&self, side: Side, inventory: &Inventory) -> TradeOffer {
        let offer = self.trade.offer(side);
        let items = offer.items.iter().filter_map(|i| inventory.get(i.id));
        TradeOffer {
            items: items.map(view).collect::<Vec<ItemView>>(),
            gold: offer.gold,
        }
    }
}

impl FakeServer {
    fn trade_event(&mut self, event: TradeEvent) {
        self.event(GameEvent::Trade(event));
    }

    pub(super) fn trade_request(&mut self, request: &TradeRequest) {
        let refused = match request {
            TradeRequest::Invite { target } => match self.partner {
                Some(partner) if partner == *target => {
                    self.open_deal(partner);
                    return;
                }
                _ => {
                    let reason = TradeClosed::Declined;
                    self.trade_event(TradeEvent::Closed { reason });
                    return;
                }
            },
            TradeRequest::Accept { from } => {
                self.open_deal(*from);
                return;
            }
            TradeRequest::Decline { .. } => return,
            TradeRequest::SetOffer { items, gold } => {
                let Some(deal) = &mut self.deal else {
                    return;
                };
                let set = deal
                    .trade
                    .set_offer(Side::A, items, *gold, &self.bag.0, self.gold);
                let offered: Vec<Uuid> = deal.trade.offered_items(Side::A).collect();
                self.bag.0.unlock_all();
                // They are in the bag: set_offer has checked that.
                let _ = self.bag.0.set_locked(offered);
                set.err()
            }
            TradeRequest::Confirm { version } => {
                let Some(deal) = &mut self.deal else {
                    return;
                };
                deal.trade.confirm(Side::A, *version).err()
            }
            TradeRequest::Cancel => {
                self.close_deal(TradeClosed::Cancelled);
                return;
            }
        };
        match refused {
            None => self.show_deal(),
            Some(error) => {
                let reason = match error {
                    rules::TradeError::StaleVersion => TradeError::StaleVersion,
                    rules::TradeError::NotEnoughGold => TradeError::NotEnoughGold,
                    _ => TradeError::InvalidItem,
                };
                self.trade_event(TradeEvent::Rejected { reason });
            }
        }
    }

    fn open_deal(&mut self, with: EntityId) {
        self.deal = Some(Deal {
            trade: Trade::new(),
            stock: filled(
                &self.data,
                &[
                    ("chain_mail", Place::Bag(0), 1),
                    ("health_potion", Place::Bag(1), 5),
                    ("ruby_ring", Place::Bag(2), 1),
                ],
            ),
        });
        let name = PARTNER.to_owned();
        self.trade_event(TradeEvent::Opened { with, name });
        self.show_deal();
    }

    /// Sends the state, and completes the trade when both agree.
    fn show_deal(&mut self) {
        let Some(deal) = &self.deal else {
            return;
        };
        let view = TradeView {
            version: deal.trade.version(),
            mine: deal.offer(Side::A, &self.bag.0),
            theirs: deal.offer(Side::B, &deal.stock),
            my_confirmed: deal.trade.has_confirmed(Side::A),
            their_confirmed: deal.trade.has_confirmed(Side::B),
        };
        let ready = deal.trade.is_ready();
        self.trade_event(TradeEvent::Updated(view));
        if ready {
            self.complete_deal();
        }
    }

    fn complete_deal(&mut self) {
        let Some(mut deal) = self.deal.take() else {
            return;
        };
        let before = self.bag.views();
        let parties = [
            Party {
                inventory: &self.bag.0,
                gold: self.gold,
            },
            Party {
                inventory: &deal.stock,
                gold: PARTNERS_GOLD,
            },
        ];
        let rules = |t: ItemId| template_rules(&self.data, t);
        let plan = deal.trade.complete(Uuid::new_v4(), parties, rules);
        self.bag.0.unlock_all();
        let done = plan.is_ok_and(|plan| {
            let applied = plan.apply([&mut self.bag.0, &mut deal.stock]).is_ok();
            if applied {
                self.gold = plan.gold[0].balance_after;
            }
            applied
        });
        if !done {
            let reason = TradeClosed::BagFull;
            return self.trade_event(TradeEvent::Closed { reason });
        }
        let changes = self.bag.changes_since(&before);
        self.event(changes);
        self.send_stats();
        let reason = TradeClosed::Completed;
        self.trade_event(TradeEvent::Closed { reason });
    }

    pub(super) fn close_deal(&mut self, reason: TradeClosed) {
        if self.deal.take().is_some() {
            self.bag.0.unlock_all();
            self.trade_event(TradeEvent::Closed { reason });
        }
    }

    fn partner_offers(&mut self, templates: &[&str], gold: u64) {
        let ids = templates
            .iter()
            .filter_map(|key| self.data.items.id_of(key));
        let ids: Vec<ItemId> = ids.collect();
        if let Some(deal) = &mut self.deal {
            let stock = deal.stock.items();
            let wanted = stock.filter(|i| ids.contains(&i.template));
            let items: Vec<Uuid> = wanted.map(|i| i.id).collect();
            let offer = deal
                .trade
                .set_offer(Side::B, &items, gold, &deal.stock, PARTNERS_GOLD);
            if let Err(error) = offer {
                tracing::error!(%error, "the partner's offer");
            }
        }
        self.show_deal();
    }

    pub(super) fn deal_cue(&mut self, name: &str) -> bool {
        match name {
            "partner_invites" => {
                if let Some(from) = self.partner {
                    let name = PARTNER.to_owned();
                    self.trade_event(TradeEvent::Invited { from, name });
                }
            }
            "partner_offers" => self.partner_offers(&["chain_mail", "health_potion"], 25),
            "partner_takes_back" => self.partner_offers(&["health_potion"], 25),
            "partner_confirms" => {
                if let Some(deal) = &mut self.deal {
                    let version = deal.trade.version();
                    if let Err(error) = deal.trade.confirm(Side::B, version) {
                        tracing::error!(%error, "the partner's confirmation");
                    }
                }
                self.show_deal();
            }
            "partner_cancels" => self.close_deal(TradeClosed::Cancelled),
            _ => return false,
        }
        true
    }
}
