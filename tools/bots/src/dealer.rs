//! Trades with whoever is near, without knowing what the other one plans.
//! Both sides may be bots: whoever is asked accepts, both offer something,
//! and both confirm once they have seen an offer from the other side.

use std::time::Duration;

use collision::distance;
use gamedata::GameData;
use protocol::{EntityKind, TradeRequest, Vec3};
use rand::seq::IteratorRandom;
use rand::RngExt;
use tokio::time::Instant;
use uuid::Uuid;

use crate::belongings::Belongings;
use crate::view::WorldView;

/// A trade that takes longer is cancelled.
const PATIENCE: Duration = Duration::from_secs(12);
const BETWEEN_INVITATIONS: Duration = Duration::from_secs(4);

#[derive(Debug, Default)]
pub struct Dealer {
    /// Since when the current trade is open.
    since: Option<Instant>,
    offered: bool,
    /// The version last confirmed.
    confirmed: Option<u32>,
    last_invitation: Option<Instant>,
    cancelled: bool,
}

impl Dealer {
    pub fn is_busy(&self) -> bool {
        self.since.is_some()
    }

    /// The next request, if there is something to do. `invites`: also starts
    /// trades, instead of only answering.
    pub fn decide(
        &mut self,
        view: &WorldView,
        belongings: &Belongings,
        at: Vec3,
        data: &GameData,
        invites: bool,
        now: Instant,
    ) -> Option<TradeRequest> {
        let trading = &view.trading;
        if trading.partner.is_none() {
            let last_invitation = self.last_invitation;
            *self = Self {
                last_invitation,
                ..Self::default()
            };
            if let Some((from, _)) = trading.invitations.first() {
                // Asked again if it is refused, but not in every frame.
                return self
                    .pause(now)
                    .then_some(TradeRequest::Accept { from: *from });
            }
            if !invites || !self.pause(now) {
                return None;
            }
            let near = |e: &Vec3| distance(at, *e) <= data.game.economy.trade_range * 0.8;
            let others = view.entities.iter().filter(|(_, e)| {
                matches!(e.kind, EntityKind::Player { dead: false, .. }) && near(&e.position)
            });
            let target = others.map(|(id, _)| *id).choose(&mut rand::rng())?;
            return Some(TradeRequest::Invite { target });
        }
        let since = *self.since.get_or_insert(now);
        if now.duration_since(since) > PATIENCE {
            let first = !std::mem::replace(&mut self.cancelled, true);
            return first.then_some(TradeRequest::Cancel);
        }
        if !self.offered && belongings.pending.is_empty() {
            self.offered = true;
            return Some(self.offer(view, belongings, data));
        }
        let state = trading.now.as_ref()?;
        // The second offer has arrived when the version has been raised twice.
        let first = trading.first_version?;
        let offers = state.version.saturating_sub(first);
        let ready = self.offered && offers >= 2 && !state.my_confirmed;
        if ready && self.confirmed != Some(state.version) {
            self.confirmed = Some(state.version);
            return Some(TradeRequest::Confirm {
                version: state.version,
            });
        }
        None
    }

    fn pause(&mut self, now: Instant) -> bool {
        let due = self
            .last_invitation
            .is_none_or(|last| now.duration_since(last) >= BETWEEN_INVITATIONS);
        if due {
            self.last_invitation = Some(now);
        }
        due
    }

    /// A little gold and perhaps something from the bag.
    fn offer(&self, view: &WorldView, belongings: &Belongings, data: &GameData) -> TradeRequest {
        let mut rng = rand::rng();
        let gold = view.me.as_ref().map_or(0, |me| me.stats.gold);
        let goods = belongings.bag().filter(|i| {
            data.items
                .get(i.template)
                .is_some_and(|d| d.kind == gamedata::ItemKind::Material)
        });
        let items: Vec<Uuid> = goods.map(|i| i.id).choose(&mut rng).into_iter().collect();
        TradeRequest::SetOffer {
            items,
            gold: rng.random_range(0..=gold / 4),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use protocol::{
        EnteredWorld, EntityId, EntitySpawn, GameEvent, SelfStats, ServerMsg, TradeClosed,
        TradeEvent, TradeOffer, TradeView,
    };

    fn told(view: &mut WorldView, event: GameEvent) {
        view.apply_msg(&ServerMsg::Game(event));
    }

    fn updated(version: u32, my_confirmed: bool) -> GameEvent {
        let nothing = || TradeOffer {
            items: vec![],
            gold: 0,
        };
        GameEvent::Trade(TradeEvent::Updated(TradeView {
            version,
            mine: nothing(),
            theirs: nothing(),
            my_confirmed,
            their_confirmed: false,
        }))
    }

    #[test]
    fn invites_offers_and_confirms_what_it_has_seen() {
        let data = GameData::load(concat!(env!("CARGO_MANIFEST_DIR"), "/../../data")).unwrap();
        let mut view = WorldView::default();
        view.apply_msg(&ServerMsg::EnteredWorld(Box::new(EnteredWorld {
            character_id: Uuid::nil(),
            map: data.maps["town"].id,
            you: EntityId(1),
            position: Vec3::default(),
            yaw: 0.0,
            stats: SelfStats {
                hp: 100,
                max_hp: 100,
                mana: 50,
                max_mana: 50,
                attack: 5,
                defense: 0,
                level: 1,
                xp: 0,
                xp_next: 100,
                gold: 40,
            },
            dead: false,
            items: vec![],
            next_input_seq: 1,
            world_time_at_tick_zero: 1.8e9,
        })));
        let mut dealer = Dealer::default();
        let belongings = Belongings::default();
        let mut now = Instant::now();
        let mut decide = |view: &WorldView, seconds: u64| {
            now += Duration::from_secs(seconds);
            dealer.decide(view, &belongings, Vec3::default(), &data, true, now)
        };
        assert_eq!(decide(&view, 0), None, "nobody is here");
        told(
            &mut view,
            GameEvent::Spawn(EntitySpawn {
                id: EntityId(2),
                position: Vec3::new(2.0, 0.0, 0.0),
                yaw: 0.0,
                kind: EntityKind::Player {
                    name: "Other".into(),
                    hp: 1,
                    max_hp: 1,
                    dead: false,
                    weapon: None,
                    level: 1,
                },
            }),
        );
        let target = EntityId(2);
        assert_eq!(decide(&view, 5), Some(TradeRequest::Invite { target }));
        assert_eq!(decide(&view, 1), None);
        told(
            &mut view,
            GameEvent::Trade(TradeEvent::Opened {
                with: target,
                name: "Other".into(),
            }),
        );
        told(&mut view, updated(41, false));
        let offer = decide(&view, 0);
        assert!(
            matches!(offer, Some(TradeRequest::SetOffer { gold: 0..=10, .. })),
            "{offer:?}"
        );
        told(&mut view, updated(42, false));
        assert_eq!(decide(&view, 0), None, "the other offer is missing");
        told(&mut view, updated(43, false));
        let confirm = |version| Some(TradeRequest::Confirm { version });
        assert_eq!(decide(&view, 0), confirm(43));
        assert_eq!(decide(&view, 0), None);
        // The other one changed its mind.
        told(&mut view, updated(44, false));
        assert_eq!(decide(&view, 0), confirm(44));
        assert_eq!(decide(&view, 13), Some(TradeRequest::Cancel));
        assert_eq!(decide(&view, 1), None);
        told(
            &mut view,
            GameEvent::Trade(TradeEvent::Closed {
                reason: TradeClosed::Cancelled,
            }),
        );
        assert_eq!(view.trading.closed, [TradeClosed::Cancelled]);
        assert_eq!(decide(&view, 5), Some(TradeRequest::Invite { target }));

        // The next trade starts above the last one and is counted afresh.
        told(
            &mut view,
            GameEvent::Trade(TradeEvent::Opened {
                with: target,
                name: "Other".into(),
            }),
        );
        told(&mut view, updated(45, false));
        assert!(matches!(
            decide(&view, 0),
            Some(TradeRequest::SetOffer { .. })
        ));
        told(&mut view, updated(46, false));
        assert_eq!(decide(&view, 0), None, "the other offer is missing");
        told(&mut view, updated(47, false));
        assert_eq!(decide(&view, 0), confirm(47));
    }
}
