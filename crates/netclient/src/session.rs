//! The QUIC game session (docs/architecture.md, sections 3 and 7).
//!
//! One background task per session owns the connection. It talks to
//! [`Session`] through a bounded event queue and a bounded send queue, so the
//! session's methods never wait for the network.

use std::collections::VecDeque;
use std::fmt;
use std::net::{Ipv4Addr, Ipv6Addr, SocketAddr};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use bytes::Bytes;
use protocol::{
    ClientDatagram, ClientMsg, CodecError, EntityMove, FrameReader, GameEvent, HelloReject,
    KickReason, MoveInput, MoveInputs, MoveUpdate, ServerDatagram, ServerMsg, SocialEvent,
    SocialRequest, MAX_CLIENT_DATAGRAM, MAX_CLIENT_FRAME, MAX_INPUTS_PER_DATAGRAM,
    MAX_SERVER_FRAME, PROTOCOL_VERSION,
};
use quinn::crypto::rustls::QuicClientConfig;
use quinn::{
    Connection, ConnectionError, Endpoint, ReadError, RecvStream, SendDatagramError, SendStream,
    VarInt,
};
use tokio::sync::{mpsc, watch, Notify};
use tokio::time::{timeout, timeout_at, Instant};

use crate::address::{first_success, BadAddress, HostPort};
use crate::{social, TrustedCa};

/// Reliable messages waiting for the application. When full, reading pauses
/// (QUIC flow control then slows the server); nothing is lost.
const MAX_QUEUED_MSGS: usize = 1024;
/// The same for social events. Counted apart, so that a flood of chat never
/// holds up the game.
const MAX_QUEUED_SOCIAL: usize = 256;
/// Movement updates waiting for the application (over 12 s at 20 Hz). When
/// full, the oldest is dropped: only the newest positions matter.
const MAX_QUEUED_MOVES: usize = 256;
/// Reliable messages waiting to be written.
const MAX_QUEUED_SENDS: usize = 256;
/// Social requests waiting to be written; the gateway accepts only a few per
/// second.
const MAX_QUEUED_REQUESTS: usize = 64;

/// The connection counts as lost after this long without a sign of life.
const IDLE_TIMEOUT_MS: u32 = 10_000;
const KEEP_ALIVE: Duration = Duration::from_secs(3);
/// After the server says or shows that it is done with us, how long to wait
/// for it to close the connection, which tells the exact reason.
const CLOSE_GRACE: Duration = Duration::from_secs(2);

const CODE_NORMAL: VarInt = VarInt::from_u32(0);
const CODE_BAD_DATA: VarInt = VarInt::from_u32(1);

// ---------------------------------------------------------------- types ---

#[derive(Debug, Clone, PartialEq)]
pub enum Event {
    /// A message from the reliable gameplay stream, in order. Never
    /// `HelloOk` or `HelloRejected`; those are the result of [`connect`].
    Msg(ServerMsg),
    /// A movement datagram: may be lost, repeated, split or out of order. The
    /// staleness rules of `MoveUpdate` are up to the application.
    Move(MoveUpdate),
    /// From the social stream, in order among themselves, but in no fixed
    /// order relative to the other events.
    Social(SocialEvent),
    /// Always the last event, and always delivered.
    Closed(CloseReason),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CloseReason {
    /// This side closed: `disconnect`, `close`, or dropping the `NetClient`.
    Local,
    /// The server said why with `ServerMsg::Kicked` (also delivered as a
    /// message). `server_closed` is false if it then failed to close the
    /// connection within two seconds, as it should.
    Kicked {
        reason: KickReason,
        server_closed: bool,
    },
    /// The server closed the connection without `Kicked`.
    ServerClosed { code: u64, reason: String },
    /// The server ended the gameplay stream but not the connection.
    StreamEnded,
    /// The server sent something that violates the protocol.
    BadServerData(String),
    /// Nothing was heard from the server for ten seconds.
    TimedOut,
    /// Any other transport failure.
    Lost(String),
}

impl fmt::Display for CloseReason {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Local => write!(f, "closed by this client"),
            Self::Kicked {
                reason,
                server_closed: true,
            } => write!(f, "kicked by the server: {reason:?}"),
            Self::Kicked {
                reason,
                server_closed: false,
            } => {
                write!(
                    f,
                    "kicked by the server: {reason:?} (but the server left the connection open)"
                )
            }
            Self::ServerClosed { code, reason } => {
                write!(f, "closed by the server: code {code}, {reason:?}")
            }
            Self::StreamEnded => write!(f, "the server ended the gameplay stream"),
            Self::BadServerData(what) => write!(f, "invalid data from the server: {what}"),
            Self::TimedOut => write!(f, "connection lost: no answer from the server"),
            Self::Lost(why) => write!(f, "connection lost: {why}"),
        }
    }
}

impl From<ConnectionError> for CloseReason {
    fn from(error: ConnectionError) -> Self {
        match error {
            ConnectionError::ApplicationClosed(close) => Self::ServerClosed {
                code: close.error_code.into_inner(),
                reason: String::from_utf8_lossy(&close.reason).into_owned(),
            },
            ConnectionError::TimedOut => Self::TimedOut,
            ConnectionError::LocallyClosed => Self::Local,
            other => Self::Lost(other.to_string()),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ConnectError {
    #[error(transparent)]
    BadAddress(#[from] BadAddress),
    /// Includes a certificate that the given CA did not sign, or that is not
    /// valid for the host in the address.
    #[error("no secure connection to the game server: {0}")]
    Tls(String),
    #[error("cannot reach the game server: {0}")]
    Unreachable(String),
    #[error("the game server did not answer in time ({0})")]
    Timeout(&'static str),
    #[error("the game server refused the login: {0:?}")]
    Rejected(HelloReject),
    /// Closed before `Hello` was answered.
    #[error("{0}")]
    Closed(CloseReason),
    #[error("the request was interrupted")]
    Interrupted,
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum SendError {
    #[error("the connection is closed")]
    Closed,
    /// The network is much slower than the application sends. The message was
    /// not queued.
    #[error("too many unsent messages")]
    QueueFull,
    #[error("message of {len} bytes exceeds the limit of {max}")]
    TooLarge { len: usize, max: usize },
    #[error("the server does not accept datagrams")]
    DatagramsUnavailable,
    #[error("the message cannot be encoded")]
    Encode,
}

// -------------------------------------------------------------- connect ---

/// Connects to `gateway_addr` (`host:port`; the certificate must be valid for
/// `host`), sends `Hello` with the ticket and waits for the answer.
pub async fn connect(
    ca: &TrustedCa,
    gateway_addr: &str,
    ticket: &str,
    time_limit: Duration,
) -> Result<Session, ConnectError> {
    connect_with_shutdown(ca, gateway_addr, ticket, time_limit, None).await
}

pub(crate) async fn connect_with_shutdown(
    ca: &TrustedCa,
    gateway_addr: &str,
    ticket: &str,
    time_limit: Duration,
    shutdown: Option<watch::Receiver<bool>>,
) -> Result<Session, ConnectError> {
    let deadline = Instant::now() + time_limit;
    let server = HostPort::parse(gateway_addr, None)?;
    let config = quic_config(ca)?;
    let hello = ClientMsg::Hello {
        protocol_version: PROTOCOL_VERSION,
        ticket: ticket.to_owned(),
    };
    let hello = encode_client_frame(&hello)
        .map_err(|e| ConnectError::Unreachable(format!("Hello: {e}")))?;

    let (endpoint, conn) = timeout_at(deadline, handshake(&server, config))
        .await
        .map_err(|_| ConnectError::Timeout("connecting"))??;
    let greeted = timeout_at(deadline, greet(&conn, &hello))
        .await
        .unwrap_or(Err(ConnectError::Timeout(
            "waiting for the answer to Hello",
        )));
    let (send, messages) = match greeted {
        Ok(streams) => streams,
        Err(error) => {
            conn.close(CODE_NORMAL, b"hello failed");
            return Err(error);
        }
    };

    let shared = Arc::new(Shared {
        queue: Mutex::default(),
        event_ready: Notify::new(),
        space_ready: Notify::new(),
        social_space_ready: Notify::new(),
        disconnect: Notify::new(),
    });
    let (outgoing, to_write) = mpsc::channel(MAX_QUEUED_SENDS);
    let (social, social_requests) = mpsc::channel(MAX_QUEUED_REQUESTS);
    let task = tokio::spawn(run(
        endpoint,
        conn.clone(),
        send,
        messages,
        to_write,
        social_requests,
        shared.clone(),
        shutdown,
    ));
    Ok(Session {
        conn,
        shared,
        outgoing,
        social,
        task: Some(task),
    })
}

/// The QUIC settings [`connect`] uses. Only for tools that must break the
/// rules of the session on purpose, such as hostile test clients; everything
/// else uses [`connect`].
pub fn quic_config(ca: &TrustedCa) -> Result<quinn::ClientConfig, ConnectError> {
    let tls = ca
        .client_config(Some(protocol::ALPN))
        .map_err(|e| ConnectError::Tls(e.to_string()))?;
    let crypto = QuicClientConfig::try_from(tls).map_err(|e| ConnectError::Tls(e.to_string()))?;
    let mut transport = quinn::TransportConfig::default();
    transport
        .max_idle_timeout(Some(VarInt::from_u32(IDLE_TIMEOUT_MS).into()))
        .keep_alive_interval(Some(KEEP_ALIVE))
        // Small, so that on a congested link old inputs are discarded instead
        // of delaying new ones.
        .datagram_send_buffer_size(4 * MAX_CLIENT_DATAGRAM)
        // The server opens no streams.
        .max_concurrent_bidi_streams(VarInt::from_u32(0))
        .max_concurrent_uni_streams(VarInt::from_u32(0));
    let mut config = quinn::ClientConfig::new(Arc::new(crypto));
    config.transport_config(Arc::new(transport));
    Ok(config)
}

async fn handshake(
    server: &HostPort,
    config: quinn::ClientConfig,
) -> Result<(Endpoint, Connection), ConnectError> {
    let addrs = server
        .resolve()
        .await
        .map_err(|e| ConnectError::Unreachable(e.to_string()))?;
    let attempt = |addr: SocketAddr| {
        let (config, host) = (config.clone(), server.host.clone());
        async move {
            let local: SocketAddr = if addr.is_ipv4() {
                (Ipv4Addr::UNSPECIFIED, 0).into()
            } else {
                (Ipv6Addr::UNSPECIFIED, 0).into()
            };
            let unreachable = |e: String| ConnectError::Unreachable(e);
            let endpoint = Endpoint::client(local).map_err(|e| unreachable(e.to_string()))?;
            let connecting = endpoint
                .connect_with(config, addr, &host)
                .map_err(|e| unreachable(e.to_string()))?;
            let conn = connecting.await.map_err(handshake_error)?;
            Ok((endpoint, conn))
        }
    };
    first_success(addrs, attempt, |e| {
        !matches!(e, ConnectError::Unreachable(_))
    })
    .await
    .unwrap_or_else(|| Err(ConnectError::Unreachable("the host has no address".into())))
}

fn handshake_error(error: ConnectionError) -> ConnectError {
    // QUIC reports TLS alerts as transport error codes 0x100..=0x1ff.
    let is_tls = |code: u64| (0x100..0x200).contains(&code);
    match &error {
        ConnectionError::TransportError(e) if is_tls(e.code.into()) => {
            ConnectError::Tls(error.to_string())
        }
        ConnectionError::ConnectionClosed(e) if is_tls(e.error_code.into()) => {
            ConnectError::Tls(error.to_string())
        }
        ConnectionError::TimedOut => ConnectError::Unreachable("no answer".into()),
        _ => ConnectError::Closed(error.into()),
    }
}

async fn greet(
    conn: &Connection,
    hello: &[u8],
) -> Result<(SendStream, MessageReader), ConnectError> {
    let (mut send, recv) = conn
        .open_bi()
        .await
        .map_err(|e| ConnectError::Closed(e.into()))?;
    let mut messages = MessageReader {
        recv,
        frames: FrameReader::new(MAX_SERVER_FRAME),
    };
    // If writing fails, reading tells the reason.
    if let Err(error) = send.write_all(hello).await {
        tracing::debug!(%error, "could not send Hello");
    }
    match messages.next(conn).await.map_err(ConnectError::Closed)? {
        ServerMsg::HelloOk => Ok((send, messages)),
        ServerMsg::HelloRejected { reason } => Err(ConnectError::Rejected(reason)),
        ServerMsg::Kicked { reason } => Err(ConnectError::Closed(kicked(conn, reason).await)),
        _ => Err(ConnectError::Closed(CloseReason::BadServerData(
            "expected an answer to Hello".into(),
        ))),
    }
}

// -------------------------------------------------------------- session ---

/// An accepted connection to the gateway. Dropping it disconnects.
///
/// `send`, `send_moves`, `send_social`, `try_event` and `disconnect` never block and may be
/// called from any thread, inside or outside a Tokio runtime.
pub struct Session {
    conn: Connection,
    shared: Arc<Shared>,
    outgoing: mpsc::Sender<Vec<u8>>,
    social: mpsc::Sender<Vec<u8>>,
    task: Option<tokio::task::JoinHandle<()>>,
}

impl fmt::Debug for Session {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Session")
            .field("server", &self.conn.remote_address())
            .finish_non_exhaustive()
    }
}

impl Session {
    /// Queues a message for the reliable stream. `Ok` means queued, not
    /// received.
    pub fn send(&self, msg: &ClientMsg) -> Result<(), SendError> {
        let frame = encode_client_frame(msg)?;
        enqueue(&self.outgoing, frame)
    }

    /// Queues a request for the social stream; answers arrive as
    /// [`Event::Social`]. `Ok` means queued, not received. The first request
    /// opens the stream, and the gateway sends no social events before that,
    /// so send `SocialRequest::Refresh` on entering the world. If the gateway
    /// ends the stream, the session goes on and the next request opens it
    /// again.
    pub fn send_social(&self, request: &SocialRequest) -> Result<(), SendError> {
        enqueue(&self.social, social::encode_request(request)?)
    }

    /// Sends one movement datagram (it may get lost). Pass the recent inputs,
    /// oldest first; the newest `MAX_INPUTS_PER_DATAGRAM` of them are sent, so
    /// a caller that keeps its last few inputs gets the redundancy for free.
    pub fn send_moves(&self, recent: &[MoveInput]) -> Result<(), SendError> {
        let newest = recent
            .get(recent.len().saturating_sub(MAX_INPUTS_PER_DATAGRAM)..)
            .unwrap_or(recent);
        let datagram = ClientDatagram::Move(MoveInputs {
            inputs: newest.to_vec(),
        });
        let bytes = protocol::encode(&datagram).map_err(|_| SendError::Encode)?;
        let max = self
            .conn
            .max_datagram_size()
            .unwrap_or(MAX_CLIENT_DATAGRAM)
            .min(MAX_CLIENT_DATAGRAM);
        let len = bytes.len();
        if len > max {
            return Err(SendError::TooLarge { len, max });
        }
        self.conn
            .send_datagram(Bytes::from(bytes))
            .map_err(|e| match e {
                SendDatagramError::UnsupportedByPeer | SendDatagramError::Disabled => {
                    SendError::DatagramsUnavailable
                }
                SendDatagramError::TooLarge => SendError::TooLarge { len, max },
                SendDatagramError::ConnectionLost(_) => SendError::Closed,
            })
    }

    /// The next event if there is one. Never blocks. Call until `None` once
    /// per frame.
    pub fn try_event(&mut self) -> Option<Event> {
        let mut queue = self.shared.lock();
        if let Some(event) = queue.events.pop_front() {
            let space_ready = match event {
                Event::Move(_) => {
                    queue.moves -= 1;
                    None
                }
                Event::Social(_) => {
                    queue.social -= 1;
                    Some(&self.shared.social_space_ready)
                }
                Event::Msg(_) | Event::Closed(_) => {
                    queue.msgs -= 1;
                    Some(&self.shared.space_ready)
                }
            };
            drop(queue);
            if let Some(space_ready) = space_ready {
                space_ready.notify_one();
            }
            return Some(event);
        }
        if queue.closed.is_some() && !queue.closed_delivered {
            queue.closed_delivered = true;
            return queue.closed.clone().map(Event::Closed);
        }
        None
    }

    /// Waits for the next event. `None` after `Event::Closed` was delivered.
    /// Cancel safe: an event is never lost when used in `select!`.
    pub async fn next_event(&mut self) -> Option<Event> {
        loop {
            if let Some(event) = self.try_event() {
                return Some(event);
            }
            if self.shared.lock().closed_delivered {
                return None;
            }
            self.shared.event_ready.notified().await;
        }
    }

    /// Why the connection is closed, or `None` while it is open. May be known
    /// before the remaining events have been read.
    pub fn close_reason(&self) -> Option<CloseReason> {
        self.shared.lock().closed.clone()
    }

    /// Smoothed round-trip time to the server.
    pub fn rtt(&self) -> Duration {
        self.conn.rtt()
    }

    /// Packet counts, losses and the state of the path, for diagnosis.
    pub fn stats(&self) -> quinn::ConnectionStats {
        self.conn.stats()
    }

    /// Movement updates discarded because the application read too slowly.
    pub fn moves_dropped(&self) -> u64 {
        self.shared.lock().moves_dropped
    }

    /// Starts closing the connection. Messages still in the send queue may be
    /// lost. `Event::Closed(CloseReason::Local)` follows. A character that is
    /// in the world stays there for the logout time and can be attacked; send
    /// `ClientMsg::LeaveWorld` first to leave properly.
    pub fn disconnect(&self) {
        self.shared.disconnect.notify_one();
    }

    /// Closes and waits (up to a second) until the server has been told. Use
    /// this before a program ends its Tokio runtime.
    pub async fn close(mut self) {
        self.disconnect();
        if let Some(task) = self.task.take() {
            let _ = task.await;
        }
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        self.disconnect();
    }
}

#[derive(Default)]
struct Queue {
    /// In order of arrival; never contains `Event::Closed`.
    events: VecDeque<Event>,
    msgs: usize,
    social: usize,
    moves: usize,
    moves_dropped: u64,
    closed: Option<CloseReason>,
    closed_delivered: bool,
}

pub(crate) struct Shared {
    queue: Mutex<Queue>,
    event_ready: Notify,
    /// One waiter each, so that a wake-up never reaches the wrong one.
    space_ready: Notify,
    social_space_ready: Notify,
    disconnect: Notify,
}

impl Shared {
    fn lock(&self) -> MutexGuard<'_, Queue> {
        // The queue is consistent after every statement, so a panic elsewhere
        // while holding the lock does not matter.
        self.queue.lock().unwrap_or_else(PoisonError::into_inner)
    }

    async fn push_msg(&self, msg: ServerMsg) {
        loop {
            {
                let mut queue = self.lock();
                if queue.msgs < MAX_QUEUED_MSGS {
                    queue.events.push_back(Event::Msg(msg));
                    queue.msgs += 1;
                    break;
                }
            }
            self.space_ready.notified().await;
        }
        self.event_ready.notify_one();
    }

    pub(crate) async fn push_social(&self, event: SocialEvent) {
        loop {
            {
                let mut queue = self.lock();
                if queue.social < MAX_QUEUED_SOCIAL {
                    queue.events.push_back(Event::Social(event));
                    queue.social += 1;
                    break;
                }
            }
            self.social_space_ready.notified().await;
        }
        self.event_ready.notify_one();
    }

    fn push_move(&self, update: MoveUpdate) {
        let mut queue = self.lock();
        if queue.moves >= MAX_QUEUED_MOVES {
            if let Some(oldest) = queue
                .events
                .iter()
                .position(|e| matches!(e, Event::Move(_)))
            {
                queue.events.remove(oldest);
                queue.moves -= 1;
                queue.moves_dropped += 1;
            }
        }
        queue.events.push_back(Event::Move(update));
        queue.moves += 1;
        drop(queue);
        self.event_ready.notify_one();
    }

    fn close(&self, reason: CloseReason) {
        self.lock().closed = Some(reason);
        self.event_ready.notify_one();
    }
}

// ------------------------------------------------------ background task ---

#[allow(clippy::too_many_arguments)] // called once, right after connecting
async fn run(
    endpoint: Endpoint,
    conn: Connection,
    send: SendStream,
    messages: MessageReader,
    to_write: mpsc::Receiver<Vec<u8>>,
    social_requests: mpsc::Receiver<Vec<u8>>,
    shared: Arc<Shared>,
    mut shutdown: Option<watch::Receiver<bool>>,
) {
    let shutdown_requested = async {
        match &mut shutdown {
            // An error means the NetClient is gone, which is the same thing.
            Some(shutdown) => drop(shutdown.wait_for(|stop| *stop).await),
            None => std::future::pending().await,
        }
    };
    let reason = tokio::select! {
        () = shared.disconnect.notified() => CloseReason::Local,
        () = shutdown_requested => CloseReason::Local,
        reason = read_messages(&conn, messages, &shared) => reason,
        reason = read_moves(&conn, &shared) => reason,
        reason = write_messages(send, to_write) => reason,
        reason = social::run(&conn, social_requests, &shared) => reason,
    };
    tracing::debug!(%reason, "session closed");
    let code = if matches!(reason, CloseReason::BadServerData(_)) {
        CODE_BAD_DATA
    } else {
        CODE_NORMAL
    };
    conn.close(code, b"");
    shared.close(reason);
    // The endpoint must live until the server has been told.
    let _ = timeout(Duration::from_secs(1), endpoint.wait_idle()).await;
}

async fn read_messages(
    conn: &Connection,
    mut messages: MessageReader,
    shared: &Shared,
) -> CloseReason {
    loop {
        match messages.next(conn).await {
            Ok(ServerMsg::HelloOk | ServerMsg::HelloRejected { .. }) => {
                return CloseReason::BadServerData("a second answer to Hello".into());
            }
            Ok(ServerMsg::Kicked { reason }) => {
                shared
                    .push_msg(ServerMsg::Kicked {
                        reason: reason.clone(),
                    })
                    .await;
                return kicked(conn, reason).await;
            }
            Ok(msg) => shared.push_msg(msg).await,
            Err(reason) => return reason,
        }
    }
}

async fn kicked(conn: &Connection, reason: KickReason) -> CloseReason {
    let server_closed = timeout(CLOSE_GRACE, conn.closed()).await.is_ok();
    CloseReason::Kicked {
        reason,
        server_closed,
    }
}

/// Returns only for malformed data. If the connection is lost, the stream may
/// still hold unread messages (such as `Kicked`), so `read_messages` decides
/// when it is over.
async fn read_moves(conn: &Connection, shared: &Shared) -> CloseReason {
    while let Ok(bytes) = conn.read_datagram().await {
        match protocol::decode(&bytes) {
            Ok(ServerDatagram::Move(update)) if is_finite_update(&update) => {
                shared.push_move(update)
            }
            Ok(_) => {
                return CloseReason::BadServerData(
                    "datagram: a position is not a finite number".into(),
                )
            }
            Err(e) => return CloseReason::BadServerData(format!("datagram: {e}")),
        }
    }
    std::future::pending().await
}

/// Returns only if the server stops listening while the connection stays up.
async fn write_messages(
    mut send: SendStream,
    mut to_write: mpsc::Receiver<Vec<u8>>,
) -> CloseReason {
    while let Some(frame) = to_write.recv().await {
        match send.write_all(&frame).await {
            Ok(()) => {}
            Err(quinn::WriteError::Stopped(_)) => {
                // Usually part of closing; prefer the reason `read_messages`
                // is about to find.
                tokio::time::sleep(CLOSE_GRACE).await;
                return CloseReason::StreamEnded;
            }
            Err(_) => break,
        }
    }
    std::future::pending().await
}

struct MessageReader {
    recv: RecvStream,
    frames: FrameReader,
}

impl MessageReader {
    async fn next(&mut self, conn: &Connection) -> Result<ServerMsg, CloseReason> {
        let bad = |e: CodecError| CloseReason::BadServerData(format!("message: {e}"));
        loop {
            if let Some(body) = self.frames.next_frame().map_err(bad)? {
                let msg = protocol::decode(&body).map_err(bad)?;
                if !is_finite_msg(&msg) {
                    return Err(CloseReason::BadServerData(
                        "message: a position is not a finite number".into(),
                    ));
                }
                return Ok(msg);
            }
            match self.recv.read_chunk(64 * 1024, true).await {
                Ok(Some(chunk)) => self.frames.push(&chunk.bytes),
                Err(ReadError::ConnectionLost(error)) => return Err(error.into()),
                // Finished or reset. The connection close that normally
                // follows says why.
                Ok(None) | Err(_) => {
                    return Err(match timeout(CLOSE_GRACE, conn.closed()).await {
                        Ok(error) => error.into(),
                        Err(_) => CloseReason::StreamEnded,
                    });
                }
            }
        }
    }
}

// -------------------------------------------------------------- helpers ---

fn enqueue(queue: &mpsc::Sender<Vec<u8>>, frame: Vec<u8>) -> Result<(), SendError> {
    queue.try_send(frame).map_err(|e| match e {
        mpsc::error::TrySendError::Full(_) => SendError::QueueFull,
        mpsc::error::TrySendError::Closed(_) => SendError::Closed,
    })
}

fn encode_client_frame(msg: &ClientMsg) -> Result<Vec<u8>, SendError> {
    let frame = protocol::encode_frame(msg).map_err(|_| SendError::Encode)?;
    let len = frame.len().saturating_sub(4);
    if len > MAX_CLIENT_FRAME {
        return Err(SendError::TooLarge {
            len,
            max: MAX_CLIENT_FRAME,
        });
    }
    Ok(frame)
}

// NaN and infinity decode fine but would silently poison every calculation
// made with them, so they are refused here, once, for all users.

fn is_finite_update(update: &MoveUpdate) -> bool {
    let entity = |e: &EntityMove| e.position.is_finite() && e.yaw.is_finite();
    update.ack.is_none_or(|ack| ack.position.is_finite()) && update.entities.iter().all(entity)
}

fn is_finite_msg(msg: &ServerMsg) -> bool {
    match msg {
        ServerMsg::EnteredWorld(e) => {
            e.position.is_finite() && e.yaw.is_finite() && e.world_time_at_tick_zero.is_finite()
        }
        ServerMsg::Game(GameEvent::Spawn(s)) => s.position.is_finite() && s.yaw.is_finite(),
        ServerMsg::Game(GameEvent::Respawned { position, .. }) => position.is_finite(),
        _ => true,
    }
}
