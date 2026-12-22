//! The table `account -> session` and the event streams of the gateways.
//!
//! Every method is one short critical section, so the invariant "at most one
//! session per account" holds at all times, whatever calls are in progress.

use std::collections::{HashMap, HashSet};
use std::sync::Mutex;

use rpc::world::{gateway_event, GatewayEvent, Kick, KickReason};
use tokio::sync::mpsc;
use tonic::Status;
use uuid::Uuid;

type EventSender = mpsc::Sender<Result<GatewayEvent, Status>>;
pub type EventReceiver = mpsc::Receiver<Result<GatewayEvent, Status>>;

#[derive(Debug, Clone, PartialEq, Eq)]
struct Session {
    id: Uuid,
    gateway: String,
}

#[derive(Default)]
struct Tables {
    by_account: HashMap<Uuid, Session>,
    account_of: HashMap<Uuid, Uuid>,
    watchers: HashMap<String, EventSender>,
}

#[derive(Default)]
pub struct Sessions {
    tables: Mutex<Tables>,
}

impl Tables {
    fn insert(&mut self, account: Uuid, session: Session) -> Option<Session> {
        self.account_of.insert(session.id, account);
        let old = self.by_account.insert(account, session);
        if let Some(old) = &old {
            self.account_of.remove(&old.id);
        }
        old
    }

    fn kick(&mut self, gateway: &str, session: Uuid) {
        let kick = Kick {
            session_id: session.to_string(),
            reason: KickReason::LoggedInElsewhere as i32,
        };
        let event = GatewayEvent {
            event: Some(gateway_event::Event::Kick(kick)),
        };
        let delivered = self
            .watchers
            .get(gateway)
            .is_some_and(|w| w.try_send(Ok(event)).is_ok());
        if !delivered {
            // Not lost: when the gateway watches again it calls SyncSessions,
            // which kicks every session that has been replaced. Dropping a
            // stream that is stuck makes the gateway do that.
            self.watchers.remove(gateway);
            tracing::warn!(gateway, %session, "kick postponed until the gateway reconnects");
        }
    }
}

impl Sessions {
    fn tables(&self) -> std::sync::MutexGuard<'_, Tables> {
        self.tables.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub fn is_current(&self, account: Uuid, session: Uuid) -> bool {
        self.tables()
            .by_account
            .get(&account)
            .is_some_and(|s| s.id == session)
    }

    pub fn account_of(&self, session: Uuid) -> Option<Uuid> {
        self.tables().account_of.get(&session).copied()
    }

    /// Makes this the account's session and kicks the one it replaces.
    pub fn open(&self, account: Uuid, session: Uuid, gateway: String) {
        let mut tables = self.tables();
        if let Some(old) = tables.insert(
            account,
            Session {
                id: session,
                gateway,
            },
        ) {
            tracing::info!(%account, old = %old.id, new = %session, "session replaced by a newer login");
            tables.kick(&old.gateway, old.id);
        }
    }

    pub fn close(&self, session: Uuid) {
        let mut tables = self.tables();
        if let Some(account) = tables.account_of.remove(&session) {
            tables.by_account.remove(&account);
        }
    }

    /// Aligns the table with what a gateway reports, given as (session,
    /// account) from oldest to newest. A session another one has replaced
    /// while the gateway was out of touch is kicked now.
    pub fn sync(&self, gateway: &str, reported: &[(Uuid, Uuid)]) {
        let mut tables = self.tables();
        let live: HashSet<Uuid> = reported.iter().map(|(session, _)| *session).collect();
        let gone: Vec<Uuid> = tables
            .by_account
            .values()
            .filter(|s| s.gateway == gateway && !live.contains(&s.id))
            .map(|s| s.id)
            .collect();
        for session in &gone {
            if let Some(account) = tables.account_of.remove(session) {
                tables.by_account.remove(&account);
            }
        }
        // Newest first: the first one to claim a free account keeps it.
        for (session, account) in reported.iter().rev() {
            match tables.by_account.get(account) {
                Some(current) if current.id == *session => {}
                Some(_) => tables.kick(gateway, *session),
                None => {
                    tables.insert(
                        *account,
                        Session {
                            id: *session,
                            gateway: gateway.to_owned(),
                        },
                    );
                }
            }
        }
        tracing::info!(
            gateway,
            reported = reported.len(),
            dropped = gone.len(),
            "gateway sessions synced"
        );
    }

    /// Starts the event stream of a gateway, ending an earlier one.
    pub fn watch(&self, gateway: String) -> EventReceiver {
        let (tx, rx) = mpsc::channel(1024);
        self.tables().watchers.insert(gateway, tx);
        rx
    }

    pub fn close_watchers(&self) {
        self.tables().watchers.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn kicked(rx: &mut EventReceiver) -> Vec<Uuid> {
        std::iter::from_fn(|| rx.try_recv().ok())
            .map(|e| match e.unwrap().event.unwrap() {
                gateway_event::Event::Kick(k) => k.session_id.parse().unwrap(),
            })
            .collect()
    }

    #[test]
    fn newer_session_replaces_and_kicks() {
        let s = Sessions::default();
        let mut events = s.watch("g1".into());
        let (account, a, b) = (Uuid::new_v4(), Uuid::new_v4(), Uuid::new_v4());
        s.open(account, a, "g1".into());
        s.open(account, b, "g2".into());
        assert!(!s.is_current(account, a) && s.is_current(account, b));
        assert_eq!(kicked(&mut events), [a]);
        s.close(a);
        assert!(
            s.is_current(account, b),
            "closing the replaced session changes nothing"
        );
        s.close(b);
        assert_eq!(s.account_of(b), None);
    }

    #[test]
    fn sync_rebuilds_drops_and_kicks() {
        let s = Sessions::default();
        let [x, y, z] = [Uuid::new_v4(), Uuid::new_v4(), Uuid::new_v4()];
        let [sx, sy_old, sy, sz, sz_new] = std::array::from_fn(|_| Uuid::new_v4());
        s.open(x, sx, "g1".into());
        s.open(z, sz_new, "g2".into());
        let mut events = s.watch("g1".into());
        s.sync("g1", &[(sy_old, y), (sz, z), (sy, y)]);
        assert_eq!(s.account_of(sx), None, "unreported session is dropped");
        assert!(s.is_current(y, sy), "the newest reported session wins");
        assert!(
            s.is_current(z, sz_new),
            "a session world already knows wins"
        );
        let mut k = kicked(&mut events);
        k.sort();
        let mut expected = [sy_old, sz];
        expected.sort();
        assert_eq!(k, expected);
    }

    #[test]
    fn kick_without_a_watcher_is_made_up_by_sync() {
        let s = Sessions::default();
        let (account, a, b) = (Uuid::new_v4(), Uuid::new_v4(), Uuid::new_v4());
        s.open(account, a, "g1".into());
        s.open(account, b, "g2".into());
        let mut events = s.watch("g1".into());
        s.sync("g1", &[(a, account)]);
        assert_eq!(kicked(&mut events), [a]);
        assert!(s.is_current(account, b));
    }
}
