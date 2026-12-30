//! A stand-in for the core service: implements CoreControl and CoreLink,
//! registers with world, saves and releases like a real core, simulates
//! nothing, and records everything it is told. Also used by the gateway's
//! tests.

use std::collections::HashMap;
use std::net::SocketAddr;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use protocol::{
    EnteredWorld, EntityId, EntityMove, GameEvent, GameRequest, MapId, MoveAck, MoveInputs,
    MoveUpdate, SelfStats, ServerMsg, Vec3,
};
use rpc::core::core_control_server::{CoreControl, CoreControlServer};
use rpc::core::core_link_server::{CoreLink, CoreLinkServer};
use rpc::core::{
    core_to_gateway, gateway_to_core, AdmitCharacterReply, AdmitCharacterRequest, CoreStats,
    CoreToGateway, DropReason, Dropped, EvictCharacterReply, EvictCharacterRequest, GatewayToCore,
    GetStatsRequest, HandedOver, MoveToClient, ToClient, Transferred,
};
use rpc::world::world_registry_client::WorldRegistryClient;
use rpc::world::{
    HandOverCharacterRequest, HeartbeatRequest, RegisterCoreRequest, ReleaseCharacterRequest,
    TransferCharacterReply, TransferCharacterRequest,
};
use sqlx::postgres::{PgConnectOptions, PgPool};
use svc_common::{AttachSecret, RequireSecret};
use tokio::net::TcpListener;
use tokio::sync::{mpsc, oneshot, watch};
use tokio_stream::wrappers::ReceiverStream;
use tonic::service::interceptor::InterceptedService;
use tonic::transport::server::TcpIncoming;
use tonic::transport::Channel;
use tonic::{Request, Response, Status, Streaming};
use uuid::Uuid;

use crate::isolated::{small_pool, Isolated, PATIENCE, SECRET};

/// The maps the tests talk about; some are not in the game data.
const MAPS: [(u32, &str); 7] = [
    (0, ""),
    (1, "town"),
    (2, "meadow"),
    (3, "world"),
    (900, "atlantis"),
    (901, "elsewhere"),
    (902, "nowhere"),
];

pub fn map_id(key: &str) -> u32 {
    let map = MAPS.iter().find(|(_, k)| *k == key);
    map.unwrap_or_else(|| panic!("no map {key:?}")).0
}

/// By the id in a message or, as INTEGER, in the database.
pub fn map_key(id: impl TryInto<u32>) -> String {
    let id = id.try_into().ok().expect("an id");
    let map = MAPS.iter().find(|(i, _)| *i == id);
    map.unwrap_or_else(|| panic!("no map {id}")).1.to_owned()
}

#[derive(Debug, Clone, PartialEq)]
pub enum Event {
    Admit {
        character: Uuid,
        epoch: i64,
    },
    Evict {
        character: Uuid,
        was_loaded: bool,
    },
    LinkHello {
        gateway: String,
    },
    Attach {
        character: Uuid,
        epoch: i64,
        session: String,
    },
    Detach {
        character: Uuid,
        session: String,
    },
    Game(GameRequest),
    Move(MoveInputs),
    /// A save was refused because the core is no longer the owner.
    Fenced {
        character: Uuid,
    },
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Behaviour {
    Normal,
    Refuse,
    Hang,
    /// Does it, but the answer never arrives.
    DoAndHang,
    /// Does it once the behaviour is `Normal` again. Only for `Attach`.
    Late,
    /// Answers, like a core whose database is slow, that it cannot save yet.
    Unsaved,
}

/// How a portal transfer ended for the source core.
#[derive(Debug, Clone, PartialEq)]
pub enum Outcome {
    Moved(TransferCharacterReply),
    /// Unfrozen where it stood.
    Stayed,
    /// Unloaded without saving; `Dropped(TRANSFER_FAILED)` was sent.
    Lost,
}

type ToGateway = mpsc::Sender<Result<CoreToGateway, Status>>;

/// The way to one attached client. Stays usable after the character has gone,
/// for sending what a real core should not send any more.
#[derive(Clone)]
pub struct Line {
    pub session: String,
    pub character: Uuid,
    tx: ToGateway,
}

impl Line {
    pub async fn send(&self, msg: core_to_gateway::Msg) {
        let _ = self.tx.send(Ok(CoreToGateway { msg: Some(msg) })).await;
    }

    pub async fn raw(&self, payload: Vec<u8>) {
        let session_id = self.session.clone();
        self.send(core_to_gateway::Msg::ToClient(ToClient {
            session_id,
            payload,
        }))
        .await;
    }

    pub async fn game(&self, event: GameEvent) {
        self.raw(protocol::encode(&ServerMsg::Game(event)).unwrap())
            .await;
    }

    pub async fn movement(&self, tick: u32) {
        let update = MoveUpdate {
            tick,
            ack: None,
            entities: vec![EntityMove {
                id: EntityId(1),
                position: Vec3::default(),
                yaw: 0.0,
            }],
        };
        self.send(core_to_gateway::Msg::Move(MoveToClient {
            session_id: self.session.clone(),
            payload: protocol::encode(&update).unwrap(),
        }))
        .await;
    }

    pub async fn dropped(&self, reason: DropReason) {
        let _ = self
            .tx
            .send(Ok(dropped(&self.session, self.character, reason)))
            .await;
    }

    pub async fn transferred(&self, addr: &str, epoch: i64, map: &str) {
        self.send(core_to_gateway::Msg::Transferred(Transferred {
            session_id: self.session.clone(),
            character_id: self.character.to_string(),
            core_grpc_addr: addr.into(),
            owner_epoch: epoch,
            map_id: map_id(map),
        }))
        .await;
    }
}

#[derive(Clone)]
pub struct Options {
    pub id: String,
    pub maps: Vec<String>,
    /// The area of its only map that it runs.
    pub area: Option<u8>,
    /// 0 picks a free port.
    pub port: u16,
    pub world_url: String,
    pub database: PgConnectOptions,
}

struct Loaded {
    epoch: i64,
    map: String,
    position: (f32, f32),
    link: Option<(String, ToGateway)>,
    /// In a portal transfer.
    frozen: bool,
    /// Admitted, but world never got the answer.
    forgotten: bool,
}

struct State {
    id: String,
    pool: PgPool,
    world: WorldRegistryClient<InterceptedService<Channel, AttachSecret>>,
    loaded: Mutex<HashMap<Uuid, Loaded>>,
    events: Mutex<Vec<Event>>,
    /// Broken rules, e.g. admitting a character that is still loaded.
    violations: Mutex<Vec<String>>,
    admit: Mutex<Behaviour>,
    evict: Mutex<Behaviour>,
    /// Anything but `Normal` leaves an Attach unanswered.
    attach: Mutex<Behaviour>,
    /// How many entities each MoveUpdate contains.
    entities: Mutex<u32>,
    /// Keep characters in the world after a Detach until they are evicted.
    lingering: Mutex<bool>,
    heartbeats: Mutex<bool>,
    /// The heartbeat loop has seen that it is switched off.
    silent: watch::Sender<bool>,
    /// EvictCharacter calls received, answered or not.
    evict_calls: AtomicUsize,
}

pub struct FakeCore {
    pub addr: SocketAddr,
    pub boot_id: Uuid,
    state: Arc<State>,
    host: Isolated,
}

impl FakeCore {
    /// Starts and waits until world knows the core.
    pub async fn start(options: Options) -> Self {
        let host = Isolated::new();
        let boot_id = Uuid::new_v4();
        let (state, addr, registered) = host
            .run(async move {
                let listener = TcpListener::bind(("127.0.0.1", options.port))
                    .await
                    .unwrap();
                let addr = listener.local_addr().unwrap();
                let channel = svc_common::lazy_channel(&options.world_url).unwrap();
                let state = Arc::new(State {
                    id: options.id,
                    pool: small_pool(&options.database),
                    world: WorldRegistryClient::with_interceptor(
                        channel,
                        AttachSecret::new(SECRET).unwrap(),
                    ),
                    loaded: Mutex::default(),
                    events: Mutex::default(),
                    violations: Mutex::default(),
                    admit: Mutex::new(Behaviour::Normal),
                    evict: Mutex::new(Behaviour::Normal),
                    attach: Mutex::new(Behaviour::Normal),
                    entities: Mutex::new(3),
                    lingering: Mutex::new(false),
                    heartbeats: Mutex::new(true),
                    silent: watch::Sender::new(false),
                    evict_calls: AtomicUsize::new(0),
                });
                let api = Api {
                    state: state.clone(),
                };
                tokio::spawn(
                    tonic::transport::Server::builder()
                        .add_service(CoreControlServer::with_interceptor(
                            api.clone(),
                            RequireSecret::new(SECRET),
                        ))
                        .add_service(CoreLinkServer::with_interceptor(
                            api,
                            RequireSecret::new(SECRET),
                        ))
                        .serve_with_incoming(TcpIncoming::from(listener).with_nodelay(Some(true))),
                );
                let (registered_tx, registered) = tokio::sync::oneshot::channel();
                tokio::spawn(stay_registered(
                    state.clone(),
                    boot_id,
                    addr,
                    options.maps,
                    options.area,
                    registered_tx,
                ));
                (state, addr, registered)
            })
            .await;
        tokio::time::timeout(PATIENCE, registered)
            .await
            .expect("core registers in time")
            .unwrap();
        Self {
            addr,
            boot_id,
            state,
            host,
        }
    }

    pub fn kill(&mut self) {
        self.host.kill();
    }

    pub fn events(&self) -> Vec<Event> {
        self.state.events.lock().unwrap().clone()
    }

    pub fn clear_events(&self) {
        self.state.events.lock().unwrap().clear();
    }

    pub fn violations(&self) -> Vec<String> {
        self.state.violations.lock().unwrap().clone()
    }

    pub fn is_loaded(&self, character: Uuid) -> bool {
        self.state.loaded.lock().unwrap().contains_key(&character)
    }

    /// Whether it has the character at exactly this epoch.
    pub fn holds(&self, character: Uuid, epoch: i64) -> bool {
        let loaded = self.state.loaded.lock().unwrap();
        loaded.get(&character).is_some_and(|l| l.epoch == epoch)
    }

    /// World's request to admit the character has arrived, answered or not.
    pub fn was_asked_to_admit(&self, character: Uuid, epoch: i64) -> bool {
        self.events().contains(&Event::Admit { character, epoch })
    }

    pub fn set_admit(&self, behaviour: Behaviour) {
        *self.state.admit.lock().unwrap() = behaviour;
    }

    pub fn set_evict(&self, behaviour: Behaviour) {
        *self.state.evict.lock().unwrap() = behaviour;
    }

    pub fn set_attach(&self, behaviour: Behaviour) {
        *self.state.attach.lock().unwrap() = behaviour;
    }

    /// Reports a release to world, which may be an outdated one.
    #[allow(dead_code)] // Only the gateway's tests use it.
    pub async fn release(&self, character: Uuid, epoch: i64) {
        release(&self.state, character, epoch).await;
    }

    #[allow(dead_code)] // Only the gateway's tests detach.
    pub fn set_lingering(&self, on: bool) {
        *self.state.lingering.lock().unwrap() = on;
    }

    pub fn set_entities(&self, count: u32) {
        *self.state.entities.lock().unwrap() = count;
    }

    /// Stops heartbeats, as if the network to world was cut. When this
    /// returns none is under way any more.
    pub async fn stop_heartbeats(&self) {
        let mut silent = self.state.silent.subscribe();
        *self.state.heartbeats.lock().unwrap() = false;
        silent.wait_for(|silent| *silent).await.unwrap();
    }

    pub fn resume_heartbeats(&self) {
        *self.state.heartbeats.lock().unwrap() = true;
    }

    pub fn evict_calls(&self) -> usize {
        self.state.evict_calls.load(Ordering::Relaxed)
    }

    pub fn line(&self, character: Uuid) -> Option<Line> {
        let loaded = self.state.loaded.lock().unwrap();
        let (session, tx) = loaded.get(&character)?.link.clone()?;
        Some(Line {
            session,
            character,
            tx,
        })
    }

    /// Sends raw bytes to the client of an attached character.
    pub async fn send_raw(&self, character: Uuid, payload: Vec<u8>) {
        self.line(character).expect("attached").raw(payload).await;
    }

    /// The character walks into a portal: everything a real core does then
    /// (architecture section 15). No answer if the core is killed before.
    pub fn start_transfer(
        &self,
        character: Uuid,
        map: &str,
        to: (f32, f32),
    ) -> oneshot::Receiver<Outcome> {
        let (tx, rx) = oneshot::channel();
        let (state, map) = (self.state.clone(), map.to_owned());
        self.host.spawn(async move {
            let _ = tx.send(state.transfer(character, map, to).await);
        });
        rx
    }

    /// The character walks into the area of another core, which gets it directly.
    /// Returns the way to the client that this core had, and the new epoch.
    #[allow(dead_code)] // Only the gateway's tests use it.
    pub async fn hand_over(&self, character: Uuid, to: &FakeCore, at: (f32, f32)) -> (Line, i64) {
        let line = self.line(character).expect("attached");
        let epoch = self.state.loaded.lock().unwrap()[&character].epoch;
        let request = HandOverCharacterRequest {
            from_core_id: self.state.id.clone(),
            to_core_id: to.state.id.clone(),
            character_id: character.to_string(),
            owner_epoch: epoch,
            x: at.0,
            z: at.1,
        };
        let mut world = self.state.world.clone();
        let reply = world.hand_over_character(request).await.unwrap();
        let reply = reply.into_inner();
        assert!(reply.moved, "{reply:?}");
        let mut loaded = self.state.loaded.lock().unwrap().remove(&character);
        let loaded = loaded.take().expect("still here");
        let moved = Loaded {
            epoch: reply.owner_epoch,
            position: at,
            link: None,
            ..loaded
        };
        to.state.loaded.lock().unwrap().insert(character, moved);
        line.send(core_to_gateway::Msg::HandedOver(HandedOver {
            session_id: line.session.clone(),
            character_id: character.to_string(),
            core_grpc_addr: reply.core_grpc_addr,
            owner_epoch: reply.owner_epoch,
            area: 1,
        }))
        .await;
        (line, reply.owner_epoch)
    }

    pub async fn transfer(&self, character: Uuid, map: &str, to: (f32, f32)) -> Outcome {
        self.start_transfer(character, map, to)
            .await
            .expect("the core is running")
    }
}

async fn stay_registered(
    state: Arc<State>,
    boot_id: Uuid,
    addr: SocketAddr,
    maps: Vec<String>,
    area: Option<u8>,
    registered: tokio::sync::oneshot::Sender<()>,
) {
    let mut registered = Some(registered);
    let mut known = false;
    loop {
        let mut world = state.world.clone();
        let silent = !*state.heartbeats.lock().unwrap();
        state.silent.send_replace(silent);
        if silent {
            // Nothing is sent.
        } else if known {
            let beat = HeartbeatRequest {
                core_id: state.id.clone(),
                boot_id: boot_id.to_string(),
                players: 0,
            };
            if let Ok(reply) = world.heartbeat(beat).await {
                known = reply.into_inner().known;
                if !known {
                    continue;
                }
            }
        } else {
            let request = RegisterCoreRequest {
                core_id: state.id.clone(),
                boot_id: boot_id.to_string(),
                grpc_addr: format!("http://{addr}"),
                map_ids: maps.iter().map(|map| map_id(map)).collect(),
                area: area.map(u32::from),
            };
            known = world.register_core(request).await.is_ok();
            if let (true, Some(tx)) = (known, registered.take_if(|_| known)) {
                let _ = tx.send(());
            }
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
}

impl State {
    fn log(&self, event: Event) {
        self.events.lock().unwrap().push(event);
    }

    /// The fenced save of architecture section 4. Moves the character a bit
    /// so tests can see that it happened.
    async fn save(&self, character: Uuid, epoch: i64) {
        if let Some(l) = self.loaded.lock().unwrap().get_mut(&character) {
            l.position.0 += 1.0;
        }
        let saved = sqlx::query(
            "UPDATE characters SET pos_x = pos_x + 1, saved_at = now() \
             WHERE id = $1 AND owner_core = $2 AND owner_epoch = $3",
        )
        .bind(character)
        .bind(&self.id)
        .bind(epoch)
        .execute(&self.pool)
        .await
        .unwrap();
        if saved.rows_affected() == 0 {
            self.log(Event::Fenced { character });
        }
    }

    async fn transfer(&self, character: Uuid, map: String, to: (f32, f32)) -> Outcome {
        let epoch = match self.loaded.lock().unwrap().get_mut(&character) {
            Some(l) if !l.frozen => {
                l.frozen = true;
                l.epoch
            }
            _ => return Outcome::Stayed,
        };
        self.save(character, epoch).await;
        let (source_map, (source_x, source_z)) = {
            let loaded = self.loaded.lock().unwrap();
            let Some(l) = loaded.get(&character).filter(|l| l.epoch == epoch) else {
                return Outcome::Lost;
            };
            (l.map.clone(), l.position)
        };
        let request = TransferCharacterRequest {
            core_id: self.id.clone(),
            character_id: character.to_string(),
            owner_epoch: epoch,
            target_map_id: map_id(&map),
            target_x: to.0,
            target_z: to.1,
            source_map_id: map_id(&source_map),
            source_x,
            source_z,
        };
        let mut world = self.world.clone();
        let call = world.transfer_character(request);
        let reply = match tokio::time::timeout(Duration::from_secs(20), call).await {
            Ok(Ok(reply)) => reply.into_inner(),
            // No answer: the database knows.
            _ => TransferCharacterReply {
                still_owner: self.owns(character, epoch).await,
                ..Default::default()
            },
        };
        let link = {
            let mut loaded = self.loaded.lock().unwrap();
            // Evicted in the meantime, or admitted again by this very
            // transfer because this core hosts the target map too.
            let old = loaded.get_mut(&character).filter(|l| l.epoch == epoch);
            match old {
                Some(l) if !reply.moved && reply.still_owner => {
                    l.frozen = false;
                    return Outcome::Stayed;
                }
                Some(_) => loaded.remove(&character).and_then(|l| l.link),
                None => loaded.get_mut(&character).and_then(|l| l.link.take()),
            }
        };
        let line = link.map(|(session, tx)| Line {
            session,
            character,
            tx,
        });
        if reply.moved {
            if let Some(line) = line {
                line.transferred(&reply.core_grpc_addr, reply.owner_epoch, &map)
                    .await;
            }
            Outcome::Moved(reply)
        } else {
            if let Some(line) = line {
                line.dropped(DropReason::TransferFailed).await;
            }
            Outcome::Lost
        }
    }

    async fn owns(&self, character: Uuid, epoch: i64) -> bool {
        sqlx::query_scalar(
            "SELECT count(*) = 1 FROM characters \
             WHERE id = $1 AND owner_core = $2 AND owner_epoch = $3",
        )
        .bind(character)
        .bind(&self.id)
        .bind(epoch)
        .fetch_one(&self.pool)
        .await
        .unwrap()
    }
}

#[derive(Clone)]
struct Api {
    state: Arc<State>,
}

async fn behave(behaviour: Behaviour) -> Result<(), Status> {
    match behaviour {
        Behaviour::Normal | Behaviour::DoAndHang | Behaviour::Late => Ok(()),
        Behaviour::Refuse => Err(Status::internal("told to refuse")),
        Behaviour::Unsaved => Err(Status::unavailable("could not be saved yet")),
        Behaviour::Hang => std::future::pending().await,
    }
}

fn dropped(session: &str, character: Uuid, reason: DropReason) -> CoreToGateway {
    let dropped = Dropped {
        session_id: session.into(),
        character_id: character.to_string(),
        reason: reason as i32,
    };
    CoreToGateway {
        msg: Some(core_to_gateway::Msg::Dropped(dropped)),
    }
}

#[tonic::async_trait]
impl CoreControl for Api {
    async fn admit_character(
        &self,
        request: Request<AdmitCharacterRequest>,
    ) -> Result<Response<AdmitCharacterReply>, Status> {
        let request = request.into_inner();
        let character: Uuid = request.character_id.parse().unwrap();
        // Read before the event is visible: a test may wait for the event and
        // then change the behaviour for the next call.
        let behaviour = *self.state.admit.lock().unwrap();
        self.state.log(Event::Admit {
            character,
            epoch: request.owner_epoch,
        });
        behave(behaviour).await?;
        let row: Option<(i32, f32, f32)> = sqlx::query_as(
            "SELECT map_id, pos_x, pos_z FROM characters WHERE id = $1 AND owner_core = $2 AND owner_epoch = $3 AND account_id::text = $4",
        )
        .bind(character)
        .bind(&self.state.id)
        .bind(request.owner_epoch)
        .bind(&request.account_id)
        .fetch_optional(&self.state.pool)
        .await
        .unwrap();
        let (map, x, z) = row.ok_or_else(|| Status::failed_precondition("not the owner"))?;
        let unanswered = behaviour == Behaviour::DoAndHang;
        let previous = {
            let mut loaded = self.state.loaded.lock().unwrap();
            let previous = loaded.remove(&character);
            // A transfer between two maps of this core: the old copy's link
            // is needed for the Transferred message.
            let link = previous
                .as_ref()
                .filter(|p| p.frozen)
                .and_then(|p| p.link.clone());
            loaded.insert(
                character,
                Loaded {
                    epoch: request.owner_epoch,
                    map: map_key(map),
                    position: (x, z),
                    link,
                    frozen: false,
                    forgotten: unanswered,
                },
            );
            previous.filter(|p| !p.frozen && !p.forgotten)
        };
        if let Some(previous) = previous {
            self.state.violations.lock().unwrap().push(format!(
                "{character} admitted at epoch {} while loaded at {}",
                request.owner_epoch, previous.epoch
            ));
        }
        if unanswered {
            std::future::pending::<()>().await;
        }
        Ok(Response::new(AdmitCharacterReply { map_id: map as u32 }))
    }

    async fn evict_character(
        &self,
        request: Request<EvictCharacterRequest>,
    ) -> Result<Response<EvictCharacterReply>, Status> {
        let character: Uuid = request.get_ref().character_id.parse().unwrap();
        let behaviour = *self.state.evict.lock().unwrap();
        self.state.evict_calls.fetch_add(1, Ordering::Relaxed);
        behave(behaviour).await?;
        let loaded = self.state.loaded.lock().unwrap().remove(&character);
        let was_loaded = loaded.is_some();
        self.state.log(Event::Evict {
            character,
            was_loaded,
        });
        if let Some(loaded) = loaded {
            self.state.save(character, loaded.epoch).await;
            if let Some((session, tx)) = loaded.link {
                let _ = tx
                    .send(Ok(dropped(&session, character, DropReason::Evicted)))
                    .await;
            }
        }
        Ok(Response::new(EvictCharacterReply { was_loaded }))
    }

    async fn get_stats(&self, _: Request<GetStatsRequest>) -> Result<Response<CoreStats>, Status> {
        Err(Status::unimplemented("not needed"))
    }
}

#[tonic::async_trait]
impl CoreLink for Api {
    type LinkStream = ReceiverStream<Result<CoreToGateway, Status>>;

    async fn link(
        &self,
        request: Request<Streaming<GatewayToCore>>,
    ) -> Result<Response<Self::LinkStream>, Status> {
        let mut inbound = request.into_inner();
        let (tx, rx) = mpsc::channel(4096);
        let state = self.state.clone();
        tokio::spawn(async move {
            let mut first = true;
            while let Ok(Some(GatewayToCore { msg: Some(msg) })) = inbound.message().await {
                if first != matches!(msg, gateway_to_core::Msg::Hello(_)) {
                    state
                        .violations
                        .lock()
                        .unwrap()
                        .push("LinkHello must be first, and only first".into());
                }
                first = false;
                handle(&state, &tx, msg).await;
            }
        });
        Ok(Response::new(ReceiverStream::new(rx)))
    }
}

async fn release(state: &State, character: Uuid, epoch: i64) {
    let release = ReleaseCharacterRequest {
        core_id: state.id.clone(),
        character_id: character.to_string(),
        owner_epoch: epoch,
    };
    let mut world = state.world.clone();
    while world.release_character(release.clone()).await.is_err() {
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
}

async fn handle(
    state: &Arc<State>,
    tx: &mpsc::Sender<Result<CoreToGateway, Status>>,
    msg: gateway_to_core::Msg,
) {
    let attached = |character: Uuid, session: &str| {
        let loaded = state.loaded.lock().unwrap();
        loaded
            .get(&character)
            .is_some_and(|l| l.link.as_ref().is_some_and(|(s, _)| s == session))
    };
    let to_client = |session: &str, msg: &ServerMsg| CoreToGateway {
        msg: Some(core_to_gateway::Msg::ToClient(ToClient {
            session_id: session.to_owned(),
            payload: protocol::encode(msg).unwrap(),
        })),
    };
    match msg {
        gateway_to_core::Msg::Hello(hello) => state.log(Event::LinkHello {
            gateway: hello.gateway_id,
        }),
        gateway_to_core::Msg::Attach(attach) => {
            let character: Uuid = attach.character_id.parse().unwrap();
            let session = attach.session_id;
            let behaviour = *state.attach.lock().unwrap();
            state.log(Event::Attach {
                character,
                epoch: attach.owner_epoch,
                session: session.clone(),
            });
            match behaviour {
                Behaviour::Normal => {}
                Behaviour::Late => {
                    while *state.attach.lock().unwrap() != Behaviour::Normal {
                        tokio::time::sleep(Duration::from_millis(10)).await;
                    }
                }
                _ => return,
            }
            let place = match state.loaded.lock().unwrap().get_mut(&character) {
                Some(l) if l.epoch == attach.owner_epoch => {
                    l.link = Some((session.clone(), tx.clone()));
                    Some((l.map.clone(), l.position))
                }
                _ => None,
            };
            let answer = if attach.handed_over && place.is_some() {
                // The client must not notice; a sign of life is a movement update.
                return;
            } else if let Some((map, (x, z))) = place {
                to_client(
                    &session,
                    &ServerMsg::EnteredWorld(Box::new(EnteredWorld {
                        character_id: character,
                        map: MapId(map_id(&map) as u16),
                        you: EntityId(1),
                        position: Vec3::new(x, 0.0, z),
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
                            gold: 0,
                        },
                        dead: false,
                        items: vec![],
                        next_input_seq: 1,
                        world_time_at_tick_zero: 1.8e9,
                    })),
                )
            } else {
                dropped(&session, character, DropReason::NotOwner)
            };
            let _ = tx.send(Ok(answer)).await;
        }
        gateway_to_core::Msg::Detach(detach) => {
            let character: Uuid = detach.character_id.parse().unwrap();
            state.log(Event::Detach {
                character,
                session: detach.session_id.clone(),
            });
            if !attached(character, &detach.session_id) {
                return;
            }
            if *state.lingering.lock().unwrap() {
                let mut loaded = state.loaded.lock().unwrap();
                if let Some(loaded) = loaded.get_mut(&character) {
                    loaded.link = None;
                }
                return;
            }
            let Some(loaded) = state.loaded.lock().unwrap().remove(&character) else {
                return;
            };
            let state = state.clone();
            tokio::spawn(async move {
                state.save(character, loaded.epoch).await;
                release(&state, character, loaded.epoch).await;
            });
        }
        gateway_to_core::Msg::DebugCores(debug) => {
            let info = ServerMsg::CoreInfo {
                area: 0,
                core: state.id.clone(),
            };
            if debug.on {
                let _ = tx.send(Ok(to_client(&debug.session_id, &info))).await;
            }
        }
        gateway_to_core::Msg::Game(game) => {
            let character: Uuid = game.character_id.parse().unwrap();
            let request: GameRequest = protocol::decode(&game.payload).unwrap();
            if !attached(character, &game.session_id) {
                state
                    .violations
                    .lock()
                    .unwrap()
                    .push(format!("game message for unattached {character}"));
                return;
            }
            if let GameRequest::Item { req, .. } = &request {
                let reply = ServerMsg::Game(GameEvent::ItemResult {
                    req: *req,
                    result: Ok(()),
                });
                let _ = tx.send(Ok(to_client(&game.session_id, &reply))).await;
            }
            let logout = request == GameRequest::Logout;
            state.log(Event::Game(request));
            if logout {
                // The countdown is over at once. World hears of it after the
                // client, who may be entering again already.
                let Some(loaded) = state.loaded.lock().unwrap().remove(&character) else {
                    return;
                };
                state.save(character, loaded.epoch).await;
                let left = dropped(&game.session_id, character, DropReason::LoggedOut);
                let _ = tx.send(Ok(left)).await;
                let state = state.clone();
                tokio::spawn(async move { release(&state, character, loaded.epoch).await });
            }
        }
        gateway_to_core::Msg::Move(moved) => {
            let character: Uuid = moved.character_id.parse().unwrap();
            let inputs: MoveInputs = protocol::decode(&moved.payload).unwrap();
            if !attached(character, &moved.session_id) {
                state
                    .violations
                    .lock()
                    .unwrap()
                    .push(format!("movement for unattached {character}"));
                return;
            }
            let seq = inputs.inputs.last().map_or(0, |i| i.seq);
            state.log(Event::Move(inputs));
            let count = *state.entities.lock().unwrap();
            let entities = (0..count)
                .map(|i| EntityMove {
                    id: EntityId(1000 + i),
                    position: Vec3::new(i as f32, 0.0, 1.0),
                    yaw: 0.5,
                })
                .collect();
            let position = Vec3::new(seq as f32, 0.0, 0.0);
            let update = MoveUpdate {
                tick: seq,
                ack: Some(MoveAck {
                    input_seq: seq,
                    position,
                }),
                entities,
            };
            let msg = core_to_gateway::Msg::Move(MoveToClient {
                session_id: moved.session_id,
                payload: protocol::encode(&update).unwrap(),
            });
            let _ = tx.send(Ok(CoreToGateway { msg: Some(msg) })).await;
        }
    }
}
