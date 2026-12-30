//! Sending to gateways without ever waiting.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use protocol::{GameEvent, MapId, MoveUpdate, ServerMsg};
use rpc::core::{
    core_to_gateway::Msg, CoreToGateway, DropReason, Dropped, HandedOver, MoveToClient, ToClient,
    Transferred,
};
use tokio::sync::{mpsc, oneshot};
use tonic::Status;
use uuid::Uuid;

pub type LinkId = u64;
pub type LinkSender = mpsc::Sender<Result<CoreToGateway, Status>>;

/// Messages one link can hold. Large enough for hundreds of players entering
/// the same crowded place in one tick; a gateway that falls further behind is
/// treated as gone, because reliable messages may not be skipped.
pub const LINK_QUEUE: usize = 256 * 1024;

/// With this many messages waiting, movement updates are skipped. They are
/// unreliable by design and would only be outdated when they arrive.
const MOVES_QUEUE_LIMIT: usize = 8 * 1024;

/// The sending side of one gateway's `CoreLink` stream.
pub struct Link {
    pub id: LinkId,
    sender: LinkSender,
    broken: AtomicBool,
    /// Dropped together with the link, which tells its stream task to end.
    _open: oneshot::Sender<()>,
}

impl Link {
    pub fn new(id: LinkId, sender: LinkSender, open: oneshot::Sender<()>) -> Self {
        Self {
            id,
            sender,
            broken: AtomicBool::new(false),
            _open: open,
        }
    }

    /// True once a message could not be delivered. The simulation then
    /// closes the link.
    pub fn is_broken(&self) -> bool {
        self.broken.load(Ordering::Relaxed)
    }

    pub fn send_dropped(&self, session_id: &str, character: Uuid, reason: DropReason) {
        self.send(Msg::Dropped(Dropped {
            session_id: session_id.to_owned(),
            character_id: character.to_string(),
            reason: reason as i32,
        }));
    }

    fn send(&self, msg: Msg) {
        if self
            .sender
            .try_send(Ok(CoreToGateway { msg: Some(msg) }))
            .is_err()
        {
            self.broken.store(true, Ordering::Relaxed);
        }
    }

    fn congested(&self) -> bool {
        self.sender.max_capacity() - self.sender.capacity() > MOVES_QUEUE_LIMIT
    }
}

/// A client session attached through a link.
#[derive(Clone)]
pub struct Session {
    pub link: Arc<Link>,
    pub id: Arc<str>,
}

impl Session {
    pub fn send(&self, msg: &ServerMsg) {
        match protocol::encode(msg) {
            Ok(payload) => self.link.send(Msg::ToClient(ToClient {
                session_id: self.id.to_string(),
                payload,
            })),
            Err(e) => tracing::error!(error = %e, "could not encode a message"),
        }
    }

    pub fn send_event(&self, event: GameEvent) {
        self.send(&ServerMsg::Game(event));
    }

    pub fn send_moves(&self, update: &MoveUpdate) {
        if self.link.congested() {
            return;
        }
        match protocol::encode(update) {
            Ok(payload) => self.link.send(Msg::Move(MoveToClient {
                session_id: self.id.to_string(),
                payload,
            })),
            Err(e) => tracing::error!(error = %e, "could not encode a movement update"),
        }
    }

    pub fn send_dropped(&self, character: Uuid, reason: DropReason) {
        self.link.send_dropped(&self.id, character, reason);
    }

    /// The core of another area owns the character now; the gateway goes there and the
    /// client does not notice. After this only movement may still be sent here.
    pub fn send_handed_over(
        &self,
        character: Uuid,
        core_grpc_addr: String,
        owner_epoch: i64,
        area: u8,
    ) {
        self.link.send(Msg::HandedOver(HandedOver {
            session_id: self.id.to_string(),
            character_id: character.to_string(),
            core_grpc_addr,
            owner_epoch,
            area: area.into(),
        }));
    }

    /// The character is on another core now; the gateway goes there.
    pub fn send_transferred(
        &self,
        character: Uuid,
        core_grpc_addr: String,
        owner_epoch: i64,
        map: MapId,
    ) {
        self.link.send(Msg::Transferred(Transferred {
            session_id: self.id.to_string(),
            character_id: character.to_string(),
            core_grpc_addr,
            owner_epoch,
            map_id: map.into(),
        }));
    }
}
