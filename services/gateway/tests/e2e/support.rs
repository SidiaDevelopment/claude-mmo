//! The test environment and the QUIC test client.

use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Duration;

use protocol::*;
use quinn::crypto::rustls::QuicClientConfig;
use sqlx::PgPool;
use tokio::sync::oneshot;
use uuid::Uuid;

use crate::fake_core::{FakeCore, Options};
use crate::https::{client_tls, post, repo_file};
use crate::isolated::{small_pool, Isolated, WorldProcess, SECRET};

pub const PATIENCE: Duration = Duration::from_secs(15);
const PASSWORD: &str = "password1";

pub struct Env {
    pub pool: PgPool,
    pub login: Isolated,
    pub login_addr: SocketAddr,
    pub login_grpc: SocketAddr,
    pub world: WorldProcess,
    pub gateway: GatewayProcess,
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
    pub async fn start(id: &str, login: SocketAddr, world: String) -> Self {
        let any = SocketAddr::from(([127, 0, 0, 1], 0));
        let config = gateway_service::Config {
            gateway_id: id.into(),
            quic_addr: any,
            grpc_addr: any,
            login_grpc_url: format!("http://{login}"),
            world_grpc_url: world,
            tls_cert_path: repo_file("certs/server.pem"),
            tls_key_path: repo_file("certs/server.key"),
            internal_secret: SECRET.into(),
            hello_timeout: Duration::from_secs(1),
            attach_timeout: Duration::from_secs(1),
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
        let any = SocketAddr::from(([127, 0, 0, 1], 0));
        let config = login_service::Config {
            https_addr: any,
            grpc_addr: any,
            tls_cert_path: repo_file("certs/server.pem"),
            tls_key_path: repo_file("certs/server.key"),
            public_gateway_addr: "localhost:4433".into(),
            internal_secret: SECRET.into(),
            ticket_lifetime: Duration::from_secs(30),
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
        let gateway = GatewayProcess::start("g1", login_grpc, world.url()).await;
        Self {
            pool,
            login: login_host,
            login_addr,
            login_grpc,
            world,
            gateway,
        }
    }

    pub async fn with_core(pool: PgPool) -> (Self, FakeCore) {
        let env = Self::new(pool).await;
        let core = env.core("core-1", &["meadow"], 0).await;
        (env, core)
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
        let mut client = TestClient::connect(self.gateway.addr).await;
        client.hello(self.ticket(name).await).await;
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
        let ServerMsg::CharacterCreated { character } = client.recv().await else {
            panic!("not created")
        };
        (client, character.id)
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
    _endpoint: quinn::Endpoint,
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
        match self.request_enter(character).await {
            ServerMsg::EnteredWorld(e) => assert_eq!(e.character_id, character),
            other => panic!("expected EnteredWorld, got {other:?}"),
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
        let inputs = MoveInputs {
            inputs: vec![MoveInput {
                seq,
                dir: [1.0, 0.0],
                yaw: 0.25,
            }],
        };
        self.conn
            .send_datagram(
                encode(&ClientDatagram::Move(inputs.clone()))
                    .unwrap()
                    .into(),
            )
            .unwrap();
        inputs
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

pub fn unavailable() -> ServerMsg {
    ServerMsg::WorldRequestFailed {
        error: WorldError::Unavailable,
    }
}

pub fn kicked(reason: KickReason) -> ServerMsg {
    ServerMsg::Kicked { reason }
}
