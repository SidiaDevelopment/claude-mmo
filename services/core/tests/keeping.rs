//! Items, gold and trades of players on several cores with one keeper, and what
//! happens when it is slow, gone, or cannot write.

mod common;

use common::item;
use common::realm::*;
use gamedata::GameData;
use protocol::{
    ActionError, GameEvent, GameRequest, ItemError, ItemRequest, TradeClosed, TradeError,
    TradeEvent, TradeRequest, TradeView, Vec3,
};
use rules::{Item, Place};
use uuid::Uuid;

/// Areas of 200 m. The border between areas 0 and 1 is at x = 200; who crosses it is handed over
/// at 220, and at 180 on the way back.
const SIDE: f32 = 600.0;

fn loot_world(at: [f32; 2]) -> GameData {
    let mut data = world(SIDE, vec![spawner("wolf", at)]);
    let loot = data.monsters["sack"].loot.clone();
    let wolf = data.monsters.by_key_mut("wolf").unwrap();
    (wolf.xp, wolf.gold, wolf.loot) = (30, [7, 7], loot);
    wolf.aggro_radius = 0.5;
    data.game.world.loot_lifetime_secs = 60;
    data
}

/// Somebody with gold and a sword. Returns the client and the sword.
fn enter_rich(realm: &mut Realm, x: f32, gold: i64) -> (usize, Uuid) {
    let (character, sword) = (Uuid::new_v4(), Uuid::new_v4());
    let position = Vec3::new(x, 0.0, 100.0);
    realm.db.insert(character, "meadow", position, 100);
    let map = realm.data.maps["world"].id;
    let row = realm.db.get(character);
    row.map = map;
    row.possessions.gold = gold;
    row.possessions.items.push(Item {
        id: sword,
        template: item("iron_sword"),
        place: Place::Bag(0),
        quantity: 1,
    });
    (realm.join(character), sword)
}

fn trades(realm: &Realm, client: usize) -> Vec<TradeEvent> {
    let events = realm.clients[client].events.iter();
    let trades = events.filter_map(|e| match e {
        GameEvent::Trade(event) => Some(event.clone()),
        _ => None,
    });
    trades.collect()
}

struct Traders {
    realm: Realm,
    /// Of areas 0 and 1.
    who: [usize; 2],
    swords: [Uuid; 2],
}

impl Traders {
    /// Two players beside each other at the border, on different cores.
    fn new() -> Self {
        Self::at([199.0, 201.0])
    }

    fn at(x: [f32; 2]) -> Self {
        let mut realm = Realm::new(world(SIDE, vec![]), &[0, 1]);
        let (one, first) = enter_rich(&mut realm, x[0], 100);
        let (other, second) = enter_rich(&mut realm, x[1], 100);
        realm.run(5);
        Self {
            realm,
            who: [one, other],
            swords: [first, second],
        }
    }

    fn ask(&mut self, side: usize, request: TradeRequest) {
        self.realm.game(self.who[side], GameRequest::Trade(request));
        self.realm.run(3);
    }

    fn open(&mut self) {
        let [target, from] = [1, 0].map(|side| self.realm.clients[self.who[side]].me);
        self.ask(0, TradeRequest::Invite { target });
        self.ask(1, TradeRequest::Accept { from });
        for side in 0..2 {
            let events = trades(&self.realm, self.who[side]);
            let open = |e: &TradeEvent| matches!(e, TradeEvent::Opened { .. });
            assert!(events.iter().any(open), "{side}: {events:?}");
        }
    }

    fn last(&self, side: usize) -> TradeEvent {
        trades(&self.realm, self.who[side]).pop().unwrap()
    }

    fn view(&self, side: usize) -> TradeView {
        match self.last(side) {
            TradeEvent::Updated(view) => view,
            other => panic!("{other:?}"),
        }
    }

    /// The first gives 60 gold, the second its sword.
    fn offer(&mut self) {
        let items = vec![self.swords[1]];
        self.ask(
            0,
            TradeRequest::SetOffer {
                items: vec![],
                gold: 60,
            },
        );
        self.ask(1, TradeRequest::SetOffer { items, gold: 0 });
    }

    fn confirm(&mut self, side: usize) {
        let version = self.view(side).version;
        self.ask(side, TradeRequest::Confirm { version });
    }

    fn assert_result(&mut self, done: bool) {
        self.realm.run(10);
        let mut counts = Vec::new();
        for side in 0..2 {
            let character = self.realm.clients[self.who[side]].character;
            let has = &self.realm.db.get(character).possessions;
            counts.push((has.gold, has.items.len()));
        }
        let expected = if done {
            [(40, 2), (160, 0)]
        } else {
            [(100, 1); 2]
        };
        assert_eq!(counts, expected);
        self.realm.assert_told();
    }

    fn assert_closed(&self, reasons: [TradeClosed; 2]) {
        let closed = reasons.map(|reason| TradeEvent::Closed { reason });
        assert_eq!([self.last(0), self.last(1)], closed);
    }
}

#[test]
fn a_trade_between_two_cores() {
    let mut t = Traders::new();
    assert_eq!((t.realm.owner(0).0, t.realm.owner(1).0), (0, 1));
    t.open();
    t.offer();
    let [one, other] = [t.view(0), t.view(1)];
    assert_eq!((one.mine, one.theirs), (other.theirs, other.mine));
    t.confirm(0);
    // Another offer clears both confirmations.
    let items = vec![t.swords[1]];
    t.ask(1, TradeRequest::SetOffer { items, gold: 1 });
    assert!(!t.view(1).my_confirmed && !t.view(1).their_confirmed);
    t.assert_result(false);
    t.offer();
    t.confirm(1);
    t.confirm(0);
    t.assert_closed([TradeClosed::Completed; 2]);
    t.assert_result(true);
    // And another one.
    t.open();
}

#[test]
fn both_cross_the_border_while_they_trade() {
    for delay in 0..4 {
        // Both on the core of area 0 at first.
        let mut t = Traders::at([198.0, 199.0]);
        t.realm.keeper_delay = delay;
        t.realm.run(5);
        let [target, from] = [t.realm.clients[1].me, t.realm.clients[0].me];
        t.ask(0, TradeRequest::Invite { target });
        t.realm.run(10);
        t.ask(1, TradeRequest::Accept { from });
        for side in 0..2 {
            t.realm.walk(side, [1.0, 0.0]);
        }
        let mut n = 0u32;
        // What they do on the way arrives at any moment of the crossing.
        while t.realm.clients[0].position.x < 226.0 {
            n += 1;
            if n.is_multiple_of(5) {
                let gold = u64::from(n);
                let offer = TradeRequest::SetOffer {
                    items: vec![],
                    gold,
                };
                let side = (n / 5 % 2) as usize;
                t.realm.game(side, GameRequest::Trade(offer));
            }
            t.realm.run(1);
        }
        for side in 0..2 {
            t.realm.walk(side, [0.0; 2]);
        }
        t.realm.run(30);
        assert_eq!((t.realm.owner(0), t.realm.owner(1)), ((1, 2), (1, 2)));
        for side in 0..2 {
            let events = trades(&t.realm, side);
            let ends = |e: &TradeEvent| matches!(e, TradeEvent::Closed { .. });
            assert!(!events.iter().any(ends), "{delay}: {events:?}");
        }
        t.offer();
        t.realm.run(20);
        t.confirm(0);
        t.realm.run(20);
        t.confirm(1);
        t.realm.run(20);
        t.assert_closed([TradeClosed::Completed; 2]);
        t.assert_result(true);
    }
}

#[test]
fn what_ends_a_trade_across_a_border() {
    type End = fn(&mut Traders);
    use TradeClosed::*;
    let ends: [(End, [Option<TradeClosed>; 2]); 4] = [
        (
            |t| t.ask(1, TradeRequest::Cancel),
            [Some(Cancelled), Some(Cancelled)],
        ),
        // They walk away from each other.
        (
            |t| {
                t.realm.walk(1, [1.0, 0.0]);
                t.realm.run(40);
                t.realm.walk(1, [0.0; 2]);
                t.realm.run(5);
            },
            [Some(TooFar), Some(TooFar)],
        ),
        // The connection of one is gone.
        (
            |t| {
                t.realm.link(1, |character, session| {
                    core_service::sim::FromLink::Detach { character, session }
                });
                t.realm.run(5);
            },
            [Some(PartnerLeft), None],
        ),
        // Its core dies.
        (
            |t| {
                t.realm.kill(1);
                t.realm.forget_core(1);
                t.realm.clients.truncate(1);
                t.realm.run(5);
            },
            [Some(PartnerLeft), None],
        ),
    ];
    for (n, (end, reasons)) in ends.into_iter().enumerate() {
        let mut t = Traders::new();
        t.open();
        t.offer();
        t.confirm(0);
        end(&mut t);
        for (side, reason) in reasons.into_iter().enumerate() {
            if let Some(reason) = reason {
                assert_eq!(t.last(side), TradeEvent::Closed { reason }, "{n}");
            }
        }
        for row in t.realm.db.characters.values() {
            let has = &row.possessions;
            assert_eq!((has.gold, has.items.len()), (100, 1), "{n}");
        }
    }
}

/// It dies when both have confirmed: before the exchange is written, or after it and before
/// anybody hears of it.
#[test]
fn the_keeper_dies_during_the_exchange() {
    for (ticks, done) in [(1, false), (6, true)] {
        let mut t = Traders::new();
        t.open();
        t.offer();
        t.confirm(0);
        t.realm.keeper_delay = 4;
        let version = t.view(1).version;
        let confirm = GameRequest::Trade(TradeRequest::Confirm { version });
        t.realm.game(1, confirm);
        t.realm.run(ticks);
        t.realm.stop_keeper();
        t.realm.run(20);
        t.realm.keeper_delay = 0;
        t.realm.start_keeper();
        t.realm.run(5);
        t.assert_result(done);
        // Whatever was written, nobody waits for ever.
        for side in 0..2 {
            let last = t.last(side);
            let over = matches!(last, TradeEvent::Closed { .. })
                || last
                    == TradeEvent::Rejected {
                        reason: TradeError::WrongState,
                    };
            assert!(over, "{done} {side}: {last:?}");
        }
        t.open();
    }
}

// ----------------------------------------------------------------- loot ---

/// Kills the wolf behind the border from this side. Returns the hunter.
fn hunt(realm: &mut Realm) -> usize {
    let hunter = realm.enter(198.0, 100.0);
    kill_wolf(realm, hunter);
    hunter
}

fn kill_wolf(realm: &mut Realm, hunter: usize) {
    realm.run(3);
    let wolf = realm.clients[hunter].monster().unwrap();
    realm.game(hunter, GameRequest::StartAttack { target: wolf });
    while realm.clients[hunter].loot().is_none() {
        realm.run(1);
    }
    assert_eq!(realm.owner(hunter).0, 0);
}

fn pick_up(realm: &mut Realm, hunter: usize) {
    let drop = realm.clients[hunter].loot().unwrap();
    realm.game(hunter, GameRequest::PickUp { drop });
}

fn rejected(realm: &Realm, client: usize, wanted: ActionError) -> bool {
    let events = &realm.clients[client].events;
    events
        .iter()
        .any(|e| matches!(e, GameEvent::ActionRejected { reason, .. } if *reason == wanted))
}

#[test]
fn a_drop_stays_with_its_core_until_it_is_an_item() {
    let mut realm = Realm::new(loot_world([200.4, 100.0]), &[0, 1]);
    let hunter = hunt(&mut realm);
    realm.keeper_delay = 6;
    pick_up(&mut realm, hunter);
    // Impatient.
    pick_up(&mut realm, hunter);
    realm.run(8);
    assert!(
        realm.clients[hunter].loot().is_some(),
        "nothing before it is written"
    );
    assert!(realm.clients[hunter].items.is_empty());
    realm.run(20);
    assert!(realm.clients[hunter].loot().is_none());
    assert_eq!(realm.clients[hunter].items.len(), 1);
    assert_eq!(realm.clients[hunter].gold, 7);
    realm.assert_told();
}

#[test]
fn a_drop_that_does_not_fit_is_there_for_later() {
    let mut realm = Realm::new(loot_world([200.4, 100.0]), &[0, 1]);
    let (hunter, sword) = enter_rich(&mut realm, 198.0, 0);
    let character = realm.clients[hunter].character;
    let op = ItemRequest::Destroy { item: sword };
    // Full before the keeper reads it: it forgets everybody and starts again.
    realm.stop_keeper();
    let pelts = (1..30).map(|slot| Item {
        id: Uuid::new_v4(),
        template: item("wolf_pelt"),
        place: Place::Bag(slot),
        quantity: 1,
    });
    realm.db.get(character).possessions.items.extend(pelts);
    realm.start_keeper();
    kill_wolf(&mut realm, hunter);
    assert_eq!(realm.clients[hunter].items.len(), 30);
    pick_up(&mut realm, hunter);
    realm.run(8);
    assert!(rejected(&realm, hunter, ActionError::BagFull));
    assert!(realm.clients[hunter].loot().is_some());
    realm.game(hunter, GameRequest::Item { req: 1, op });
    realm.run(3);
    pick_up(&mut realm, hunter);
    realm.run(8);
    assert!(realm.clients[hunter].loot().is_none());
    realm.assert_told();
}

// ------------------------------------------------------------- failures ---

/// Without the keeper the world goes on; whoever wants something with items is told after a
/// while that it did not work, and then it is not done later either.
#[test]
fn the_world_goes_on_without_the_keeper() {
    let mut realm = Realm::new(loot_world([200.4, 100.0]), &[0, 1]);
    let (rich, sword) = enter_rich(&mut realm, 190.0, 100);
    realm.run(3);
    let hunter = hunt(&mut realm);
    realm.run(5);
    let gold = realm.clients[hunter].gold;
    realm.stop_keeper();
    let equip = ItemRequest::Equip { item: sword };
    realm.game(rich, GameRequest::Item { req: 1, op: equip });
    pick_up(&mut realm, hunter);
    realm.walk(rich, [0.0, 1.0]);
    let from = realm.clients[rich].position.z;
    realm.run(100);
    assert!(realm.clients[rich].position.z > from + 25.0);
    assert!(realm.clients[rich].longest_gap <= 4);
    realm.run(100);
    let failed = GameEvent::ItemResult {
        req: 1,
        result: Err(ItemError::Failed),
    };
    assert!(realm.clients[rich].events.contains(&failed));
    assert!(rejected(&realm, hunter, ActionError::Busy));
    assert!(realm.clients[hunter].loot().is_some());

    realm.start_keeper();
    realm.run(10);
    assert_eq!(realm.clients[hunter].gold, gold);
    assert!(realm.clients[hunter].items.is_empty());
    realm.assert_told();
    pick_up(&mut realm, hunter);
    let equip = ItemRequest::Equip { item: sword };
    realm.game(rich, GameRequest::Item { req: 2, op: equip });
    realm.run(8);
    let worked = GameEvent::ItemResult {
        req: 2,
        result: Ok(()),
    };
    assert!(realm.clients[rich].events.contains(&worked));
    assert_eq!(realm.clients[hunter].items.len(), 1);
    realm.assert_told();
}

/// The database of the keeper is gone for a while, for everybody.
#[test]
fn what_cannot_be_written_did_not_happen() {
    let mut realm = Realm::new(loot_world([200.4, 100.0]), &[0, 1]);
    let hunter = hunt(&mut realm);
    realm.run(5);
    realm.database_is_down = true;
    pick_up(&mut realm, hunter);
    realm.run(20);
    assert!(realm.clients[hunter].loot().is_some());
    assert!(realm.clients[hunter].items.is_empty());
    realm.database_is_down = false;
    realm.run(10);
    pick_up(&mut realm, hunter);
    realm.run(10);
    assert!(realm.clients[hunter].loot().is_none());
    assert_eq!(realm.clients[hunter].items.len(), 1);
    realm.assert_told();
}

/// Players who fight, pick up, sort their bags and cross borders, with a keeper that is slow,
/// disappears and starts again: they always end up with what they were told.
#[test]
fn told_and_written_never_part() {
    for round in 0..12 {
        let monsters = (0..20u8).map(|n| {
            let x = 170.0 + f32::from(n % 10) * 6.0;
            let z = if n < 10 { 99.0 } else { 101.0 };
            spawner("wolf", [x, z])
        });
        let mut data = loot_world([0.0; 2]);
        let map = data.maps.by_key_mut("world").unwrap();
        map.spawner = monsters.collect();
        // One blow is enough, so that there is a lot to pick up.
        data.monsters.by_key_mut("wolf").unwrap().max_hp = 1;
        data.game.player.max_hp = 1_000_000;
        let mut realm = Realm::new(data, &[0, 1]);
        let mut swords = Vec::new();
        for n in 0..6u8 {
            let (client, sword) = enter_rich(&mut realm, 180.0 + f32::from(n) * 8.0, 100);
            assert_eq!(client, usize::from(n));
            swords.push(sword);
        }
        realm.keeper_delay = round % 6;
        for n in 0..3600u32 {
            // They fight for a while, and then all go to the other side: nobody is handed over in
            // a fight.
            let travels = n % 600 >= 250;
            for (client, sword) in swords.iter().enumerate() {
                if travels {
                    if n % 600 == 250 {
                        realm.game(client, GameRequest::StopAttack);
                    }
                    let to = if n / 600 % 2 == 0 { 245.0 } else { 155.0 };
                    let way: f32 = to - realm.clients[client].position.x;
                    let dir = if way.abs() < 1.0 { 0.0 } else { way.signum() };
                    realm.walk(client, [dir, 0.0]);
                }
                let of = &realm.clients[client];
                let near = |wanted: bool| {
                    let me = of.position;
                    let mut seen: Vec<_> = of.seen.iter().collect();
                    seen.retain(|(_, (kind, _))| match kind {
                        protocol::EntityKind::Loot { yours, .. } => wanted && *yours,
                        protocol::EntityKind::Monster { .. } => !wanted,
                        _ => false,
                    });
                    let far = |at: &Vec3| collision::distance(*at, me);
                    seen.sort_by(|a, b| far(&a.1 .1).total_cmp(&far(&b.1 .1)));
                    seen.first().map(|(id, _)| **id)
                };
                let (drop, target) = (near(true), near(false));
                match fastrand::u32(0..40) {
                    0 if !travels => {
                        let there = of.position.x < 200.0;
                        realm.walk(client, [if there { 1.0 } else { -1.0 }, 0.0]);
                    }
                    1 if !travels => realm.walk(client, [0.0; 2]),
                    2..5 if !travels => {
                        if let Some(target) = target {
                            let to = of.seen[&target].1;
                            let me = of.position;
                            let far = collision::distance(to, me).max(0.1);
                            realm.walk(client, [(to.x - me.x) / far, (to.z - me.z) / far]);
                            realm.game(client, GameRequest::StartAttack { target });
                        }
                    }
                    5..9 => {
                        if let Some(drop) = drop {
                            realm.game(client, GameRequest::PickUp { drop });
                        }
                    }
                    9 => {
                        let op = ItemRequest::MoveInBag {
                            item: *sword,
                            to_slot: fastrand::u16(..30),
                        };
                        realm.game(client, GameRequest::Item { req: n, op });
                    }
                    _ => {}
                }
            }
            // In the middle of a fight, and of the crossings.
            match n % 700 {
                200 => realm.stop_keeper(),
                230 => realm.start_keeper(),
                _ => {}
            }
            realm.run(1);
        }
        for client in 0..6 {
            realm.walk(client, [0.0; 2]);
            realm.game(client, GameRequest::StopAttack);
        }
        realm.run(400);
        let gold: u64 = realm.clients.iter().map(|c| c.gold).sum();
        let items: usize = realm.clients.iter().map(|c| c.items.len()).sum();
        let crossed = realm.shared.lock().unwrap().hand_overs;
        println!("{gold} gold, {items} items, {crossed} hand-overs");
        assert!(
            gold > 900 && items > 15 && crossed > 5,
            "something happened"
        );
        realm.assert_told();
        assert_eq!(realm.refused, 0);
        for client in &realm.clients {
            assert!(client.dropped.is_none());
        }
    }
}
