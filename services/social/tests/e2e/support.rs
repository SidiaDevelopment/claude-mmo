//! A social service that can be killed and restarted, characters in a real
//! database, and shorthands for a fake gateway.

use std::net::SocketAddr;
use std::time::Duration;

use edge_link::fake_gateway::{Client, Edge, FakeGateway, Isolated, WAIT};
use protocol::{
    MapId, MemberView, SocialError, SocialEvent, SocialNotice, SocialRequest, SocialState,
};
use rpc::social::social_directory_client::SocialDirectoryClient;
use rpc::social::ChatContext;
use social_service::{Config, Social};
use sqlx::postgres::{PgConnectOptions, PgPool, PgPoolOptions};
use svc_common::AttachSecret;
use tonic::service::interceptor::InterceptedService;
use tonic::transport::Channel;
use uuid::Uuid;

pub const TOWN: MapId = MapId(1);
pub const MEADOW: MapId = MapId(2);
pub const SECRET: &str = "test-secret-0123456789";
pub const GRACE: Duration = Duration::from_millis(700);

pub type Directory = SocialDirectoryClient<InterceptedService<Channel, AttachSecret>>;

pub struct Env {
    pub pool: PgPool,
    pub config: Config,
    service: Isolated,
    pub gateway: FakeGateway,
}

pub fn test_config() -> Config {
    let mut config = Config::new(SocketAddr::from(([127, 0, 0, 1], 0)), SECRET.into());
    config.grace = GRACE;
    config
}

impl Env {
    pub async fn new(pool: PgPool) -> Self {
        Self::with(pool, test_config()).await
    }

    pub async fn with(pool: PgPool, mut config: Config) -> Self {
        let service = launch(&mut config, &pool.connect_options()).await;
        let gateway = connect(&config, "g1").await;
        Self {
            pool,
            config,
            service,
            gateway,
        }
    }

    pub fn kill(&mut self) {
        self.service.kill();
    }

    /// Starts the service again on the same port and database; the gateway
    /// reconnects but has not announced anyone yet.
    pub async fn restart(&mut self) {
        self.kill();
        self.service = launch(&mut self.config, &self.pool.connect_options()).await;
        self.gateway = connect(&self.config, "g1").await;
    }

    pub fn url(&self) -> String {
        format!("http://{}", self.config.grpc_addr)
    }

    pub fn directory(&self) -> Directory {
        SocialDirectoryClient::with_interceptor(
            svc_common::lazy_channel(&self.url()).unwrap(),
            AttachSecret::new(SECRET).unwrap(),
        )
    }

    pub async fn context(&self, who: &Client) -> ChatContext {
        let request = rpc::social::GetChatContextRequest {
            character_id: who.character.to_string(),
        };
        let reply = self.directory().get_chat_context(request).await;
        reply.unwrap().into_inner()
    }

    /// A character that is not online.
    pub async fn character(&self, name: &str) -> Client {
        create_character(&self.pool, name).await
    }

    /// A character that has entered `town` and received its first state.
    pub async fn player(&self, name: &str) -> Client {
        let client = self.character(name).await;
        self.enter(&client, TOWN).await;
        client
    }

    pub async fn enter(&self, client: &Client, map: MapId) -> SocialState {
        self.gateway.online(client, map).await;
        self.state(client, |_| true).await
    }

    pub async fn ask(&self, client: &Client, request: SocialRequest) {
        self.gateway.request(client, request).await;
    }

    /// Asks and expects a refusal.
    pub async fn refused(&self, client: &Client, request: SocialRequest, error: SocialError) {
        self.ask(client, request.clone()).await;
        let event = self
            .gateway
            .next_where(client, |e| matches!(e, SocialEvent::RequestFailed { .. }))
            .await;
        assert_eq!(event, SocialEvent::RequestFailed { error }, "{request:?}");
    }

    /// The next state that satisfies `wanted`.
    pub async fn state(
        &self,
        client: &Client,
        wanted: impl Fn(&SocialState) -> bool,
    ) -> SocialState {
        let event = self
            .gateway
            .next_where(client, |e| matches!(e, SocialEvent::State(s) if wanted(s)))
            .await;
        match event {
            SocialEvent::State(state) => *state,
            _ => unreachable!(),
        }
    }

    pub async fn notice(&self, client: &Client, notice: SocialNotice) {
        let wanted = SocialEvent::Notice(notice);
        self.gateway.next_where(client, |e| *e == wanted).await;
    }

    /// `who` joins the party of `leader` through an invitation.
    pub async fn team_up(&self, leader: &Client, who: &Client) {
        self.ask(leader, party_invite(who)).await;
        self.gateway
            .next_where(who, |e| matches!(e, SocialEvent::PartyInvited { .. }))
            .await;
        self.ask(who, party_accept(leader)).await;
        for client in [leader, who] {
            self.state(client, |s| party(s).contains(&who.name)).await;
        }
    }

    pub async fn found_guild(&self, leader: &Client, name: &str) {
        self.ask(leader, SocialRequest::GuildCreate { name: name.into() })
            .await;
        self.state(leader, |s| s.guild.is_some()).await;
    }

    pub async fn recruit(&self, leader: &Client, who: &Client, guild: &str) {
        self.ask(leader, guild_invite(who)).await;
        self.gateway
            .next_where(who, |e| matches!(e, SocialEvent::GuildInvited { .. }))
            .await;
        self.ask(
            who,
            SocialRequest::GuildAccept {
                guild: guild.into(),
            },
        )
        .await;
        for client in [leader, who] {
            self.state(client, |s| guild_names(s).contains(&who.name))
                .await;
        }
    }

    pub async fn count(&self, sql: &'static str) -> i64 {
        sqlx::query_scalar(sql).fetch_one(&self.pool).await.unwrap()
    }
}

pub async fn connect(config: &Config, id: &str) -> FakeGateway {
    let url = format!("http://{}", config.grpc_addr);
    FakeGateway::connect(Edge::Social, &url, id, SECRET).await
}

/// Starts the service and stores the address it listens on in `config`.
async fn launch(config: &mut Config, database: &PgConnectOptions) -> Isolated {
    let service = Isolated::new();
    let (wanted, database) = (config.clone(), database.clone());
    let social = service
        .run(async move {
            // Small: many tests share one PostgreSQL.
            let pool = PgPoolOptions::new()
                .max_connections(4)
                .acquire_timeout(Duration::from_secs(2))
                .connect_lazy_with(database);
            Social::bind(wanted, pool).await.unwrap()
        })
        .await;
    config.grpc_addr = social.grpc_addr().unwrap();
    service.spawn(async move { social.run(std::future::pending()).await.unwrap() });
    service
}

pub async fn create_character(pool: &PgPool, name: &str) -> Client {
    let id: Uuid = sqlx::query_scalar(
        "WITH a AS (INSERT INTO accounts (username, password_hash) VALUES ($1, 'x') RETURNING id)
         INSERT INTO characters (account_id, name, map_id, pos_x, pos_y, pos_z, hp)
         SELECT id, $1, 1, 0, 0, 0, 1 FROM a RETURNING id",
    )
    .bind(name)
    .fetch_one(pool)
    .await
    .unwrap();
    Client::new(id, name)
}

pub async fn within<T>(work: impl std::future::Future<Output = T>) -> T {
    tokio::time::timeout(WAIT, work).await.expect("in time")
}

pub fn party_invite(who: &Client) -> SocialRequest {
    SocialRequest::PartyInvite {
        name: who.name.clone(),
    }
}
pub fn party_accept(from: &Client) -> SocialRequest {
    SocialRequest::PartyAccept {
        from: from.name.clone(),
    }
}
pub fn party_kick(who: &Client) -> SocialRequest {
    SocialRequest::PartyKick {
        name: who.name.clone(),
    }
}
pub fn guild_invite(who: &Client) -> SocialRequest {
    SocialRequest::GuildInvite {
        name: who.name.clone(),
    }
}
pub fn guild_kick(who: &Client) -> SocialRequest {
    SocialRequest::GuildKick {
        name: who.name.clone(),
    }
}
pub fn friend_add(name: &str) -> SocialRequest {
    SocialRequest::FriendAdd { name: name.into() }
}
pub fn friend_remove(name: &str) -> SocialRequest {
    SocialRequest::FriendRemove { name: name.into() }
}
pub fn ignore_add(name: &str) -> SocialRequest {
    SocialRequest::IgnoreAdd { name: name.into() }
}
pub fn ignore_remove(name: &str) -> SocialRequest {
    SocialRequest::IgnoreRemove { name: name.into() }
}

fn names(group: &Option<protocol::GroupView>) -> Vec<String> {
    let members = group.iter().flat_map(|g| &g.members);
    members.map(|m| m.name.clone()).collect()
}
pub fn party(state: &SocialState) -> Vec<String> {
    names(&state.party)
}
pub fn guild_names(state: &SocialState) -> Vec<String> {
    names(&state.guild)
}

pub fn on(name: &str, map: MapId) -> MemberView {
    MemberView {
        name: name.into(),
        online: true,
        map: Some(map),
    }
}
pub fn off(name: &str) -> MemberView {
    MemberView {
        name: name.into(),
        online: false,
        map: None,
    }
}
