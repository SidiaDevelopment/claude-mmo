//! A stand-in for the core service: implements CoreControl and CoreLink,
//! registers with world, saves and releases like a real core, simulates
//! nothing, and records everything it is told. Also used by the gateway's
//! tests.

use std::collections::HashMap;
use std::net::SocketAddr;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use protocol::{
    EnteredWorld, EntityId, EntityMove, GameEvent, GameRequest, MoveAck, MoveInputs, MoveUpdate,
    SelfStats, ServerMsg, Vec3,
};
use rpc::core::core_control_server::{CoreControl, CoreControlServer};
use rpc::core::core_link_server::{CoreLink, CoreLinkServer};
use rpc::core::{
    core_to_gateway, gateway_to_core, AdmitCharacterReply, AdmitCharacterRequest, CoreStats,
    CoreToGateway, DropReason, Dropped, EvictCharacterReply, EvictCharacterRequest, GatewayToCore,
    GetStatsRequest, MoveToClient, ToClient,
};
use rpc::world::world_registry_client::WorldRegistryClient;
use rpc::world::{HeartbeatRequest, RegisterCoreRequest, ReleaseCharacterRequest};
use sqlx::postgres::{PgConnectOptions, PgPool};
use svc_common::{AttachSecret, RequireSecret};
use tokio::net::TcpListener;
use tokio::sync::mpsc;
use tokio_stream::wrappers::ReceiverStream;
use tonic::service::interceptor::InterceptedService;
use tonic::transport::server::TcpIncoming;
use tonic::transport::Channel;
use tonic::{Request, Response, Status, Streaming};
use uuid::Uuid;

use crate::isolated::{small_pool, Isolated, SECRET};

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
}

#[derive(Clone)]
pub struct Options {
    pub id: String,
    pub maps: Vec<String>,
    /// 0 picks a free port.
    pub port: u16,
    pub world_url: String,
    pub database: PgConnectOptions,
}

struct Loaded {
    epoch: i64,
    link: Option<(String, mpsc::Sender<Result<CoreToGateway, Status>>)>,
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
    heartbeats: Mutex<bool>,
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
                    heartbeats: Mutex::new(true),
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
                    registered_tx,
                ));
                (state, addr, registered)
            })
            .await;
        tokio::time::timeout(Duration::from_secs(20), registered)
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

    pub fn set_admit(&self, behaviour: Behaviour) {
        *self.state.admit.lock().unwrap() = behaviour;
    }

    pub fn set_evict(&self, behaviour: Behaviour) {
        *self.state.evict.lock().unwrap() = behaviour;
    }

    pub fn set_attach(&self, behaviour: Behaviour) {
        *self.state.attach.lock().unwrap() = behaviour;
    }

    pub fn set_entities(&self, count: u32) {
        *self.state.entities.lock().unwrap() = count;
    }

    /// Stops or resumes heartbeats, as if the network to world was cut.
    pub fn set_heartbeats(&self, on: bool) {
        *self.state.heartbeats.lock().unwrap() = on;
    }

    /// Sends raw bytes to the client of an attached character.
    pub async fn send_raw(&self, character: Uuid, payload: Vec<u8>) {
        let (session, tx) = {
            let loaded = self.state.loaded.lock().unwrap();
            loaded
                .get(&character)
                .and_then(|l| l.link.clone())
                .expect("attached")
        };
        let msg = core_to_gateway::Msg::ToClient(ToClient {
            session_id: session,
            payload,
        });
        tx.send(Ok(CoreToGateway { msg: Some(msg) })).await.unwrap();
    }
}

async fn stay_registered(
    state: Arc<State>,
    boot_id: Uuid,
    addr: SocketAddr,
    maps: Vec<String>,
    registered: tokio::sync::oneshot::Sender<()>,
) {
    let mut registered = Some(registered);
    let mut known = false;
    loop {
        let mut world = state.world.clone();
        if !*state.heartbeats.lock().unwrap() {
            // Silent.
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
                maps: maps.clone(),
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
}

#[derive(Clone)]
struct Api {
    state: Arc<State>,
}

async fn behave(behaviour: &Mutex<Behaviour>) -> Result<(), Status> {
    let behaviour = *behaviour.lock().unwrap();
    match behaviour {
        Behaviour::Normal => Ok(()),
        Behaviour::Refuse => Err(Status::internal("told to refuse")),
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
        self.state.log(Event::Admit {
            character,
            epoch: request.owner_epoch,
        });
        behave(&self.state.admit).await?;
        let map: Option<String> = sqlx::query_scalar(
            "SELECT map_key FROM characters WHERE id = $1 AND owner_core = $2 AND owner_epoch = $3 AND account_id::text = $4",
        )
        .bind(character)
        .bind(&self.state.id)
        .bind(request.owner_epoch)
        .bind(&request.account_id)
        .fetch_optional(&self.state.pool)
        .await
        .unwrap();
        let map_key = map.ok_or_else(|| Status::failed_precondition("not the owner"))?;
        let previous = self.state.loaded.lock().unwrap().insert(
            character,
            Loaded {
                epoch: request.owner_epoch,
                link: None,
            },
        );
        if let Some(previous) = previous {
            self.state.violations.lock().unwrap().push(format!(
                "{character} admitted at epoch {} while loaded at {}",
                request.owner_epoch, previous.epoch
            ));
        }
        Ok(Response::new(AdmitCharacterReply { map_key }))
    }

    async fn evict_character(
        &self,
        request: Request<EvictCharacterRequest>,
    ) -> Result<Response<EvictCharacterReply>, Status> {
        let character: Uuid = request.get_ref().character_id.parse().unwrap();
        behave(&self.state.evict).await?;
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
            state.log(Event::Attach {
                character,
                epoch: attach.owner_epoch,
                session: session.clone(),
            });
            if *state.attach.lock().unwrap() != Behaviour::Normal {
                return;
            }
            let accepted = match state.loaded.lock().unwrap().get_mut(&character) {
                Some(l) if l.epoch == attach.owner_epoch => {
                    l.link = Some((session.clone(), tx.clone()));
                    true
                }
                _ => false,
            };
            let answer = if accepted {
                to_client(
                    &session,
                    &ServerMsg::EnteredWorld(Box::new(EnteredWorld {
                        character_id: character,
                        map: "meadow".into(),
                        you: EntityId(1),
                        position: Vec3::default(),
                        yaw: 0.0,
                        stats: SelfStats {
                            hp: 100,
                            max_hp: 100,
                            attack: 5,
                        },
                        dead: false,
                        items: vec![],
                        next_input_seq: 1,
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
            let Some(loaded) = state.loaded.lock().unwrap().remove(&character) else {
                return;
            };
            let state = state.clone();
            tokio::spawn(async move {
                state.save(character, loaded.epoch).await;
                let release = ReleaseCharacterRequest {
                    core_id: state.id.clone(),
                    character_id: character.to_string(),
                    owner_epoch: loaded.epoch,
                };
                while state
                    .world
                    .clone()
                    .release_character(release.clone())
                    .await
                    .is_err()
                {
                    tokio::time::sleep(Duration::from_millis(200)).await;
                }
            });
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
            state.log(Event::Game(request));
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
