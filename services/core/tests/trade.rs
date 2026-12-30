//! Trades with exact ticks and a database played by the test. Interrupted
//! trades against the real database are in economy.rs.

mod common;

use common::harness::*;
use common::stage::*;
use common::Event;
use core_service::sim::FromLink;
use keeping::{Act, ToKeeper};
use protocol::{
    EntityId, GameEvent, GameRequest, ItemError, ItemRequest, ShopError, ShopRequest, TradeClosed,
    TradeError, TradeEvent, TradeRequest, TradeView, Vec3,
};
use rules::Place;
use uuid::Uuid;

const INVITE: fn(EntityId) -> TradeRequest = |target| TradeRequest::Invite { target };
const ACCEPT: fn(EntityId) -> TradeRequest = |from| TradeRequest::Accept { from };

fn offer(items: &[Uuid], gold: u64) -> TradeRequest {
    let items = items.to_vec();
    TradeRequest::SetOffer { items, gold }
}

struct Pair {
    s: Stage,
    a: Actor,
    b: Actor,
    /// Ten potions, 100 gold.
    potions: Uuid,
    /// A sword, a pelt and 50 gold.
    sword: Uuid,
    pelt: Uuid,
}

fn rejected(reason: TradeError) -> Vec<TradeEvent> {
    vec![TradeEvent::Rejected { reason }]
}

fn closed(reason: TradeClosed) -> TradeEvent {
    TradeEvent::Closed { reason }
}

impl Pair {
    /// Two players beside the merchant.
    fn new() -> Self {
        Self::at(MERCHANT)
    }

    fn at(place: Vec3) -> Self {
        let mut s = Stage::new();
        let mut items = Vec::new();
        let a = s.enter_as("a", "arena", near(place, 2.0), |c| {
            c.name = "Alice".into();
            c.possessions.gold = 100;
        });
        let b = s.enter_as("b", "arena", near(place, 4.0), |c| {
            c.name = "Bob".into();
            c.possessions.gold = 50;
        });
        for (actor, key, slot, quantity) in [
            (a, "health_potion", 0, 10),
            (b, "iron_sword", 0, 1),
            (b, "wolf_pelt", 1, 1),
        ] {
            let place = Place::Bag(slot);
            items.push(s.h.db.give_stack(actor.character, key, place, quantity));
        }
        let mut pair = Self {
            s,
            a,
            b,
            potions: items[0],
            sword: items[1],
            pelt: items[2],
        };
        pair.reload();
        pair
    }

    /// Lets both enter again, with what is in the database now.
    fn reload(&mut self) {
        for actor in [&mut self.a, &mut self.b] {
            self.s.h.detach(actor.session, actor.character);
            self.s.h.run_jobs();
            self.s.h.join(1, actor.session, actor.character, 1);
            actor.id = entered(&self.s.run(1), actor.session).you;
        }
        self.s.run(1);
    }

    fn open(&mut self) {
        assert!(self.s.trade(self.a, INVITE(self.b.id)).is_empty());
        let opened = self.s.trade(self.b, ACCEPT(self.a.id));
        assert!(matches!(opened[0], TradeEvent::Opened { .. }));
    }

    /// Sends a request; returns the trade events of both.
    fn both(&mut self, actor: Actor, request: TradeRequest) -> [Vec<TradeEvent>; 2] {
        self.s.h.events(1);
        self.s.request(actor, GameRequest::Trade(request));
        self.s.h.run_jobs();
        self.events()
    }

    fn events(&mut self) -> [Vec<TradeEvent>; 2] {
        let events = self.s.h.events(1);
        [self.a, self.b].map(|p| trades(&game_events(&events, p.session)))
    }

    fn view(&mut self, actor: Actor, request: TradeRequest) -> TradeView {
        let events = self.s.trade(actor, request);
        match &events[..] {
            [TradeEvent::Updated(view)] => view.clone(),
            other => panic!("{other:?}"),
        }
    }

    /// Both offer something and confirm; the keeper has not heard the second one
    /// yet.
    fn confirm(&mut self) {
        self.open();
        self.view(self.a, offer(&[self.potions], 30));
        let version = self.view(self.b, offer(&[self.sword], 0)).version;
        self.view(self.a, TradeRequest::Confirm { version });
        let confirm = GameRequest::Trade(TradeRequest::Confirm { version });
        self.s.request(self.b, confirm);
        assert!(!self.s.h.asks.is_empty());
    }

    fn owns(&self, actor: Actor, item: Uuid) -> bool {
        let inventory = self.s.h.sim.inventory(actor.character).unwrap();
        inventory.get(item).is_some()
    }

    fn gold(&self) -> [u64; 2] {
        [self.a, self.b].map(|p| self.s.h.sim.gold(p.character).unwrap())
    }

    fn assert_untouched(&self) {
        assert!(self.owns(self.a, self.potions) && self.owns(self.b, self.sword));
        assert_eq!(self.gold(), [100, 50]);
    }
}

#[test]
fn a_trade_from_the_invitation_to_the_end() {
    let mut p = Pair::new();
    let [none, invited] = p.both(p.a, INVITE(p.b.id));
    assert!(none.is_empty());
    let (from, name) = (p.a.id, "Alice".to_owned());
    assert_eq!(invited, [TradeEvent::Invited { from, name }]);
    let [mine, theirs] = p.both(p.b, ACCEPT(p.a.id));
    let opened = |with, name: &str| TradeEvent::Opened {
        with,
        name: name.into(),
    };
    assert_eq!(mine[0], opened(p.b.id, "Bob"));
    assert_eq!(theirs[0], opened(p.a.id, "Alice"));
    let mut start = 0;
    for events in [&mine, &theirs] {
        let TradeEvent::Updated(view) = &events[1] else {
            panic!("{events:?}")
        };
        start = view.version;
        assert!(!view.my_confirmed && !view.their_confirmed);
        assert!(view.mine.items.is_empty() && view.theirs.items.is_empty());
    }

    let [mine, theirs] = p.both(p.a, offer(&[p.potions], 30));
    let (TradeEvent::Updated(mine), TradeEvent::Updated(theirs)) = (&mine[0], &theirs[0]) else {
        panic!()
    };
    assert_eq!(
        (mine.mine.clone(), mine.version),
        (theirs.theirs.clone(), start + 1)
    );
    assert_eq!((mine.mine.gold, mine.mine.items[0].quantity), (30, 10));

    let version = p.view(p.b, offer(&[p.sword, p.pelt], 5)).version;
    let view = p.view(p.a, TradeRequest::Confirm { version });
    assert!(view.my_confirmed && !view.their_confirmed);
    p.assert_untouched();
    p.s.h.events(1);
    let confirm = GameRequest::Trade(TradeRequest::Confirm { version });
    p.s.request(p.b, confirm);
    assert_eq!(p.events(), [vec![], vec![]], "nothing before the commit");
    p.assert_untouched();
    p.s.h.run_jobs();
    let events = p.s.h.events(1);
    for actor in [p.a, p.b] {
        let events = game_events(&events, actor.session);
        let both = |e: &GameEvent| matches!(e, GameEvent::Trade(TradeEvent::Updated(v)) if v.my_confirmed && v.their_confirmed);
        assert!(both(&events[0]), "{events:?}");
        assert!(matches!(events[1], GameEvent::InventoryChanged { .. }));
        assert!(matches!(events[2], GameEvent::Stats(_)));
        let end = GameEvent::Trade(closed(TradeClosed::Completed));
        assert_eq!(events[3..], [end]);
    }
    assert!(p.owns(p.b, p.potions) && p.owns(p.a, p.sword) && p.owns(p.a, p.pelt));
    assert_eq!(p.gold(), [75, 75]);

    // Nothing stays locked, and both can trade again.
    let equip = ItemRequest::Equip { item: p.sword };
    assert_eq!(p.s.item(p.a, equip).0, Ok(()));
    p.open();
}

#[test]
fn changing_an_offer_clears_both_confirmations() {
    let mut p = Pair::new();
    p.open();
    let version = p.view(p.a, offer(&[p.potions], 30)).version;
    assert!(p.view(p.a, TradeRequest::Confirm { version }).my_confirmed);
    let changed = p.view(p.b, offer(&[p.sword], 0));
    assert!(!changed.my_confirmed && !changed.their_confirmed);
    assert_eq!(changed.version, version + 1);
    // Bob confirms what he saw before Alice reduced her offer.
    let reduced = p.view(p.a, offer(&[], 1));
    let stale = TradeRequest::Confirm {
        version: changed.version,
    };
    assert_eq!(p.s.trade(p.b, stale), rejected(TradeError::StaleVersion));
    for version in [0, u32::MAX, reduced.version + 1] {
        let wrong = TradeRequest::Confirm { version };
        assert_eq!(p.s.trade(p.b, wrong), rejected(TradeError::StaleVersion));
    }
    let version = reduced.version;
    p.view(p.a, TradeRequest::Confirm { version });
    // Also when only the own offer changes, with both requests at once.
    p.s.request(p.a, GameRequest::Trade(offer(&[], 2)));
    p.s.request(p.b, GameRequest::Trade(TradeRequest::Confirm { version }));
    p.s.h.run_jobs();
    let [_, theirs] = p.events();
    let last = theirs.last().unwrap();
    assert_eq!(*last, rejected(TradeError::StaleVersion)[0]);
    p.assert_untouched();
}

#[test]
fn every_way_a_trade_request_is_refused() {
    let mut p = Pair::new();
    let far = p.s.enter("far", near(MERCHANT, 7.5));
    let dead =
        p.s.enter_as("dead", "arena", near(MERCHANT, 3.0), |c| c.hp = 0);
    let away = p.s.enter("away", near(DUMMY, 5.0));
    let third = p.s.enter("third", near(MERCHANT, 3.0));
    let npc = p.s.npc(p.a, "merchant");
    p.s.run(1);
    let nonsense = [
        p.a.id,
        dead.id,
        away.id,
        npc,
        EntityId(0),
        EntityId(u32::MAX),
    ];
    for target in nonsense {
        let events = p.s.trade(p.a, INVITE(target));
        assert_eq!(events, rejected(TradeError::InvalidTarget), "{target:?}");
    }
    let events = p.s.trade(p.a, INVITE(far.id));
    assert_eq!(events, rejected(TradeError::OutOfRange));
    let events = p.s.trade(dead, INVITE(p.a.id));
    assert_eq!(events, rejected(TradeError::WrongState));
    let not_open = [
        ACCEPT(p.b.id),
        TradeRequest::Decline { from: p.b.id },
        offer(&[], 1),
        TradeRequest::Confirm { version: 1 },
        TradeRequest::Cancel,
    ];
    for request in not_open {
        let events = p.s.trade(p.a, request.clone());
        assert_eq!(events, rejected(TradeError::WrongState), "{request:?}");
    }

    // Invited: only the invited one can accept, and both are busy.
    assert!(p.s.trade(p.a, INVITE(p.b.id)).is_empty());
    for (actor, target) in [
        (p.a, p.b),
        (p.b, p.a),
        (third, p.a),
        (third, p.b),
        (p.a, third),
    ] {
        let events = p.s.trade(actor, INVITE(target.id));
        assert_eq!(events, rejected(TradeError::Busy));
    }
    for (actor, from) in [(p.a, p.b), (p.a, p.a), (p.b, third), (third, p.a)] {
        let events = p.s.trade(actor, ACCEPT(from.id));
        assert_eq!(events, rejected(TradeError::WrongState));
    }
    let events = p.s.trade(p.a, offer(&[], 1));
    assert_eq!(events, rejected(TradeError::WrongState));
    p.s.trade(p.b, ACCEPT(p.a.id));

    // Open.
    let wrong = [
        offer(&[Uuid::new_v4()], 0),
        offer(&[p.sword], 0),
        offer(&[p.potions, p.potions], 0),
    ];
    for request in wrong {
        let events = p.s.trade(p.a, request);
        assert_eq!(events, rejected(TradeError::InvalidItem));
    }
    for gold in [101, u64::MAX] {
        let events = p.s.trade(p.a, offer(&[], gold));
        assert_eq!(events, rejected(TradeError::NotEnoughGold));
    }
    p.assert_untouched();
}

#[test]
fn an_equipped_item_cannot_be_offered() {
    let mut p = Pair::new();
    let item = p.sword;
    assert_eq!(p.s.item(p.b, ItemRequest::Equip { item }).0, Ok(()));
    p.open();
    let events = p.s.trade(p.b, offer(&[item], 0));
    assert_eq!(events, rejected(TradeError::InvalidItem));
}

#[test]
fn what_is_offered_cannot_be_used_otherwise() {
    let mut p = Pair::new();
    let npc = p.s.npc(p.a, "merchant");
    p.open();
    p.view(p.a, offer(&[p.potions], 80));
    p.view(p.b, offer(&[p.sword], 0));
    let (item, busy) = (p.potions, Err(ItemError::Busy));
    let requests = [
        ItemRequest::MoveInBag { item, to_slot: 5 },
        ItemRequest::Use { item },
        ItemRequest::Destroy { item },
    ];
    for request in requests {
        assert_eq!(p.s.item(p.a, request.clone()).0, busy, "{request:?}");
    }
    let equip = ItemRequest::Equip { item: p.sword };
    assert_eq!(p.s.item(p.b, equip).0, busy);
    let sell = ShopRequest::Sell {
        npc,
        item,
        quantity: 1,
    };
    assert_eq!(p.s.shop(p.a, sell.clone()).0, Err(ShopError::Busy));
    // 80 of the 100 gold are offered; two potions cost 20, three cost 30.
    let buy = |quantity| ShopRequest::Buy {
        npc,
        item: common::item("health_potion"),
        quantity,
    };
    assert_eq!(p.s.shop(p.a, buy(3)).0, Err(ShopError::Busy));
    assert_eq!(p.s.shop(p.a, buy(11)).0, Err(ShopError::NotEnoughGold));
    assert_eq!(p.s.shop(p.a, buy(2)).0, Ok(()));
    let offered = p.s.h.sim.inventory(p.a.character).unwrap().get(item);
    assert_eq!(offered.unwrap().quantity, 10, "nothing is added to it");

    // Taking something out of the offer frees it, and so does the end.
    p.view(p.a, offer(&[], 0));
    assert_eq!(p.s.shop(p.a, sell).0, Ok(()));
    p.s.trade(p.a, TradeRequest::Cancel);
    let equip = ItemRequest::Equip { item: p.sword };
    assert_eq!(p.s.item(p.b, equip).0, Ok(()));
}

#[test]
fn invitations_can_be_declined_withdrawn_or_forgotten() {
    let mut p = Pair::new();
    let decline = TradeRequest::Decline { from: p.a.id };
    let ends = [
        (p.b, decline, TradeClosed::Declined),
        (p.a, TradeRequest::Cancel, TradeClosed::Cancelled),
        (p.b, TradeRequest::Cancel, TradeClosed::Cancelled),
    ];
    for (actor, request, reason) in ends {
        p.s.trade(p.a, INVITE(p.b.id));
        let events = p.both(actor, request);
        assert_eq!(events, [vec![closed(reason)], vec![closed(reason)]]);
    }
    p.s.trade(p.a, INVITE(p.b.id));
    p.s.run(599);
    assert_eq!(p.events(), [vec![], vec![]]);
    p.s.h.tick();
    p.s.h.run_jobs();
    let expired = vec![closed(TradeClosed::Expired)];
    assert_eq!(p.events(), [expired.clone(), expired]);
    let events = p.s.trade(p.b, ACCEPT(p.a.id));
    assert_eq!(events, rejected(TradeError::WrongState));
}

#[test]
fn accepting_needs_both_close_together() {
    let mut p = Pair::new();
    p.s.trade(p.a, INVITE(p.b.id));
    p.s.walk(p.b, [1.0, 0.0], 12);
    let events = p.s.trade(p.b, ACCEPT(p.a.id));
    assert_eq!(events, rejected(TradeError::OutOfRange));
    p.s.walk(p.b, [-1.0, 0.0], 12);
    assert!(p.s.trade(p.b, ACCEPT(p.a.id)).len() == 2, "still invited");
}

/// Runs `end` during an open trade in which both have made an offer and one
/// has confirmed. Returns what the two were told.
fn ended_by(p: &mut Pair, end: impl FnOnce(&mut Pair)) -> [Vec<TradeEvent>; 2] {
    p.open();
    p.view(p.a, offer(&[p.potions], 30));
    let version = p.view(p.b, offer(&[p.sword], 0)).version;
    p.view(p.a, TradeRequest::Confirm { version });
    p.s.h.events(1);
    end(p);
    p.s.h.run_jobs();
    p.events()
}

#[test]
fn whatever_separates_the_two_ends_the_trade() {
    let left = || vec![closed(TradeClosed::PartnerLeft)];

    let mut p = Pair::new();
    let events = ended_by(&mut p, |p| p.s.h.detach("a", p.a.character));
    assert_eq!(events, [vec![], left()]);
    assert!(p.owns(p.b, p.sword));
    let item = p.sword;
    assert_eq!(p.s.item(p.b, ItemRequest::Equip { item }).0, Ok(()));

    let mut p = Pair::new();
    let events = ended_by(&mut p, |p| {
        let link = FromLink::Closed { link: 1 };
        p.s.h.sim.handle_link(link, p.s.h.now);
    });
    // Both are gone; whether the link still takes the news does not matter.
    assert!(events.iter().all(|e| e.is_empty() || *e == left()));
    p.assert_untouched();

    // The same character with a new session.
    let mut p = Pair::new();
    let events = ended_by(&mut p, |p| p.s.h.attach(1, "a", p.a.character, 1));
    assert_eq!(events[1], left());

    let mut p = Pair::new();
    let events = ended_by(&mut p, |p| {
        for _ in 0..28 {
            let walked = p.s.walk(p.b, [1.0, 0.0], 1);
            let mine = trades(&game_events(&walked, "a"));
            if !mine.is_empty() {
                assert_eq!(mine, [closed(TradeClosed::TooFar)]);
                return;
            }
        }
        panic!("still open");
    });
    assert_eq!(events, [vec![], vec![]]);
    p.assert_untouched();
}

#[test]
fn dying_ends_the_trade() {
    let mut p = Pair::at(near(OGRE, 12.0));
    p.open();
    p.view(p.a, offer(&[p.potions], 30));
    // One walks towards the ogre and dies before being too far away.
    let mut events = Vec::new();
    for _ in 0..200 {
        events.extend(p.s.walk(p.a, [-1.0, 0.0], 1));
        if !trades(&game_events(&events, "b")).is_empty() {
            break;
        }
        events.extend(p.s.walk(p.b, [-1.0, 0.0], 1));
    }
    for session in ["a", "b"] {
        let told = trades(&game_events(&events, session));
        assert_eq!(told.last(), Some(&closed(TradeClosed::Died)), "{session}");
    }
    p.assert_untouched();
}

#[test]
fn a_portal_ends_the_trade() {
    let mut p = Pair::at(Vec3::new(PORTAL.x, 0.0, PORTAL.z - 3.0));
    ended_by(&mut p, |p| {
        for _ in 0..40 {
            p.s.walk(p.a, [-0.5, 1.0], 1);
            if !p.s.h.transfers.is_empty() {
                return;
            }
        }
        panic!("no transfer");
    });
    // Both are free, one of them frozen.
    let events = p.s.trade(p.b, TradeRequest::Cancel);
    assert_eq!(events, rejected(TradeError::WrongState));
    for (actor, target) in [(p.a, p.b), (p.b, p.a)] {
        let events = p.s.trade(actor, INVITE(target.id));
        let reason = if actor.id == p.a.id {
            TradeError::WrongState
        } else {
            TradeError::InvalidTarget
        };
        assert_eq!(events, rejected(reason));
    }
}

#[test]
fn a_full_bag_ends_the_trade_without_changes() {
    let mut p = Pair::new();
    for slot in 2..30 {
        p.s.h.db.give(p.b.character, "wolf_pelt", Place::Bag(slot));
    }
    p.reload();
    p.open();
    let version = p.view(p.a, offer(&[p.potions], 0)).version;
    p.view(p.a, TradeRequest::Confirm { version });
    let events = p.both(p.b, TradeRequest::Confirm { version });
    for events in events {
        assert_eq!(events.last(), Some(&closed(TradeClosed::BagFull)));
    }
    assert!(p.s.h.keeper.writes.is_empty());
    p.assert_untouched();
}

#[test]
fn an_empty_trade_completes() {
    let mut p = Pair::new();
    assert!(p.s.trade(p.a, INVITE(p.b.id)).is_empty());
    let opened = p.s.trade(p.b, ACCEPT(p.a.id));
    let TradeEvent::Updated(TradeView { version, .. }) = opened[1] else {
        panic!("{opened:?}")
    };
    p.view(p.a, TradeRequest::Confirm { version });
    let events = p.both(p.b, TradeRequest::Confirm { version });
    for events in events {
        assert_eq!(events.last(), Some(&closed(TradeClosed::Completed)));
    }
    p.assert_untouched();
}

/// A trade is not completed while an earlier operation is being written.
#[test]
fn completion_waits_for_pending_operations() {
    let mut p = Pair::new();
    p.open();
    let version = p.view(p.a, offer(&[p.potions], 0)).version;
    p.view(p.a, TradeRequest::Confirm { version });
    let op = ItemRequest::Equip { item: p.sword };
    p.s.request(p.b, GameRequest::Item { req: 9, op });
    let pending = p.s.h.ask().unwrap();
    // Behind the item operation in the queue.
    let confirm = GameRequest::Trade(TradeRequest::Confirm { version });
    p.s.request(p.b, confirm);
    assert!(p.s.h.asks.is_empty());
    p.s.h.keep(vec![pending]);
    let next = p.s.h.ask();
    assert!(
        matches!(&next, Some(ToKeeper::Ask(ask)) if matches!(ask.act, Act::Confirm { .. })),
        "{next:?}"
    );
    p.s.h.keep(next.into_iter().collect());
    assert!(p.owns(p.b, p.potions) && p.owns(p.b, p.sword));
}

/// Once both have confirmed, a trade cannot be cancelled, and neither side can do
/// anything else with what it gave.
#[test]
fn a_confirmed_trade_goes_on_whatever_happens() {
    let mut p = Pair::new();
    p.confirm();
    for actor in [p.a, p.b] {
        p.s.request(actor, GameRequest::Trade(TradeRequest::Cancel));
    }
    let op = ItemRequest::Destroy { item: p.potions };
    p.s.request(p.a, GameRequest::Item { req: 1, op });
    // One of the two even leaves.
    p.s.h.detach("b", p.b.character);
    p.s.h.run_jobs();
    let events = game_events(&p.s.h.events(1), "a");
    let completed = GameEvent::Trade(closed(TradeClosed::Completed));
    assert!(events.contains(&completed));
    let refused = GameEvent::ItemResult {
        req: 1,
        result: Err(ItemError::NoSuchItem),
    };
    assert!(events.contains(&refused), "it is Bob's now");
    assert!(p.owns(p.a, p.sword));
    assert_eq!(p.s.h.sim.gold(p.a.character), Some(70));
    p.s.h.join(1, "b", p.b.character, 2);
    let again = entered(&p.s.run(1), "b");
    assert_eq!(again.stats.gold, 80);
    assert!(again.items.iter().any(|i| i.id == p.potions));
}

#[test]
fn a_trade_that_cannot_be_written_fails_for_both() {
    let mut p = Pair::new();
    p.confirm();
    p.s.h.events(1);
    let asked = p.s.h.asked();
    p.s.h.keep_with(asked, true);
    for events in p.events() {
        assert_eq!(events.last(), Some(&closed(TradeClosed::Failed)));
    }
    p.assert_untouched();
    let item = p.potions;
    let op = ItemRequest::MoveInBag { item, to_slot: 7 };
    assert_eq!(p.s.item(p.a, op).0, Ok(()), "not locked any more");
}

/// The keeper dies between the confirmations: whoever has confirmed has to begin
/// again, and nothing has changed hands.
#[test]
fn a_keeper_that_dies_before_the_exchange_leaves_nothing_half_done() {
    let mut p = Pair::new();
    p.confirm();
    p.s.h.events(1);
    p.s.h.keeper.restart([]);
    p.s.h.new_line();
    p.s.h.run_jobs();
    for events in p.events() {
        assert!(events.contains(&closed(TradeClosed::Failed)));
    }
    assert!(p.s.h.keeper.writes.is_empty());
    p.assert_untouched();
    p.open();
}

/// It dies after the exchange, before anybody hears of it.
#[test]
fn a_keeper_that_dies_after_the_exchange_has_done_it_once() {
    let mut p = Pair::new();
    p.confirm();
    p.s.h.events(1);
    let asked = p.s.h.asked();
    p.s.h.keeper_says(asked, false);
    let done: Vec<Uuid> = p.s.h.db.written.iter().copied().collect();
    p.s.h.keeper.restart(done);
    p.s.h.new_line();
    p.s.h.run_jobs();
    assert_eq!(p.s.h.keeper.writes.len(), 1);
    assert!(p.owns(p.b, p.potions) && p.owns(p.a, p.sword));
    assert_eq!(p.gold(), [70, 80]);
    p.open();
}

#[test]
fn requests_for_a_trade_are_bounded() {
    let mut p = Pair::new();
    p.open();
    let op = ItemRequest::MoveInBag {
        item: p.pelt,
        to_slot: 9,
    };
    p.s.request(p.b, GameRequest::Item { req: 1, op });
    p.s.h.events(1);
    for gold in 0..20 {
        p.s.request(p.b, GameRequest::Trade(offer(&[], gold)));
    }
    let [_, theirs] = p.events();
    assert_eq!(theirs, vec![rejected(TradeError::Busy)[0].clone(); 12]);
    p.s.h.run_jobs();
    let events: Vec<Event> = p.s.h.events(1);
    assert_eq!(trades(&game_events(&events, "b")).len(), 8);
}

/// The partner cancels while requests of the victim wait behind an item
/// operation, and opens another trade in which the numbers would fit.
#[test]
fn queued_requests_do_not_reach_a_later_trade() {
    let mut p = Pair::new();
    p.open();
    let version = p.view(p.a, offer(&[p.potions], 0)).version;
    let op = ItemRequest::Equip { item: p.sword };
    p.s.request(p.b, GameRequest::Item { req: 9, op });
    let pending = p.s.h.ask().unwrap();
    let confirm = |version| GameRequest::Trade(TradeRequest::Confirm { version });
    p.s.request(p.b, GameRequest::Trade(offer(&[], 50)));
    // Right for this trade, and for one that starts at version 1.
    p.s.request(p.b, confirm(version + 1));

    let ended = p.s.trade(p.a, TradeRequest::Cancel);
    assert_eq!(ended, [closed(TradeClosed::Cancelled)]);
    assert!(p.s.trade(p.a, INVITE(p.b.id)).is_empty());
    p.s.request(p.b, GameRequest::Trade(ACCEPT(p.a.id)));
    p.s.h.events(1);
    p.s.h.keep(vec![pending]);
    p.s.h.run_jobs();
    let [partner, victim] = p.events();
    let refused = rejected(TradeError::WrongState)[0].clone();
    assert_eq!(victim[..2], [refused.clone(), refused]);
    // The later trade begins empty, and works.
    for events in [&partner[..], &victim[2..]] {
        let [TradeEvent::Opened { .. }, TradeEvent::Updated(view)] = events else {
            panic!("{events:?}")
        };
        assert!(!view.my_confirmed && !view.their_confirmed);
        assert_eq!((view.mine.gold, view.theirs.gold), (0, 0));
    }
    let version = p.view(p.a, offer(&[], 0)).version;
    let view = p.view(p.a, TradeRequest::Confirm { version });
    assert!(view.my_confirmed && !view.their_confirmed);
    p.assert_untouched();
    assert!(p.view(p.b, offer(&[], 1)).version > version);
}

/// The victim's confirmation is still on its way when the next trade opens.
#[test]
fn a_late_confirmation_does_not_fit_a_later_trade() {
    let mut p = Pair::new();
    let mut last = 0;
    for changes in [3, 1, 2] {
        p.open();
        let mut seen = Vec::new();
        for gold in 0..changes {
            let version = p.view(p.a, offer(&[], gold)).version;
            assert!(version > last + 1, "{version} may have been in use");
            for late in [0, 1, last.saturating_sub(1), last] {
                let late = TradeRequest::Confirm { version: late };
                assert_eq!(p.s.trade(p.b, late), rejected(TradeError::StaleVersion));
            }
            seen.push(version);
        }
        assert!(seen.is_sorted_by(|a, b| a < b), "{seen:?}");
        last = seen[seen.len() - 1];
        p.s.trade(p.a, TradeRequest::Cancel);
    }
    p.assert_untouched();
}

/// Players take a portal and trade there: all maps of a core count together.
#[test]
fn versions_do_not_repeat_on_another_map() {
    let mut p = Pair::new();
    p.open();
    let last = p.view(p.a, offer(&[], 1)).version;
    let c =
        p.s.enter_as("c", "haven", near(Vec3::default(), 1.0), |_| {});
    let d =
        p.s.enter_as("d", "haven", near(Vec3::default(), 2.0), |_| {});
    p.s.run(1);
    assert!(p.s.trade(c, INVITE(d.id)).is_empty());
    match &p.s.trade(d, ACCEPT(c.id))[..] {
        [TradeEvent::Opened { .. }, TradeEvent::Updated(view)] => assert!(view.version > last),
        other => panic!("{other:?}"),
    }
}
