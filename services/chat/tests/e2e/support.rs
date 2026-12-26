use std::net::SocketAddr;
use std::time::Duration;

use edge_link::fake_gateway::{Client, Edge, FakeGateway, Isolated, WAIT};
use protocol::{ChatChannel, ChatError, ChatScope, MapId, SocialEvent, SocialRequest, SocialState};
use rpc::social::social_directory_client::SocialDirectoryClient;
use sqlx::postgres::{PgConnectOptions, PgPool, PgPoolOptions};
use tokio::time::{sleep, Instant};
use uuid::Uuid;

pub const TOWN: MapId = MapId(1);
pub const MEADOW: MapId = MapId(2);
pub const SECRET: &str = "test-secret-0123456789";
pub const GRACE: Duration = Duration::from_millis(700);

/// A service on a runtime of its own, always on the same port.
pub struct Process {
    pub addr: SocketAddr,
    host: Isolated,
}

impl Process {
    pub fn url(&self) -> String {
        format!("http://{}", self.addr)
    }

    pub fn kill(&mut self) {
        self.host.kill();
    }
}

pub async fn start_social(addr: SocketAddr, database: &PgConnectOptions) -> Process {
    let host = Isolated::new();
    let database = database.clone();
    let social = host
        .run(async move {
            let pool = PgPoolOptions::new()
                .max_connections(4)
                .connect_lazy_with(database);
            let config = social_service::Config::new(addr, SECRET.into());
            social_service::Social::bind(config, pool).await.unwrap()
        })
        .await;
    let addr = social.grpc_addr().unwrap();
    host.spawn(async move { social.run(std::future::pending()).await.unwrap() });
    Process { addr, host }
}

pub async fn start_chat(social_url: &str) -> Process {
    let host = Isolated::new();
    let any = SocketAddr::from(([127, 0, 0, 1], 0));
    let mut config = chat_service::Config::new(any, social_url.into(), SECRET.into());
    config.grace = GRACE;
    let chat = host
        .run(async move { chat_service::Chat::bind(config).await.unwrap() })
        .await;
    let addr = chat.grpc_addr().unwrap();
    host.spawn(async move { chat.run(std::future::pending()).await.unwrap() });
    Process { addr, host }
}

pub async fn chat_gateway(chat: &Process, id: &str) -> FakeGateway {
    FakeGateway::connect(Edge::Chat, &chat.url(), id, SECRET).await
}

/// Both services and a gateway linked to both.
pub struct Env {
    pub pool: PgPool,
    pub social: Process,
    pub chat: Process,
    pub to_social: FakeGateway,
    pub gateway: FakeGateway,
}

impl Env {
    pub async fn new(pool: PgPool) -> Self {
        let any = SocketAddr::from(([127, 0, 0, 1], 0));
        let social = start_social(any, &pool.connect_options()).await;
        let chat = start_chat(&social.url()).await;
        let to_social = FakeGateway::connect(Edge::Social, &social.url(), "g1", SECRET).await;
        let gateway = chat_gateway(&chat, "g1").await;
        Self {
            pool,
            social,
            chat,
            to_social,
            gateway,
        }
    }

    pub async fn restart_social(&mut self) {
        self.social.kill();
        self.social = start_social(self.social.addr, &self.pool.connect_options()).await;
        self.to_social = FakeGateway::connect(Edge::Social, &self.social.url(), "g1", SECRET).await;
    }

    pub async fn enter(&self, client: &Client, map: MapId) {
        self.to_social.online(client, map).await;
        self.gateway.online(client, map).await;
        self.social_state(client, |_| true).await;
    }

    pub async fn player(&self, name: &str, map: MapId) -> Client {
        let id: Uuid = sqlx::query_scalar(
            "WITH a AS (INSERT INTO accounts (username, password_hash) VALUES ($1, 'x')
                        RETURNING id)
             INSERT INTO characters (account_id, name, map_id, pos_x, pos_y, pos_z, hp)
             SELECT id, $1, 1, 0, 0, 0, 1 FROM a RETURNING id",
        )
        .bind(name)
        .fetch_one(&self.pool)
        .await
        .unwrap();
        let client = Client::new(id, name);
        self.enter(&client, map).await;
        client
    }

    pub async fn social(&self, client: &Client, request: SocialRequest) {
        self.to_social.request(client, request).await;
    }

    pub async fn social_state(&self, client: &Client, wanted: impl Fn(&SocialState) -> bool) {
        let wanted = |e: &SocialEvent| matches!(e, SocialEvent::State(s) if wanted(s));
        self.to_social.next_where(client, wanted).await;
    }

    pub async fn team_up(&self, leader: &Client, who: &Client) {
        let name = who.name.clone();
        self.social(leader, SocialRequest::PartyInvite { name })
            .await;
        let invited = |e: &SocialEvent| matches!(e, SocialEvent::PartyInvited { .. });
        self.to_social.next_where(who, invited).await;
        let from = leader.name.clone();
        self.social(who, SocialRequest::PartyAccept { from }).await;
        self.social_state(who, |s| s.party.is_some()).await;
    }

    pub async fn guild(&self, name: &str, leader: &Client, members: &[&Client]) {
        let create = SocialRequest::GuildCreate { name: name.into() };
        self.social(leader, create).await;
        self.social_state(leader, |s| s.guild.is_some()).await;
        for who in members {
            let invite = SocialRequest::GuildInvite {
                name: who.name.clone(),
            };
            self.social(leader, invite).await;
            let invited = |e: &SocialEvent| matches!(e, SocialEvent::GuildInvited { .. });
            self.to_social.next_where(who, invited).await;
            let accept = SocialRequest::GuildAccept { guild: name.into() };
            self.social(who, accept).await;
            self.social_state(who, |s| s.guild.is_some()).await;
        }
    }

    pub async fn ignore(&self, who: &Client, ignored: &Client) {
        let name = ignored.name.clone();
        self.social(who, SocialRequest::IgnoreAdd { name }).await;
        self.social_state(who, |s| s.ignores.contains(&ignored.name))
            .await;
        // Let chat fetch the change it has just been told about.
        sleep(Duration::from_millis(200)).await;
    }

    pub async fn say(&self, from: &Client, channel: ChatChannel, text: &str) {
        say(&self.gateway, from, channel, text).await;
    }

    /// Says something; exactly `hearers` must receive it, `others` nothing.
    pub async fn reaches(
        &self,
        from: &Client,
        channel: ChatChannel,
        scope: ChatScope,
        hearers: &[&Client],
        others: &[&Client],
    ) {
        let text = Uuid::new_v4().to_string();
        self.say(from, channel, &text).await;
        for client in hearers {
            let event = self.gateway.next(client).await;
            let expected = heard(scope.clone(), from, &text);
            assert_eq!(event, expected, "heard by {}", client.name);
        }
        for client in hearers.iter().chain(others) {
            assert_eq!(self.gateway.drain(client).await, [], "{}", client.name);
        }
    }
}

pub async fn say(gateway: &FakeGateway, from: &Client, channel: ChatChannel, text: &str) {
    let text = text.into();
    gateway
        .request(from, SocialRequest::Chat { channel, text })
        .await;
}

pub fn heard(scope: ChatScope, from: &Client, text: &str) -> SocialEvent {
    SocialEvent::Chat {
        scope,
        from: from.name.clone(),
        text: text.into(),
    }
}

pub fn rejected(reason: ChatError) -> SocialEvent {
    SocialEvent::ChatRejected { reason }
}

pub fn whisper(to: &str) -> ChatChannel {
    ChatChannel::Whisper { to: to.into() }
}

/// Waits until social answers calls again.
pub async fn social_answers(url: &str) {
    let deadline = Instant::now() + WAIT;
    let secret = svc_common::AttachSecret::new(SECRET).unwrap();
    let channel = svc_common::lazy_channel(url).unwrap();
    let mut client = SocialDirectoryClient::with_interceptor(channel, secret);
    let request = rpc::social::WatchChatContextsRequest {};
    while client.watch_chat_contexts(request).await.is_err() {
        assert!(Instant::now() < deadline, "social does not answer");
        sleep(Duration::from_millis(50)).await;
    }
}
