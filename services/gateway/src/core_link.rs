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
    core_to_gateway, gateway_to_core, Attach, ClientGame, ClientMove, CoreToGateway, DebugCores,
    Detach, DropReason, GatewayToCore, LinkHello,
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
    /// The character walked into the area of another core. The client does not
    /// notice, and this core may still send something for a moment.
    HandedOver {
        core_grpc_addr: String,
        owner_epoch: i64,
    },
    /// The connection to the core broke or could not be made.
    LinkLost,
}

enum Command {
    Attach {
        attach: Attach,
        client: Attached,
    },
    Detach(Detach),
    /// Nothing that this core sends for the session under this attachment is
    /// wanted any more.
    Forget {
        session_id: String,
        attachment: u64,
    },
    Game(ClientGame),
    Move(ClientMove),
    DebugCores(DebugCores),
}

struct Attached {
    mailbox: Mailbox,
    attachment: u64,
    /// From the beginning if the character was handed over: the client is in the
    /// world already, and no `EnteredWorld` will come.
    entered: bool,
    /// Handed over to another core. What still comes are the last messages.
    left: bool,
}

/// An attach that waits for the connection, and what the client did since.
/// Somebody who is handed over goes on playing, so nothing of it may be lost.
struct Waiting {
    attach: Attach,
    client: Attached,
    then: Vec<Command>,
}

/// So many inputs are kept while the connection is made; two seconds' worth.
const WAITING_MOVES: usize = 40;

impl Attached {
    fn tell(&self, event: CoreEvent) {
        self.mailbox.deliver(ClientEvent::Core {
            attachment: self.attachment,
            event,
        });
    }
}

/// A client's side of its place on a core.
#[derive(Clone)]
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

    /// Turns the debug view of the cores on or off.
    pub fn debug_cores(&self, on: bool) {
        self.command(Command::DebugCores(DebugCores {
            character_id: self.character_id.clone(),
            session_id: self.session_id.clone(),
            on,
        }));
    }

    /// The character was handed over to another core a moment ago, and whatever
    /// this core may still have had to say has been said.
    pub fn forget(self) {
        self.command(Command::Forget {
            session_id: self.session_id.clone(),
            attachment: self.number,
        });
    }

    pub fn detach(self) {
        let (character_id, session_id) = (self.character_id.clone(), self.session_id.clone());
        self.command(Command::Detach(Detach {
            character_id,
            session_id,
        }));
    }
}

/// The character a core is asked to serve.
pub struct Served {
    pub character: Uuid,
    pub owner_epoch: i64,
    pub handed_over: bool,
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
    /// `LinkLost`, tagged with `number`. A character that was `handed_over` by
    /// another core is in the world already: no `Entered` comes.
    pub fn attach(
        &self,
        addr: &str,
        Served {
            character,
            owner_epoch,
            handed_over,
        }: Served,
        session: Uuid,
        number: u64,
        mailbox: Mailbox,
    ) -> anyhow::Result<Attachment> {
        let (character_id, session_id) = (character.to_string(), session.to_string());
        let attach = Attach {
            character_id: character_id.clone(),
            owner_epoch,
            session_id: session_id.clone(),
            handed_over,
        };
        let client = Attached {
            mailbox,
            attachment: number,
            entered: handed_over,
            left: false,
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
        let mut waiting: Vec<Waiting> = Vec::new();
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
                .chain(waiting.drain(..).map(|w| w.client))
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
        waiting: Vec<Waiting>,
    ) -> Ended {
        for Waiting {
            attach,
            client,
            then,
        } in waiting
        {
            let attach = std::iter::once(Command::Attach { attach, client });
            for command in attach.chain(then) {
                if let Err(e) = self.forward(&outbound, command) {
                    return Ended::Broken(e);
                }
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
            Command::Forget {
                session_id,
                attachment,
            } => {
                // The character may have come back here since.
                if self
                    .attached
                    .get(&session_id)
                    .is_some_and(|client| client.attachment == attachment)
                {
                    self.attached.remove(&session_id);
                }
                return Ok(());
            }
            Command::DebugCores(debug) => gateway_to_core::Msg::DebugCores(debug),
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
                let client = self.attached.get(&d.session_id);
                let Some(client) = client.filter(|c| !c.left) else {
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
                let client = self.attached.get(&t.session_id);
                if !client.is_some_and(|c| c.entered && !c.left) {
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
            Some(core_to_gateway::Msg::HandedOver(h)) => {
                let client = self.attached.get_mut(&h.session_id);
                let Some(client) = client.filter(|c| c.entered && !c.left) else {
                    return;
                };
                // It stays attached until the client's task says `Forget`.
                client.left = true;
                client.tell(CoreEvent::HandedOver {
                    core_grpc_addr: h.core_grpc_addr,
                    owner_epoch: h.owner_epoch,
                });
            }
            None => tracing::warn!(core = self.addr, "the core sent an unknown message"),
        }
    }
}

/// While there is no connection only attaches matter, and what their clients do
/// afterwards. The core unloads the characters of a broken link by itself.
fn queue(waiting: &mut Vec<Waiting>, command: Command) {
    let session = match &command {
        Command::Attach { .. } | Command::Forget { .. } => None,
        Command::Detach(detach) => Some(&detach.session_id),
        Command::Game(game) => Some(&game.session_id),
        Command::Move(movement) => Some(&movement.session_id),
        Command::DebugCores(debug) => Some(&debug.session_id),
    };
    let found = session.and_then(|s| waiting.iter().position(|w| w.attach.session_id == *s));
    match command {
        Command::Attach { attach, client } => waiting.push(Waiting {
            attach,
            client,
            then: Vec::new(),
        }),
        Command::Forget {
            session_id,
            attachment,
        } => {
            waiting
                .retain(|w| w.attach.session_id != session_id || w.client.attachment != attachment);
        }
        Command::Detach(_) => {
            // The core has a character that was handed over in the world and
            // must hear that its client is gone.
            if let Some(at) = found {
                if waiting[at].attach.handed_over {
                    waiting[at].then.push(command);
                } else {
                    waiting.remove(at);
                }
            }
        }
        Command::Game(_) | Command::Move(_) | Command::DebugCores(_) => {
            let Some(waiting) = found.map(|at| &mut waiting[at]) else {
                return;
            };
            let is_move = |command: &Command| matches!(command, Command::Move(_));
            // Later datagrams repeat the inputs of the last ones only, so the
            // first are as good as any.
            if is_move(&command)
                && waiting.then.iter().filter(|c| is_move(c)).count() >= WAITING_MOVES
            {
                return;
            }
            waiting.then.push(command);
        }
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
