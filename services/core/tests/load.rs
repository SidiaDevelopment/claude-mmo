//! Tick times with many players fighting in one place, through the complete
//! core: real gRPC and PostgreSQL. Needs `DATABASE_URL`. Run it with
//! `--release -- --nocapture` for meaningful numbers.

mod common;

use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Duration, Instant};

use common::*;
use core_service::store::PgStore;
use protocol::{
    EntityId, EntityKind, GameEvent, GameRequest, ItemRequest, ServerMsg, ShopRequest, TradeClosed,
    TradeEvent, TradeRequest, Vec3,
};
use sqlx::PgPool;
use tokio::net::TcpListener;
use uuid::Uuid;

const MEASURED: Duration = Duration::from_secs(10);

/// What a simple player knows and wants.
struct Bot {
    character: Uuid,
    me: EntityId,
    position: Vec3,
    dead: bool,
    next_seq: u32,
    monsters: HashMap<EntityId, Vec3>,
    loot: HashMap<EntityId, Vec3>,
    items: Vec<Uuid>,
    map: String,
    epoch: i64,
    /// On the way to a portal.
    travelling: bool,
    npc: Option<EntityId>,
    others: HashMap<EntityId, Vec3>,
    portals: Vec<Vec3>,
    invited_by: Option<EntityId>,
    trade: Option<u32>,
    /// Whether something is offered in the open trade.
    offers: bool,
}

#[derive(Debug, Default)]
struct Seen {
    attacks: u64,
    kills: u64,
    deaths: u64,
    items: u64,
    moves: u64,
    shopped: u64,
    trades: u64,
    transfers: u64,
}

impl Bot {
    fn new(character: Uuid) -> Self {
        Self {
            character,
            me: EntityId(0),
            position: Vec3::default(),
            dead: false,
            next_seq: 1,
            monsters: HashMap::new(),
            loot: HashMap::new(),
            items: Vec::new(),
            map: String::new(),
            epoch: 1,
            travelling: false,
            npc: None,
            others: HashMap::new(),
            portals: Vec::new(),
            invited_by: None,
            trade: None,
            offers: false,
        }
    }

    fn receive(&mut self, event: Event, seen: &mut Seen) {
        match event {
            Event::Message(_, ServerMsg::EnteredWorld(w)) => {
                *self = Self {
                    me: w.you,
                    position: w.position,
                    next_seq: w.next_input_seq,
                    dead: w.dead,
                    items: w.items.iter().map(|i| i.id).collect(),
                    map: map_key(w.map),
                    epoch: self.epoch,
                    ..Self::new(self.character)
                };
            }
            Event::Message(_, ServerMsg::Game(event)) => match event {
                GameEvent::Spawn(s) => match s.kind {
                    EntityKind::Monster { .. } => {
                        self.monsters.insert(s.id, s.position);
                    }
                    EntityKind::Loot { yours: true, .. } => {
                        self.loot.insert(s.id, s.position);
                    }
                    EntityKind::Npc { .. } => self.npc = Some(s.id),
                    EntityKind::Portal { .. } => self.portals.push(s.position),
                    EntityKind::Player { .. } => {
                        self.others.insert(s.id, s.position);
                    }
                    _ => {}
                },
                GameEvent::ShopResult { result: Ok(()), .. } => seen.shopped += 1,
                GameEvent::Trade(event) => match event {
                    TradeEvent::Invited { from, .. } => self.invited_by = Some(from),
                    TradeEvent::Updated(view) => {
                        self.trade = Some(view.version);
                        self.offers = [&view.mine, &view.theirs].iter().any(|o| o.gold > 0);
                    }
                    TradeEvent::Closed { reason } => {
                        (self.trade, self.invited_by) = (None, None);
                        seen.trades += u64::from(reason == TradeClosed::Completed);
                    }
                    _ => {}
                },
                GameEvent::Despawn { id } => {
                    self.monsters.remove(&id);
                    self.loot.remove(&id);
                    self.others.remove(&id);
                }
                // Everybody sees everything; count what happens once.
                GameEvent::Attack { attacker, .. } if attacker == self.me => seen.attacks += 1,
                GameEvent::Died { id, killer } => {
                    seen.kills += u64::from(killer == Some(self.me));
                    if id == self.me {
                        seen.deaths += 1;
                        self.dead = true;
                    }
                }
                GameEvent::Respawned { id, .. } if id == self.me => self.dead = false,
                GameEvent::InventoryChanged { upserts, removed } => {
                    seen.items += 1;
                    self.items
                        .retain(|i| !removed.contains(i) && upserts.iter().all(|u| u.id != *i));
                    self.items.extend(upserts.iter().map(|u| u.id));
                }
                _ => {}
            },
            Event::Move(_, update) => {
                seen.moves += update.entities.len() as u64;
                if let Some(ack) = update.ack {
                    self.position = ack.position;
                }
                for e in update.entities {
                    if let Some(p) = self.monsters.get_mut(&e.id) {
                        *p = e.position;
                    }
                }
            }
            Event::Dropped(s, _, reason) => panic!("{s} dropped: {reason:?}"),
            Event::Transferred(t) => panic!("{t:?}"),
            Event::Message(_, other) => panic!("{other:?}"),
        }
    }

    /// Buys, sells and trades beside the merchant.
    async fn trade(&mut self, name: &str, step: u32, sender: &Gateway) {
        let merchant = Vec3::new(-8.0, 0.0, 0.0);
        let mut dir = [(step as f32).sin(), (step as f32).cos()];
        if collision::distance(self.position, merchant) > 2.5 {
            dir = [merchant.x - self.position.x, merchant.z - self.position.z];
        }
        self.walk(name, dir, sender).await;
        let Some(npc) = self.npc else { return };
        let item = fastrand::choice(&self.items).copied();
        let request = match step % 12 {
            0 => {
                let item = common::item("health_potion");
                let quantity = 1;
                let op = ShopRequest::Buy {
                    npc,
                    item,
                    quantity,
                };
                GameRequest::Shop { req: step, op }
            }
            3 if self.items.len() > 3 => {
                let Some(item) = item else { return };
                let quantity = 1;
                let op = ShopRequest::Sell {
                    npc,
                    item,
                    quantity,
                };
                GameRequest::Shop { req: step, op }
            }
            6 if self.trade.is_none() => match self.invited_by {
                Some(from) => GameRequest::Trade(TradeRequest::Accept { from }),
                None => {
                    let near = self
                        .others
                        .iter()
                        .find(|(_, p)| collision::distance(self.position, **p) < 4.0);
                    let Some((target, _)) = near else { return };
                    GameRequest::Trade(TradeRequest::Invite { target: *target })
                }
            },
            8 if self.trade.is_some() && !self.offers => {
                GameRequest::Trade(TradeRequest::SetOffer {
                    items: item.into_iter().collect(),
                    gold: 1,
                })
            }
            10 => match self.trade {
                Some(version) => GameRequest::Trade(TradeRequest::Confirm { version }),
                None => return,
            },
            _ => return,
        };
        sender.request(self.character, name, request).await;
    }

    async fn walk(&mut self, name: &str, dir: [f32; 2], sender: &Gateway) {
        let step = vec![input(self.next_seq, dir)];
        sender.send_move(self.character, name, step).await;
        self.next_seq += 1;
    }

    /// Walks into the nearest portal.
    async fn travel(&mut self, name: &str, sender: &Gateway) {
        let distance = |p: &Vec3| collision::distance(*p, self.position);
        let nearest = self
            .portals
            .iter()
            .min_by(|a, b| distance(a).total_cmp(&distance(b)));
        // The portal of the crowd is known, if not always in view.
        let to = nearest.copied().unwrap_or(Vec3::new(40.0, 0.0, 0.0));
        let to = if self.map == "haven" {
            Vec3::new(0.0, 0.0, -10.0)
        } else {
            to
        };
        let dir = [to.x - self.position.x, to.z - self.position.z];
        self.walk(name, dir, sender).await;
    }

    /// Walks to the nearest monster and fights it, several requests a second.
    async fn act(&mut self, name: &str, step: u32, sender: &Gateway) {
        let distance = |p: &Vec3| collision::distance(*p, self.position);
        let nearest = self
            .monsters
            .iter()
            .min_by(|a, b| distance(a.1).total_cmp(&distance(b.1)));
        let mut dir = [step as f32, 1.0];
        if let Some((_, p)) = nearest.filter(|(_, p)| distance(p) > 1.5) {
            dir = [p.x - self.position.x, p.z - self.position.z];
        }
        sender
            .send_move(self.character, name, vec![input(self.next_seq, dir)])
            .await;
        self.next_seq += 1;
        let request = if self.dead {
            step.is_multiple_of(20).then_some(GameRequest::Respawn)
        } else {
            match (step % 10, nearest) {
                (0, Some((target, _))) => Some(GameRequest::StartAttack { target: *target }),
                (3, Some((target, _))) => Some(GameRequest::UseSkill {
                    skill: skill("power_strike"),
                    target: Some(*target),
                }),
                (5, _) => {
                    let near = self.loot.iter().find(|(_, p)| distance(p) < 2.9);
                    near.map(|(drop, _)| GameRequest::PickUp { drop: *drop })
                }
                (7, _) => fastrand::choice(&self.items).map(|item| {
                    let op = match fastrand::u8(..4) {
                        0 => ItemRequest::Equip { item: *item },
                        1 => ItemRequest::Destroy { item: *item },
                        _ => ItemRequest::MoveInBag {
                            item: *item,
                            to_slot: fastrand::u16(..30),
                        },
                    };
                    GameRequest::Item { req: step, op }
                }),
                _ => None,
            }
        };
        if let Some(request) = request {
            sender.request(self.character, name, request).await;
        }
    }
}

/// Longer than any database job may take, so a wait without any progress for
/// this long means that something is stuck.
const STALL: Duration = Duration::from_secs(20);

/// Waits until the operations still queued when the fight ended are written.
/// How long that takes depends on how busy the machine is, so only progress
/// is required.
async fn drain(core: &TestCore, pool: &PgPool) {
    let started = Instant::now();
    let mut first = None;
    let mut quiet = 0;
    let (mut written, mut progress) = (0, started);
    loop {
        let pending = core.stats(false).await.pending_db_jobs;
        let rows: i64 = sqlx::query_scalar("SELECT count(*) FROM item_audit")
            .fetch_one(pool)
            .await
            .unwrap();
        let (initially, before) = *first.get_or_insert((pending, rows));
        // Between two operations of a character there is a moment without a job.
        quiet = if pending == 0 && rows == written {
            quiet + 1
        } else {
            0
        };
        if quiet == 2 {
            println!(
                "drained {initially} running jobs and what waited behind them in {:?}: {} audit rows",
                started.elapsed(),
                rows - before
            );
            return;
        }
        if rows != written {
            (written, progress) = (rows, Instant::now());
        }
        assert!(
            progress.elapsed() < STALL,
            "{pending} database jobs are stuck; nothing written for {STALL:?}"
        );
        tokio::time::sleep(Duration::from_millis(250)).await;
    }
}

fn pass_on(event: Option<Event>, bots: &mut HashMap<String, Bot>, seen: &mut Seen) {
    let event = event.expect("the link is open");
    let (Event::Message(s, _) | Event::Move(s, _) | Event::Dropped(s, _, _)) = &event else {
        return;
    };
    if let Some(bot) = bots.get_mut(&s.clone()) {
        bot.receive(event, seen);
    }
}

/// `travel`: a part of the players trades in the haven, and everybody goes
/// through a portal now and then.
async fn fight(pool: &PgPool, count: usize, travel: bool) {
    // Connected like the real core, with as many connections.
    let store = PgStore::connect_lazy(&database_url(pool).0, CORE_ID).unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let world_url = format!("http://{}", listener.local_addr().unwrap());
    let world = start_world(listener).await;
    let few = sqlx::postgres::PgPoolOptions::new().max_connections(2);
    let options = (*pool.connect_options()).clone();
    let _ = world.pool.set(few.connect_with(options).await.unwrap());
    let store = Arc::new(TestStore::around(store, pool));
    let (maps, social) = (["crowd", "haven", "arena"], "http://127.0.0.1:9");
    let core = TestCore::start_as(CORE_ID, &maps, store, timings(), world_url, world, social).await;
    let mut gateway = core.gateway().await;
    // The other half of the second connection is not used.
    let requests = Gateway {
        sender: gateway.sender.clone(),
        stream: core.gateway().await.stream,
    };
    let mut bots: HashMap<String, Bot> = HashMap::new();
    let mut seen = Seen::default();
    for n in 0..count {
        let name = format!("Bot{count}n{n}{travel}");
        let character = create_character(pool, &name, Vec3::default(), 1).await;
        let (x, z) = (fastrand::f32() * 30.0 - 15.0, fastrand::f32() * 30.0 - 15.0);
        if travel && n % 5 < 2 {
            let (x, z) = (-8.0 + x / 5.0, z / 5.0);
            place_on(pool, character, "haven", x, z).await;
        } else {
            place_on(pool, character, "crowd", x, z).await;
        }
        give_gold(pool, character, 200).await;
        // Keep reading meanwhile: the core cuts off a gateway that does not.
        let admitted = core.admit(character, 1);
        tokio::pin!(admitted);
        loop {
            tokio::select! {
                result = &mut admitted => break drop(result.unwrap()),
                event = gateway.next(), if !bots.is_empty() => pass_on(event, &mut bots, &mut seen),
            }
        }
        gateway.attach(character, 1, &name).await;
        bots.insert(name, Bot::new(character));
    }
    let mut timer = tokio::time::interval(Duration::from_millis(50));
    let started = Instant::now();
    let mut step = 0u32;
    let warm_up = Duration::from_secs(3);
    let mut measuring = false;
    while started.elapsed() < warm_up + MEASURED {
        tokio::select! {
            biased;
            _ = timer.tick() => {
                step += 1;
                for (n, (name, bot)) in bots.iter_mut().enumerate() {
                    if travel && fastrand::u32(..400) == 0 {
                        bot.travelling = true;
                    }
                    if bot.travelling && !bot.dead {
                        bot.travel(name, &requests).await;
                    } else if bot.map == "haven" {
                        bot.trade(name, step + n as u32, &requests).await;
                    } else {
                        bot.act(name, step + n as u32, &requests).await;
                    }
                }
                if !measuring && started.elapsed() > warm_up {
                    measuring = true;
                    core.stats(true).await;
                    seen = Seen::default();
                }
            }
            event = gateway.next() => match event {
                // What the real gateway does.
                Some(Event::Transferred(t)) => {
                    let bot = bots.get_mut(&t.session_id).unwrap();
                    (bot.epoch, seen.transfers) = (t.owner_epoch, seen.transfers + 1);
                    requests.attach(bot.character, t.owner_epoch, &t.session_id).await;
                }
                event => pass_on(event, &mut bots, &mut seen),
            },
        }
    }
    let stats = core.stats(false).await;
    println!("{count} players: {stats:?}\n{seen:?}");
    if travel {
        // Some are between two maps at this moment.
        assert!(stats.players as usize > count * 9 / 10);
        assert!(seen.shopped > 50 && seen.trades > 20 && seen.transfers > 20);
    } else {
        assert_eq!(stats.players as usize, count);
    }
    assert!(seen.kills > 20 && seen.items > 5, "there was a fight");
    // Single ticks are at the mercy of whatever else runs on the machine.
    assert!(
        stats.tick_p50_micros < 25_000 && stats.tick_p99_micros < 50_000,
        "{stats:?}"
    );
    // About 200 ticks, none skipped.
    assert!(stats.ticks >= 190, "{stats:?}");
    drain(&core, pool).await;
    assert_audit_clean(pool).await;
    core.world.pool.get().unwrap().close().await;
}

/// One after the other, so that they do not disturb each other.
#[sqlx::test(migrations = "../../migrations")]
async fn many_players_fighting_in_one_place(pool: PgPool) {
    fight(&pool, 50, false).await;
    fight(&pool, 200, false).await;
    fight(&pool, 200, true).await;
}
