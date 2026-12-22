//! Tick times with many players fighting in one place, through the complete
//! core: real gRPC and PostgreSQL. Needs `DATABASE_URL`. Run it with
//! `--release -- --nocapture` for meaningful numbers.

mod common;

use std::collections::HashMap;
use std::time::{Duration, Instant};

use common::*;
use protocol::{EntityId, EntityKind, GameEvent, GameRequest, ItemRequest, ServerMsg, Vec3};
use sqlx::PgPool;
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
}

#[derive(Debug, Default)]
struct Seen {
    attacks: u64,
    kills: u64,
    deaths: u64,
    items: u64,
    moves: u64,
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
        }
    }

    fn receive(&mut self, event: Event, seen: &mut Seen) {
        match event {
            Event::Message(_, ServerMsg::EnteredWorld(w)) => {
                (self.me, self.position, self.next_seq) = (w.you, w.position, w.next_input_seq);
            }
            Event::Message(_, ServerMsg::Game(event)) => match event {
                GameEvent::Spawn(s) => match s.kind {
                    EntityKind::Monster { .. } => {
                        self.monsters.insert(s.id, s.position);
                    }
                    EntityKind::Loot { yours: true, .. } => {
                        self.loot.insert(s.id, s.position);
                    }

                    _ => {}
                },
                GameEvent::Despawn { id } => {
                    self.monsters.remove(&id);
                    self.loot.remove(&id);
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
            Event::Message(_, other) => panic!("{other:?}"),
        }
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
                    skill: "power_strike".into(),
                    target: *target,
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

async fn fight(pool: &PgPool, count: usize) {
    let core = TestCore::start(pool, timings()).await;
    let mut gateway = core.gateway().await;
    // The other half of the second connection is not used.
    let requests = Gateway {
        sender: gateway.sender.clone(),
        stream: core.gateway().await.stream,
    };
    let mut bots = HashMap::new();
    for n in 0..count {
        let name = format!("Bot{count}n{n}");
        let character = create_character(pool, &name, Vec3::default(), 1).await;
        let (x, z) = (fastrand::f32() * 30.0 - 15.0, fastrand::f32() * 30.0 - 15.0);
        place_on(pool, character, "crowd", x, z).await;
        core.admit(character, 1).await.unwrap();
        gateway.attach(character, 1, &name).await;
        bots.insert(name, Bot::new(character));
    }
    let mut seen = Seen::default();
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
                    bot.act(name, step + n as u32, &requests).await;
                }
                if !measuring && started.elapsed() > warm_up {
                    measuring = true;
                    core.stats(true).await;
                    seen = Seen::default();
                }
            }
            event = gateway.next() => {
                let event = event.expect("the link is open");
                let (Event::Message(s, _) | Event::Move(s, _) | Event::Dropped(s, _, _)) = &event;
                let session = s.clone();
                bots.get_mut(&session).unwrap().receive(event, &mut seen);
            }
        }
    }
    let stats = core.stats(false).await;
    println!("{count} players: {stats:?}\n{seen:?}");
    assert_eq!(stats.players as usize, count);
    assert!(seen.kills > 20 && seen.items > 5, "there was a fight");
    assert!(stats.tick_p99_micros < 25_000, "{stats:?}");
    // About 200 ticks, none skipped.
    assert!(stats.ticks >= 190, "{stats:?}");
    eventually("database work to finish", async || {
        core.stats(false).await.pending_db_jobs == 0
    })
    .await;
    assert_audit_clean(pool).await;
}

/// One after the other, so that they do not disturb each other.
#[sqlx::test(migrations = "../../migrations")]
async fn many_players_fighting_in_one_place(pool: PgPool) {
    fight(&pool, 50).await;
    fight(&pool, 200).await;
}
