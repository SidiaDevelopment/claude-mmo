//! A real core running inside the test, with a fake world service and a fake
//! gateway around it. Everything talks real gRPC on loopback.
#![allow(dead_code)]

use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use core_service::config::{Config, Timings};
use core_service::service;
use core_service::store::{BoxFuture, CharacterSave, PgStore, Store, StoreError, StoredCharacter};
use protocol::{EnteredWorld, MoveInput, MoveInputs, MoveUpdate, ServerMsg, Vec3};
use rpc::core::core_control_client::CoreControlClient;
use rpc::core::core_link_client::CoreLinkClient;
use rpc::core::gateway_to_core::Msg;
use rpc::core::*;
use rpc::world::world_registry_server::{WorldRegistry, WorldRegistryServer};
use rpc::world::*;
use sqlx::PgPool;
use svc_common::{AttachSecret, RequireSecret};
use tokio::net::TcpListener;
use tokio::sync::{mpsc, oneshot};
use tokio::task::JoinHandle;
use tokio_stream::wrappers::ReceiverStream;
use tonic::service::interceptor::InterceptedService;
use tonic::transport::server::TcpIncoming;
use tonic::transport::{Channel, Server};
use tonic::{Request, Response, Status, Streaming};
use uuid::Uuid;

pub const SECRET: &str = "a-secret-for-tests-only";
pub const CORE_ID: &str = "core-test";
pub const WAIT: Duration = Duration::from_secs(10);

pub fn data_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../data")
}

// ------------------------------------------------------------- fake world ---

#[derive(Default)]
pub struct WorldLog {
    pub registrations: Mutex<Vec<RegisterCoreRequest>>,
    pub heartbeats: AtomicUsize,
    pub releases: Mutex<Vec<(Uuid, i64)>>,
    /// Answer the next heartbeat with known = false.
    pub forget: AtomicBool,
    pub refuse_releases: AtomicBool,
}

struct FakeWorld(Arc<WorldLog>);

#[tonic::async_trait]
impl WorldRegistry for FakeWorld {
    async fn register_core(
        &self,
        r: Request<RegisterCoreRequest>,
    ) -> Result<Response<RegisterCoreReply>, Status> {
        self.0.registrations.lock().unwrap().push(r.into_inner());
        Ok(Response::new(RegisterCoreReply {}))
    }
    async fn heartbeat(
        &self,
        _: Request<HeartbeatRequest>,
    ) -> Result<Response<HeartbeatReply>, Status> {
        self.0.heartbeats.fetch_add(1, Ordering::SeqCst);
        Ok(Response::new(HeartbeatReply {
            known: !self.0.forget.swap(false, Ordering::SeqCst),
        }))
    }
    async fn release_character(
        &self,
        r: Request<ReleaseCharacterRequest>,
    ) -> Result<Response<ReleaseCharacterReply>, Status> {
        if self.0.refuse_releases.load(Ordering::SeqCst) {
            return Err(Status::unavailable("database down"));
        }
        let r = r.into_inner();
        assert_eq!(r.core_id, CORE_ID);
        self.0
            .releases
            .lock()
            .unwrap()
            .push((r.character_id.parse().unwrap(), r.owner_epoch));
        Ok(Response::new(ReleaseCharacterReply {}))
    }
}

pub async fn start_world(listener: TcpListener) -> Arc<WorldLog> {
    let log = Arc::new(WorldLog::default());
    let service =
        WorldRegistryServer::with_interceptor(FakeWorld(log.clone()), RequireSecret::new(SECRET));
    tokio::spawn(
        Server::builder()
            .add_service(service)
            .serve_with_incoming(TcpIncoming::from(listener)),
    );
    log
}

// ---------------------------------------------------------- faulty store ---

#[derive(Clone, Copy, PartialEq)]
pub enum Fault {
    None,
    Fail,
    Hang,
}

/// The real store with a switch to break it.
pub struct TestStore {
    inner: PgStore,
    pub fault: Mutex<Fault>,
    pub saves_started: AtomicUsize,
}

impl TestStore {
    pub fn set(&self, fault: Fault) {
        *self.fault.lock().unwrap() = fault;
    }

    async fn trip(&self) -> Result<(), StoreError> {
        let fault = *self.fault.lock().unwrap();
        match fault {
            Fault::None => Ok(()),
            Fault::Fail => Err(StoreError::Unavailable("injected".into())),
            Fault::Hang => std::future::pending().await,
        }
    }
}

impl Store for TestStore {
    fn load(
        &self,
        character: Uuid,
        epoch: i64,
    ) -> BoxFuture<'_, Result<StoredCharacter, StoreError>> {
        Box::pin(async move {
            self.trip().await?;
            self.inner.load(character, epoch).await
        })
    }
    fn save(&self, save: CharacterSave) -> BoxFuture<'_, Result<(), StoreError>> {
        Box::pin(async move {
            self.saves_started.fetch_add(1, Ordering::SeqCst);
            self.trip().await?;
            self.inner.save(save).await
        })
    }
}

// -------------------------------------------------------------- the core ---

pub struct TestCore {
    pub address: SocketAddr,
    pub control: CoreControlClient<InterceptedService<Channel, AttachSecret>>,
    pub world: Arc<WorldLog>,
    pub store: Arc<TestStore>,
    pub stop: Option<oneshot::Sender<()>>,
    pub running: JoinHandle<anyhow::Result<()>>,
}

/// Contract timings, except that nothing is saved periodically unless a test
/// asks for it.
pub fn timings() -> Timings {
    Timings {
        save_interval: Duration::from_secs(3600),
        ..Timings::default()
    }
}

impl TestCore {
    pub async fn start(pool: &PgPool, timings: Timings) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let world_url = format!("http://{}", listener.local_addr().unwrap());
        let world = start_world(listener).await;
        Self::start_with_world(pool, timings, world_url, world).await
    }

    pub async fn start_with_world(
        pool: &PgPool,
        timings: Timings,
        world_url: String,
        world: Arc<WorldLog>,
    ) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let store = Arc::new(TestStore {
            inner: PgStore::new(pool.clone(), CORE_ID),
            fault: Mutex::new(Fault::None),
            saves_started: AtomicUsize::new(0),
        });
        let config = Config {
            core_id: CORE_ID.into(),
            maps: vec!["meadow".into()],
            advertise_url: format!("http://{address}"),
            world_url,
            database_url: String::new(),
            secret: SECRET.into(),
            data_dir: data_dir(),
        };
        let (stop, stopped) = oneshot::channel::<()>();
        let running = tokio::spawn(service::run(
            config,
            timings,
            store.clone(),
            listener,
            async {
                let _ = stopped.await;
            },
        ));
        let channel = svc_common::lazy_channel(&format!("http://{address}")).unwrap();
        let control =
            CoreControlClient::with_interceptor(channel, AttachSecret::new(SECRET).unwrap());
        Self {
            address,
            control,
            world,
            store,
            stop: Some(stop),
            running,
        }
    }

    pub async fn admit(&self, character: Uuid, epoch: i64) -> Result<String, Status> {
        let request = AdmitCharacterRequest {
            character_id: character.to_string(),
            owner_epoch: epoch,
            account_id: String::new(),
        };
        self.control
            .clone()
            .admit_character(request)
            .await
            .map(|r| r.into_inner().map_key)
    }

    pub async fn evict(&self, character: Uuid) -> Result<bool, Status> {
        let request = EvictCharacterRequest {
            character_id: character.to_string(),
        };
        self.control
            .clone()
            .evict_character(request)
            .await
            .map(|r| r.into_inner().was_loaded)
    }

    pub async fn stats(&self, reset: bool) -> CoreStats {
        self.control
            .clone()
            .get_stats(GetStatsRequest { reset })
            .await
            .unwrap()
            .into_inner()
    }

    pub fn releases(&self) -> Vec<(Uuid, i64)> {
        self.world.releases.lock().unwrap().clone()
    }

    pub async fn gateway(&self) -> Gateway {
        Gateway::connect(self.address).await
    }
}

/// Polls until `check` holds.
pub async fn eventually(what: &str, mut check: impl AsyncFnMut() -> bool) {
    let deadline = tokio::time::Instant::now() + WAIT;
    while !check().await {
        assert!(
            tokio::time::Instant::now() < deadline,
            "timed out waiting for: {what}"
        );
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

// --------------------------------------------------------- fake gateway ---

#[derive(Debug, Clone, PartialEq)]
pub enum Event {
    Message(String, ServerMsg),
    Move(String, MoveUpdate),
    Dropped(String, Uuid, DropReason),
}

pub struct Gateway {
    pub sender: mpsc::Sender<GatewayToCore>,
    pub stream: Streaming<CoreToGateway>,
}

impl Gateway {
    pub async fn connect(address: SocketAddr) -> Self {
        let gateway = Self::open(address).await;
        gateway
            .send(Msg::Hello(LinkHello {
                gateway_id: "gateway-test".into(),
            }))
            .await;
        gateway
    }

    /// Opens the stream without introducing itself.
    pub async fn open(address: SocketAddr) -> Self {
        let channel = svc_common::lazy_channel(&format!("http://{address}")).unwrap();
        let mut client =
            CoreLinkClient::with_interceptor(channel, AttachSecret::new(SECRET).unwrap());
        let (sender, receiver) = mpsc::channel(4096);
        let stream = client
            .link(ReceiverStream::new(receiver))
            .await
            .unwrap()
            .into_inner();
        Self { sender, stream }
    }

    pub async fn send(&self, msg: Msg) {
        self.sender
            .send(GatewayToCore { msg: Some(msg) })
            .await
            .unwrap();
    }

    pub async fn attach(&self, character: Uuid, epoch: i64, session: &str) {
        let attach = Attach {
            character_id: character.to_string(),
            owner_epoch: epoch,
            session_id: session.into(),
        };
        self.send(Msg::Attach(attach)).await;
    }

    pub async fn detach(&self, character: Uuid, session: &str) {
        self.send(Msg::Detach(Detach {
            character_id: character.to_string(),
            session_id: session.into(),
        }))
        .await;
    }

    pub async fn send_move(&self, character: Uuid, session: &str, inputs: Vec<MoveInput>) {
        self.send_move_bytes(
            character,
            session,
            protocol::encode(&MoveInputs { inputs }).unwrap(),
        )
        .await;
    }

    pub async fn send_move_bytes(&self, character: Uuid, session: &str, payload: Vec<u8>) {
        let msg = ClientMove {
            character_id: character.to_string(),
            session_id: session.into(),
            payload,
        };
        self.send(Msg::Move(msg)).await;
    }

    pub async fn send_game_bytes(&self, character: Uuid, session: &str, payload: Vec<u8>) {
        let msg = ClientGame {
            character_id: character.to_string(),
            session_id: session.into(),
            payload,
        };
        self.send(Msg::Game(msg)).await;
    }

    /// The next event; None when the core has ended the stream.
    pub async fn next(&mut self) -> Option<Event> {
        let message = tokio::time::timeout(WAIT, self.stream.message())
            .await
            .expect("no event from the core");
        Some(match message.ok()??.msg.unwrap() {
            core_to_gateway::Msg::ToClient(m) => {
                Event::Message(m.session_id, protocol::decode(&m.payload).unwrap())
            }
            core_to_gateway::Msg::Move(m) => {
                Event::Move(m.session_id, protocol::decode(&m.payload).unwrap())
            }
            core_to_gateway::Msg::Dropped(d) => {
                let reason = d.reason();
                Event::Dropped(d.session_id, d.character_id.parse().unwrap(), reason)
            }
        })
    }

    /// Skips events until `pick` accepts one.
    pub async fn until<T>(&mut self, what: &str, mut pick: impl FnMut(Event) -> Option<T>) -> T {
        let search = async {
            loop {
                let event = self
                    .next()
                    .await
                    .unwrap_or_else(|| panic!("stream ended waiting for: {what}"));
                if let Some(found) = pick(event) {
                    return found;
                }
            }
        };
        tokio::time::timeout(WAIT, search)
            .await
            .unwrap_or_else(|_| panic!("timed out waiting for: {what}"))
    }

    pub async fn entered(&mut self, session: &str) -> EnteredWorld {
        self.until("EnteredWorld", |e| match e {
            Event::Message(s, ServerMsg::EnteredWorld(w)) if s == session => Some(*w),
            Event::Dropped(s, _, reason) if s == session => panic!("dropped: {reason:?}"),
            _ => None,
        })
        .await
    }

    pub async fn dropped(&mut self, session: &str) -> DropReason {
        self.until("Dropped", |e| match e {
            Event::Dropped(s, _, reason) if s == session => Some(reason),
            _ => None,
        })
        .await
    }

    /// Waits for the update that acknowledges `seq` or later.
    pub async fn ack(&mut self, session: &str, seq: u32) -> MoveUpdate {
        self.until("MoveAck", |e| match e {
            Event::Move(s, m) if s == session && m.ack.unwrap().input_seq >= seq => Some(m),
            _ => None,
        })
        .await
    }
}

pub fn input(seq: u32, dir: [f32; 2]) -> MoveInput {
    MoveInput { seq, dir, yaw: 0.5 }
}

// ------------------------------------------------------------- database ---

/// Creates an account with one character owned by the test core at `epoch`.
pub async fn create_character(pool: &PgPool, name: &str, position: Vec3, epoch: i64) -> Uuid {
    let account: Uuid = sqlx::query_scalar(
        "INSERT INTO accounts (username, password_hash) VALUES ($1, 'x') RETURNING id",
    )
    .bind(name)
    .fetch_one(pool)
    .await
    .unwrap();
    sqlx::query_scalar(
        "INSERT INTO characters (account_id, name, owner_core, owner_epoch, map_key, pos_x, pos_y, pos_z, yaw, hp)
         VALUES ($1, $2, $3, $4, 'meadow', $5, $6, $7, 1.25, 80) RETURNING id",
    )
    .bind(account)
    .bind(name)
    .bind(CORE_ID)
    .bind(epoch)
    .bind(position.x)
    .bind(position.y)
    .bind(position.z)
    .fetch_one(pool)
    .await
    .unwrap()
}

/// Saved position and whether it was written after the row was created.
pub async fn saved(pool: &PgPool, character: Uuid) -> (Vec3, bool) {
    let row: (f32, f32, f32, bool) = sqlx::query_as(
        "SELECT pos_x, pos_y, pos_z, saved_at > created_at FROM characters WHERE id = $1",
    )
    .bind(character)
    .fetch_one(pool)
    .await
    .unwrap();
    (Vec3::new(row.0, row.1, row.2), row.3)
}
