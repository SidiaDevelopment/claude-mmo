//! A gateway for tests: a client of `SocialLink` or `ChatLink` that plays
//! any number of characters.

use std::collections::{HashMap, VecDeque};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use protocol::{MapId, SocialEvent, SocialRequest};
use rpc::chat::chat_link_client::ChatLinkClient;
use rpc::edge::{
    edge_to_gateway, gateway_to_edge::Msg, ClientRequest, EdgeHello, EdgeToGateway, GatewayToEdge,
    Offline, Online,
};
use rpc::social::social_link_client::SocialLinkClient;
use svc_common::AttachSecret;
use tokio::sync::mpsc;
use tokio::task::JoinHandle;
use tokio::time::{sleep, Instant};
use tokio_stream::wrappers::ReceiverStream;
use uuid::Uuid;

/// How long tests wait for something that must happen.
pub const WAIT: Duration = Duration::from_secs(10);
/// How long tests wait to be convinced that nothing happens.
pub const QUIET: Duration = Duration::from_millis(250);

#[derive(Clone, Copy)]
pub enum Edge {
    Social,
    Chat,
}

/// A character as the gateway knows it.
#[derive(Debug, Clone)]
pub struct Client {
    pub session: Uuid,
    pub character: Uuid,
    pub name: String,
}

impl Client {
    pub fn new(character: Uuid, name: &str) -> Self {
        Self {
            session: Uuid::new_v4(),
            character,
            name: name.into(),
        }
    }
}

type Inboxes = Arc<Mutex<HashMap<String, VecDeque<SocialEvent>>>>;

pub struct FakeGateway {
    tx: mpsc::Sender<GatewayToEdge>,
    inboxes: Inboxes,
    reader: JoinHandle<()>,
}

impl FakeGateway {
    /// Connects, retrying while the service is (re)starting.
    pub async fn connect(edge: Edge, url: &str, id: &str, secret: &str) -> Self {
        let deadline = Instant::now() + WAIT;
        loop {
            match Self::try_connect(edge, url, id, secret).await {
                Ok(gateway) => return gateway,
                Err(status) if Instant::now() > deadline => panic!("no link: {status}"),
                Err(_) => sleep(Duration::from_millis(50)).await,
            }
        }
    }

    pub async fn try_connect(
        edge: Edge,
        url: &str,
        id: &str,
        secret: &str,
    ) -> Result<Self, tonic::Status> {
        let channel = svc_common::lazy_channel(url).expect("a valid url");
        let secret = AttachSecret::new(secret).expect("a valid secret");
        let (tx, rx) = mpsc::channel(4096);
        let hello = Msg::Hello(EdgeHello {
            gateway_id: id.into(),
        });
        let _ = tx.send(GatewayToEdge { msg: Some(hello) }).await;
        let outbound = ReceiverStream::new(rx);
        let inbound = match edge {
            Edge::Social => {
                let mut client = SocialLinkClient::with_interceptor(channel, secret);
                client.link(outbound).await?
            }
            Edge::Chat => {
                let mut client = ChatLinkClient::with_interceptor(channel, secret);
                client.link(outbound).await?
            }
        };
        let mut inbound = inbound.into_inner();
        let inboxes = Inboxes::default();
        let store = inboxes.clone();
        let reader = tokio::spawn(async move {
            while let Ok(Some(EdgeToGateway { msg })) = inbound.message().await {
                let Some(edge_to_gateway::Msg::ToClient(to)) = msg else {
                    continue;
                };
                let event = protocol::decode(&to.payload).expect("a valid event");
                let mut inboxes = store.lock().unwrap();
                inboxes.entry(to.session_id).or_default().push_back(event);
            }
        });
        Ok(Self {
            tx,
            inboxes,
            reader,
        })
    }

    pub async fn send(&self, msg: Msg) {
        // Fails when the service is gone; tests notice by what is missing.
        let _ = self.tx.send(GatewayToEdge { msg: Some(msg) }).await;
    }

    pub async fn online(&self, client: &Client, map: MapId) {
        self.send(Msg::Online(Online {
            session_id: client.session.to_string(),
            account_id: Uuid::nil().to_string(),
            character_id: client.character.to_string(),
            character_name: client.name.clone(),
            map_id: map.into(),
        }))
        .await;
    }

    pub async fn offline(&self, client: &Client) {
        self.send(Msg::Offline(Offline {
            session_id: client.session.to_string(),
        }))
        .await;
    }

    pub async fn request(&self, client: &Client, request: SocialRequest) {
        let payload = protocol::encode(&request).expect("encodable");
        self.raw(&client.session.to_string(), payload).await;
    }

    pub async fn raw(&self, session_id: &str, payload: Vec<u8>) {
        self.send(Msg::Request(ClientRequest {
            session_id: session_id.into(),
            payload,
        }))
        .await;
    }

    /// True once the service has ended the link.
    pub fn is_closed(&self) -> bool {
        self.reader.is_finished()
    }

    pub fn try_next(&self, client: &Client) -> Option<SocialEvent> {
        self.inboxes
            .lock()
            .unwrap()
            .get_mut(&client.session.to_string())?
            .pop_front()
    }

    /// The next event for this client.
    pub async fn next(&self, client: &Client) -> SocialEvent {
        self.next_where(client, |_| true).await
    }

    /// The next event that satisfies `wanted`; earlier ones are discarded.
    pub async fn next_where(
        &self,
        client: &Client,
        wanted: impl Fn(&SocialEvent) -> bool,
    ) -> SocialEvent {
        let deadline = Instant::now() + WAIT;
        let mut skipped = Vec::new();
        loop {
            while let Some(event) = self.try_next(client) {
                if wanted(&event) {
                    return event;
                }
                skipped.push(event);
            }
            assert!(
                Instant::now() < deadline,
                "{} did not get the event; got {skipped:#?}",
                client.name
            );
            sleep(Duration::from_millis(3)).await;
        }
    }

    /// Everything that arrives for this client until it has been quiet for
    /// [`QUIET`].
    pub async fn drain(&self, client: &Client) -> Vec<SocialEvent> {
        let mut events = Vec::new();
        let mut last = Instant::now();
        while last.elapsed() < QUIET {
            while let Some(event) = self.try_next(client) {
                events.push(event);
                last = Instant::now();
            }
            sleep(Duration::from_millis(5)).await;
        }
        events
    }
}

impl Drop for FakeGateway {
    /// Breaks the link, like a gateway that dies.
    fn drop(&mut self) {
        self.reader.abort();
    }
}

/// Runs a service on its own Tokio runtime so that a test can kill it like a
/// process: all its tasks stop and all its sockets close at once.
pub struct Isolated(Option<tokio::runtime::Runtime>);

impl Isolated {
    pub fn new() -> Self {
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .build()
            .expect("a runtime");
        Self(Some(runtime))
    }

    pub async fn run<T: Send + 'static>(
        &self,
        work: impl std::future::Future<Output = T> + Send + 'static,
    ) -> T {
        self.spawn(work).await.expect("no panic")
    }

    pub fn spawn<T: Send + 'static>(
        &self,
        work: impl std::future::Future<Output = T> + Send + 'static,
    ) -> JoinHandle<T> {
        self.0.as_ref().expect("still running").spawn(work)
    }

    pub fn kill(&mut self) {
        if let Some(runtime) = self.0.take() {
            runtime.shutdown_background();
        }
    }
}

impl Default for Isolated {
    fn default() -> Self {
        Self::new()
    }
}

impl Drop for Isolated {
    fn drop(&mut self) {
        self.kill();
    }
}
