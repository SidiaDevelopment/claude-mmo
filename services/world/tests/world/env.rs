//! The world service, its database and its callers.

use std::time::Duration;

use rpc::world::world_registry_client::WorldRegistryClient;
use rpc::world::world_sessions_client::WorldSessionsClient;
use rpc::world::*;
use sqlx::PgPool;
use svc_common::AttachSecret;
use tokio::sync::SemaphorePermit;
use tonic::service::interceptor::InterceptedService;
use tonic::transport::Channel;
use tonic::{Code, Status};
use uuid::Uuid;

use crate::fake_core::{map_key, FakeCore, Options};
use crate::isolated::{environment_permit, WorldProcess, PATIENCE, SECRET};

pub type Registry = WorldRegistryClient<InterceptedService<Channel, AttachSecret>>;

/// Where the database says a character is.
#[derive(Debug, Clone, PartialEq)]
pub struct Row {
    pub map: String,
    pub at: (f32, f32),
    pub owner: Option<String>,
    pub epoch: i64,
}

pub type Client = WorldSessionsClient<InterceptedService<Channel, AttachSecret>>;

pub struct Env {
    pub pool: PgPool,
    pub world: WorldProcess,
    pub client: Client,
    _permit: SemaphorePermit<'static>,
}

impl Env {
    pub async fn new(pool: PgPool) -> Self {
        let data = concat!(env!("CARGO_MANIFEST_DIR"), "/../../data");
        Self::with_data(pool, data.into()).await
    }

    pub async fn with_data(pool: PgPool, data: std::path::PathBuf) -> Self {
        let _permit = environment_permit().await;
        let world = WorldProcess::start_with(&pool.connect_options(), data).await;
        let client = connect(&world.url());
        Self {
            pool,
            world,
            client,
            _permit,
        }
    }

    pub async fn core(&self, id: &str, maps: &[&str]) -> FakeCore {
        self.core_on_port(id, maps, 0).await
    }

    /// The core of one area of the large map.
    pub async fn area_core(&self, area: u8) -> FakeCore {
        FakeCore::start(Options {
            id: format!("core-a{area}"),
            maps: vec!["world".into()],
            area: Some(area),
            port: 0,
            world_url: self.world.url(),
            database: (*self.pool.connect_options()).clone(),
        })
        .await
    }

    pub async fn core_on_port(&self, id: &str, maps: &[&str], port: u16) -> FakeCore {
        FakeCore::start(Options {
            id: id.into(),
            maps: maps.iter().map(|m| m.to_string()).collect(),
            area: None,
            port,
            world_url: self.world.url(),
            database: (*self.pool.connect_options()).clone(),
        })
        .await
    }

    pub async fn account(&self, name: &str) -> Uuid {
        sqlx::query_scalar(
            "INSERT INTO accounts (username, password_hash) VALUES ($1, 'x') RETURNING id",
        )
        .bind(name)
        .fetch_one(&self.pool)
        .await
        .unwrap()
    }

    pub async fn create(&self, account: Uuid, name: &str) -> Result<CharacterInfo, Status> {
        let request = CreateCharacterRequest {
            account_id: account.to_string(),
            name: name.into(),
        };
        self.client
            .clone()
            .create_character(request)
            .await
            .map(|r| r.into_inner().character.unwrap())
    }

    pub async fn open(&self, gateway: &str, account: Uuid) -> Uuid {
        let session = Uuid::new_v4();
        let request = OpenSessionRequest {
            gateway_id: gateway.into(),
            session_id: session.to_string(),
            account_id: account.to_string(),
        };
        self.client.clone().open_session(request).await.unwrap();
        session
    }

    pub async fn enter(
        &self,
        account: Uuid,
        session: Uuid,
        character: Uuid,
    ) -> Result<EnterWorldReply, Status> {
        let request = EnterWorldRequest {
            account_id: account.to_string(),
            session_id: session.to_string(),
            character_id: character.to_string(),
        };
        self.client
            .clone()
            .enter_world(request)
            .await
            .map(|r| r.into_inner())
    }

    pub async fn watch(&self, gateway: &str) -> tonic::Streaming<GatewayEvent> {
        let request = WatchGatewayRequest {
            gateway_id: gateway.into(),
        };
        self.client
            .clone()
            .watch_gateway(request)
            .await
            .unwrap()
            .into_inner()
    }

    /// (owner_core, owner_epoch)
    pub async fn owner(&self, character: Uuid) -> (Option<String>, i64) {
        sqlx::query_as("SELECT owner_core, owner_epoch FROM characters WHERE id = $1")
            .bind(character)
            .fetch_one(&self.pool)
            .await
            .unwrap()
    }

    pub async fn row(&self, character: Uuid) -> Row {
        let (map, x, z, owner, epoch): (i32, f32, f32, Option<String>, i64) = sqlx::query_as(
            "SELECT map_id, pos_x, pos_z, owner_core, owner_epoch FROM characters WHERE id = $1",
        )
        .bind(character)
        .fetch_one(&self.pool)
        .await
        .unwrap();
        Row {
            map: map_key(map),
            at: (x, z),
            owner,
            epoch,
        }
    }

    /// Tries with new sessions until the backend has recovered.
    pub async fn enter_eventually(&self, account: Uuid, character: Uuid) -> EnterWorldReply {
        let deadline = tokio::time::Instant::now() + PATIENCE;
        loop {
            match open_and_enter(self.client.clone(), account, character).await {
                Ok(reply) => return reply,
                Err(e) => assert!(
                    matches!(
                        e.code(),
                        Code::Unavailable | Code::Unknown | Code::Cancelled
                    ),
                    "{e}"
                ),
            }
            assert!(tokio::time::Instant::now() < deadline, "never recovered");
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    }

    pub fn registry(&self) -> Registry {
        WorldRegistryClient::with_interceptor(
            svc_common::lazy_channel(&self.world.url()).unwrap(),
            AttachSecret::new(SECRET).unwrap(),
        )
    }

    /// An account with a session and one character.
    pub async fn player(&self, name: &str) -> (Uuid, Uuid, Uuid) {
        let account = self.account(name).await;
        let character = self
            .create(account, name)
            .await
            .unwrap()
            .id
            .parse()
            .unwrap();
        (account, self.open("g1", account).await, character)
    }
}

pub fn connect(url: &str) -> Client {
    WorldSessionsClient::with_interceptor(
        svc_common::lazy_channel(url).unwrap(),
        AttachSecret::new(SECRET).unwrap(),
    )
}

pub async fn wait_until(what: &str, mut condition: impl AsyncFnMut() -> bool) {
    let deadline = tokio::time::Instant::now() + PATIENCE;
    while !condition().await {
        assert!(
            tokio::time::Instant::now() < deadline,
            "timed out waiting until {what}"
        );
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
}

pub fn owned_by(core: &str, epoch: i64) -> (Option<String>, i64) {
    (Some(core.to_owned()), epoch)
}

/// A second login that goes straight into the world.
pub async fn open_and_enter(
    mut client: Client,
    account: Uuid,
    character: Uuid,
) -> Result<EnterWorldReply, Status> {
    let session_id = Uuid::new_v4().to_string();
    let open = OpenSessionRequest {
        gateway_id: "g1".into(),
        session_id: session_id.clone(),
        account_id: account.to_string(),
    };
    client.open_session(open).await?;
    let enter = EnterWorldRequest {
        account_id: account.to_string(),
        session_id,
        character_id: character.to_string(),
    };
    client.enter_world(enter).await.map(|r| r.into_inner())
}
