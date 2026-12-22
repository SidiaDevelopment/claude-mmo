//! The trade between two players as the server describes it, and what the
//! player may ask for next.
//!
//! Everything shown comes from [`TradeEvent`]s. A confirmation names the
//! version that was on the screen, and right after the partner changed
//! something it is held back for a moment, so nobody can confirm an offer
//! they have not seen.

use std::collections::BTreeMap;

use protocol::{
    EntityId, ItemView, TradeClosed, TradeError, TradeEvent, TradeOffer, TradeRequest, TradeView,
};
use uuid::Uuid;

/// Seconds after a change by the partner in which confirming is not possible.
pub const LOOK_FIRST: f64 = 1.5;
/// How long to wait for the answer to a request before allowing the next.
const ANSWER_TIMEOUT: f64 = 3.0;

#[derive(Debug, Clone, PartialEq)]
pub struct Invite {
    pub from: EntityId,
    pub name: String,
    /// Local time at which the server lets it expire.
    pub until: f64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Side {
    Mine,
    Theirs,
}

/// Why the confirm button can or cannot be pressed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConfirmState {
    Ready,
    /// Both offers are empty.
    NothingOffered,
    /// The partner has just changed the offer.
    LookFirst,
    /// The player's own change has not come back from the server yet.
    Sending,
    Confirmed,
}

/// Changed offer: items and gold.
type Wanted = (Vec<Uuid>, u64);

#[derive(Debug, Clone)]
pub struct OpenTrade {
    pub name: String,
    pub view: TradeView,
    /// Whose change cleared a confirmation, until the player confirms again.
    pub cleared: Option<Side>,
    /// What the partner's last change did.
    pub their_change: Difference,
    theirs_changed: f64,
    /// The offer asked for but not confirmed by the server, and until when to
    /// wait for it.
    wanted: Option<(Wanted, f64)>,
    /// Version confirmed but not acknowledged yet, and until when to wait.
    confirming: Option<(u32, f64)>,
}

impl OpenTrade {
    pub fn confirm_state(&self, now: f64) -> ConfirmState {
        let empty = |offer: &TradeOffer| offer.items.is_empty() && offer.gold == 0;
        let sent = self
            .confirming
            .is_some_and(|(version, until)| version == self.view.version && now < until);
        if self.view.my_confirmed {
            ConfirmState::Confirmed
        } else if sent || self.wanted.as_ref().is_some_and(|(_, until)| now < *until) {
            ConfirmState::Sending
        } else if empty(&self.view.mine) && empty(&self.view.theirs) {
            ConfirmState::NothingOffered
        } else if now - self.theirs_changed < LOOK_FIRST {
            ConfirmState::LookFirst
        } else {
            ConfirmState::Ready
        }
    }

    /// The player's offer as it will be once the server has answered.
    fn my_offer(&self, now: f64) -> Wanted {
        match &self.wanted {
            Some((wanted, until)) if now < *until => wanted.clone(),
            _ => {
                let mine = &self.view.mine;
                (mine.items.iter().map(|i| i.id).collect(), mine.gold)
            }
        }
    }

    fn update(&mut self, view: TradeView, now: f64) {
        let before = std::mem::replace(&mut self.view, view);
        let view = &self.view;
        // Changes are by version, not by content: whatever has a new version
        // has to be looked at again.
        if view.version != before.version {
            let theirs = view.theirs != before.theirs;
            if theirs {
                self.theirs_changed = now;
                self.their_change = Difference::between(&before.theirs, &view.theirs);
            }
            if before.my_confirmed || before.their_confirmed {
                self.cleared = Some(if theirs { Side::Theirs } else { Side::Mine });
            }
        }
        if view.my_confirmed {
            self.cleared = None;
        }
        let mine = (
            view.mine.items.iter().map(|i| i.id).collect(),
            view.mine.gold,
        );
        if self.wanted.as_ref().is_some_and(|(w, _)| *w == mine) {
            self.wanted = None;
        }
    }
}

/// What one version of an offer has that the one before did not, by item
/// template, and the other way round.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Difference {
    pub added: Vec<(String, u32)>,
    pub taken_back: Vec<(String, u32)>,
    /// Before and now, if it is not the same.
    pub gold: Option<(u64, u64)>,
}

impl Difference {
    fn between(before: &TradeOffer, now: &TradeOffer) -> Self {
        let totals = |offer: &TradeOffer| {
            let mut totals = BTreeMap::<String, u32>::new();
            for item in &offer.items {
                *totals.entry(item.template.clone()).or_default() += u32::from(item.quantity);
            }
            totals
        };
        let more = |a: &BTreeMap<String, u32>, b: &BTreeMap<String, u32>| {
            let less = |key: &String| b.get(key).copied().unwrap_or(0);
            let more = a
                .iter()
                .map(|(k, n)| (k.clone(), n.saturating_sub(less(k))));
            more.filter(|(_, n)| *n > 0).collect()
        };
        let (old, new) = (totals(before), totals(now));
        Self {
            added: more(&new, &old),
            taken_back: more(&old, &new),
            gold: (before.gold != now.gold).then_some((before.gold, now.gold)),
        }
    }
}

/// A trade that is over, kept to tell the player what came of it.
#[derive(Debug, Clone)]
pub struct Ended {
    pub name: String,
    pub reason: TradeClosed,
    /// The offers at the end. They changed hands only if it was completed.
    pub gave: Vec<ItemView>,
    pub gave_gold: u64,
    pub got: Vec<ItemView>,
    pub got_gold: u64,
}

#[derive(Debug, Default)]
pub struct Trade {
    pub invites: Vec<Invite>,
    /// Whom the player asked, until they answer or the time is over.
    pub asked: Option<Invite>,
    pub open: Option<OpenTrade>,
    pub ended: Option<Ended>,
}

impl Trade {
    /// `invite_seconds`: how long the server keeps an invitation.
    pub fn on_event(&mut self, event: &TradeEvent, invite_seconds: f64, now: f64) {
        match event {
            TradeEvent::Invited { from, name } => {
                self.invites.retain(|i| i.from != *from);
                self.invites.push(Invite {
                    from: *from,
                    name: name.clone(),
                    until: now + invite_seconds,
                });
            }
            TradeEvent::Opened { with, name } => {
                self.invites.retain(|i| i.from != *with);
                self.asked = None;
                self.ended = None;
                self.open = Some(OpenTrade {
                    name: name.clone(),
                    view: nothing_offered(),
                    cleared: None,
                    their_change: Difference::default(),
                    theirs_changed: f64::NEG_INFINITY,
                    wanted: None,
                    confirming: None,
                });
            }
            TradeEvent::Updated(view) => {
                if let Some(open) = &mut self.open {
                    open.update(view.clone(), now);
                }
            }
            TradeEvent::Closed { reason } => {
                self.asked = None;
                if let Some(open) = self.open.take() {
                    self.ended = Some(Ended {
                        name: open.name,
                        reason: *reason,
                        gave: open.view.mine.items,
                        gave_gold: open.view.mine.gold,
                        got: open.view.theirs.items,
                        got_gold: open.view.theirs.gold,
                    });
                }
            }
            TradeEvent::Rejected { reason } => match &mut self.open {
                Some(open) => {
                    open.wanted = None;
                    open.confirming = None;
                    if *reason == TradeError::StaleVersion {
                        open.cleared = Some(Side::Theirs);
                    }
                }
                None => self.asked = None,
            },
        }
    }

    pub fn expire(&mut self, now: f64) {
        self.invites.retain(|i| now < i.until);
        if self.asked.as_ref().is_some_and(|a| now >= a.until) {
            self.asked = None;
        }
    }

    pub fn offers(&self, item: Uuid) -> bool {
        let open = self.open.as_ref();
        open.is_some_and(|t| t.view.mine.items.iter().any(|i| i.id == item))
    }

    // --- What the player asks for ---------------------------------------------

    /// Puts an item into the offer, or takes it out again.
    pub fn toggle_item(&mut self, item: Uuid, now: f64) -> Option<TradeRequest> {
        let (mut items, gold) = self.open.as_ref()?.my_offer(now);
        match items.iter().position(|i| *i == item) {
            Some(at) => {
                items.remove(at);
            }
            None => items.push(item),
        }
        self.offer((items, gold), now)
    }

    pub fn offer_gold(&mut self, gold: u64, now: f64) -> Option<TradeRequest> {
        let (items, before) = self.open.as_ref()?.my_offer(now);
        if gold == before {
            return None; // Would only clear the confirmations.
        }
        self.offer((items, gold), now)
    }

    fn offer(&mut self, wanted: Wanted, now: f64) -> Option<TradeRequest> {
        let open = self.open.as_mut()?;
        let (items, gold) = wanted.clone();
        open.wanted = Some((wanted, now + ANSWER_TIMEOUT));
        Some(TradeRequest::SetOffer { items, gold })
    }

    /// `version` is the one that was on the screen. `None` if that is not the
    /// current one or this is not the moment.
    pub fn confirm(&mut self, version: u32, now: f64) -> Option<TradeRequest> {
        let open = self.open.as_mut()?;
        if open.view.version != version || open.confirm_state(now) != ConfirmState::Ready {
            return None;
        }
        open.confirming = Some((version, now + ANSWER_TIMEOUT));
        Some(TradeRequest::Confirm { version })
    }
}

fn nothing_offered() -> TradeView {
    let nothing = || TradeOffer {
        items: Vec::new(),
        gold: 0,
    };
    TradeView {
        version: 0,
        mine: nothing(),
        theirs: nothing(),
        my_confirmed: false,
        their_confirmed: false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::game::testing::item;

    const BOB: EntityId = EntityId(5);

    fn offer(items: &[&ItemView], gold: u64) -> TradeOffer {
        TradeOffer {
            items: items.iter().map(|i| (*i).clone()).collect(),
            gold,
        }
    }

    fn updated(
        version: u32,
        mine: TradeOffer,
        theirs: TradeOffer,
        confirmed: (bool, bool),
    ) -> TradeEvent {
        TradeEvent::Updated(TradeView {
            version,
            mine,
            theirs,
            my_confirmed: confirmed.0,
            their_confirmed: confirmed.1,
        })
    }

    fn opened() -> Trade {
        let mut trade = Trade::default();
        trade.on_event(
            &TradeEvent::Opened {
                with: BOB,
                name: "Bob".into(),
            },
            30.0,
            0.0,
        );
        trade.on_event(
            &updated(1, offer(&[], 0), offer(&[], 0), (false, false)),
            30.0,
            0.0,
        );
        trade
    }

    fn state(trade: &Trade, now: f64) -> ConfirmState {
        trade.open.as_ref().unwrap().confirm_state(now)
    }

    #[test]
    fn invitations_come_and_go() {
        let mut trade = Trade::default();
        let invited = TradeEvent::Invited {
            from: BOB,
            name: "Bob".into(),
        };
        trade.on_event(&invited, 30.0, 0.0);
        trade.on_event(&invited, 30.0, 10.0);
        assert_eq!(trade.invites.len(), 1, "asked twice, one question");
        trade.expire(39.0);
        assert_eq!(trade.invites.len(), 1);
        trade.expire(40.0);
        assert!(trade.invites.is_empty());
    }

    #[test]
    fn an_empty_trade_cannot_be_confirmed() {
        let mut trade = opened();
        assert_eq!(state(&trade, 10.0), ConfirmState::NothingOffered);
        assert_eq!(trade.confirm(1, 10.0), None);
    }

    #[test]
    fn quick_clicks_build_on_each_other() {
        let mut trade = opened();
        let (a, b) = (item("wolf_pelt", 0), item("boar_tusk", 1));
        trade.toggle_item(a.id, 1.0);
        let second = trade.toggle_item(b.id, 1.1);
        let both = TradeRequest::SetOffer {
            items: vec![a.id, b.id],
            gold: 0,
        };
        assert_eq!(second, Some(both), "the first is not lost");
        assert!(!trade.offers(a.id), "shown only when the server says so");
        assert_eq!(state(&trade, 1.2), ConfirmState::Sending);
        let none = (false, false);
        trade.on_event(&updated(2, offer(&[&a], 0), offer(&[], 0), none), 30.0, 1.2);
        assert_eq!(state(&trade, 1.3), ConfirmState::Sending, "one to come");
        trade.on_event(
            &updated(3, offer(&[&a, &b], 0), offer(&[], 0), none),
            30.0,
            1.3,
        );
        assert_eq!(state(&trade, 1.4), ConfirmState::Ready);
        let out = trade.toggle_item(a.id, 2.0);
        let rest = TradeRequest::SetOffer {
            items: vec![b.id],
            gold: 0,
        };
        assert_eq!(out, Some(rest));
    }

    #[test]
    fn a_change_by_the_partner_clears_and_must_be_looked_at() {
        let mut trade = opened();
        let pelt = item("wolf_pelt", 0);
        trade.on_event(
            &updated(2, offer(&[&pelt], 0), offer(&[], 20), (false, false)),
            30.0,
            1.0,
        );
        assert_eq!(
            trade.confirm(2, 5.0),
            Some(TradeRequest::Confirm { version: 2 })
        );
        assert_eq!(trade.confirm(2, 5.1), None, "asked once");
        trade.on_event(
            &updated(2, offer(&[&pelt], 0), offer(&[], 20), (true, false)),
            30.0,
            5.2,
        );
        assert_eq!(state(&trade, 5.3), ConfirmState::Confirmed);
        // The partner takes gold back.
        trade.on_event(
            &updated(3, offer(&[&pelt], 0), offer(&[], 2), (false, false)),
            30.0,
            6.0,
        );
        let open = trade.open.as_ref().unwrap();
        assert_eq!(open.cleared, Some(Side::Theirs));
        assert_eq!(state(&trade, 6.0), ConfirmState::LookFirst);
        assert_eq!(trade.confirm(3, 6.0), None, "in the moment of the change");
        assert_eq!(trade.confirm(2, 9.0), None, "the version of before");
        assert!(trade.confirm(3, 6.0 + LOOK_FIRST).is_some());
    }

    #[test]
    fn my_own_change_clears_the_partners_confirmation() {
        let mut trade = opened();
        trade.on_event(
            &updated(2, offer(&[], 5), offer(&[], 9), (false, true)),
            30.0,
            0.0,
        );
        assert!(trade.offer_gold(5, 3.0).is_none(), "no change");
        assert!(trade.offer_gold(7, 3.0).is_some());
        trade.on_event(
            &updated(3, offer(&[], 7), offer(&[], 9), (false, false)),
            30.0,
            3.1,
        );
        let open = trade.open.as_ref().unwrap();
        assert_eq!(open.cleared, Some(Side::Mine));
        assert_eq!(state(&trade, 3.2), ConfirmState::Ready, "I know my change");
    }

    #[test]
    fn a_stale_confirmation_is_not_a_confirmation() {
        let mut trade = opened();
        let view = updated(2, offer(&[], 5), offer(&[], 0), (false, false));
        trade.on_event(&view, 30.0, 0.0);
        trade.confirm(2, 5.0).unwrap();
        let stale = TradeEvent::Rejected {
            reason: TradeError::StaleVersion,
        };
        trade.on_event(&stale, 30.0, 5.1);
        let open = trade.open.as_ref().expect("the trade goes on");
        assert!(!open.view.my_confirmed && open.cleared.is_some());
    }

    #[test]
    fn a_refused_offer_leaves_the_servers_one() {
        let mut trade = opened();
        trade.offer_gold(999, 1.0);
        let refused = TradeEvent::Rejected {
            reason: TradeError::NotEnoughGold,
        };
        trade.on_event(&refused, 30.0, 1.1);
        let pelt = item("wolf_pelt", 0);
        let next = trade.toggle_item(pelt.id, 1.2);
        let expected = TradeRequest::SetOffer {
            items: vec![pelt.id],
            gold: 0,
        };
        assert_eq!(next, Some(expected), "without the refused gold");
    }

    #[test]
    fn the_end_keeps_what_was_agreed() {
        let mut trade = opened();
        let pelt = item("wolf_pelt", 0);
        trade.on_event(
            &updated(2, offer(&[&pelt], 0), offer(&[], 20), (true, true)),
            30.0,
            1.0,
        );
        let done = TradeEvent::Closed {
            reason: TradeClosed::Completed,
        };
        trade.on_event(&done, 30.0, 1.1);
        assert!(trade.open.is_none());
        let ended = trade.ended.as_ref().unwrap();
        assert_eq!((ended.gave.len(), ended.got_gold), (1, 20));
        // Declining an invitation closes nothing that was open.
        let mut trade = Trade::default();
        let declined = TradeEvent::Closed {
            reason: TradeClosed::Declined,
        };
        trade.on_event(&declined, 30.0, 0.0);
        assert!(trade.ended.is_none());
    }

    #[test]
    fn a_change_says_what_is_missing_now() {
        let offer = |things: &[(&str, u16)], gold| TradeOffer {
            items: things
                .iter()
                .map(|(t, n)| crate::game::testing::stack(t, 0, *n))
                .collect(),
            gold,
        };
        let before = offer(&[("chain_mail", 1), ("wolf_pelt", 5)], 10);
        let now = offer(&[("wolf_pelt", 3), ("wolf_pelt", 4)], 10);
        let change = Difference::between(&before, &now);
        assert_eq!(change.taken_back, [("chain_mail".to_owned(), 1)]);
        assert_eq!(change.added, [("wolf_pelt".to_owned(), 2)]);
        assert_eq!(change.gold, None);
    }
}
