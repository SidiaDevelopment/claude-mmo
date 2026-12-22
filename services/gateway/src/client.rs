//! One task per client connection. It owns everything about the player's
//! session: the QUIC connection, where the player is (character selection,
//! entering, in the world), and the limits.

use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;
use std::time::{Duration, Instant};

use bytes::Bytes;
use protocol::{
    ClientDatagram, ClientMsg, FrameReader, HelloReject, KickReason, LeaveReason, MoveUpdate,
    ServerMsg, WorldError, MAX_CLIENT_DATAGRAM, MAX_CLIENT_FRAME, MAX_INPUTS_PER_DATAGRAM,
    PROTOCOL_VERSION,
};
use quinn::{Connection, Incoming, RecvStream};
use rpc::world::EnterWorldReply;
use tokio::sync::mpsc;
use uuid::Uuid;

use crate::backoff::Backoff;
use crate::core_link::{Attachment, CoreEvent};
use crate::flood::{FloodGuard, Verdict};
use crate::outbox::{Outbox, Stuck};
use crate::sessions::{ClientEvent, Mailbox};
use crate::split::split;
use crate::Shared;

/// QUIC application close codes. Informational: the client learns the reason
/// from `Kicked` or `HelloRejected`.
pub mod close_code {
    use quinn::VarInt;
    pub const BYE: VarInt = VarInt::from_u32(0);
    pub const REFUSED: VarInt = VarInt::from_u32(1);
    pub const NO_HELLO: VarInt = VarInt::from_u32(2);
    pub const TOO_SLOW: VarInt = VarInt::from_u32(3);
}

const QUIC_HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(5);
/// How long a last message (kick, rejection) may take to reach the client.
const FAREWELL_TIMEOUT: Duration = Duration::from_secs(1);
/// Longer strings cannot be tickets; login need not be bothered.
const MAX_TICKET_LEN: usize = 128;

/// Reads frames from the gameplay stream.
struct Frames {
    stream: RecvStream,
    reader: FrameReader,
}

enum FrameError {
    /// Oversized frame, or the stream ended inside one.
    Malformed,
    /// The client closed the stream or the connection.
    Closed,
}

impl Frames {
    fn new(stream: RecvStream) -> Self {
        Self {
            stream,
            reader: FrameReader::new(MAX_CLIENT_FRAME),
        }
    }

    /// Cancel-safe: received bytes are in `reader` before the next await.
    async fn next(&mut self) -> Result<Vec<u8>, FrameError> {
        loop {
            match self.reader.next_frame() {
                Ok(Some(frame)) => return Ok(frame),
                Ok(None) => {}
                Err(_) => return Err(FrameError::Malformed),
            }
            match self.stream.read_chunk(MAX_CLIENT_FRAME, true).await {
                Ok(Some(chunk)) => self.reader.push(&chunk.bytes),
                Ok(None) if self.reader.buffered() > 0 => return Err(FrameError::Malformed),
                Ok(None) | Err(_) => return Err(FrameError::Closed),
            }
        }
    }
}

/// Serves one connection from the first packet to the last.
pub async fn serve(shared: Arc<Shared>, incoming: Incoming) {
    let peer = incoming.remote_address();
    let Ok(connecting) = incoming.accept() else {
        return;
    };
    let connection = match tokio::time::timeout(QUIC_HANDSHAKE_TIMEOUT, connecting).await {
        Ok(Ok(connection)) => connection,
        Ok(Err(e)) => return tracing::debug!(%peer, "QUIC handshake failed: {e}"),
        Err(_) => return tracing::debug!(%peer, "QUIC handshake timed out"),
    };

    let welcome = async {
        let hello = async {
            let (send, recv) = connection.accept_bi().await.ok()?;
            let mut frames = Frames::new(recv);
            let first = frames.next().await;
            Some((Outbox::new(send), frames, first))
        };
        match tokio::time::timeout(shared.config.hello_timeout, hello).await {
            Ok(Some((out, frames, first))) => {
                let account = authenticate(&shared, first).await;
                Some((out, frames, account))
            }
            Ok(None) => None,
            Err(_) => {
                tracing::debug!(%peer, "no Hello in time");
                connection.close(close_code::NO_HELLO, b"no hello in time");
                None
            }
        }
    };
    let welcomed = tokio::select! {
        welcomed = welcome => welcomed,
        () = shared.stop.cancelled() => return connection.close(close_code::BYE, b"shutdown"),
    };
    let Some((out, frames, account)) = welcomed else {
        return;
    };
    let account = match account {
        Ok(account) => account,
        Err(refusal) => {
            tracing::debug!(%peer, ?refusal, "client refused");
            return farewell(&connection, out, frames, refusal).await;
        }
    };

    let session = Uuid::new_v4();
    let (mailbox, events) = Mailbox::new(connection.clone());
    let opened = {
        let _gate = shared.sessions.sync_gate.read().await;
        // Listed before world knows it: a kick may arrive before the reply.
        shared.sessions.insert(session, account, mailbox.clone());
        shared.backend.open_session(session, account).await
    };
    if let Err(e) = opened {
        tracing::warn!(%account, "cannot open a session: {e}");
        shared.sessions.remove(session);
        // World may have opened it although the answer was lost.
        shared.tasks.spawn(close_session(shared.clone(), session));
        let refusal = ServerMsg::HelloRejected {
            reason: HelloReject::Unavailable,
        };
        return farewell(&connection, out, frames, refusal).await;
    }
    tracing::info!(%peer, %account, %session, "session opened");

    let now = Instant::now();
    let mut client = Client {
        shared: shared.clone(),
        connection: connection.clone(),
        session,
        account,
        mailbox,
        out,
        place: Place::Selection,
        attachments: 0,
        world_request: None,
        messages: FloodGuard::new(30, 60, now),
        datagrams: FloodGuard::new(40, 80, now),
        malformed_datagrams: 0,
    };
    let mut frames = frames;
    let end = match client.out.send(&ServerMsg::HelloOk) {
        Ok(()) => client.run(&mut frames, events).await,
        Err(Stuck) => End::Disconnected,
    };

    // The character leaves the world first; the client may be slow.
    if let Place::Entering { attachment, .. } | Place::InWorld(attachment) = client.place {
        attachment.detach();
    }
    shared.sessions.remove(session);
    shared.tasks.spawn(close_session(shared.clone(), session));
    tracing::info!(%account, %session, ?end, malformed_datagrams = client.malformed_datagrams, "session ended");
    match end {
        End::Kick(reason) => {
            farewell(
                &connection,
                client.out,
                frames,
                ServerMsg::Kicked { reason },
            )
            .await
        }
        End::Disconnected => connection.close(close_code::BYE, b""),
        End::TooSlow => connection.close(close_code::TOO_SLOW, b"too slow"),
    }
}

/// Checks the first frame. The error is the last message to the client.
async fn authenticate(
    shared: &Shared,
    first: Result<Vec<u8>, FrameError>,
) -> Result<Uuid, ServerMsg> {
    let violation = ServerMsg::Kicked {
        reason: KickReason::ProtocolViolation,
    };
    let Ok(frame) = first else {
        return Err(violation);
    };
    let Ok(ClientMsg::Hello {
        protocol_version,
        ticket,
    }) = protocol::decode(&frame)
    else {
        return Err(violation);
    };
    let rejected = |reason| ServerMsg::HelloRejected { reason };
    if protocol_version != PROTOCOL_VERSION {
        return Err(rejected(HelloReject::VersionMismatch {
            server_version: PROTOCOL_VERSION,
        }));
    }
    if ticket.len() > MAX_TICKET_LEN {
        return Err(rejected(HelloReject::BadTicket));
    }
    match shared.backend.redeem_ticket(ticket).await {
        Ok(Some(account)) => Ok(account),
        Ok(None) => Err(rejected(HelloReject::BadTicket)),
        Err(e) => {
            tracing::warn!("cannot check a ticket: {e}");
            Err(rejected(HelloReject::Unavailable))
        }
    }
}

/// Sends a last message and closes the connection. `_frames` is kept until
/// then: dropping it would tell the client to stop sending, which it might
/// take for an error before it reads the message.
async fn farewell(connection: &Connection, out: Outbox, _frames: Frames, message: ServerMsg) {
    let _ = out.send(&message);
    out.finish(FAREWELL_TIMEOUT).await;
    connection.close(close_code::REFUSED, b"");
}

/// Tells world that a session is over. If world stays unreachable, the next
/// `SyncSessions` does it.
async fn close_session(shared: Arc<Shared>, session: Uuid) {
    let mut backoff = Backoff::new();
    for _ in 0..5 {
        let result = {
            let _gate = shared.sessions.sync_gate.read().await;
            shared
                .backend
                .close_session(session, Duration::from_secs(3))
                .await
        };
        match result {
            Ok(()) => return,
            Err(e) => tracing::debug!(%session, "cannot close the session: {e}"),
        }
        tokio::select! {
            () = tokio::time::sleep(backoff.delay()) => {}
            () = shared.stop.cancelled() => return,
        }
    }
}

#[derive(Debug)]
enum End {
    Disconnected,
    TooSlow,
    Kick(KickReason),
}

impl From<Stuck> for End {
    fn from(_: Stuck) -> Self {
        Self::TooSlow
    }
}

/// Where the player is.
enum Place {
    /// Character selection.
    Selection,
    /// World has assigned a core; waiting for the core's `EnteredWorld`.
    Entering {
        attachment: Attachment,
        deadline: tokio::time::Instant,
        /// The client has already asked to leave again.
        leave: bool,
    },
    InWorld(Attachment),
}

/// Outcome of a request to the world service.
enum WorldReply {
    Answer(ServerMsg),
    Enter {
        character: Uuid,
        reply: EnterWorldReply,
    },
}

type WorldRequest = Pin<Box<dyn Future<Output = WorldReply> + Send>>;

struct Client {
    shared: Arc<Shared>,
    connection: Connection,
    session: Uuid,
    account: Uuid,
    mailbox: Mailbox,
    out: Outbox,
    place: Place,
    /// Number of attaches so far; see [`ClientEvent::Core`].
    attachments: u64,
    /// The request to world in progress. Until it is answered no further
    /// frame is read, so requests are answered in order and a client cannot
    /// pile them up. Kicks, movement and events are still handled.
    world_request: Option<WorldRequest>,
    messages: FloodGuard,
    datagrams: FloodGuard,
    malformed_datagrams: u64,
}

/// `Err` ends the session.
type Step = Result<(), End>;

impl Client {
    async fn run(&mut self, frames: &mut Frames, mut events: mpsc::Receiver<ClientEvent>) -> End {
        let connection = self.connection.clone();
        let stop = self.shared.stop.clone();
        loop {
            let attach_deadline = match &self.place {
                Place::Entering { deadline, .. } => Some(*deadline),
                _ => None,
            };
            let step = tokio::select! {
                () = stop.cancelled() => Err(End::Kick(KickReason::ServerShutdown)),
                _ = connection.closed() => Err(End::Disconnected),
                Some(event) = events.recv() => self.on_event(event),
                reply = poll_request(&mut self.world_request) => {
                    self.world_request = None;
                    self.on_world_reply(reply)
                }
                frame = frames.next(), if self.world_request.is_none() => self.on_frame(frame),
                datagram = connection.read_datagram() => match datagram {
                    Ok(datagram) => self.on_datagram(&datagram),
                    Err(_) => Err(End::Disconnected),
                },
                () = tokio::time::sleep_until(attach_deadline.unwrap_or_else(tokio::time::Instant::now)),
                    if attach_deadline.is_some() => self.on_attach_timeout(),
            };
            if let Err(end) = step {
                return end;
            }
        }
    }

    fn say(&self, message: ServerMsg) -> Step {
        Ok(self.out.send(&message)?)
    }

    fn fail(&self, error: WorldError) -> Step {
        self.say(ServerMsg::WorldRequestFailed { error })
    }

    fn on_frame(&mut self, frame: Result<Vec<u8>, FrameError>) -> Step {
        let frame = match frame {
            Ok(frame) => frame,
            Err(FrameError::Malformed) => return Err(End::Kick(KickReason::ProtocolViolation)),
            Err(FrameError::Closed) => return Err(End::Disconnected),
        };
        match self.messages.check(Instant::now()) {
            Verdict::Accept => {}
            Verdict::Ignore => return Ok(()),
            Verdict::Kick => return Err(End::Kick(KickReason::RateLimited)),
        }
        let Ok(message) = protocol::decode::<ClientMsg>(&frame) else {
            return Err(End::Kick(KickReason::ProtocolViolation));
        };
        self.on_message(message)
    }

    fn on_message(&mut self, message: ClientMsg) -> Step {
        let (shared, account, session) = (self.shared.clone(), self.account, self.session);
        match message {
            ClientMsg::Hello { .. } => return Err(End::Kick(KickReason::ProtocolViolation)),
            ClientMsg::Ping { nonce } => return self.say(ServerMsg::Pong { nonce }),
            ClientMsg::ListCharacters => {
                self.world_request = Some(Box::pin(async move {
                    WorldReply::Answer(match shared.backend.list_characters(account).await {
                        Ok(list) => ServerMsg::Characters { list },
                        Err(error) => ServerMsg::WorldRequestFailed { error },
                    })
                }));
            }
            ClientMsg::CreateCharacter { name } => {
                self.world_request = Some(Box::pin(async move {
                    WorldReply::Answer(match shared.backend.create_character(account, name).await {
                        Ok(character) => ServerMsg::CharacterCreated { character },
                        Err(error) => ServerMsg::WorldRequestFailed { error },
                    })
                }));
            }
            ClientMsg::EnterWorld {
                character_id: character,
            } => {
                if !matches!(self.place, Place::Selection) {
                    return self.fail(WorldError::AlreadyInWorld);
                }
                self.world_request = Some(Box::pin(async move {
                    match shared
                        .backend
                        .enter_world(account, session, character)
                        .await
                    {
                        Ok(reply) => WorldReply::Enter { character, reply },
                        Err(error) => WorldReply::Answer(ServerMsg::WorldRequestFailed { error }),
                    }
                }));
            }
            ClientMsg::LeaveWorld => match &mut self.place {
                Place::Selection => return self.fail(WorldError::NotInWorld),
                Place::Entering { leave, .. } => *leave = true,
                Place::InWorld(_) => return self.leave(),
            },
            ClientMsg::Game(request) => {
                if let Place::InWorld(attachment) = &self.place {
                    match protocol::encode(&request) {
                        Ok(payload) => attachment.game(payload),
                        Err(e) => tracing::error!("cannot encode a game request: {e}"),
                    }
                }
            }
        }
        Ok(())
    }

    fn on_datagram(&mut self, datagram: &Bytes) -> Step {
        match self.datagrams.check(Instant::now()) {
            Verdict::Accept => {}
            Verdict::Ignore => return Ok(()),
            Verdict::Kick => return Err(End::Kick(KickReason::RateLimited)),
        }
        let inputs = match protocol::decode(datagram) {
            Ok(ClientDatagram::Move(inputs))
                if datagram.len() <= MAX_CLIENT_DATAGRAM
                    && (1..=MAX_INPUTS_PER_DATAGRAM).contains(&inputs.inputs.len()) =>
            {
                inputs
            }
            _ => {
                self.malformed_datagrams += 1;
                return Ok(());
            }
        };
        if let Place::InWorld(attachment) = &self.place {
            match protocol::encode(&inputs) {
                Ok(payload) => attachment.movement(payload),
                Err(e) => tracing::error!("cannot encode movement: {e}"),
            }
        }
        Ok(())
    }

    fn on_world_reply(&mut self, reply: WorldReply) -> Step {
        let (character, reply) = match reply {
            WorldReply::Answer(message) => return self.say(message),
            WorldReply::Enter { character, reply } => (character, reply),
        };
        self.attachments += 1;
        let attached = self.shared.links.attach(
            &reply.core_grpc_addr,
            character,
            reply.owner_epoch,
            self.session,
            self.attachments,
            self.mailbox.clone(),
        );
        match attached {
            Ok(attachment) => {
                let deadline = tokio::time::Instant::now() + self.shared.config.attach_timeout;
                self.place = Place::Entering {
                    attachment,
                    deadline,
                    leave: false,
                };
                Ok(())
            }
            Err(e) => {
                tracing::error!(core = reply.core_id, "cannot use the core's address: {e}");
                self.fail(WorldError::Unavailable)
            }
        }
    }

    /// Leaves the world at the client's request.
    fn leave(&mut self) -> Step {
        if let Place::InWorld(attachment) = std::mem::replace(&mut self.place, Place::Selection) {
            attachment.detach();
            self.say(ServerMsg::LeftWorld {
                reason: LeaveReason::Requested,
            })?;
        }
        Ok(())
    }

    fn on_attach_timeout(&mut self) -> Step {
        if let Place::Entering { attachment, .. } =
            std::mem::replace(&mut self.place, Place::Selection)
        {
            tracing::warn!(session = %self.session, "the core did not answer an attach");
            attachment.detach();
        }
        self.fail(WorldError::Unavailable)
    }

    fn on_event(&mut self, event: ClientEvent) -> Step {
        let (attachment, event) = match event {
            ClientEvent::Kick(reason) => return Err(End::Kick(reason)),
            ClientEvent::Core { attachment, event } => (attachment, event),
        };
        let current = match &self.place {
            Place::Selection => return Ok(()),
            Place::Entering { attachment, .. } | Place::InWorld(attachment) => attachment.number,
        };
        if attachment != current {
            return Ok(());
        }
        match event {
            CoreEvent::Entered(message) => {
                match std::mem::replace(&mut self.place, Place::Selection) {
                    Place::Entering {
                        attachment, leave, ..
                    } => {
                        self.place = Place::InWorld(attachment);
                        self.out.send_encoded(&message)?;
                        if leave {
                            self.leave()?;
                        }
                    }
                    other => self.place = other,
                }
                Ok(())
            }
            CoreEvent::Message(message) => Ok(self.out.send_encoded(&message)?),
            CoreEvent::Movement(update) => {
                self.send_movement(&update);
                Ok(())
            }
            CoreEvent::Dropped => self.lose_place(LeaveReason::Removed),
            CoreEvent::LinkLost => self.lose_place(LeaveReason::CoreUnavailable),
        }
    }

    /// The core no longer serves the player.
    fn lose_place(&mut self, reason: LeaveReason) -> Step {
        match std::mem::replace(&mut self.place, Place::Selection) {
            // The client is still waiting for the answer to `EnterWorld`.
            Place::Entering { .. } => self.fail(WorldError::Unavailable),
            Place::InWorld(_) => self.say(ServerMsg::LeftWorld { reason }),
            Place::Selection => Ok(()),
        }
    }

    fn send_movement(&self, update: &[u8]) {
        // `None`: the client does not accept datagrams. Movement is then
        // skipped, never moved to the reliable stream.
        let Some(max_size) = self.connection.max_datagram_size() else {
            return;
        };
        match protocol::decode::<MoveUpdate>(update).and_then(|update| split(update, max_size)) {
            Ok(parts) => {
                for part in parts {
                    // Fails if the connection is closing or the path's limit
                    // has just shrunk; the next update replaces this one.
                    let _ = self.connection.send_datagram(part);
                }
            }
            Err(e) => tracing::error!("a core sent a malformed movement update: {e}"),
        }
    }
}

/// Waits for the request in progress; forever if there is none.
async fn poll_request(request: &mut Option<WorldRequest>) -> WorldReply {
    match request {
        Some(request) => request.await,
        None => std::future::pending().await,
    }
}
