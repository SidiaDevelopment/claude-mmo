//! A real core running inside the test, with a fake world service and a fake
//! gateway around it. Everything talks real gRPC on loopback.
#![allow(dead_code)]

pub mod harness;
pub mod process;
pub mod realm;
pub mod stage;
pub mod tale;

use std::collections::HashMap;
use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

use core_service::config::{Config, Timings};
use core_service::service;
use core_service::store::{
    BoxFuture, CharacterSave, PgStore, Store, StoreError, StoredCharacter, Truth, Write,
};
use gamedata::ids::InvalidId;
use gamedata::GameData;
use protocol::{
    EnteredWorld, GameEvent, GameRequest, ItemId, MapId, MonsterId, MoveInput, MoveInputs,
    MoveUpdate, NpcId, ServerMsg, SkillId, Vec3,
};
use rpc::core::core_control_client::CoreControlClient;
use rpc::core::core_link_client::CoreLinkClient;
use rpc::core::gateway_to_core::Msg;
use rpc::core::*;
use rpc::world::world_registry_server::{WorldRegistry, WorldRegistryServer};
use rpc::world::*;
use rules::Place;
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

/// Data made for the tests: fixed monsters in known places.
pub fn data_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/data")
}

/// The data the game is played with.
pub fn real_data_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../data")
}

// ------------------------------------------------------- things by their keys ---

/// The test data, for looking up ids. Tests may play with a changed copy, but
/// the ids are the same.
pub fn data() -> &'static GameData {
    static DATA: OnceLock<GameData> = OnceLock::new();
    DATA.get_or_init(|| GameData::load(data_dir()).unwrap())
}

/// The long and empty map that [`harness::Harness::new`] adds.
pub const FIELD: MapId = MapId(1100);
/// The key the tests use for an item that is no longer in the data.
pub const GONE: &str = "gone_from_the_data";

pub fn item(key: &str) -> ItemId {
    if key == GONE {
        return ItemId(60_000);
    }
    data().items[key].id
}

pub fn item_key(id: ItemId) -> String {
    data().items.label(id).into_owned()
}

pub fn skill(key: &str) -> SkillId {
    if key == "nonsense" {
        return SkillId(60_000);
    }
    data().skills[key].id
}

pub fn monster(key: &str) -> MonsterId {
    data().monsters[key].id
}

pub fn npc(key: &str) -> NpcId {
    data().npcs[key].id
}

pub fn map(key: &str) -> MapId {
    match key {
        "field" => FIELD,
        // Only in the data of the game.
        "town" => MapId(1),
        key => data().maps[key].id,
    }
}

pub fn map_key(id: MapId) -> String {
    match id {
        FIELD => "field".into(),
        id => data().maps.label(id).into_owned(),
    }
}

/// The map of a gRPC message or of a database row.
pub fn map_key_of(id: impl TryInto<MapId, Error = InvalidId>) -> String {
    map_key(id.try_into().unwrap())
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
    pub transfers: Mutex<Vec<TransferCharacterRequest>>,
    pub transfer: Mutex<Transfer>,
    pub pool: OnceLock<PgPool>,
}

/// What the fake world does when asked for a transfer.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub enum Transfer {
    /// The real thing: new owner in the database, admission by the new core.
    #[default]
    Move,
    /// The target cannot be reached: nothing changes.
    Refuse,
    /// The character ends up offline.
    Lose,
    Error,
    Hang,
    /// Moves the character, but the answer gets lost.
    MoveAndError,
    MoveAndHang,
}

impl WorldLog {
    /// Moves the ownership and admits the character on the target core.
    async fn move_character(&self, r: &TransferCharacterRequest) -> TransferCharacterReply {
        let pool = self.pool.get().unwrap();
        let host = {
            let cores = self.registrations.lock().unwrap();
            let host = cores
                .iter()
                .rev()
                .find(|c| c.map_ids.contains(&r.target_map_id));
            host.cloned()
        };
        let still_owner = TransferCharacterReply {
            still_owner: true,
            ..Default::default()
        };
        let Some(host) = host else {
            return still_owner;
        };
        let character: Uuid = r.character_id.parse().unwrap();
        let epoch: Option<i64> = sqlx::query_scalar(
            "UPDATE characters SET owner_core = $4, owner_epoch = owner_epoch + 1, map_id = $5, pos_x = $6, pos_z = $7
             WHERE id = $1 AND owner_core = $2 AND owner_epoch = $3 RETURNING owner_epoch",
        )
        .bind(character)
        .bind(&r.core_id)
        .bind(r.owner_epoch)
        .bind(&host.core_id)
        .bind(r.target_map_id as i32)
        .bind(r.target_x)
        .bind(r.target_z)
        .fetch_optional(pool)
        .await
        .unwrap();
        let Some(epoch) = epoch else {
            return TransferCharacterReply::default();
        };
        let channel = svc_common::lazy_channel(&host.grpc_addr).unwrap();
        let admitted =
            CoreControlClient::with_interceptor(channel, AttachSecret::new(SECRET).unwrap())
                .admit_character(AdmitCharacterRequest {
                    character_id: r.character_id.clone(),
                    owner_epoch: epoch,
                    account_id: String::new(),
                })
                .await;
        if admitted.is_err() {
            // Puts it back where it was, as the property of nobody.
            sqlx::query(
                "UPDATE characters SET owner_core = NULL, owner_epoch = owner_epoch + 1, map_id = $2, pos_x = $3, pos_z = $4
                 WHERE id = $1 AND owner_epoch = $5",
            )
            .bind(character)
            .bind(r.source_map_id as i32)
            .bind(r.source_x)
            .bind(r.source_z)
            .bind(epoch)
            .execute(pool)
            .await
            .unwrap();
            return TransferCharacterReply::default();
        }
        TransferCharacterReply {
            moved: true,
            still_owner: false,
            core_id: host.core_id,
            core_grpc_addr: host.grpc_addr,
            owner_epoch: epoch,
        }
    }
}

struct FakeWorld(Arc<WorldLog>);

#[tonic::async_trait]
impl WorldRegistry for FakeWorld {
    async fn register_core(
        &self,
        r: Request<RegisterCoreRequest>,
    ) -> Result<Response<RegisterCoreReply>, Status> {
        self.0.registrations.lock().unwrap().push(r.into_inner());
        Ok(Response::new(RegisterCoreReply::default()))
    }
    async fn heartbeat(
        &self,
        _: Request<HeartbeatRequest>,
    ) -> Result<Response<HeartbeatReply>, Status> {
        self.0.heartbeats.fetch_add(1, Ordering::SeqCst);
        Ok(Response::new(HeartbeatReply {
            known: !self.0.forget.swap(false, Ordering::SeqCst),
            peers: Vec::new(),
        }))
    }
    async fn get_clock(
        &self,
        _: Request<GetClockRequest>,
    ) -> Result<Response<GetClockReply>, Status> {
        Ok(Response::new(GetClockReply {
            tick_zero_unix_ms: 1_700_000_000_000,
        }))
    }
    async fn hand_over_character(
        &self,
        _: Request<HandOverCharacterRequest>,
    ) -> Result<Response<HandOverCharacterReply>, Status> {
        Err(Status::unimplemented("this world knows no areas"))
    }
    async fn release_character(
        &self,
        r: Request<ReleaseCharacterRequest>,
    ) -> Result<Response<ReleaseCharacterReply>, Status> {
        if self.0.refuse_releases.load(Ordering::SeqCst) {
            return Err(Status::unavailable("database down"));
        }
        let r = r.into_inner();
        self.0
            .releases
            .lock()
            .unwrap()
            .push((r.character_id.parse().unwrap(), r.owner_epoch));
        Ok(Response::new(ReleaseCharacterReply {}))
    }
    async fn transfer_character(
        &self,
        r: Request<TransferCharacterRequest>,
    ) -> Result<Response<TransferCharacterReply>, Status> {
        let r = r.into_inner();
        self.0.transfers.lock().unwrap().push(r.clone());
        let mode = *self.0.transfer.lock().unwrap();
        match mode {
            Transfer::Move => Ok(Response::new(self.0.move_character(&r).await)),
            Transfer::Refuse => Ok(Response::new(TransferCharacterReply {
                still_owner: true,
                ..Default::default()
            })),
            Transfer::Lose => {
                sqlx::query(
                    "UPDATE characters SET owner_core = NULL, owner_epoch = owner_epoch + 1 WHERE id = $1",
                )
                .bind(r.character_id.parse::<Uuid>().unwrap())
                .execute(self.0.pool.get().unwrap())
                .await
                .unwrap();
                Ok(Response::new(TransferCharacterReply::default()))
            }
            Transfer::Error => Err(Status::unavailable("injected")),
            Transfer::Hang => std::future::pending().await,
            Transfer::MoveAndError => {
                self.0.move_character(&r).await;
                Err(Status::unavailable("injected"))
            }
            Transfer::MoveAndHang => {
                self.0.move_character(&r).await;
                std::future::pending().await
            }
        }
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

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Fault {
    None,
    /// Nothing is written, and the core is told so.
    Fail,
    Hang,
    /// Item writes happen, but the answer gets lost.
    LoseAnswer,
    /// Item writes do not happen, and the core cannot tell.
    LoseWrite,
    /// The same, but only for the next write.
    LoseOneWrite,
}

/// The real store with a switch to break it.
pub struct TestStore {
    inner: PgStore,
    pub fault: Mutex<Fault>,
    pub saves_started: AtomicUsize,
}

impl TestStore {
    pub fn new(pool: &PgPool) -> Self {
        Self::of_core(pool, CORE_ID)
    }

    pub fn of_core(pool: &PgPool, core_id: &str) -> Self {
        Self::around(PgStore::new(pool.clone(), core_id))
    }

    pub fn around(inner: PgStore) -> Self {
        Self {
            inner,
            fault: Mutex::new(Fault::None),
            saves_started: AtomicUsize::new(0),
        }
    }

    pub fn set(&self, fault: Fault) {
        *self.fault.lock().unwrap() = fault;
    }

    async fn trip(&self) -> Result<(), StoreError> {
        let fault = *self.fault.lock().unwrap();
        match fault {
            Fault::Fail => Err(StoreError::Unavailable("injected".into())),
            Fault::Hang => std::future::pending().await,
            _ => Ok(()),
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
    fn save(&self, save: CharacterSave) -> BoxFuture<'_, Result<i64, StoreError>> {
        Box::pin(async move {
            self.saves_started.fetch_add(1, Ordering::SeqCst);
            self.trip().await?;
            self.inner.save(save).await
        })
    }
    fn write(&self, write: Write) -> BoxFuture<'_, Result<(), StoreError>> {
        Box::pin(async move {
            self.trip().await?;
            let fault = *self.fault.lock().unwrap();
            if fault == Fault::LoseOneWrite {
                self.set(Fault::None);
            }
            if matches!(fault, Fault::LoseWrite | Fault::LoseOneWrite) {
                return Err(StoreError::Uncertain("injected".into()));
            }
            self.inner.write(write).await?;
            match fault {
                Fault::LoseAnswer => Err(StoreError::Uncertain("injected".into())),
                _ => Ok(()),
            }
        })
    }
    fn truth(
        &self,
        character: Uuid,
        epoch: i64,
        op: Uuid,
    ) -> BoxFuture<'_, Result<Truth, StoreError>> {
        Box::pin(async move {
            self.trip().await?;
            self.inner.truth(character, epoch, op).await
        })
    }
    fn owns(&self, character: Uuid, epoch: i64) -> BoxFuture<'_, Result<bool, StoreError>> {
        Box::pin(async move {
            self.trip().await?;
            self.inner.owns(character, epoch).await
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
        let _ = world.pool.set(pool.clone());
        Self::start_with_world(pool, timings, world_url, world).await
    }

    pub async fn start_with_world(
        pool: &PgPool,
        timings: Timings,
        world_url: String,
        world: Arc<WorldLog>,
    ) -> Self {
        Self::start_with(Arc::new(TestStore::new(pool)), timings, world_url, world).await
    }

    pub async fn start_with(
        store: Arc<TestStore>,
        timings: Timings,
        world_url: String,
        world: Arc<WorldLog>,
    ) -> Self {
        let maps = &["meadow", "arena", "crowd"];
        let social_url = "http://127.0.0.1:9";
        Self::start_as(CORE_ID, maps, store, timings, world_url, world, social_url).await
    }

    pub async fn start_as(
        core_id: &str,
        maps: &[&str],
        store: Arc<TestStore>,
        timings: Timings,
        world_url: String,
        world: Arc<WorldLog>,
        social_url: &str,
    ) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let config = Config {
            core_id: core_id.into(),
            maps: maps.iter().map(|m| m.to_string()).collect(),
            area: None,
            advertise_url: format!("http://{address}"),
            world_url,
            social_url: social_url.into(),
            database_url: String::new(),
            secret: SECRET.into(),
            data_dir: data_dir(),
            logout_seconds: None,
            story_reload: false,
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
            .map(|r| map_key_of(r.into_inner().map_id))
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
    Transferred(Transferred),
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
            handed_over: false,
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

    pub async fn request(&self, character: Uuid, session: &str, request: GameRequest) {
        self.send_game_bytes(character, session, protocol::encode(&request).unwrap())
            .await;
    }

    /// Waits for a game event of a session that `pick` accepts.
    pub async fn game<T>(
        &mut self,
        what: &str,
        session: &str,
        mut pick: impl FnMut(GameEvent) -> Option<T>,
    ) -> T {
        self.until(what, |e| match e {
            Event::Message(s, ServerMsg::Game(event)) if s == session => pick(event),
            _ => None,
        })
        .await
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
            core_to_gateway::Msg::Transferred(t) => Event::Transferred(t),
            core_to_gateway::Msg::HandedOver(h) => panic!("nobody asked for {h:?}"),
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

    /// Waits until the character of a session is on another core.
    pub async fn transferred(&mut self, session: &str) -> Transferred {
        self.until("Transferred", |e| match e {
            Event::Transferred(t) if t.session_id == session => Some(t),
            Event::Dropped(s, _, reason) if s == session => panic!("dropped: {reason:?}"),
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

// ------------------------------------------------- database connection ---

/// Stands between a core and PostgreSQL and can cut all connections.
pub struct Proxy {
    pub address: SocketAddr,
    open: Arc<tokio::sync::watch::Sender<bool>>,
}

impl Proxy {
    pub async fn start(server: String) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let open = Arc::new(tokio::sync::watch::channel(true).0);
        let gate = open.clone();
        tokio::spawn(async move {
            while let Ok((mut client, _)) = listener.accept().await {
                let mut gate = gate.subscribe();
                let server = server.clone();
                tokio::spawn(async move {
                    if !*gate.borrow_and_update() {
                        return;
                    }
                    let Ok(mut upstream) = tokio::net::TcpStream::connect(server).await else {
                        return;
                    };
                    tokio::select! {
                        _ = tokio::io::copy_bidirectional(&mut client, &mut upstream) => {}
                        _ = gate.wait_for(|open| !open) => {}
                    }
                });
            }
        });
        Self { address, open }
    }

    pub fn set_open(&self, open: bool) {
        self.open.send_replace(open);
    }
}

/// `DATABASE_URL` with the name of the test's own database, and its server.
pub fn database_url(pool: &PgPool) -> (String, String) {
    let url = std::env::var("DATABASE_URL").unwrap();
    let database = pool.connect_options().get_database().unwrap().to_owned();
    let (base, _) = url.rsplit_once('/').unwrap();
    let server = base.rsplit_once('@').unwrap().1.to_owned();
    (format!("{base}/{database}"), server)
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
        "INSERT INTO characters (account_id, name, owner_core, owner_epoch, map_id, pos_x, pos_y, pos_z, yaw, hp)
         VALUES ($1, $2, $3, $4, 2, $5, $6, $7, 1.25, 80) RETURNING id",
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

/// Gives a character an item with a proper audit trail.
pub async fn give_item(pool: &PgPool, character: Uuid, template: &str, place: Place) -> Uuid {
    give_stack(pool, character, template, place, 1).await
}

pub async fn give_stack(
    pool: &PgPool,
    character: Uuid,
    template: &str,
    place: Place,
    quantity: i32,
) -> Uuid {
    let id = Uuid::new_v4();
    let (location, slot) = match place {
        Place::Bag(slot) => ("bag", slot as i16),
        Place::Equipped(slot) => ("equipped", slot as i16),
    };
    sqlx::query(
        "WITH item AS (
             INSERT INTO items (id, template_id, owner_character_id, location, slot, minted_from, quantity)
             VALUES ($1, $2, $3, $4, $5, $1, $6))
         INSERT INTO item_audit (item_id, template_id, action, reason, character_id, to_location, to_slot, core_id,
             owner_epoch, quantity, op_id)
         VALUES ($1, $2, 'mint', 'loot', $3, $4, $5, 'test', 0, $6, $1)",
    )
    .bind(id)
    .bind(i32::from(item(template)))
    .bind(character)
    .bind(location)
    .bind(slot)
    .bind(quantity)
    .execute(pool)
    .await
    .unwrap();
    id
}

/// Gives a character gold with a proper audit trail.
pub async fn give_gold(pool: &PgPool, character: Uuid, amount: i64) {
    sqlx::query(
        "WITH paid AS (UPDATE characters SET gold = gold + $2 WHERE id = $1 RETURNING gold)
         INSERT INTO gold_audit (character_id, delta, balance_after, reason, op_id, core_id, owner_epoch)
         SELECT $1, $2, gold, 'loot', $3, 'test', 0 FROM paid",
    )
    .bind(character)
    .bind(amount)
    .bind(Uuid::new_v4())
    .execute(pool)
    .await
    .unwrap();
}

pub async fn gold_of(pool: &PgPool, character: Uuid) -> i64 {
    sqlx::query_scalar("SELECT gold FROM characters WHERE id = $1")
        .bind(character)
        .fetch_one(pool)
        .await
        .unwrap()
}

/// The item rows of a character: id, template and place.
pub async fn item_rows(pool: &PgPool, character: Uuid) -> HashMap<Uuid, (String, Place)> {
    let stacks = stack_rows(pool, character).await;
    let rows = stacks.into_iter();
    rows.map(|(id, (template, place, _))| (id, (template, place)))
        .collect()
}

/// The same with quantities.
pub async fn stack_rows(pool: &PgPool, character: Uuid) -> HashMap<Uuid, (String, Place, u16)> {
    let rows: Vec<(Uuid, i32, String, i16, i32)> = sqlx::query_as(
        "SELECT id, template_id, location, slot, quantity FROM items WHERE owner_character_id = $1",
    )
    .bind(character)
    .fetch_all(pool)
    .await
    .unwrap();
    rows.into_iter()
        .map(|(id, template, location, slot, quantity)| {
            let place = if location == "bag" {
                Place::Bag(slot as u16)
            } else {
                Place::Equipped(slot as u16)
            };
            (
                id,
                (
                    item_key(template.try_into().unwrap()),
                    place,
                    quantity as u16,
                ),
            )
        })
        .collect()
}

/// The four consistency views must always be empty.
pub async fn assert_audit_clean(pool: &PgPool) {
    let counts: (i64, i64, i64, i64) = sqlx::query_as(
        "SELECT (SELECT count(*) FROM item_audit_mismatches), (SELECT count(*) FROM item_audit_chain_breaks),
                (SELECT count(*) FROM gold_audit_mismatches), (SELECT count(*) FROM gold_audit_unbalanced_trades)",
    )
    .fetch_one(pool)
    .await
    .unwrap();
    assert_eq!(counts, (0, 0, 0, 0));
}

/// Moves a character to a place on a map before it enters.
pub async fn place_on(pool: &PgPool, character: Uuid, map: &str, x: f32, z: f32) {
    sqlx::query("UPDATE characters SET map_id = $2, pos_x = $3, pos_z = $4 WHERE id = $1")
        .bind(character)
        .bind(i32::from(self::map(map)))
        .bind(x)
        .bind(z)
        .execute(pool)
        .await
        .unwrap();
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
