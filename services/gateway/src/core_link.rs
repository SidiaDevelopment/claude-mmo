//! The `CoreLink` streams: one per core address, shared by all players of
//! this gateway on that core.
//!
//! Each link is a task that owns the stream and the list of attached
//! sessions. It never waits for a client, and clients never wait for it.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use protocol::{LeaveReason, ServerMsg};
use rpc::core::core_link_client::CoreLinkClient;
use rpc::core::{
    core_to_gateway, gateway_to_core, Attach, ClientGame, ClientMove, CoreToGateway, Detach,
    DropReason, GatewayToCore, LinkHello,
};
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
use crate::sessions::{ClientEvent, Mailbox};

const CONNECT_TIMEOUT: Duration = Duration::from_secs(5);
/// Messages waiting for a core that does not read.
const OUTBOUND_CAPACITY: usize = 16 * 1024;
/// A link that nobody has used and that could not connect for this long is
/// forgotten (the core moved to another address).
const GIVE_UP_AFTER: Duration = Duration::from_secs(300);

/// What a core (or the loss of it) means for one attached client.
pub enum CoreEvent {
    /// The attach succeeded.
    Entered {
        /// The encoded `ServerMsg::EnteredWorld`.
        message: Vec<u8>,
        next_input_seq: u32,
    },
    /// An encoded `ServerMsg` for the gameplay stream.
    Message(Vec<u8>),
    /// An encoded `MoveUpdate`.
    Movement(Vec<u8>),
    /// The core does not serve this character (any longer).
    Dropped(LeaveReason),
    /// The character went through a portal; another core serves it now.
    Transferred {
        core_grpc_addr: String,
        owner_epoch: i64,
        /// For the edge services; the gateway itself does not look at it.
        map_id: u32,
    },
    /// The connection to the core broke or could not be made.
    LinkLost,
}

enum Command {
    Attach { attach: Attach, client: Attached },
    Detach(Detach),
    Game(ClientGame),
    Move(ClientMove),
}

struct Attached {
    mailbox: Mailbox,
    attachment: u64,
    entered: bool,
}

impl Attached {
    fn tell(&self, event: CoreEvent) {
        self.mailbox.deliver(ClientEvent::Core {
            attachment: self.attachment,
            event,
        });
    }
}

/// A client's side of its place on a core.
pub struct Attachment {
    pub number: u64,
    pub character: Uuid,
    // Unbounded, but the link task never waits, and clients are rate limited.
    commands: mpsc::UnboundedSender<Command>,
    character_id: String,
    session_id: String,
}

impl Attachment {
    fn command(&self, command: Command) {
        // Fails only if the link task is gone; the client is told LinkLost.
        let _ = self.commands.send(command);
    }

    /// `payload` is an encoded `GameRequest`.
    pub fn game(&self, payload: Vec<u8>) {
        self.command(Command::Game(ClientGame {
            character_id: self.character_id.clone(),
            session_id: self.session_id.clone(),
            payload,
        }));
    }

    /// `payload` is an encoded `MoveInputs`.
    pub fn movement(&self, payload: Vec<u8>) {
        self.command(Command::Move(ClientMove {
            character_id: self.character_id.clone(),
            session_id: self.session_id.clone(),
            payload,
        }));
    }

    pub fn detach(self) {
        let (character_id, session_id) = (self.character_id.clone(), self.session_id.clone());
        self.command(Command::Detach(Detach {
            character_id,
            session_id,
        }));
    }
}

type Links = Arc<Mutex<HashMap<String, mpsc::UnboundedSender<Command>>>>;

pub struct CoreLinks {
    gateway_id: String,
    secret: AttachSecret,
    links: Links,
    tasks: TaskTracker,
}

impl CoreLinks {
    pub fn new(gateway_id: String, secret: AttachSecret) -> Self {
        Self {
            gateway_id,
            secret,
            links: Links::default(),
            tasks: TaskTracker::new(),
        }
    }

    /// Asks the core at `addr` to serve a character it has been given by
    /// world. The outcome arrives in the mailbox as `Entered`, `Dropped` or
    /// `LinkLost`, tagged with `number`.
    pub fn attach(
        &self,
        addr: &str,
        character: Uuid,
        owner_epoch: i64,
        session: Uuid,
        number: u64,
        mailbox: Mailbox,
    ) -> anyhow::Result<Attachment> {
        let (character_id, session_id) = (character.to_string(), session.to_string());
        let attach = Attach {
            character_id: character_id.clone(),
            owner_epoch,
            session_id: session_id.clone(),
        };
        let client = Attached {
            mailbox,
            attachment: number,
            entered: false,
        };

        // The command is sent under the lock: a link that gives up checks
        // under the same lock that nothing is waiting for it.
        let mut links = self.links.lock().unwrap_or_else(|e| e.into_inner());
        let commands = match links.get(addr) {
            Some(commands) => commands.clone(),
            None => {
                let channel = svc_common::lazy_channel(addr)?;
                let (commands, receiver) = mpsc::unbounded_channel();
                let link = Link {
                    addr: addr.to_owned(),
                    gateway_id: self.gateway_id.clone(),
                    client: CoreLinkClient::with_interceptor(channel, self.secret.clone()),
                    commands: receiver,
                    attached: HashMap::new(),
                    links: self.links.clone(),
                };
                self.tasks.spawn(link.run());
                links.insert(addr.to_owned(), commands.clone());
                commands
            }
        };
        let _ = commands.send(Command::Attach { attach, client });
        drop(links);
        Ok(Attachment {
            number,
            character,
            commands,
            character_id,
            session_id,
        })
    }

    /// Closes all links after everything queued has been sent.
    pub async fn shutdown(&self, limit: Duration) {
        self.links.lock().unwrap_or_else(|e| e.into_inner()).clear();
        self.tasks.close();
        if tokio::time::timeout(limit, self.tasks.wait())
            .await
            .is_err()
        {
            tracing::warn!("a core did not close its link in time");
        }
    }
}

/// Why a connected link ended.
enum Ended {
    Broken(Status),
    /// The gateway is stopping.
    Closed,
}

struct Link {
    addr: String,
    gateway_id: String,
    client: CoreLinkClient<InterceptedService<Channel, AttachSecret>>,
    commands: mpsc::UnboundedReceiver<Command>,
    attached: HashMap<String, Attached>,
    links: Links,
}

impl Link {
    async fn run(mut self) {
        let mut backoff = Backoff::new();
        let mut last_useful = Instant::now();
        // Attaches that arrived while there was no connection.
        let mut waiting: Vec<(Attach, Attached)> = Vec::new();
        loop {
            let mut connecting =
                std::pin::pin!(open_stream(self.client.clone(), self.gateway_id.clone()));
            let connected = loop {
                tokio::select! {
                    result = &mut connecting => break result,
                    command = self.commands.recv() => match command {
                        Some(command) => queue(&mut waiting, command),
                        None => return,
                    },
                }
            };
            match connected {
                Ok((outbound, inbound)) => {
                    tracing::info!(core = self.addr, "core link connected");
                    backoff.reset();
                    match self
                        .relay(outbound, inbound, std::mem::take(&mut waiting))
                        .await
                    {
                        Ended::Closed => return,
                        Ended::Broken(e) => {
                            tracing::warn!(
                                core = self.addr,
                                players = self.attached.len(),
                                "core link broke: {e}"
                            );
                        }
                    }
                    last_useful = Instant::now();
                }
                Err(e) => tracing::warn!(core = self.addr, "cannot connect to core: {e}"),
            }
            for client in self
                .attached
                .drain()
                .map(|(_, c)| c)
                .chain(waiting.drain(..).map(|(_, c)| c))
            {
                client.tell(CoreEvent::LinkLost);
            }

            if last_useful.elapsed() > GIVE_UP_AFTER {
                let mut links = self.links.lock().unwrap_or_else(|e| e.into_inner());
                if self.commands.is_empty() {
                    tracing::info!(core = self.addr, "core link given up");
                    links.remove(&self.addr);
                    return;
                }
            }
            // Retry after a pause, or at once if a player wants to enter:
            // world only sends players to cores it knows to be alive.
            let mut pause = std::pin::pin!(tokio::time::sleep(backoff.delay()));
            while waiting.is_empty() {
                tokio::select! {
                    () = &mut pause => break,
                    command = self.commands.recv() => match command {
                        Some(command) => queue(&mut waiting, command),
                        None => return,
                    },
                }
            }
            if !waiting.is_empty() {
                last_useful = Instant::now();
            }
        }
    }

    async fn relay(
        &mut self,
        outbound: mpsc::Sender<GatewayToCore>,
        mut inbound: Streaming<CoreToGateway>,
        waiting: Vec<(Attach, Attached)>,
    ) -> Ended {
        for (attach, client) in waiting {
            if let Err(e) = self.forward(&outbound, Command::Attach { attach, client }) {
                return Ended::Broken(e);
            }
        }
        loop {
            tokio::select! {
                command = self.commands.recv() => match command {
                    Some(command) => {
                        if let Err(e) = self.forward(&outbound, command) {
                            return Ended::Broken(e);
                        }
                    }
                    None => {
                        // End our half and let the core end the other one, so
                        // that the last Detach is not lost with the stream.
                        drop(outbound);
                        while let Ok(Some(_)) = inbound.message().await {}
                        return Ended::Closed;
                    }
                },
                message = inbound.message() => match message {
                    Ok(Some(message)) => self.dispatch(message),
                    Ok(None) => return Ended::Broken(Status::unavailable("the core closed the link")),
                    Err(e) => return Ended::Broken(e),
                },
            }
        }
    }

    fn forward(
        &mut self,
        outbound: &mpsc::Sender<GatewayToCore>,
        command: Command,
    ) -> Result<(), Status> {
        let mut may_drop = false;
        let msg = match command {
            Command::Attach { attach, client } => {
                self.attached.insert(attach.session_id.clone(), client);
                gateway_to_core::Msg::Attach(attach)
            }
            Command::Detach(detach) => {
                self.attached.remove(&detach.session_id);
                gateway_to_core::Msg::Detach(detach)
            }
            Command::Game(game) => gateway_to_core::Msg::Game(game),
            Command::Move(movement) => {
                may_drop = true;
                gateway_to_core::Msg::Move(movement)
            }
        };
        match outbound.try_send(GatewayToCore { msg: Some(msg) }) {
            Ok(()) => Ok(()),
            Err(mpsc::error::TrySendError::Full(_)) if may_drop => Ok(()),
            // Reliable messages may not be dropped, so give up the link.
            Err(mpsc::error::TrySendError::Full(_)) => {
                Err(Status::unavailable("the core does not read"))
            }
            Err(mpsc::error::TrySendError::Closed(_)) => {
                Err(Status::unavailable("the stream is closed"))
            }
        }
    }

    fn dispatch(&mut self, message: CoreToGateway) {
        // Messages for sessions that are not attached are normal: they were
        // under way when the client left.
        match message.msg {
            Some(core_to_gateway::Msg::ToClient(m)) => {
                let Some(client) = self.attached.get_mut(&m.session_id) else {
                    return;
                };
                if client.entered {
                    client.tell(CoreEvent::Message(m.payload));
                } else if let Ok(ServerMsg::EnteredWorld(e)) = protocol::decode(&m.payload) {
                    client.entered = true;
                    client.tell(CoreEvent::Entered {
                        message: m.payload,
                        next_input_seq: e.next_input_seq,
                    });
                }
                // Anything else is a leftover of this session's previous
                // visit, sent before the core saw the new Attach.
            }
            Some(core_to_gateway::Msg::Move(m)) => {
                if let Some(client) = self.attached.get(&m.session_id).filter(|c| c.entered) {
                    client.tell(CoreEvent::Movement(m.payload));
                }
            }
            Some(core_to_gateway::Msg::Dropped(d)) => {
                let Some(client) = self.attached.get(&d.session_id) else {
                    return;
                };
                // Leaving and entering again quickly: world evicted the
                // previous visit, or it ended by itself, and the news
                // arrives after the new Attach. A refused Attach is answered
                // with NOT_OWNER instead.
                let reason = d.reason();
                if !client.entered
                    && matches!(
                        reason,
                        DropReason::Evicted | DropReason::TransferFailed | DropReason::LoggedOut
                    )
                {
                    return;
                }
                tracing::info!(core = self.addr, character = d.character_id, reason = ?d.reason(), "dropped by core");
                client.tell(CoreEvent::Dropped(match reason {
                    DropReason::TransferFailed => LeaveReason::TransferFailed,
                    DropReason::LoggedOut => LeaveReason::Requested,
                    _ => LeaveReason::Removed,
                }));
                self.attached.remove(&d.session_id);
            }
            Some(core_to_gateway::Msg::Transferred(t)) => {
                // As above: a transfer of the previous visit is history.
                if !self.attached.get(&t.session_id).is_some_and(|c| c.entered) {
                    return;
                }
                // Whatever this core still sends for the session is stale.
                if let Some(client) = self.attached.remove(&t.session_id) {
                    client.tell(CoreEvent::Transferred {
                        core_grpc_addr: t.core_grpc_addr,
                        owner_epoch: t.owner_epoch,
                        map_id: t.map_id,
                    });
                }
            }
            None => tracing::warn!(core = self.addr, "the core sent an unknown message"),
        }
    }
}

/// While there is no connection only attaches matter. The core unloads the
/// characters of a broken link by itself.
fn queue(waiting: &mut Vec<(Attach, Attached)>, command: Command) {
    match command {
        Command::Attach { attach, client } => waiting.push((attach, client)),
        Command::Detach(detach) => waiting.retain(|(a, _)| a.session_id != detach.session_id),
        Command::Game(_) | Command::Move(_) => {}
    }
}

async fn open_stream(
    mut client: CoreLinkClient<InterceptedService<Channel, AttachSecret>>,
    gateway_id: String,
) -> Result<(mpsc::Sender<GatewayToCore>, Streaming<CoreToGateway>), Status> {
    let (outbound, receiver) = mpsc::channel(OUTBOUND_CAPACITY);
    let hello = GatewayToCore {
        msg: Some(gateway_to_core::Msg::Hello(LinkHello { gateway_id })),
    };
    outbound
        .try_send(hello)
        .map_err(|_| Status::internal("a new channel is full"))?;
    match tokio::time::timeout(CONNECT_TIMEOUT, client.link(ReceiverStream::new(receiver))).await {
        Ok(result) => result.map(|response| (outbound, response.into_inner())),
        Err(_) => Err(Status::deadline_exceeded("no answer in time")),
    }
}
