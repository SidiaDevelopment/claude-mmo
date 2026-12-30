//! One task per client connection. It owns everything about the player's
//! session: the QUIC connection, where the player is (character selection,
//! entering, in the world, between two maps), and the limits.
//!
//! Its handlers never wait. In particular nothing here waits for the social
//! stream or the services behind it.

use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;
use std::time::{Duration, Instant};

use bytes::Bytes;
use protocol::{
    ClientDatagram, ClientMsg, GameRequest, HelloReject, KickReason, LeaveReason, MoveUpdate,
    ServerMsg, SocialRequest, WorldError, MAX_CLIENT_DATAGRAM, MAX_CLIENT_FRAME,
    MAX_INPUTS_PER_DATAGRAM, PROTOCOL_VERSION,
};
use quinn::{Connection, ConnectionError, Incoming, RecvStream, SendStream};
use rpc::edge::Online;
use rpc::world::EnterWorldReply;
use tokio::sync::mpsc;
use uuid::Uuid;

use crate::backoff::Backoff;
use crate::core_link::{Attachment, CoreEvent, Served};
use crate::edge_link::Service;
use crate::flood::{FloodGuard, Verdict};
use crate::frames::{FrameError, Frames};
use crate::input_gate::InputGate;
use crate::outbox::{Outbox, Stuck};
use crate::sessions::{ClientEvent, Mailbox};
use crate::social_stream::{self, SocialQueue, SocialStream};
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
const FAREWELL_TIMEOUT: Duration = Duration::from_secs(3);
/// How long the core that handed the player over is still listened to.
const LAST_WORDS: Duration = Duration::from_millis(500);
/// Longer strings cannot be tickets; login need not be bothered.
const MAX_TICKET_LEN: usize = 128;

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
            let mut frames = Frames::new(recv, MAX_CLIENT_FRAME);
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
        joining: None,
        previous: None,
        debug_cores: false,
        attachments: 0,
        world_request: None,
        messages: FloodGuard::new(30, 60, now),
        datagrams: FloodGuard::new(40, 80, now),
        inputs: InputGate::default(),
        malformed_datagrams: 0,
        character: None,
        online: false,
        social: None,
        social_events: SocialQueue::default(),
        social_requests: FloodGuard::new(10, 20, now),
    };
    let mut frames = frames;
    let end = match client.out.send(&ServerMsg::HelloOk) {
        Ok(()) => client.run(&mut frames, events).await,
        Err(Stuck) => End::Disconnected,
    };

    // The character leaves the world first; the client may be slow.
    client.go_offline();
    client.forget_previous();
    if let Place::Entering { attachment, .. }
    | Place::Transferring { attachment, .. }
    | Place::InWorld(attachment) = client.place
    {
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
        /// The client has already asked to log out; the core is told as soon
        /// as the character is there.
        leave: bool,
    },
    InWorld(Attachment),
    /// Gone through a portal; waiting for the `EnteredWorld` of the core that
    /// has the character now. For the client it is still in the world.
    Transferring {
        attachment: Attachment,
        deadline: tokio::time::Instant,
        /// As in `Entering`.
        leave: bool,
    },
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
    /// In the world, but handed over to a core that has not sent anything yet:
    /// when to give it up.
    joining: Option<tokio::time::Instant>,
    /// The core that handed the player over, and until when it may still have
    /// something to say.
    previous: Option<(Attachment, tokio::time::Instant)>,
    /// The client wants to see which cores there are.
    debug_cores: bool,
    /// Number of attaches so far; see [`ClientEvent::Core`].
    attachments: u64,
    /// The request to world in progress. Until it is answered no further
    /// frame is read, so requests are answered in order and a client cannot
    /// pile them up. Kicks, movement and events are still handled.
    world_request: Option<WorldRequest>,
    messages: FloodGuard,
    datagrams: FloodGuard,
    inputs: InputGate,
    malformed_datagrams: u64,
    /// The character that is in the world or entering it, as chat and social
    /// need to know it.
    character: Option<Online>,
    /// Whether they have been told.
    online: bool,
    social: Option<SocialStream>,
    social_events: SocialQueue,
    /// Counts requests and also opened streams.
    social_requests: FloodGuard,
}

/// `Err` ends the session.
type Step = Result<(), End>;

impl Client {
    async fn run(&mut self, frames: &mut Frames, mut events: mpsc::Receiver<ClientEvent>) -> End {
        let connection = self.connection.clone();
        let stop = self.shared.stop.clone();
        loop {
            let attach_deadline = match &self.place {
                Place::Entering { deadline, .. } | Place::Transferring { deadline, .. } => {
                    Some(*deadline)
                }
                Place::InWorld(_) => self.joining,
                Place::Selection => None,
            };
            let last_words = self.previous.as_ref().map(|(_, until)| *until);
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
                stream = connection.accept_bi(), if self.social.is_none() => {
                    self.on_social_stream(stream)
                }
                frame = social_stream::next_frame(&mut self.social) => self.on_social_frame(frame),
                () = tokio::time::sleep_until(attach_deadline.unwrap_or_else(tokio::time::Instant::now)),
                    if attach_deadline.is_some() => self.on_attach_timeout(),
                () = tokio::time::sleep_until(last_words.unwrap_or_else(tokio::time::Instant::now)),
                    if last_words.is_some() => {
                    self.forget_previous();
                    Ok(())
                }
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
            ClientMsg::LeaveWorld => {
                if matches!(self.place, Place::Selection) {
                    return self.fail(WorldError::NotInWorld);
                }
                self.on_game_request(&GameRequest::Logout);
            }
            ClientMsg::Game(request) => self.on_game_request(&request),
            ClientMsg::DebugCores(on) => {
                // Before that no core can be asked; it is told at `Entered`.
                self.debug_cores = on;
                if let Place::InWorld(attachment) = &self.place {
                    attachment.debug_cores(on);
                }
            }
        }
        Ok(())
    }

    fn on_game_request(&mut self, request: &GameRequest) {
        match &mut self.place {
            Place::InWorld(attachment) => match protocol::encode(request) {
                Ok(payload) => attachment.game(payload),
                Err(e) => tracing::error!("cannot encode a game request: {e}"),
            },
            // No core can be asked yet. The wish to leave is remembered,
            // everything else is dropped.
            Place::Entering { leave, .. } | Place::Transferring { leave, .. } => match request {
                GameRequest::Logout => *leave = true,
                GameRequest::CancelLogout => *leave = false,
                _ => {}
            },
            Place::Selection => {}
        }
    }

    fn on_social_stream(
        &mut self,
        stream: Result<(SendStream, RecvStream), ConnectionError>,
    ) -> Step {
        let Ok((send, recv)) = stream else {
            return Err(End::Disconnected);
        };
        match self.social_requests.check(Instant::now()) {
            Verdict::Accept => {
                self.social = Some(SocialStream::new(send, recv, self.social_events.clone()));
                Ok(())
            }
            Verdict::Ignore => Ok(()),
            Verdict::Kick => Err(End::Kick(KickReason::RateLimited)),
        }
    }

    fn on_social_frame(&mut self, frame: Result<Vec<u8>, FrameError>) -> Step {
        let frame = match frame {
            Ok(frame) => frame,
            Err(FrameError::Malformed) => return Err(End::Kick(KickReason::ProtocolViolation)),
            // Playing goes on without it, and the client may open another.
            Err(FrameError::Closed) => {
                self.social = None;
                return Ok(());
            }
        };
        match self.social_requests.check(Instant::now()) {
            Verdict::Accept => {}
            Verdict::Ignore => return Ok(()),
            Verdict::Kick => return Err(End::Kick(KickReason::RateLimited)),
        }
        let service = match protocol::decode(&frame) {
            Ok(SocialRequest::Chat { .. }) => Service::Chat,
            Ok(_) => Service::Social,
            Err(_) => return Err(End::Kick(KickReason::ProtocolViolation)),
        };
        if self.online {
            self.shared.edges.request(service, self.session, frame);
        } else {
            self.social_events.push(&service.not_in_world());
        }
        Ok(())
    }

    /// Tells chat and social that the character is in the world, or on
    /// another map than before.
    fn go_online(&mut self) {
        if let Some(character) = &self.character {
            self.shared.edges.online(character, &self.social_events);
            self.online = true;
        }
    }

    fn go_offline(&mut self) {
        if std::mem::take(&mut self.online) {
            self.shared.edges.offline(self.session);
        }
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
        let newest = inputs.inputs.iter().map(|i| i.seq).max().unwrap_or(0);
        if !self.inputs.admits(newest, Instant::now()) {
            return Ok(());
        }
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
        self.character = Some(Online {
            session_id: self.session.to_string(),
            account_id: self.account.to_string(),
            character_id: character.to_string(),
            character_name: reply.character_name,
            map_id: reply.map_id,
        });
        match self.attach(&reply.core_grpc_addr, character, reply.owner_epoch, false) {
            Some((attachment, deadline)) => {
                self.place = Place::Entering {
                    attachment,
                    deadline,
                    leave: false,
                };
                Ok(())
            }
            None => self.fail(WorldError::Unavailable),
        }
    }

    /// Asks a core to serve the character. Returns the time by which it must
    /// have answered; `None` if the address is unusable.
    fn attach(
        &mut self,
        core_grpc_addr: &str,
        character: Uuid,
        owner_epoch: i64,
        handed_over: bool,
    ) -> Option<(Attachment, tokio::time::Instant)> {
        self.attachments += 1;
        let attached = self.shared.links.attach(
            core_grpc_addr,
            Served {
                character,
                owner_epoch,
                handed_over,
            },
            self.session,
            self.attachments,
            self.mailbox.clone(),
        );
        match attached {
            Ok(attachment) => {
                let deadline = tokio::time::Instant::now() + self.shared.config.attach_timeout;
                Some((attachment, deadline))
            }
            Err(e) => {
                tracing::error!(core_grpc_addr, "cannot use the core's address: {e}");
                None
            }
        }
    }

    /// The character went through a portal. The client is not told until the
    /// new core sends its `EnteredWorld`.
    fn on_transferred(&mut self, core_grpc_addr: &str, owner_epoch: i64, map_id: u32) -> Step {
        let Place::InWorld(old) = &self.place else {
            return Ok(());
        };
        let character = old.character;
        if let Some(character) = &mut self.character {
            character.map_id = map_id;
        }
        match self.attach(core_grpc_addr, character, owner_epoch, false) {
            Some((attachment, deadline)) => {
                self.place = Place::Transferring {
                    attachment,
                    deadline,
                    leave: false,
                };
                Ok(())
            }
            None => self.lose_place(LeaveReason::TransferFailed),
        }
    }

    /// The character walked over the border to the area of another core. The
    /// client is not told. From here on its input goes there; input numbers
    /// go on, so the input gate stays as it is.
    fn on_handed_over(&mut self, core_grpc_addr: &str, owner_epoch: i64) -> Step {
        let Place::InWorld(old) = &self.place else {
            return Ok(());
        };
        let character = old.character;
        let Some((attachment, deadline)) =
            self.attach(core_grpc_addr, character, owner_epoch, true)
        else {
            return self.lose_place(LeaveReason::CoreUnavailable);
        };
        if self.debug_cores {
            attachment.debug_cores(true);
        }
        self.forget_previous();
        self.joining = Some(deadline);
        if let Place::InWorld(old) = std::mem::replace(&mut self.place, Place::InWorld(attachment))
        {
            self.previous = Some((old, tokio::time::Instant::now() + LAST_WORDS));
        }
        Ok(())
    }

    fn forget_previous(&mut self) {
        if let Some((attachment, _)) = self.previous.take() {
            attachment.forget();
        }
    }

    /// Something that the core which handed the player over still had to say.
    fn on_last_words(&mut self, attachment: u64, event: CoreEvent) -> Step {
        let current = self.previous.as_ref().map(|(a, _)| a.number);
        if current != Some(attachment) {
            return Ok(());
        }
        match event {
            CoreEvent::Message(message) => Ok(self.out.send_encoded(&message)?),
            // Only as long as the new core is silent; then it knows better.
            CoreEvent::Movement(update) if self.joining.is_some() => {
                self.send_movement(&update);
                Ok(())
            }
            _ => Ok(()),
        }
    }

    fn on_attach_timeout(&mut self) -> Step {
        tracing::warn!(session = %self.session, "the core did not answer an attach");
        match std::mem::replace(&mut self.place, Place::Selection) {
            Place::Entering { attachment, .. } => {
                attachment.detach();
                self.fail(WorldError::Unavailable)
            }
            Place::Transferring { attachment, .. } => {
                attachment.detach();
                self.go_offline();
                self.debug_cores = false;
                self.say(ServerMsg::LeftWorld {
                    reason: LeaveReason::TransferFailed,
                })
            }
            Place::InWorld(attachment) if self.joining.is_some() => {
                self.place = Place::InWorld(attachment.clone());
                attachment.detach();
                self.lose_place(LeaveReason::CoreUnavailable)
            }
            other => {
                self.place = other;
                Ok(())
            }
        }
    }

    fn on_event(&mut self, event: ClientEvent) -> Step {
        let (attachment, event) = match event {
            ClientEvent::Kick(reason) => return Err(End::Kick(reason)),
            ClientEvent::Core { attachment, event } => (attachment, event),
        };
        let current = match &self.place {
            Place::Selection => return Ok(()),
            Place::Entering { attachment, .. }
            | Place::Transferring { attachment, .. }
            | Place::InWorld(attachment) => attachment.number,
        };
        if attachment != current {
            return self.on_last_words(attachment, event);
        }
        if matches!(event, CoreEvent::Message(_) | CoreEvent::Movement(_)) {
            self.joining = None;
        }
        match event {
            CoreEvent::Entered {
                message,
                next_input_seq,
            } => {
                let (attachment, leave) = match std::mem::replace(&mut self.place, Place::Selection)
                {
                    Place::Entering {
                        attachment, leave, ..
                    }
                    | Place::Transferring {
                        attachment, leave, ..
                    } => (attachment, leave),
                    other => {
                        self.place = other;
                        return Ok(());
                    }
                };
                self.place = Place::InWorld(attachment);
                self.inputs.restart(next_input_seq, Instant::now());
                self.out.send_encoded(&message)?;
                self.go_online();
                if let (true, Place::InWorld(attachment)) = (self.debug_cores, &self.place) {
                    attachment.debug_cores(true);
                }
                if leave {
                    self.on_game_request(&GameRequest::Logout);
                }
                Ok(())
            }
            CoreEvent::Message(message) => Ok(self.out.send_encoded(&message)?),
            CoreEvent::Movement(update) => {
                self.send_movement(&update);
                Ok(())
            }
            CoreEvent::Transferred {
                core_grpc_addr,
                owner_epoch,
                map_id,
            } => self.on_transferred(&core_grpc_addr, owner_epoch, map_id),
            CoreEvent::HandedOver {
                core_grpc_addr,
                owner_epoch,
            } => self.on_handed_over(&core_grpc_addr, owner_epoch),
            CoreEvent::Dropped(reason) => self.lose_place(reason),
            CoreEvent::LinkLost => self.lose_place(LeaveReason::CoreUnavailable),
        }
    }

    /// The core no longer serves the player.
    fn lose_place(&mut self, reason: LeaveReason) -> Step {
        self.go_offline();
        self.forget_previous();
        self.joining = None;
        self.debug_cores = false;
        match std::mem::replace(&mut self.place, Place::Selection) {
            // The client is still waiting for the answer to `EnterWorld`.
            Place::Entering { .. } => self.fail(WorldError::Unavailable),
            Place::InWorld(_) => self.say(ServerMsg::LeftWorld { reason }),
            // Whatever the reason, the new core did not take the character.
            Place::Transferring { .. } => self.say(ServerMsg::LeftWorld {
                reason: LeaveReason::TransferFailed,
            }),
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
