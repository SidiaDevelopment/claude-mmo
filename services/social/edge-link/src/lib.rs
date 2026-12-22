//! The service side of `ChatLink` and `SocialLink` (see `proto/edge.proto`):
//! who is online through which gateway, and how to reach them.
//!
//! [`Hub`] holds the online characters ([`Players`]) together with the
//! service's own state (a [`Handler`]) behind one lock. Everything a gateway
//! reports is applied there, one message at a time and without waiting, so
//! a handler always sees a consistent picture and events in order.

#[cfg(feature = "fake-gateway")]
pub mod fake_gateway;
mod players;

use std::pin::Pin;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use protocol::{SocialEvent, SocialRequest, MAX_SOCIAL_FRAME};
use rpc::edge::{gateway_to_edge::Msg, EdgeToGateway, GatewayToEdge};
use tokio::sync::mpsc;
use tokio_stream::wrappers::ReceiverStream;
use tokio_stream::Stream;
use tokio_util::sync::CancellationToken;
use tonic::{Status, Streaming};
use uuid::Uuid;

pub use players::{Arrival, Player, Players};
use players::{Change, LinkId};

/// How long the sessions of a broken link stay online while waiting to be
/// announced again (fixed by `proto/edge.proto`).
pub const GRACE: Duration = Duration::from_secs(5);
/// Messages waiting for a gateway that does not read. Beyond this the link
/// is closed; the gateway reconnects and announces its sessions again.
const OUTBOUND_CAPACITY: usize = 16 * 1024;
const HELLO_TIMEOUT: Duration = Duration::from_secs(5);

/// What a service does with the characters behind the links. All methods run
/// under the hub's lock: they must not wait and must not call [`Hub::with`]
/// (the hub is passed in only so that tasks can be given a copy).
pub trait Handler: Send + Sized + 'static {
    /// The answer to a request from a session that is not in the world.
    const NOT_IN_WORLD: SocialEvent;

    fn online(&mut self, hub: &Hub<Self>, players: &Players, character: Uuid, arrival: Arrival);
    /// `player` has already been removed from `players`.
    fn offline(&mut self, players: &Players, player: Player);
    /// `character` is the one the gateway announced for the session; nothing
    /// in `request` can be trusted.
    fn request(&mut self, players: &Players, character: Uuid, request: SocialRequest);
}

struct Shared<H> {
    state: Mutex<(Players, H)>,
    grace: Duration,
    closing: CancellationToken,
}

pub struct Hub<H>(Arc<Shared<H>>);

impl<H> Clone for Hub<H> {
    fn clone(&self) -> Self {
        Self(self.0.clone())
    }
}

/// What a `Link` call returns.
pub type LinkStream = Pin<Box<dyn Stream<Item = Result<EdgeToGateway, Status>> + Send>>;

impl<H: Handler> Hub<H> {
    pub fn new(handler: H, grace: Duration) -> Self {
        Self(Arc::new(Shared {
            state: Mutex::new((Players::default(), handler)),
            grace,
            closing: CancellationToken::new(),
        }))
    }

    fn lock(&self) -> MutexGuard<'_, (Players, H)> {
        self.0.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Short, synchronous access to the online players and the service state.
    pub fn with<R>(&self, work: impl FnOnce(&Players, &mut H) -> R) -> R {
        let (players, handler) = &mut *self.lock();
        work(players, handler)
    }

    /// Ends all links, now and in the future. For shutdown.
    pub fn close(&self) {
        self.0.closing.cancel();
    }

    /// Serves one `Link` call. Returns at once; a task does the work.
    pub fn serve(&self, inbound: Streaming<GatewayToEdge>) -> LinkStream {
        let (tx, rx) = mpsc::channel(OUTBOUND_CAPACITY);
        let hub = self.clone();
        tokio::spawn(async move { hub.run_link(inbound, tx).await });
        Box::pin(ReceiverStream::new(rx))
    }

    async fn run_link(
        &self,
        mut inbound: Streaming<GatewayToEdge>,
        tx: mpsc::Sender<Result<EdgeToGateway, Status>>,
    ) {
        let stop = self.0.closing.child_token();
        let first = tokio::select! {
            () = stop.cancelled() => return,
            first = tokio::time::timeout(HELLO_TIMEOUT, inbound.message()) => first,
        };
        let Ok(Ok(Some(GatewayToEdge {
            msg: Some(Msg::Hello(hello)),
        }))) = first
        else {
            let refusal = Status::invalid_argument("the first message must be Hello");
            let _ = tx.try_send(Err(refusal));
            return;
        };
        let gateway = hello.gateway_id;
        tracing::info!(gateway, "gateway connected");
        let (link, epoch) = self.lock().0.link_opened(gateway.clone(), tx, stop.clone());
        self.sweep_later(gateway.clone(), epoch);

        loop {
            let message = tokio::select! {
                () = stop.cancelled() => break,
                message = inbound.message() => message,
            };
            match message {
                Ok(Some(message)) => self.receive(link, message),
                Ok(None) => break,
                Err(status) => {
                    tracing::debug!(gateway, "link failed: {status}");
                    break;
                }
            }
        }
        let epoch = self.lock().0.link_closed(link);
        if let Some(epoch) = epoch {
            tracing::warn!(gateway, "gateway link lost");
            self.sweep_later(gateway, epoch);
        }
    }

    fn receive(&self, link: LinkId, message: GatewayToEdge) {
        let (players, handler) = &mut *self.lock();
        match message.msg {
            Some(Msg::Online(online)) => {
                for change in players.online(link, online) {
                    self.apply(players, handler, change);
                }
            }
            Some(Msg::Offline(offline)) => {
                if let Some(player) = players.offline(link, &offline.session_id) {
                    self.apply(players, handler, Change::Offline(player));
                }
            }
            Some(Msg::Request(request)) => {
                // The gateway enforces the same limit on the client's frames.
                if request.payload.len() > MAX_SOCIAL_FRAME {
                    tracing::debug!("oversized request ignored");
                    return;
                }
                let Ok(decoded) = protocol::decode::<SocialRequest>(&request.payload) else {
                    tracing::debug!("malformed request ignored");
                    return;
                };
                match players.sender(link, &request.session_id) {
                    Some(character) => handler.request(players, character, decoded),
                    None => players.answer(link, request.session_id, &H::NOT_IN_WORLD),
                }
            }
            Some(Msg::Hello(_)) | None => {}
        }
    }

    fn apply(&self, players: &Players, handler: &mut H, change: Change) {
        match change {
            Change::Online(character, arrival) => {
                handler.online(self, players, character, arrival);
            }
            Change::Offline(player) => handler.offline(players, player),
        }
    }

    /// After the grace period, takes the sessions offline that the gateway
    /// has not announced on its current link, unless the link has changed
    /// again by then (which starts a new period).
    fn sweep_later(&self, gateway: String, epoch: u64) {
        let hub = self.clone();
        tokio::spawn(async move {
            tokio::select! {
                () = hub.0.closing.cancelled() => return,
                () = tokio::time::sleep(hub.0.grace) => {}
            }
            let (players, handler) = &mut *hub.lock();
            for player in players.sweep(&gateway, epoch) {
                hub.apply(players, handler, Change::Offline(player));
            }
        });
    }
}
