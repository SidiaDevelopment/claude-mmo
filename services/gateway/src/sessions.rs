//! The sessions living on this gateway, and the mailboxes of their tasks.

use std::collections::HashMap;
use std::sync::Mutex;

use protocol::KickReason;
use rpc::world::SessionInfo;
use tokio::sync::mpsc;
use uuid::Uuid;

use crate::client::close_code;
use crate::core_link::CoreEvent;

/// What other tasks tell a client's task.
pub enum ClientEvent {
    Kick(KickReason),
    Core {
        /// Number of the attachment the event belongs to, so that leftovers
        /// of an earlier visit to the world can be recognised.
        attachment: u64,
        event: CoreEvent,
    },
}

/// Delivers events without ever waiting. A client whose mailbox is full is
/// disconnected: one stuck player must not hold up a stream shared by all.
#[derive(Clone)]
pub struct Mailbox {
    events: mpsc::Sender<ClientEvent>,
    connection: quinn::Connection,
}

impl Mailbox {
    pub fn new(connection: quinn::Connection) -> (Self, mpsc::Receiver<ClientEvent>) {
        let (events, receiver) = mpsc::channel(4096);
        (Self { events, connection }, receiver)
    }

    pub fn deliver(&self, event: ClientEvent) {
        if let Err(mpsc::error::TrySendError::Full(_)) = self.events.try_send(event) {
            tracing::warn!("a client's mailbox is full; disconnecting it");
            self.connection.close(close_code::TOO_SLOW, b"too slow");
        }
    }
}

struct Entry {
    account: Uuid,
    /// Opening order; world needs to know which of two sessions is newer.
    order: u64,
    mailbox: Mailbox,
}

#[derive(Default)]
struct Table {
    by_id: HashMap<Uuid, Entry>,
    opened: u64,
}

#[derive(Default)]
pub struct Sessions {
    table: Mutex<Table>,
    /// Calls that open or close a session hold this for reading, a sync for
    /// writing. Otherwise a sync could carry a list from before an
    /// `OpenSession` that overtakes it, and world would drop the new session.
    pub sync_gate: tokio::sync::RwLock<()>,
}

impl Sessions {
    fn table(&self) -> std::sync::MutexGuard<'_, Table> {
        self.table.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub fn insert(&self, session: Uuid, account: Uuid, mailbox: Mailbox) {
        let mut table = self.table();
        table.opened += 1;
        let order = table.opened;
        table.by_id.insert(
            session,
            Entry {
                account,
                order,
                mailbox,
            },
        );
    }

    pub fn remove(&self, session: Uuid) {
        self.table().by_id.remove(&session);
    }

    pub fn kick(&self, session: Uuid, reason: KickReason) {
        if let Some(entry) = self.table().by_id.get(&session) {
            entry.mailbox.deliver(ClientEvent::Kick(reason));
        }
    }

    /// All sessions, oldest first.
    pub fn report(&self) -> Vec<SessionInfo> {
        let table = self.table();
        let mut entries: Vec<_> = table.by_id.iter().collect();
        entries.sort_by_key(|(_, e)| e.order);
        entries
            .into_iter()
            .map(|(id, e)| SessionInfo {
                session_id: id.to_string(),
                account_id: e.account.to_string(),
            })
            .collect()
    }
}
