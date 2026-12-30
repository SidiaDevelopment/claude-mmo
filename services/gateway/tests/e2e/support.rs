//! The test environment and the QUIC test client.

use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Duration;

use protocol::*;
use quinn::crypto::rustls::QuicClientConfig;
use sqlx::PgPool;
use tokio::sync::{oneshot, SemaphorePermit};
use uuid::Uuid;

use crate::fake_core::{FakeCore, Options};
use crate::fake_edge::FakeEdge;
use crate::https::{client_tls, post, repo_file};
pub use crate::isolated::PATIENCE;
use crate::isolated::{environment_permit, small_pool, Isolated, WorldProcess, SECRET};

/// The real limits; see `HEARTBEAT_TIMEOUT`.
pub const HELLO_TIMEOUT: Duration = Duration::from_secs(5);
pub const ATTACH_TIMEOUT: Duration = Duration::from_secs(10);
const PASSWORD: &str = "password1";

pub struct Env {
    pub pool: PgPool,
    pub login: Isolated,
    pub login_addr: SocketAddr,
    pub login_grpc: SocketAddr,
    pub world: WorldProcess,
    pub chat: FakeEdge,
    pub social: FakeEdge,
    pub gateway: GatewayProcess,
    _permit: SemaphorePermit<'static>,
}

pub struct GatewayProcess {
    pub addr: SocketAddr,
    pub grpc: SocketAddr,
    /// Dropping it kills the gateway.
    _host: Isolated,
    stop: Option<oneshot::Sender<()>>,
    stopped: Option<oneshot::Receiver<()>>,
}

impl GatewayProcess {
    pub async fn start(id: &str, login: SocketAddr, [world, chat, social]: [String; 3]) -> Self {
        let any = SocketAddr::from(([127, 0, 0, 1], 0));
        let config = gateway_service::Config {
            gateway_id: id.into(),
            quic_addr: any,
            grpc_addr: any,
            login_grpc_url: format!("http://{login}"),
            world_grpc_url: world,
            chat_grpc_url: chat,
            social_grpc_url: social,
            tls_cert_path: repo_file("certs/server.pem"),
            tls_key_path: repo_file("certs/server.key"),
            internal_secret: SECRET.into(),
            hello_timeout: HELLO_TIMEOUT,
            attach_timeout: ATTACH_TIMEOUT,
            max_connections: 1000,
        };
        let host = Isolated::new();
        let gateway = host
            .run(async move { gateway_service::Gateway::bind(config).await.unwrap() })
            .await;
        let (addr, grpc) = (gateway.quic_addr().unwrap(), gateway.grpc_addr().unwrap());
        let (stop, stop_rx) = oneshot::channel::<()>();
        let (stopped_tx, stopped) = oneshot::channel();
        host.spawn(async move {
            let shutdown = async {
                if stop_rx.await.is_err() {
                    std::future::pending::<()>().await;
                }
            };
            gateway.run(shutdown).await.unwrap();
            let _ = stopped_tx.send(());
        });
        Self {
            addr,
            grpc,
            _host: host,
            stop: Some(stop),
            stopped: Some(stopped),
        }
    }

    pub fn request_stop(&mut self) {
        self.stop.take().unwrap().send(()).unwrap();
    }

    pub async fn wait_stopped(&mut self) {
        tokio::time::timeout(PATIENCE, self.stopped.take().unwrap())
            .await
            .expect("stops in time")
            .unwrap();
    }
}

impl Env {
    pub async fn new(pool: PgPool) -> Self {
        let _permit = environment_permit().await;
        let any = SocketAddr::from(([127, 0, 0, 1], 0));
        let config = login_service::Config {
            https_addr: any,
            grpc_addr: any,
            tls_cert_path: repo_file("certs/server.pem"),
            tls_key_path: repo_file("certs/server.key"),
            public_gateway_addr: "localhost:4433".into(),
            internal_secret: SECRET.into(),
            ticket_lifetime: Duration::from_secs(120),
            key_lifetime: Duration::from_secs(3600),
            ticket_cleanup_interval: Duration::from_secs(30),
            requests_per_ip_per_minute: 10_000,
            registrations_per_username_per_minute: 10_000,
            failed_logins_per_source_per_minute: 10_000,
            failed_logins_per_username_per_minute: 100_000,
            max_tracked_keys: 10_000,
        };
        let login_host = Isolated::new();
        let database = pool.connect_options();
        let login = login_host
            .run(async move {
                login_service::Login::bind(config, small_pool(&database))
                    .await
                    .unwrap()
            })
            .await;
        let (login_addr, login_grpc) = (login.https_addr().unwrap(), login.grpc_addr().unwrap());
        login_host.spawn(async move { login.run(std::future::pending()).await.unwrap() });
        let world = WorldProcess::start(&pool.connect_options()).await;
        let (chat, social) = (FakeEdge::start(0).await, FakeEdge::start(0).await);
        let urls = [world.url(), chat.url(), social.url()];
        let gateway = GatewayProcess::start("g1", login_grpc, urls).await;
        Self {
            pool,
            login: login_host,
            login_addr,
            login_grpc,
            world,
            chat,
            social,
            gateway,
            _permit,
        }
    }

    pub async fn with_core(pool: PgPool) -> (Self, FakeCore) {
        let env = Self::new(pool).await;
        let core = env.core("core-1", &["town"], 0).await;
        (env, core)
    }

    /// The cores of the town and of the meadow.
    pub async fn with_two_maps(pool: PgPool) -> (Self, FakeCore, FakeCore) {
        let (env, town) = Self::with_core(pool).await;
        let meadow = env.core("core-2", &["meadow"], 0).await;
        (env, town, meadow)
    }

    /// Another gateway for the same services.
    pub async fn gateway(&self, id: &str) -> GatewayProcess {
        let urls = [self.world.url(), self.chat.url(), self.social.url()];
        GatewayProcess::start(id, self.login_grpc, urls).await
    }

    pub async fn core(&self, id: &str, maps: &[&str], port: u16) -> FakeCore {
        FakeCore::start(Options {
            id: id.into(),
            maps: maps.iter().map(|m| m.to_string()).collect(),
            port,
            world_url: self.world.url(),
            database: (*self.pool.connect_options()).clone(),
        })
        .await
    }

    pub async fn register(&self, name: &str) {
        let body = serde_json::json!({ "username": name, "password": PASSWORD });
        assert_eq!(post(self.login_addr, "/v1/register", body).await.0, 201);
    }

    pub async fn ticket(&self, name: &str) -> String {
        let body = serde_json::json!({ "username": name, "password": PASSWORD });
        let (status, reply) = post(self.login_addr, "/v1/login", body).await;
        assert_eq!(status, 200, "{reply}");
        reply["ticket"].as_str().unwrap().to_owned()
    }

    /// Logs an existing account in, up to `HelloOk`.
    pub async fn log_in(&self, name: &str) -> TestClient {
        // The ticket first: the time for the hello starts with the connection,
        // and a login takes long on a busy machine.
        let ticket = self.ticket(name).await;
        let mut client = TestClient::connect(self.gateway.addr).await;
        client.hello(ticket).await;
        assert_eq!(client.recv().await, ServerMsg::HelloOk);
        client
    }

    /// A new account with one character, at character selection.
    pub async fn player(&self, name: &str) -> (TestClient, Uuid) {
        self.register(name).await;
        let mut client = self.log_in(name).await;
        client
            .send(&ClientMsg::CreateCharacter { name: name.into() })
            .await;
        match client.recv().await {
            ServerMsg::CharacterCreated { character } => (client, character.id),
            // When PostgreSQL stalls for more than 5 s the gateway stops
            // waiting, but world still creates the character. This is only
            // preparation; `characters` tests the answers.
            answer if answer == unavailable() => {
                let mut created = None;
                wait_until("the character is created after all", async || {
                    created = sqlx::query_scalar("SELECT id FROM characters WHERE name = $1")
                        .bind(name)
                        .fetch_optional(&self.pool)
                        .await
                        .unwrap();
                    created.is_some()
                })
                .await;
                (client, created.unwrap())
            }
            other => panic!("expected CharacterCreated, got {other:?}"),
        }
    }

    /// A new account whose character is in the world.
    pub async fn player_in_world(&self, name: &str) -> (TestClient, Uuid) {
        let (mut client, character) = self.player(name).await;
        client.enter(character).await;
        (client, character)
    }

    /// (owner_core, owner_epoch)
    pub async fn owner(&self, character: Uuid) -> (Option<String>, i64) {
        sqlx::query_as("SELECT owner_core, owner_epoch FROM characters WHERE id = $1")
            .bind(character)
            .fetch_one(&self.pool)
            .await
            .unwrap()
    }

    pub async fn wait_unowned(&self, character: Uuid) {
        wait_until("the character is released", async || {
            self.owner(character).await.0.is_none()
        })
        .await;
    }
}

pub async fn wait_until(what: &str, mut condition: impl AsyncFnMut() -> bool) {
    let deadline = tokio::time::Instant::now() + PATIENCE;
    while !condition().await {
        assert!(
            tokio::time::Instant::now() < deadline,
            "timed out waiting until {what}"
        );
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
}

pub struct TestClient {
    pub conn: quinn::Connection,
    /// Taken by tests that write from another task.
    pub tx: Option<quinn::SendStream>,
    rx: quinn::RecvStream,
    reader: FrameReader,
    social: Option<SocialSide>,
    _endpoint: quinn::Endpoint,
}

/// The client's end of its social stream.
pub struct SocialSide {
    pub tx: quinn::SendStream,
    rx: quinn::RecvStream,
    reader: FrameReader,
}

pub async fn quic_connect(addr: SocketAddr) -> (quinn::Endpoint, quinn::Connection) {
    let mut tls = client_tls();
    tls.alpn_protocols = vec![ALPN.to_vec()];
    let config = quinn::ClientConfig::new(Arc::new(QuicClientConfig::try_from(tls).unwrap()));
    let mut endpoint = quinn::Endpoint::client(SocketAddr::from(([127, 0, 0, 1], 0))).unwrap();
    endpoint.set_default_client_config(config);
    let conn = endpoint
        .connect(addr, "localhost")
        .unwrap()
        .await
        .expect("QUIC connection");
    (endpoint, conn)
}

impl TestClient {
    pub async fn connect(addr: SocketAddr) -> Self {
        let (endpoint, conn) = quic_connect(addr).await;
        let (tx, rx) = conn.open_bi().await.unwrap();
        Self {
            conn,
            tx: Some(tx),
            rx,
            reader: FrameReader::new(MAX_SERVER_FRAME),
            social: None,
            _endpoint: endpoint,
        }
    }

    pub fn stream(&mut self) -> &mut quinn::SendStream {
        self.tx.as_mut().expect("the sending half is still here")
    }

    pub async fn hello(&mut self, ticket: String) {
        self.send(&ClientMsg::Hello {
            protocol_version: PROTOCOL_VERSION,
            ticket,
        })
        .await;
    }

    pub async fn send(&mut self, msg: &ClientMsg) {
        self.stream()
            .write_all(&encode_frame(msg).unwrap())
            .await
            .expect("connection is open");
    }

    /// Next message, or `None` once the connection or stream has ended.
    pub async fn try_recv(&mut self) -> Option<ServerMsg> {
        loop {
            if let Some(frame) = self.reader.next_frame().unwrap() {
                return Some(decode(&frame).unwrap());
            }
            let chunk = tokio::time::timeout(PATIENCE, self.rx.read_chunk(65536, true)).await;
            match chunk.expect("a message in time") {
                Ok(Some(chunk)) => self.reader.push(&chunk.bytes),
                Ok(None) | Err(_) => return None,
            }
        }
    }

    pub async fn recv(&mut self) -> ServerMsg {
        self.try_recv().await.expect("connection is open")
    }

    /// The client must receive this as its last message, and then the
    /// connection must close.
    pub async fn expect_farewell(&mut self, last: ServerMsg) {
        let mut previous = None;
        while let Some(msg) = self.try_recv().await {
            previous = Some(msg);
        }
        assert_eq!(previous, Some(last));
        self.expect_closed().await;
    }

    pub async fn expect_closed(&self) {
        tokio::time::timeout(PATIENCE, self.conn.closed())
            .await
            .expect("closed in time");
    }

    pub async fn request_enter(&mut self, character: Uuid) -> ServerMsg {
        self.send(&ClientMsg::EnterWorld {
            character_id: character,
        })
        .await;
        self.recv().await
    }

    pub async fn enter(&mut self, character: Uuid) {
        self.send(&ClientMsg::EnterWorld {
            character_id: character,
        })
        .await;
        self.expect_entered(character).await;
    }

    pub async fn expect_entered(&mut self, character: Uuid) -> EnteredWorld {
        match self.recv().await {
            ServerMsg::EnteredWorld(e) => {
                assert_eq!(e.character_id, character);
                *e
            }
            other => panic!("expected EnteredWorld, got {other:?}"),
        }
    }

    /// Opens a (new) social stream. The gateway sees it with the first frame.
    pub async fn open_social(&mut self) {
        let opening = tokio::time::timeout(PATIENCE, self.conn.open_bi()).await;
        let (tx, rx) = opening.expect("a stream is allowed").unwrap();
        self.social = Some(SocialSide {
            tx,
            rx,
            reader: FrameReader::new(MAX_SERVER_FRAME),
        });
    }

    pub fn social(&mut self) -> &mut SocialSide {
        self.social.as_mut().expect("open_social was called")
    }

    pub async fn try_social_send(
        &mut self,
        request: &SocialRequest,
    ) -> Result<(), quinn::WriteError> {
        let frame = encode_frame(request).unwrap();
        self.social().tx.write_all(&frame).await
    }

    pub async fn social_send(&mut self, request: &SocialRequest) {
        self.try_social_send(request).await.expect("stream is open");
    }

    pub async fn social_recv(&mut self) -> SocialEvent {
        let social = self.social();
        loop {
            if let Some(frame) = social.reader.next_frame().unwrap() {
                return decode(&frame).unwrap();
            }
            let chunk = tokio::time::timeout(PATIENCE, social.rx.read_chunk(65536, true)).await;
            let chunk = chunk.expect("an event in time").unwrap();
            social.reader.push(&chunk.expect("stream is open").bytes);
        }
    }

    /// Tries until the backend has recovered.
    pub async fn enter_eventually(&mut self, character: Uuid) {
        let deadline = tokio::time::Instant::now() + PATIENCE;
        loop {
            match self.request_enter(character).await {
                ServerMsg::EnteredWorld(_) => return,
                ServerMsg::WorldRequestFailed {
                    error: WorldError::Unavailable,
                } => {}
                other => panic!("unexpected {other:?}"),
            }
            assert!(tokio::time::Instant::now() < deadline, "never recovered");
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    }

    /// Round trip to the gateway.
    pub async fn check_alive(&mut self) {
        self.send(&ClientMsg::Ping { nonce: 77 }).await;
        assert_eq!(self.recv().await, ServerMsg::Pong { nonce: 77 });
    }

    /// Round trip to the core.
    pub async fn check_playing(&mut self, req: u32) {
        let op = ItemRequest::Destroy { item: Uuid::nil() };
        self.send(&ClientMsg::Game(GameRequest::Item { req, op }))
            .await;
        assert_eq!(
            self.recv().await,
            ServerMsg::Game(GameEvent::ItemResult {
                req,
                result: Ok(())
            })
        );
    }

    pub fn send_move(&self, seq: u32) -> MoveInputs {
        let inputs = move_input(seq);
        self.conn
            .send_datagram(
                encode(&ClientDatagram::Move(inputs.clone()))
                    .unwrap()
                    .into(),
            )
            .unwrap();
        inputs
    }

    /// Sends a movement input until its echo arrives: datagrams may get lost
    /// when the machine is busy. No update with a higher number may come.
    pub async fn echo_move(&self, seq: u32) -> MoveUpdate {
        let deadline = tokio::time::Instant::now() + PATIENCE;
        while tokio::time::Instant::now() < deadline {
            self.send_move(seq);
            let echo = async {
                loop {
                    let update = self.recv_move().await.0;
                    assert!(update.tick <= seq, "stale movement {}", update.tick);
                    if update.tick == seq {
                        return update;
                    }
                }
            };
            if let Ok(update) = tokio::time::timeout(Duration::from_secs(2), echo).await {
                return update;
            }
        }
        panic!("no echo of movement {seq}");
    }

    /// Next movement datagram and its size.
    pub async fn recv_move(&self) -> (MoveUpdate, usize) {
        let datagram = tokio::time::timeout(PATIENCE, self.conn.read_datagram())
            .await
            .expect("in time")
            .unwrap();
        let ServerDatagram::Move(update) =
            decode(&datagram).expect("every datagram decodes on its own");
        (update, datagram.len())
    }
}

/// What `send_move` sends.
pub fn move_input(seq: u32) -> MoveInputs {
    MoveInputs {
        inputs: vec![MoveInput {
            seq,
            dir: [1.0, 0.0],
            yaw: 0.25,
        }],
    }
}

pub fn unavailable() -> ServerMsg {
    ServerMsg::WorldRequestFailed {
        error: WorldError::Unavailable,
    }
}

pub fn kicked(reason: KickReason) -> ServerMsg {
    ServerMsg::Kicked { reason }
}
