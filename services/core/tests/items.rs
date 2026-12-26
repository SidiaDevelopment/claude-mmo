//! Item operations through the real persistence code against real PostgreSQL,
//! with the simulation ticked by the test and failures injected in between.
//! Needs `DATABASE_URL`.

mod common;

use std::collections::{BTreeSet, HashMap};
use std::time::Duration;

use common::harness::*;
use common::*;
use core_service::sim::Control;
use core_service::store::{ItemChange, Store, StoreError, Write};
use gamedata::GameData;
use protocol::{
    ActionError, ActionKind, EntityId, EntityKind, GameEvent, GameRequest, ItemError, ItemLocation,
    ItemRequest, ItemView, ServerMsg,
};
use rpc::core::DropReason;
use rules::Place;
use sqlx::PgPool;
use tokio::sync::oneshot;
use uuid::Uuid;

struct World {
    h: Harness,
    store: TestStore,
    pool: PgPool,
}

struct Client {
    character: Uuid,
    session: String,
    epoch: i64,
    /// What a real client would believe, from the messages alone.
    items: HashMap<Uuid, ItemView>,
    drops: BTreeSet<EntityId>,
    monsters: BTreeSet<EntityId>,
    events: Vec<GameEvent>,
    dropped: Option<DropReason>,
}

fn data() -> GameData {
    let mut data = GameData::load(data_dir()).unwrap();
    data.maps
        .retain(|map| map.key == "arena" || map.key == "meadow");
    data.monsters.by_key_mut("dummy").unwrap().max_hp = 1;
    data.monsters.by_key_mut("dummy").unwrap().respawn_secs = 1;
    data.game.world.loot_lifetime_secs = 100_000;
    data
}

impl World {
    fn new(pool: &PgPool) -> Self {
        let mut h = Harness::with_data(&data());
        h.open_link(1, 1_000_000);
        Self {
            h,
            store: TestStore::new(pool),
            pool: pool.clone(),
        }
    }

    async fn enter(&mut self, name: &str) -> Client {
        let character = create_character(&self.pool, name, protocol::Vec3::default(), 0).await;
        place_on(&self.pool, character, "arena", -58.0, -60.0).await;
        let mut client = Client {
            character,
            session: name.into(),
            epoch: 0,
            items: HashMap::new(),
            drops: BTreeSet::new(),
            monsters: BTreeSet::new(),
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
        self.h.tick();
    }

    /// One tick, with the results of all jobs. Clients read their messages.
    async fn step(&mut self, clients: &mut [&mut Client]) {
        self.h.run_jobs_on(&self.store).await;
        self.h.tick();
        for event in self.h.events(1) {
            match event {
                Event::Message(s, msg) => {
                    if let Some(c) = clients.iter_mut().find(|c| c.session == s) {
                        c.receive(msg);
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

    fn request(&mut self, client: &Client, request: GameRequest) {
        self.h.game(client.character, &client.session, request);
    }

    fn item(&mut self, client: &Client, req: u32, op: ItemRequest) {
        self.request(client, GameRequest::Item { req, op });
    }

    /// Kills the dummy and returns a drop of the client.
    async fn hunt(&mut self, client: &mut Client) -> EntityId {
        loop {
            if let Some(target) = client.monsters.first().copied() {
                self.request(client, GameRequest::StartAttack { target });
            }
            self.step(&mut [client]).await;
            if let Some(drop) = client.drops.first() {
                return *drop;
            }
        }
    }

    /// Memory, client and database agree, and the audit is consistent.
    async fn assert_consistent(&self, client: &Client) {
        let rows = item_rows(&self.pool, client.character).await;
        let inventory = self.h.sim.inventory(client.character).unwrap();
        let memory: HashMap<_, _> = inventory
            .items()
            .map(|i| (i.id, (item_key(i.template), i.place)))
            .collect();
        assert_eq!(memory, rows);
        let believed: HashMap<_, _> = client
            .items
            .iter()
            .map(|(id, v)| (*id, (item_key(v.template), place(v))))
            .collect();
        assert_eq!(believed, rows);
        assert_audit_clean(&self.pool).await;
    }
}

fn place(view: &ItemView) -> Place {
    match view.location {
        ItemLocation::Bag => Place::Bag(view.slot),
        ItemLocation::Equipped => Place::Equipped(view.slot),
    }
}

impl Client {
    fn receive(&mut self, msg: ServerMsg) {
        match msg {
            ServerMsg::EnteredWorld(w) => {
                self.items = w.items.into_iter().map(|i| (i.id, i)).collect();
                self.drops.clear();
                self.monsters.clear();
            }
            ServerMsg::Game(event) => {
                match &event {
                    GameEvent::Spawn(s) => match s.kind {
                        EntityKind::Loot { yours: true, .. } => drop(self.drops.insert(s.id)),
                        EntityKind::Monster { .. } => drop(self.monsters.insert(s.id)),
                        _ => {}
                    },
                    GameEvent::Despawn { id } => {
                        self.drops.remove(id);
                        self.monsters.remove(id);
                    }
                    GameEvent::InventoryChanged { upserts, removed } => {
                        self.items.extend(upserts.iter().map(|i| (i.id, i.clone())));
                        self.items.retain(|id, _| !removed.contains(id));
                    }
                    _ => {}
                }
                self.events.push(event);
            }
            other => panic!("{other:?}"),
        }
    }

    fn result(&self, wanted: u32) -> Option<Result<(), ItemError>> {
        self.events.iter().find_map(|e| match e {
            GameEvent::ItemResult { req, result } if *req == wanted => Some(*result),
            _ => None,
        })
    }

    fn rejected(&self, reason: ActionError) -> bool {
        self.events.contains(&GameEvent::ActionRejected {
            action: ActionKind::PickUp,
            reason,
        })
    }
}

fn random_request(random: &mut fastrand::Rng, client: &Client) -> GameRequest {
    let items: Vec<Uuid> = client.items.keys().copied().collect();
    let item = random
        .choice(&items)
        .copied()
        .filter(|_| random.u8(..10) > 0)
        .unwrap_or(Uuid::from_u128(random.u128(..)));
    let to_slot = if random.u8(..10) == 0 {
        random.u16(..)
    } else {
        random.u16(..30)
    };
    let op = match random.u8(..10) {
        0..=3 => ItemRequest::MoveInBag { item, to_slot },
        4..=6 => ItemRequest::Equip { item },
        7..=8 => ItemRequest::Unequip { item },
        _ => ItemRequest::Destroy { item },
    };
    match random.u8(..10) {
        0..=3 => match random.choice(client.drops.iter()) {
            Some(drop) => GameRequest::PickUp { drop: *drop },
            None => GameRequest::StopAttack,
        },
        _ => GameRequest::Item {
            req: random.u32(..),
            op,
        },
    }
}

/// Random operations of three players, with a database that fails in every
/// way it can: refusing, losing answers, losing writes. Also leaving and
/// coming back in the middle of things.
#[sqlx::test(migrations = "../../migrations")]
async fn random_operations_and_failures_keep_items_consistent(pool: PgPool) {
    let seed = fastrand::u64(..);
    println!("seed {seed}");
    let mut random = fastrand::Rng::with_seed(seed);
    let mut world = World::new(&pool);
    let mut clients = Vec::new();
    for name in ["Alice", "Bob", "Carol"] {
        clients.push(world.enter(name).await);
    }
    for _round in 0..15 {
        for _ in 0..60 {
            let fault = match random.u8(..20) {
                0..=1 => Fault::Fail,
                2..=3 => Fault::LoseAnswer,
                4..=5 => Fault::LoseWrite,
                _ => Fault::None,
            };
            world.store.set(fault);
            for client in &mut clients {
                if let Some(target) = client.monsters.first().copied() {
                    world.request(client, GameRequest::StartAttack { target });
                }
                for _ in 0..random.u8(..4) {
                    let request = random_request(&mut random, client);
                    world.request(client, request);
                }
            }
            if random.u8(..12) == 0 {
                // Leave at any moment, even with a write under way.
                let client = &mut clients[random.usize(..3)];
                world.h.detach(&client.session.clone(), client.character);
                world.store.set(Fault::None);
                world.h.run_jobs_on(&world.store).await;
                world.join(client).await;
            }
            world
                .step(&mut clients.iter_mut().collect::<Vec<_>>())
                .await;
        }
        // Let everything come to rest.
        world.store.set(Fault::None);
        for _ in 0..220 {
            world
                .step(&mut clients.iter_mut().collect::<Vec<_>>())
                .await;
        }
        for client in &clients {
            assert_eq!(client.dropped, None);
            world.assert_consistent(client).await;
        }
    }
    let audit: Vec<(String, i64)> =
        sqlx::query_as("SELECT action, count(*) FROM item_audit GROUP BY action")
            .fetch_all(&pool)
            .await
            .unwrap();
    println!("{audit:?}");
    assert!(
        audit.len() == 3 && audit.iter().all(|(_, n)| *n > 10),
        "every action was exercised: {audit:?}"
    );
}

#[sqlx::test(migrations = "../../migrations")]
async fn a_pick_up_with_a_lost_answer_gives_one_item(pool: PgPool) {
    let mut world = World::new(&pool);
    let mut client = world.enter("Alice").await;
    let drop = world.hunt(&mut client).await;
    world.store.set(Fault::LoseAnswer);
    world.request(&client, GameRequest::PickUp { drop });
    world.request(&client, GameRequest::PickUp { drop });
    for _ in 0..3 {
        world.step(&mut [&mut client]).await;
    }
    assert!(!client.drops.contains(&drop), "found to be an item");
    assert_eq!(client.items.len(), 1);
    world.request(&client, GameRequest::PickUp { drop });
    world.step(&mut [&mut client]).await;
    assert!(client.rejected(ActionError::InvalidTarget));
    world.assert_consistent(&client).await;
}

#[sqlx::test(migrations = "../../migrations")]
async fn a_pick_up_that_was_not_written_can_be_repeated(pool: PgPool) {
    let mut world = World::new(&pool);
    let mut client = world.enter("Alice").await;
    let drop = world.hunt(&mut client).await;
    for fault in [Fault::LoseWrite, Fault::Fail] {
        client.events.clear();
        world.store.set(fault);
        world.request(&client, GameRequest::PickUp { drop });
        for _ in 0..3 {
            world.step(&mut [&mut client]).await;
        }
        assert!(
            client.rejected(ActionError::Busy)
                && client.drops.contains(&drop)
                && client.items.is_empty()
        );
    }
    world.store.set(Fault::None);
    world.request(&client, GameRequest::PickUp { drop });
    for _ in 0..2 {
        world.step(&mut [&mut client]).await;
    }
    assert_eq!(
        (client.items.len(), client.drops.contains(&drop)),
        (1, false)
    );
    world.assert_consistent(&client).await;
}

/// The worst case: the write succeeded but its answer was lost, the player
/// left, came back, destroyed the item, and picks the same drop up again.
#[sqlx::test(migrations = "../../migrations")]
async fn a_drop_never_becomes_a_second_item(pool: PgPool) {
    let mut world = World::new(&pool);
    let mut client = world.enter("Alice").await;
    let drop = world.hunt(&mut client).await;
    world.store.set(Fault::LoseAnswer);
    world.request(&client, GameRequest::PickUp { drop });
    world.h.detach("Alice", client.character);
    world.h.run_jobs_on(&world.store).await;
    world.store.set(Fault::None);
    world.join(&mut client).await;
    world.step(&mut [&mut client]).await;
    assert!(
        client.items.len() == 1 && client.drops.contains(&drop),
        "the item is there, and so is the drop"
    );
    let item = *client.items.keys().next().unwrap();
    world.item(&client, 1, ItemRequest::Destroy { item });
    for _ in 0..2 {
        world.step(&mut [&mut client]).await;
    }
    assert!(client.items.is_empty());
    world.request(&client, GameRequest::PickUp { drop });
    for _ in 0..3 {
        world.step(&mut [&mut client]).await;
    }
    assert!(client.items.is_empty(), "no second item");
    let mints: i64 = sqlx::query_scalar("SELECT count(*) FROM item_audit WHERE action = 'mint'")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(mints, 1);
    world.assert_consistent(&client).await;
    assert!(!client.drops.contains(&drop), "the used up drop is gone");
}

#[sqlx::test(migrations = "../../migrations")]
async fn a_drop_whose_item_is_in_the_bag_disappears(pool: PgPool) {
    let mut world = World::new(&pool);
    let mut client = world.enter("Alice").await;
    let drop = world.hunt(&mut client).await;
    world.store.set(Fault::LoseAnswer);
    world.request(&client, GameRequest::PickUp { drop });
    world.h.detach("Alice", client.character);
    world.h.run_jobs_on(&world.store).await;
    world.store.set(Fault::None);
    world.join(&mut client).await;
    world.request(&client, GameRequest::PickUp { drop });
    for _ in 0..2 {
        world.step(&mut [&mut client]).await;
    }
    assert!(client.rejected(ActionError::InvalidTarget) && !client.drops.contains(&drop));
    assert_eq!(client.items.len(), 1);
    world.assert_consistent(&client).await;
}

#[sqlx::test(migrations = "../../migrations")]
async fn item_operations_after_losing_ownership_write_nothing(pool: PgPool) {
    let mut world = World::new(&pool);
    let mut client = world.enter("Alice").await;
    let drop = world.hunt(&mut client).await;
    sqlx::query("UPDATE characters SET owner_epoch = owner_epoch + 1")
        .execute(&pool)
        .await
        .unwrap();
    world.request(&client, GameRequest::PickUp { drop });
    for _ in 0..2 {
        world.step(&mut [&mut client]).await;
    }
    assert_eq!(client.dropped, Some(DropReason::NotOwner));
    assert_eq!(world.h.sim.character_count(), 0);
    let rows: i64 = sqlx::query_scalar(
        "SELECT (SELECT count(*) FROM items) + (SELECT count(*) FROM item_audit)",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(rows, 0);
}

/// After a lost connection the old transaction may still be ending on the
/// server. Reading the items must wait for it.
#[sqlx::test(migrations = "../../migrations")]
async fn reading_items_waits_for_an_unfinished_transaction(pool: PgPool) {
    let character = create_character(&pool, "Alice", protocol::Vec3::default(), 1).await;
    let item = give_item(&pool, character, "wolf_pelt", Place::Bag(0)).await;
    let store = TestStore::new(&pool);
    let mut old = pool.begin().await.unwrap();
    sqlx::query("SELECT 1 FROM characters WHERE id = $1 FOR SHARE")
        .bind(character)
        .execute(&mut *old)
        .await
        .unwrap();
    sqlx::query("UPDATE items SET slot = 7 WHERE id = $1")
        .bind(item)
        .execute(&mut *old)
        .await
        .unwrap();
    let mut read = store.truth(character, 1, Uuid::nil());
    assert!(
        tokio::time::timeout(Duration::from_millis(500), &mut read)
            .await
            .is_err(),
        "must wait"
    );
    old.commit().await.unwrap();
    assert_eq!(
        read.await.unwrap().possessions.items[0].place,
        Place::Bag(7)
    );
    assert!(matches!(
        store.truth(character, 2, Uuid::nil()).await,
        Err(StoreError::NotOwner)
    ));
}

/// Changes that do not fit the stored rows are never forced in.
#[sqlx::test(migrations = "../../migrations")]
async fn contradicting_rows_abort_and_the_truth_is_read_again(pool: PgPool) {
    let mut world = World::new(&pool);
    let mut client = world.enter("Alice").await;
    let drop = world.hunt(&mut client).await;
    world.request(&client, GameRequest::PickUp { drop });
    for _ in 0..2 {
        world.step(&mut [&mut client]).await;
    }
    let item = *client.items.keys().next().unwrap();
    // Somebody edits the database by hand, properly.
    sqlx::query(
        "WITH moved AS (UPDATE items SET slot = 20)
         INSERT INTO item_audit (item_id, template_id, action, reason, character_id, from_location, from_slot,
             to_location, to_slot, core_id, owner_epoch)
         SELECT id, template_id, 'move', 'rearrange', owner_character_id, 'bag', 0, 'bag', 20, 'hand', 0 FROM items",
    )
    .execute(&pool)
    .await
    .unwrap();
    world.item(&client, 1, ItemRequest::MoveInBag { item, to_slot: 5 });
    for _ in 0..3 {
        world.step(&mut [&mut client]).await;
    }
    assert_eq!(client.result(1), Some(Err(ItemError::Failed)));
    assert_eq!(client.items[&item].slot, 20);
    world.assert_consistent(&client).await;
}

/// With a slow database most of the time goes by waiting for a connection.
/// That must not use up the time for the work itself: operations would be
/// given up half way, and nearly nothing would get written any more.
#[sqlx::test(migrations = "../../migrations")]
async fn waiting_for_a_connection_does_not_use_up_the_time_to_write(pool: PgPool) {
    let character = create_character(&pool, "Alice", protocol::Vec3::default(), 1).await;
    let item = give_item(&pool, character, "wolf_pelt", Place::Bag(0)).await;
    let single = sqlx::postgres::PgPoolOptions::new()
        .max_connections(1)
        .connect_with((*pool.connect_options()).clone())
        .await
        .unwrap();
    let store = TestStore::new(&single);
    let busy = single.acquire().await.unwrap();
    let mut lock = pool.begin().await.unwrap();
    sqlx::query("LOCK TABLE item_audit IN SHARE MODE")
        .execute(&mut *lock)
        .await
        .unwrap();
    let write = store.write(Write {
        op: Uuid::new_v4(),
        owners: vec![(character, 1)],
        items: vec![ItemChange {
            owner: character,
            previous_owner: None,
            change: rules::Change {
                item,
                template: common::item("wolf_pelt"),
                action: rules::Action::Move {
                    from: Place::Bag(0),
                    to: Place::Bag(3),
                    quantity: 1,
                },
                reason: rules::Reason::Rearrange,
            },
        }],
        gold: vec![],
        progress: None,
    });
    let slow_database = async {
        tokio::time::sleep(Duration::from_secs(4)).await;
        drop(busy);
        tokio::time::sleep(Duration::from_secs(2)).await;
        lock.commit().await.unwrap();
    };
    let (written, ()) = tokio::join!(write, slow_database);
    written.unwrap();
    assert_eq!(item_rows(&pool, character).await[&item].1, Place::Bag(3));
    assert_audit_clean(&pool).await;
}
