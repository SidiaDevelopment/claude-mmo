//! Gold, stacks, the shop and trades through the real persistence code
//! against real PostgreSQL, with failures injected at every step. The
//! simulation is ticked by the test. Needs `DATABASE_URL`.

mod common;

use std::collections::{BTreeMap, HashMap};

use common::harness::*;
use common::stage::{near, DUMMY, MERCHANT, SACK};
use common::*;
use core_service::sim::Control;
use core_service::store::{GoldChange, GoldReason, ItemChange, PgStore, Store, StoreError, Write};
use gamedata::GameData;
use protocol::{
    EnteredWorld, EntityId, EntityKind, GameEvent, GameRequest, ItemRequest, ItemView, ServerMsg,
    ShopError, ShopRequest, TradeClosed, TradeEvent, TradeRequest, Vec3,
};
use rpc::core::DropReason;
use rules::{Action, Change, Place, Reason};
use sqlx::PgPool;
use tokio::sync::oneshot;
use uuid::Uuid;

/// What a real client would believe, from the messages alone.
struct Client {
    character: Uuid,
    session: String,
    epoch: i64,
    me: EntityId,
    items: HashMap<Uuid, ItemView>,
    gold: u64,
    entities: BTreeMap<EntityId, EntityKind>,
    /// Version of the open trade.
    trade: Option<u32>,
    invited_by: Option<EntityId>,
    events: Vec<GameEvent>,
    dropped: Option<DropReason>,
}

struct World {
    h: Harness,
    store: TestStore,
    pool: PgPool,
}

fn data() -> GameData {
    let mut data = GameData::load(data_dir()).unwrap();
    data.maps
        .retain(|map| map.key == "arena" || map.key == "haven");
    data.game.world.loot_lifetime_secs = 100_000;
    data
}

impl Client {
    fn enter(&mut self, w: EnteredWorld) {
        self.me = w.you;
        self.items = w.items.into_iter().map(|i| (i.id, i)).collect();
        self.gold = w.stats.gold;
        self.entities.clear();
        (self.trade, self.invited_by) = (None, None);
    }

    fn receive(&mut self, event: GameEvent) {
        match &event {
            GameEvent::Spawn(s) => drop(self.entities.insert(s.id, s.kind.clone())),
            GameEvent::Despawn { id } => drop(self.entities.remove(id)),
            GameEvent::Stats(s) => self.gold = s.gold,
            GameEvent::InventoryChanged { upserts, removed } => {
                self.items.retain(|id, _| !removed.contains(id));
                self.items.extend(upserts.iter().map(|i| (i.id, i.clone())));
            }
            GameEvent::Trade(event) => match event {
                TradeEvent::Invited { from, .. } => self.invited_by = Some(*from),
                TradeEvent::Updated(view) => self.trade = Some(view.version),
                TradeEvent::Closed { .. } => (self.trade, self.invited_by) = (None, None),
                _ => {}
            },
            _ => {}
        }
        self.events.push(event);
    }

    fn find(&self, pick: impl Fn(&EntityKind) -> bool) -> Option<EntityId> {
        let mut found = self.entities.iter().filter(|(_, kind)| pick(kind));
        found.next().map(|(id, _)| *id)
    }

    fn loot(&self) -> Option<EntityId> {
        self.find(|k| matches!(k, EntityKind::Loot { yours: true, .. }))
    }

    fn merchant(&self) -> EntityId {
        self.find(|k| matches!(k, EntityKind::Npc { npc } if *npc == common::npc("merchant")))
            .expect("the merchant")
    }

    fn closed(&self) -> Option<TradeClosed> {
        self.events.iter().rev().find_map(|e| match e {
            GameEvent::Trade(TradeEvent::Closed { reason }) => Some(*reason),
            _ => None,
        })
    }
}

impl World {
    fn new(pool: &PgPool) -> Self {
        Self::with(pool, data())
    }

    fn with(pool: &PgPool, data: GameData) -> Self {
        let mut h = Harness::with_data(&data);
        h.open_link(1, 1_000_000);
        Self {
            h,
            store: TestStore::new(pool),
            pool: pool.clone(),
        }
    }

    async fn enter(&mut self, name: &str, at: Vec3, gold: i64) -> Client {
        let character = create_character(&self.pool, name, Vec3::default(), 0).await;
        place_on(&self.pool, character, "arena", at.x, at.z).await;
        if gold > 0 {
            give_gold(&self.pool, character, gold).await;
        }
        let mut client = Client {
            character,
            session: name.into(),
            epoch: 0,
            me: EntityId(0),
            items: HashMap::new(),
            gold: 0,
            entities: BTreeMap::new(),
            trade: None,
            invited_by: None,
            events: Vec::new(),
            dropped: None,
        };
        self.join(&mut client).await;
        client
    }

    /// What world and a gateway do to let a character in.
    async fn join(&mut self, client: &mut Client) {
        client.epoch = sqlx::query_scalar(
            "UPDATE characters SET owner_core = $2, owner_epoch = owner_epoch + 1 WHERE id = $1 RETURNING owner_epoch",
        )
        .bind(client.character)
        .bind(CORE_ID)
        .fetch_one(&self.pool)
        .await
        .unwrap();
        let (reply, mut answer) = oneshot::channel();
        let admit = Control::Admit {
            character: client.character,
            epoch: client.epoch,
            reply,
        };
        self.h.sim.handle_control(admit, self.h.now);
        self.h.run_jobs_on(&self.store).await;
        answer.try_recv().unwrap().unwrap();
        self.h
            .attach(1, &client.session, client.character, client.epoch);
        client.dropped = None;
    }

    async fn leave_and_join(&mut self, client: &mut Client) {
        self.h.detach(&client.session, client.character);
        let fault = *self.store.fault.lock().unwrap();
        // Writes under way meet the failure; the final save has to work.
        if fault != Fault::Fail {
            self.h.run_jobs_on(&self.store).await;
        }
        self.store.set(Fault::None);
        self.h.run_jobs_on(&self.store).await;
        self.join(client).await;
        self.store.set(fault);
    }

    async fn step(&mut self, clients: &mut [&mut Client]) {
        self.h.run_jobs_on(&self.store).await;
        self.h.tick();
        for event in self.h.events(1) {
            match event {
                Event::Message(s, msg) => {
                    let client = clients.iter_mut().find(|c| c.session == s);
                    match (client, msg) {
                        (Some(c), ServerMsg::EnteredWorld(w)) => c.enter(*w),
                        (Some(c), ServerMsg::Game(event)) => c.receive(event),
                        _ => {}
                    }
                }
                Event::Dropped(s, _, reason) => {
                    if let Some(c) = clients.iter_mut().find(|c| c.session == s) {
                        c.dropped = Some(reason);
                    }
                }
                Event::Move(..) | Event::Transferred(_) => {}
            }
        }
    }

    async fn steps(&mut self, count: usize, clients: &mut [&mut Client]) {
        for _ in 0..count {
            self.step(clients).await;
        }
    }

    fn request(&mut self, client: &Client, request: GameRequest) {
        self.h.game(client.character, &client.session, request);
    }

    fn trade(&mut self, client: &Client, request: TradeRequest) {
        self.request(client, GameRequest::Trade(request));
    }

    /// Memory, client and database agree, and the audit is consistent.
    async fn assert_consistent(&self, clients: &[&Client]) {
        for client in clients {
            let rows = stack_rows(&self.pool, client.character).await;
            let inventory = self.h.sim.inventory(client.character).expect("loaded");
            let memory: HashMap<_, _> = inventory
                .items()
                .map(|i| (i.id, (item_key(i.template), i.place, i.quantity)))
                .collect();
            assert_eq!(memory, rows, "memory of {}", client.session);
            let believed: HashMap<_, _> = client
                .items
                .iter()
                .map(|(id, v)| (*id, (item_key(v.template), place(v), v.quantity)))
                .collect();
            assert_eq!(believed, rows, "what {} was told", client.session);
            let gold = gold_of(&self.pool, client.character).await as u64;
            let memory = self.h.sim.gold(client.character);
            assert_eq!((memory, client.gold), (Some(gold), gold));
        }
        assert_audit_clean(&self.pool).await;
    }
}

fn place(view: &ItemView) -> Place {
    match view.location {
        protocol::ItemLocation::Bag => Place::Bag(view.slot),
        protocol::ItemLocation::Equipped => Place::Equipped(view.slot),
    }
}

fn buy(npc: EntityId, item: &str, quantity: u16) -> ShopRequest {
    ShopRequest::Buy {
        npc,
        item: common::item(item),
        quantity,
    }
}

/// Failures and whether the write happens nevertheless.
const FAULTS: [(Fault, bool); 4] = [
    (Fault::None, true),
    (Fault::Fail, false),
    (Fault::LoseAnswer, true),
    (Fault::LoseWrite, false),
];

#[sqlx::test(migrations = "../../migrations")]
async fn shopping_with_every_failure(pool: PgPool) {
    let mut world = World::new(&pool);
    let mut c = world.enter("Alice", near(MERCHANT, 2.0), 100).await;
    world.step(&mut [&mut c]).await;
    let mut gold = 100i64;
    for (fault, written) in FAULTS {
        for request in ["buy", "sell"] {
            c.events.clear();
            let npc = c.merchant();
            let op = match request {
                "buy" => buy(npc, "health_potion", 1),
                _ => ShopRequest::Sell {
                    npc,
                    item: *c.items.keys().next().expect("a potion"),
                    quantity: 1,
                },
            };
            world.store.set(fault);
            world.request(&c, GameRequest::Shop { req: 5, op });
            world.steps(3, &mut [&mut c]).await;
            // `Fail` also breaks reading back, but nothing has to be read.
            world.store.set(Fault::None);
            world.steps(3, &mut [&mut c]).await;
            let result = if written {
                gold += if request == "buy" { -10 } else { 2 };
                Ok(())
            } else {
                Err(ShopError::Failed)
            };
            let answer = GameEvent::ShopResult { req: 5, result };
            let answers = c.events.iter().filter(|e| **e == answer).count();
            assert_eq!(answers, 1, "{fault:?} {request}: {:?}", c.events);
            assert_eq!(c.gold as i64, gold, "{fault:?} {request}");
            world.assert_consistent(&[&c]).await;
        }
        if fault == Fault::None {
            // Something to sell when buying fails.
            let op = buy(c.merchant(), "health_potion", 1);
            world.request(&c, GameRequest::Shop { req: 6, op });
            world.steps(2, &mut [&mut c]).await;
            gold -= 10;
        }
    }
}

/// The answer is lost, and the player leaves before the core knows better.
#[sqlx::test(migrations = "../../migrations")]
async fn leaving_with_an_unknown_outcome(pool: PgPool) {
    let mut world = World::new(&pool);
    let mut c = world.enter("Alice", near(MERCHANT, 2.0), 100).await;
    world.step(&mut [&mut c]).await;
    for (fault, gold) in [(Fault::LoseAnswer, 90), (Fault::LoseWrite, 90)] {
        world.store.set(fault);
        let op = buy(c.merchant(), "health_potion", 1);
        world.request(&c, GameRequest::Shop { req: 5, op });
        world.leave_and_join(&mut c).await;
        world.store.set(Fault::None);
        world.steps(2, &mut [&mut c]).await;
        assert_eq!((c.gold, c.items.len()), (gold, 1));
        world.assert_consistent(&[&c]).await;
    }
}

/// Gold is earned without a request, so it must arrive without another one:
/// once, whatever fails.
#[sqlx::test(migrations = "../../migrations")]
async fn earned_gold_arrives_exactly_once(pool: PgPool) {
    let mut world = World::new(&pool);
    let mut c = world.enter("Alice", near(SACK, 2.0), 0).await;
    world.step(&mut [&mut c]).await;
    let faults = [
        Fault::None,
        Fault::Fail,
        Fault::LoseAnswer,
        Fault::LoseOneWrite,
    ];
    for (round, fault) in faults.into_iter().enumerate() {
        c.events.clear();
        world.store.set(fault);
        let killed = |c: &Client| c.events.iter().any(|e| matches!(e, GameEvent::Died { .. }));
        while !killed(&c) {
            if let Some(target) = c.find(|k| matches!(k, EntityKind::Monster { .. })) {
                world.request(&c, GameRequest::StartAttack { target });
            }
            world.step(&mut [&mut c]).await;
        }
        world.steps(3, &mut [&mut c]).await;
        world.store.set(Fault::None);
        world.steps(150, &mut [&mut c]).await;
        let looted = GameEvent::GoldLooted { amount: 5 };
        let told = c.events.iter().filter(|e| **e == looted).count();
        assert_eq!(told, 1, "{fault:?}");
        assert_eq!(c.gold, 5 * (round as u64 + 1));
        world.assert_consistent(&[&c]).await;
    }
}

/// Loot that goes completely onto existing stacks creates no item, so only
/// the operation id protects the drop from being picked up twice.
#[sqlx::test(migrations = "../../migrations")]
async fn a_merged_drop_is_never_paid_twice(pool: PgPool) {
    let mut world = World::new(&pool);
    let mut c = world.enter("Alice", near(SACK, 2.0), 0).await;
    let stack = give_stack(&pool, c.character, "herb", Place::Bag(3), 2).await;
    world.leave_and_join(&mut c).await;
    world.step(&mut [&mut c]).await;
    while c.loot().is_none() {
        if let Some(target) = c.find(|k| matches!(k, EntityKind::Monster { .. })) {
            world.request(&c, GameRequest::StartAttack { target });
        }
        world.step(&mut [&mut c]).await;
    }
    let drop = c.loot().unwrap();
    // The gold of the kill is written first.
    world.steps(2, &mut [&mut c]).await;
    // Written, but the answer is lost and the player leaves: nobody here
    // knows, and the drop is still on the ground.
    world.store.set(Fault::LoseAnswer);
    world.request(&c, GameRequest::PickUp { drop });
    world.leave_and_join(&mut c).await;
    world.store.set(Fault::None);
    world.steps(2, &mut [&mut c]).await;
    assert_eq!(c.items[&stack].quantity, 3);
    assert_eq!(c.loot(), Some(drop));
    for _ in 0..2 {
        world.request(&c, GameRequest::PickUp { drop });
        world.steps(3, &mut [&mut c]).await;
    }
    assert_eq!(c.items[&stack].quantity, 3, "not once more");
    assert_eq!(c.loot(), None, "and the drop is gone");
    world.assert_consistent(&[&c]).await;
}

// ---------------------------------------------------------------- trades ---

/// Alice gives 10 of her potions' stack and 30 gold for Bob's sword.
struct Trading {
    world: World,
    a: Client,
    b: Client,
    potions: Uuid,
    bobs: Uuid,
    sword: Uuid,
}

impl Trading {
    async fn new(pool: &PgPool) -> Self {
        Self::of(pool, "Alice", "Bob").await
    }

    async fn of(pool: &PgPool, alice: &str, bob: &str) -> Self {
        let mut world = World::new(pool);
        let mut a = world.enter(alice, near(MERCHANT, 2.0), 100).await;
        let mut b = world.enter(bob, near(MERCHANT, 4.0), 50).await;
        let potions = give_stack(pool, a.character, "health_potion", Place::Bag(0), 10).await;
        // The traded potions go onto this stack, and the rest beside it.
        let bobs = give_stack(pool, b.character, "health_potion", Place::Bag(1), 15).await;
        let sword = give_item(pool, b.character, "iron_sword", Place::Bag(0)).await;
        world.leave_and_join(&mut a).await;
        world.leave_and_join(&mut b).await;
        world.steps(2, &mut [&mut a, &mut b]).await;
        Self {
            world,
            a,
            b,
            potions,
            bobs,
            sword,
        }
    }

    async fn steps(&mut self, count: usize) {
        let clients = &mut [&mut self.a, &mut self.b];
        self.world.steps(count, clients).await;
    }

    /// Everything up to Bob's confirmation, which is sent but not handled by
    /// the database yet.
    async fn confirm(&mut self) {
        let target = self.b.me;
        self.world.trade(&self.a, TradeRequest::Invite { target });
        let from = self.a.me;
        self.world.trade(&self.b, TradeRequest::Accept { from });
        for (client, items, gold) in [
            (&self.a, vec![self.potions], 30),
            (&self.b, vec![self.sword], 0),
        ] {
            let offer = TradeRequest::SetOffer { items, gold };
            self.world.trade(client, offer);
        }
        self.steps(1).await;
        let version = self.a.trade.expect("an open trade");
        for client in [&self.a, &self.b] {
            self.world.trade(client, TradeRequest::Confirm { version });
        }
    }

    /// All of it or nothing, for both, in the database.
    async fn assert_all_or_nothing(&self, traded: bool) {
        let pool = &self.world.pool;
        let a = stack_rows(pool, self.a.character).await;
        let b = stack_rows(pool, self.b.character).await;
        let units = |rows: &HashMap<Uuid, (String, Place, u16)>| -> u16 {
            let potions = rows.values().filter(|r| r.0 == "health_potion");
            potions.map(|r| r.2).sum()
        };
        let gold = (
            gold_of(pool, self.a.character).await,
            gold_of(pool, self.b.character).await,
        );
        let state = (
            units(&a),
            units(&b),
            a.contains_key(&self.sword),
            b.contains_key(&self.sword),
            gold,
        );
        if traded {
            assert_eq!(state, (0, 25, true, false, (70, 80)));
            assert_eq!(b[&self.bobs].2, 20);
        } else {
            assert_eq!(state, (10, 15, false, true, (100, 50)));
        }
        assert_audit_clean(pool).await;
    }
}

#[sqlx::test(migrations = "../../migrations")]
async fn a_trade_with_every_failure_is_all_or_nothing(pool: PgPool) {
    for (n, (fault, written)) in FAULTS.into_iter().enumerate() {
        let mut t = Trading::of(&pool, &format!("Alice{n}"), &format!("Bob{n}")).await;
        t.confirm().await;
        t.world.store.set(fault);
        t.steps(2).await;
        t.world.store.set(Fault::None);
        t.steps(20).await;
        let reason = if written {
            TradeClosed::Completed
        } else {
            TradeClosed::Failed
        };
        assert_eq!(
            (t.a.closed(), t.b.closed()),
            (Some(reason), Some(reason)),
            "{fault:?}"
        );
        t.assert_all_or_nothing(written).await;
        t.world.assert_consistent(&[&t.a, &t.b]).await;
    }
}

/// One of the two is owned by somebody else when the trade is completed.
#[sqlx::test(migrations = "../../migrations")]
async fn a_fenced_out_partner_stops_the_trade(pool: PgPool) {
    let mut t = Trading::new(&pool).await;
    t.confirm().await;
    sqlx::query(
        "UPDATE characters SET owner_core = 'other', owner_epoch = owner_epoch + 1 WHERE id = $1",
    )
    .bind(t.b.character)
    .execute(&pool)
    .await
    .unwrap();
    t.steps(5).await;
    assert_eq!(t.b.dropped, Some(DropReason::NotOwner));
    assert_eq!(t.a.closed(), Some(TradeClosed::Failed));
    t.assert_all_or_nothing(false).await;
    t.world.assert_consistent(&[&t.a]).await;
}

/// Both leave while the trade is being written and its answer gets lost.
#[sqlx::test(migrations = "../../migrations")]
async fn leaving_during_a_trade_shows_the_truth_afterwards(pool: PgPool) {
    let mut t = Trading::new(&pool).await;
    t.confirm().await;
    t.world.store.set(Fault::LoseAnswer);
    let Trading { world, a, b, .. } = &mut t;
    world.h.detach("Alice", a.character);
    world.leave_and_join(b).await;
    world.store.set(Fault::None);
    world.h.run_jobs_on(&world.store).await;
    world.join(a).await;
    t.steps(3).await;
    t.world.assert_consistent(&[&t.a, &t.b]).await;
    // Leaving came after the confirmations, so it was being written.
    t.assert_all_or_nothing(true).await;
}

// ----------------------------------------------------------------- store ---

fn gold(character: Uuid, delta: i64, balance_after: i64, reason: GoldReason) -> GoldChange {
    GoldChange {
        character,
        delta,
        balance_after,
        reason,
        counterparty: None,
    }
}

/// What the store refuses, it refuses completely.
#[sqlx::test(migrations = "../../migrations")]
async fn the_store_writes_everything_or_nothing(pool: PgPool) {
    let a = create_character(&pool, "Alice", Vec3::default(), 1).await;
    let b = create_character(&pool, "Bob", Vec3::default(), 1).await;
    give_gold(&pool, a, 100).await;
    let sword = give_item(&pool, a, "iron_sword", Place::Bag(0)).await;
    let store = PgStore::new(pool.clone(), CORE_ID);
    let give_sword = |quantity| ItemChange {
        owner: b,
        previous_owner: Some(a),
        change: Change {
            item: sword,
            template: item("iron_sword"),
            action: Action::Move {
                from: Place::Bag(0),
                to: Place::Bag(0),
                quantity,
            },
            reason: Reason::Trade,
        },
    };
    let good = Write {
        op: Uuid::new_v4(),
        owners: vec![(a, 1), (b, 1)],
        items: vec![give_sword(1)],
        gold: vec![
            GoldChange {
                counterparty: Some(b),
                ..gold(a, -40, 60, GoldReason::Trade)
            },
            GoldChange {
                counterparty: Some(a),
                ..gold(b, 40, 40, GoldReason::Trade)
            },
        ],
        progress: None,
    };
    let mut fenced = good.clone();
    fenced.owners[1].1 = 2;
    assert!(matches!(
        store.write(fenced).await,
        Err(StoreError::NotOwner)
    ));
    let mut wrong_quantity = good.clone();
    wrong_quantity.items = vec![give_sword(2)];
    let mut wrong_gold = good.clone();
    wrong_gold.gold[1].balance_after = 41;
    let mut stranger = good.clone();
    stranger.gold[1].character = Uuid::new_v4();
    for write in [wrong_quantity, wrong_gold, stranger] {
        let result = store.write(write).await;
        assert!(matches!(result, Err(StoreError::Uncertain(_))));
    }
    assert_eq!(gold_of(&pool, a).await, 100);
    assert!(item_rows(&pool, a).await.contains_key(&sword));
    assert_audit_clean(&pool).await;

    let truth = store.truth(a, 1, good.op).await.unwrap();
    assert!(!truth.written && truth.possessions.gold == 100);
    store.write(good.clone()).await.unwrap();
    let truth = store.truth(a, 1, good.op).await.unwrap();
    assert!(truth.written && truth.possessions.gold == 60 && truth.possessions.items.is_empty());
    let again = store.write(good).await;
    assert!(matches!(again, Err(StoreError::AlreadyWritten)));
    assert_audit_clean(&pool).await;
}

/// Trades of the same characters in both directions at once: the rows are
/// locked in one order, so they wait for each other but never deadlock.
#[sqlx::test(migrations = "../../migrations")]
async fn crossing_writes_do_not_deadlock(pool: PgPool) {
    let a = create_character(&pool, "Alice", Vec3::default(), 1).await;
    let b = create_character(&pool, "Bob", Vec3::default(), 1).await;
    give_gold(&pool, a, 1000).await;
    give_gold(&pool, b, 1000).await;
    let store = PgStore::new(pool.clone(), CORE_ID);
    let pay = |from: Uuid, to: Uuid| Write {
        op: Uuid::new_v4(),
        owners: vec![(from, 1), (to, 1)],
        items: vec![],
        gold: vec![
            GoldChange {
                counterparty: Some(to),
                ..gold(from, -1, 999, GoldReason::Trade)
            },
            GoldChange {
                counterparty: Some(from),
                ..gold(to, 1, 1001, GoldReason::Trade)
            },
        ],
        progress: None,
    };
    for _ in 0..30 {
        let (one, other) = tokio::join!(store.write(pay(a, b)), store.write(pay(b, a)));
        // The second one finds other balances than it expects.
        let written = [&one, &other].iter().filter(|r| r.is_ok()).count();
        assert_eq!(written, 1, "{one:?} {other:?}");
        let back = if one.is_ok() { (b, a) } else { (a, b) };
        let write = Write {
            gold: vec![
                GoldChange {
                    counterparty: Some(back.1),
                    ..gold(back.0, -1, 1000, GoldReason::Trade)
                },
                GoldChange {
                    counterparty: Some(back.0),
                    ..gold(back.1, 1, 1000, GoldReason::Trade)
                },
            ],
            ..pay(back.0, back.1)
        };
        store.write(write).await.unwrap();
    }
    assert_audit_clean(&pool).await;
}

// ---------------------------------------------------------------- random ---

fn random_request(random: &mut fastrand::Rng, client: &Client, others: &[EntityId]) -> GameRequest {
    let items: Vec<Uuid> = client.items.keys().copied().collect();
    let any = Uuid::from_u128(random.u128(..));
    let item = random.choice(&items).copied().unwrap_or(any);
    let quantity = random.u16(0..6);
    let npc = client.merchant();
    let other = *random.choice(others).unwrap();
    let req = random.u32(..);
    match random.u8(..24) {
        0..=2 => match client.loot() {
            Some(drop) => GameRequest::PickUp { drop },
            None => GameRequest::StopAttack,
        },
        3 => {
            let to_slot = random.u16(..31);
            let op = ItemRequest::MoveInBag { item, to_slot };
            GameRequest::Item { req, op }
        }
        4 => {
            let op = ItemRequest::Equip { item };
            GameRequest::Item { req, op }
        }
        5 => {
            let op = ItemRequest::Unequip { item };
            GameRequest::Item { req, op }
        }
        6 => {
            let op = ItemRequest::Use { item };
            GameRequest::Item { req, op }
        }
        7 if random.bool() => {
            let op = ItemRequest::Destroy { item };
            GameRequest::Item { req, op }
        }
        7..=8 => {
            let sold = ["health_potion", "mana_potion", "leather_cap", "relic"];
            let op = buy(npc, random.choice(sold).unwrap(), quantity);
            GameRequest::Shop { req, op }
        }
        9 => {
            let op = ShopRequest::Sell {
                npc,
                item,
                quantity,
            };
            GameRequest::Shop { req, op }
        }
        10..=11 => GameRequest::Trade(TradeRequest::Invite { target: other }),
        12..=15 => match (client.invited_by, client.trade) {
            (Some(from), None) => GameRequest::Trade(TradeRequest::Accept { from }),
            _ => GameRequest::StopAttack,
        },
        16..=18 => {
            let count = random.usize(..3).min(items.len());
            let items = random.choose_multiple(items.iter().copied(), count);
            let gold = random.u64(..20);
            GameRequest::Trade(TradeRequest::SetOffer { items, gold })
        }
        19..=22 => {
            let version = client.trade.unwrap_or(0);
            GameRequest::Trade(TradeRequest::Confirm { version })
        }
        _ if random.u8(..4) == 0 => GameRequest::Trade(TradeRequest::Cancel),
        _ => GameRequest::StopAttack,
    }
}

/// Players trade, loot, shop, use and move items, die and leave at random
/// moments, while the database fails in every way it can. Whatever happens,
/// memory, clients and database agree in the end, and every item and coin is
/// accounted for by an audited source.
#[sqlx::test(migrations = "../../migrations")]
async fn a_random_economy_conserves_everything(pool: PgPool) {
    let seed = fastrand::u64(..);
    println!("seed {seed}");
    let mut random = fastrand::Rng::with_seed(seed);
    let mut data = data();
    // Everything in one place, and a monster that kills now and then.
    let arena = data.maps.by_key_mut("arena").unwrap();
    for spawner in &mut arena.spawner {
        if spawner.monster == common::monster("sack") {
            spawner.center = [MERCHANT.x + 2.0, MERCHANT.z - 1.5];
        }
        if spawner.monster == common::monster("ogre") {
            spawner.center = [MERCHANT.x + 3.0, MERCHANT.z - 3.0];
        }
    }
    arena.spawn = [MERCHANT.x + 2.0, MERCHANT.z];
    arena.spawn_radius = 0.5;
    let ogre = data.monsters.by_key_mut("ogre").unwrap();
    (ogre.attack, ogre.attack_interval_ms) = (15, 1000);
    data.game.economy.potion_cooldown_ms = 500;
    let mut world = World::with(&pool, data);
    let mut clients = Vec::new();
    for (n, name) in ["Alice", "Bob", "Carol", "Dave"].into_iter().enumerate() {
        let at = near(MERCHANT, 1.0 + n as f32 * 0.5);
        clients.push(world.enter(name, at, 200).await);
    }
    world
        .step(&mut clients.iter_mut().collect::<Vec<_>>())
        .await;
    let (mut completed, mut deaths) = (0, 0);
    for _round in 0..12 {
        for _ in 0..80 {
            world.store.set(match random.u8(..30) {
                0 => Fault::Fail,
                1..=2 => Fault::LoseAnswer,
                3..=4 => Fault::LoseWrite,
                _ => Fault::None,
            });
            let ids: Vec<EntityId> = clients.iter().map(|c| c.me).collect();
            for client in &clients {
                let sack = |k: &EntityKind| matches!(k, EntityKind::Monster { monster, .. } if *monster == common::monster("sack"));
                if let Some(target) = client.find(sack) {
                    world.request(client, GameRequest::StartAttack { target });
                }
                world.request(client, GameRequest::Respawn);
                for _ in 0..random.u8(..5) {
                    let request = random_request(&mut random, client, &ids);
                    world.request(client, request);
                }
            }
            if random.u8(..25) == 0 {
                let n = random.usize(..clients.len());
                world.leave_and_join(&mut clients[n]).await;
            }
            world
                .step(&mut clients.iter_mut().collect::<Vec<_>>())
                .await;
        }
        world.store.set(Fault::None);
        for client in &clients {
            world.trade(client, TradeRequest::Cancel);
        }
        // The operations that failed are read again after up to 5 s.
        for _ in 0..220 {
            world
                .step(&mut clients.iter_mut().collect::<Vec<_>>())
                .await;
        }
        for client in &mut clients {
            assert_eq!(client.dropped, None);
            for event in client.events.drain(..) {
                match event {
                    GameEvent::Trade(TradeEvent::Closed {
                        reason: TradeClosed::Completed,
                    }) => completed += 1,
                    GameEvent::Died { id, .. } if id == client.me => deaths += 1,
                    _ => {}
                }
            }
        }
        world
            .assert_consistent(&clients.iter().collect::<Vec<_>>())
            .await;
        assert_conserved(&pool).await;
    }
    let reasons: Vec<(String, String, i64)> = sqlx::query_as(
        "SELECT action, reason, count(*) FROM item_audit GROUP BY 1, 2
         UNION ALL SELECT 'gold', reason, count(*) FROM gold_audit GROUP BY 2 ORDER BY 1, 2",
    )
    .fetch_all(&pool)
    .await
    .unwrap();
    println!("{completed} completed sides, {deaths} deaths, {reasons:?}");
    let seen = |action: &str, reason: &str| reasons.iter().any(|r| r.0 == action && r.1 == reason);
    assert!(completed > 0 && seen("move", "trade") && seen("gold", "trade"));
    assert!(seen("gold", "shop_buy") && seen("gold", "shop_sell") && seen("gold", "loot"));
    assert!(seen("adjust", "loot") && seen("adjust", "shop_buy"));
}

/// Units per kind of item, and gold, by who made and who destroyed them.
/// Trades and moves must neither make nor destroy anything.
async fn assert_conserved(pool: &PgPool) {
    let changed: Vec<(i32, Uuid, i64)> = sqlx::query_as(
        "WITH units AS (
             SELECT a.op_id, a.template_id, a.reason,
                    CASE a.action
                        WHEN 'mint' THEN a.quantity
                        WHEN 'destroy' THEN -a.quantity
                        WHEN 'adjust' THEN a.quantity - (
                            SELECT p.quantity FROM item_audit p
                            WHERE p.item_id = a.item_id AND p.seq < a.seq ORDER BY p.seq DESC LIMIT 1)
                        ELSE 0
                    END AS change
             FROM item_audit a)
         SELECT template_id, op_id, sum(change)::BIGINT FROM units
         WHERE reason IN ('trade', 'merge', 'rearrange', 'equip', 'unequip')
         GROUP BY 1, 2 HAVING sum(change) <> 0",
    )
    .fetch_all(pool)
    .await
    .unwrap();
    assert!(
        changed.is_empty(),
        "units appeared or vanished: {changed:?}"
    );
    let (trades, balances, sources): (i64, i64, i64) = sqlx::query_as(
        "SELECT coalesce((SELECT sum(delta) FROM gold_audit WHERE reason = 'trade'), 0)::BIGINT,
                (SELECT sum(gold) FROM characters)::BIGINT,
                (SELECT sum(delta) FROM gold_audit WHERE reason <> 'trade')::BIGINT",
    )
    .fetch_one(pool)
    .await
    .unwrap();
    assert_eq!((trades, balances), (0, sources));
}

#[sqlx::test(migrations = "../../migrations")]
async fn level_mana_and_experience_are_saved(pool: PgPool) {
    let mut world = World::new(&pool);
    let mut c = world.enter("Alice", near(DUMMY, 2.0), 0).await;
    world.h.detach("Alice", c.character);
    world.h.run_jobs_on(&world.store).await;
    sqlx::query("UPDATE characters SET xp = 330")
        .execute(&pool)
        .await
        .unwrap();
    world.join(&mut c).await;
    world.step(&mut [&mut c]).await;
    let target = c.find(|k| matches!(k, EntityKind::Monster { .. })).unwrap();
    let skill = skill("power_strike");
    let target = Some(target);
    world.request(&c, GameRequest::UseSkill { skill, target });
    world.h.detach("Alice", c.character);
    world.h.run_jobs_on(&world.store).await;
    let row: (i32, i64, i32) = sqlx::query_as("SELECT level::INTEGER, xp, mana FROM characters")
        .fetch_one(&pool)
        .await
        .unwrap();
    // 330 is 10 into level 3, where the maximum is 66.
    assert_eq!((row.0, row.1), (3, 330));
    assert!(row.2 < 66 && row.2 > 0, "{row:?}");
}
