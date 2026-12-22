//! The streams to the two edge services, chat and social: one each, shared
//! by all players of this gateway (`proto/edge.proto`).
//!
//! Playing must not depend on them. Each link is a task of its own; clients
//! hand it commands without waiting, and what a service sends goes straight
//! to the players' social queues, never through the mailboxes that carry
//! gameplay. A link that is down, slow or flooding is therefore only its own
//! problem.

use std::collections::{HashMap, VecDeque};
use std::future::Future;
use std::sync::Mutex;
use std::time::Duration;

use protocol::{ChatError, SocialError, SocialEvent};
use rpc::chat::chat_link_client::ChatLinkClient;
use rpc::edge::{
    edge_to_gateway, gateway_to_edge, ClientRequest, EdgeHello, EdgeToGateway, GatewayToEdge,
    Offline, Online,
};
use rpc::social::social_link_client::SocialLinkClient;
use svc_common::AttachSecret;
use tokio::sync::mpsc;
use tokio::time::Instant;
use tokio_stream::wrappers::ReceiverStream;
use tokio_util::task::TaskTracker;
use tonic::service::interceptor::InterceptedService;
use tonic::transport::Channel;
use tonic::{Status, Streaming};
use uuid::Uuid;

use crate::backoff::Backoff;
use crate::social_stream::SocialQueue;
use crate::Config;

type Internal = InterceptedService<Channel, AttachSecret>;

const CONNECT_TIMEOUT: Duration = Duration::from_secs(5);
const OUTBOUND_CAPACITY: usize = 256;
/// Requests waiting for a service that reads slowly. More are refused.
const MAX_WAITING: usize = 1024;
/// A service that takes nothing at all for this long is treated as down.
const STALL_TIMEOUT: Duration = Duration::from_secs(5);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Service {
    Chat,
    Social,
}

impl Service {
    /// The answer to a request that this service cannot receive now.
    fn unavailable(self) -> SocialEvent {
        match self {
            Self::Chat => SocialEvent::ChatRejected {
                reason: ChatError::Unavailable,
            },
            Self::Social => SocialEvent::RequestFailed {
                error: SocialError::Unavailable,
            },
        }
    }

    /// The answer to a request from a player who is not in the world.
    pub fn not_in_world(self) -> SocialEvent {
        match self {
            Self::Chat => SocialEvent::ChatRejected {
                reason: ChatError::NotInWorld,
            },
            Self::Social => SocialEvent::RequestFailed {
                error: SocialError::NotInWorld,
            },
        }
    }
}

enum Command {
    Online { online: Online, events: SocialQueue },
    Offline(Offline),
    Request(ClientRequest),
}

/// Both links.
pub struct EdgeLinks {
    chat: Commands,
    social: Commands,
    tasks: TaskTracker,
}

/// `None` once the gateway is stopping. Unbounded, but the link task never
/// waits, and clients are rate limited.
type Commands = Mutex<Option<mpsc::UnboundedSender<Command>>>;

fn send(commands: &Commands, command: Command) {
    if let Some(commands) = &*commands.lock().unwrap_or_else(|e| e.into_inner()) {
        let _ = commands.send(command);
    }
}

impl EdgeLinks {
    /// Starts connecting at once. Must be called within a Tokio runtime.
    pub fn start(config: &Config, secret: AttachSecret) -> anyhow::Result<Self> {
        let tasks = TaskTracker::new();
        let start = |service, url: &str| -> anyhow::Result<Commands> {
            let channel = svc_common::lazy_channel(url)?;
            let (commands, receiver) = mpsc::unbounded_channel();
            let link = Link {
                service,
                client: match service {
                    Service::Chat => {
                        Client::Chat(ChatLinkClient::with_interceptor(channel, secret.clone()))
                    }
                    Service::Social => {
                        Client::Social(SocialLinkClient::with_interceptor(channel, secret.clone()))
                    }
                },
                gateway_id: config.gateway_id.clone(),
                commands: receiver,
                present: HashMap::new(),
            };
            tasks.spawn(link.run());
            Ok(Mutex::new(Some(commands)))
        };
        Ok(Self {
            chat: start(Service::Chat, &config.chat_grpc_url)?,
            social: start(Service::Social, &config.social_grpc_url)?,
            tasks,
        })
    }

    /// A character is in the world, or now on another map.
    pub fn online(&self, online: &Online, events: &SocialQueue) {
        for commands in [&self.chat, &self.social] {
            let command = Command::Online {
                online: online.clone(),
                events: events.clone(),
            };
            send(commands, command);
        }
    }

    pub fn offline(&self, session: Uuid) {
        for commands in [&self.chat, &self.social] {
            let session_id = session.to_string();
            send(commands, Command::Offline(Offline { session_id }));
        }
    }

    /// `payload` is an encoded `SocialRequest` of a session that is online.
    /// If the service is down, the session's queue gets the refusal.
    pub fn request(&self, service: Service, session: Uuid, payload: Vec<u8>) {
        let commands = match service {
            Service::Chat => &self.chat,
            Service::Social => &self.social,
        };
        let session_id = session.to_string();
        send(
            commands,
            Command::Request(ClientRequest {
                session_id,
                payload,
            }),
        );
    }

    /// Closes both links after everything queued has been sent.
    pub async fn shutdown(&self, limit: Duration) {
        for commands in [&self.chat, &self.social] {
            commands.lock().unwrap_or_else(|e| e.into_inner()).take();
        }
        self.tasks.close();
        if tokio::time::timeout(limit, self.tasks.wait())
            .await
            .is_err()
        {
            tracing::warn!("an edge service did not close its link in time");
        }
    }
}

#[derive(Clone)]
enum Client {
    Chat(ChatLinkClient<Internal>),
    Social(SocialLinkClient<Internal>),
}

impl Client {
    async fn open(
        mut self,
        gateway_id: String,
    ) -> Result<(mpsc::Sender<GatewayToEdge>, Streaming<EdgeToGateway>), Status> {
        let (outbound, receiver) = mpsc::channel(OUTBOUND_CAPACITY);
        let hello = message(gateway_to_edge::Msg::Hello(EdgeHello { gateway_id }));
        outbound
            .try_send(hello)
            .map_err(|_| Status::internal("a new channel is full"))?;
        let requests = ReceiverStream::new(receiver);
        let call = async {
            match &mut self {
                Self::Chat(client) => client.link(requests).await,
                Self::Social(client) => client.link(requests).await,
            }
        };
        match tokio::time::timeout(CONNECT_TIMEOUT, call).await {
            Ok(result) => result.map(|response| (outbound, response.into_inner())),
            Err(_) => Err(Status::deadline_exceeded("no answer in time")),
        }
    }
}

fn message(msg: gateway_to_edge::Msg) -> GatewayToEdge {
    GatewayToEdge { msg: Some(msg) }
}

struct Present {
    online: Online,
    events: SocialQueue,
}

/// The gateway is stopping.
struct Closed;

struct Link {
    service: Service,
    client: Client,
    gateway_id: String,
    commands: mpsc::UnboundedReceiver<Command>,
    /// Everyone to announce after a reconnect, by session id. Kept up to date
    /// whether there is a connection or not.
    present: HashMap<String, Present>,
}

impl Link {
    async fn run(mut self) {
        let service = self.service;
        let mut backoff = Backoff::new();
        loop {
            let connecting = self.client.clone().open(self.gateway_id.clone());
            let Ok(connected) = self.without_connection(connecting).await else {
                return;
            };
            match connected {
                Ok((outbound, inbound)) => {
                    tracing::info!(
                        ?service,
                        players = self.present.len(),
                        "edge link connected"
                    );
                    backoff.reset();
                    match self.relay(outbound, inbound).await {
                        Ok(Closed) => return,
                        Err(e) => tracing::warn!(?service, "edge link broke: {e}"),
                    }
                }
                Err(e) => tracing::warn!(?service, "cannot connect to edge service: {e}"),
            }
            let pause = tokio::time::sleep(backoff.delay());
            if self.without_connection(pause).await.is_err() {
                return;
            }
        }
    }

    /// Waits for something while keeping the table current and refusing
    /// requests.
    async fn without_connection<T>(&mut self, wait: impl Future<Output = T>) -> Result<T, Closed> {
        let mut wait = std::pin::pin!(wait);
        loop {
            tokio::select! {
                done = &mut wait => return Ok(done),
                command = self.commands.recv() => match command.ok_or(Closed)? {
                    Command::Request(request) => self.refuse(&request.session_id),
                    command => {
                        self.apply(command);
                    }
                },
            }
        }
    }

    fn refuse(&self, session_id: &str) {
        if let Some(present) = self.present.get(session_id) {
            present.events.push(&self.service.unavailable());
        }
    }

    /// Notes a command in the table and returns what to tell the service.
    fn apply(&mut self, command: Command) -> Option<GatewayToEdge> {
        let msg = match command {
            Command::Online { online, events } => {
                let present = Present {
                    online: online.clone(),
                    events,
                };
                self.present.insert(online.session_id.clone(), present);
                gateway_to_edge::Msg::Online(online)
            }
            Command::Offline(offline) => {
                self.present.remove(&offline.session_id)?;
                gateway_to_edge::Msg::Offline(offline)
            }
            Command::Request(request) => gateway_to_edge::Msg::Request(request),
        };
        Some(message(msg))
    }

    async fn relay(
        &mut self,
        outbound: mpsc::Sender<GatewayToEdge>,
        mut inbound: Streaming<EdgeToGateway>,
    ) -> Result<Closed, Status> {
        // Everything goes through this queue, so the announcements are out
        // before anything that came later.
        let mut waiting: VecDeque<GatewayToEdge> = self
            .present
            .values()
            .map(|p| message(gateway_to_edge::Msg::Online(p.online.clone())))
            .collect();
        let mut progress = Instant::now();
        loop {
            tokio::select! {
                command = self.commands.recv() => {
                    let Some(command) = command else {
                        break;
                    };
                    if waiting.is_empty() {
                        progress = Instant::now();
                    }
                    match &command {
                        // The announcements of a reconnect do not count.
                        Command::Request(request)
                            if waiting.len() >= MAX_WAITING + self.present.len() =>
                        {
                            self.refuse(&request.session_id);
                        }
                        _ => waiting.extend(self.apply(command)),
                    }
                }
                permit = outbound.reserve(), if !waiting.is_empty() => {
                    let permit = permit.map_err(|_| Status::unavailable("the stream is closed"))?;
                    if let Some(message) = waiting.pop_front() {
                        permit.send(message);
                    }
                    progress = Instant::now();
                }
                () = tokio::time::sleep_until(progress + STALL_TIMEOUT), if !waiting.is_empty() => {
                    return Err(Status::deadline_exceeded("the service does not read"));
                }
                message = inbound.message() => match message? {
                    Some(message) => self.dispatch(message),
                    None => return Err(Status::unavailable("the service closed the link")),
                },
            }
        }
        // Stopping: the last Offlines, then our end of the stream.
        for message in waiting {
            if outbound.send(message).await.is_err() {
                return Ok(Closed);
            }
        }
        drop(outbound);
        while let Ok(Some(_)) = inbound.message().await {}
        Ok(Closed)
    }

    fn dispatch(&self, message: EdgeToGateway) {
        match message.msg {
            // Unknown sessions are normal: they have just left.
            Some(edge_to_gateway::Msg::ToClient(m)) => {
                if let Some(present) = self.present.get(&m.session_id) {
                    present.events.push_encoded(m.payload);
                }
            }
            None => tracing::warn!(service = ?self.service, "unknown message from an edge service"),
        }
    }
}
