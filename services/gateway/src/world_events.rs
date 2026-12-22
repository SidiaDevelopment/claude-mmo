//! Keeps the `WatchGateway` stream open, delivers kicks, and tells world
//! about the live sessions after every (re)connect.

use std::sync::Arc;

use protocol::KickReason;
use rpc::world::{gateway_event, GatewayEvent};
use tonic::Status;

use crate::backoff::Backoff;
use crate::Shared;

pub async fn run(shared: Arc<Shared>) {
    let mut backoff = Backoff::new();
    loop {
        let Err(e) = watch(&shared, &mut backoff).await;
        tracing::warn!("connection to world lost, retrying: {e}");
        tokio::time::sleep(backoff.delay()).await;
    }
}

async fn watch(shared: &Shared, backoff: &mut Backoff) -> Result<std::convert::Infallible, Status> {
    let mut events = shared.backend.watch().await?;
    // The stream is open first, so that kicks caused by the sync (sessions
    // that were replaced while we were away) reach us.
    let sync = async {
        let _gate = shared.sessions.sync_gate.write().await;
        let sessions = shared.sessions.report();
        let count = sessions.len();
        shared.backend.sync_sessions(sessions).await.map(|()| count)
    };
    tokio::pin!(sync);
    let mut synced = false;
    loop {
        tokio::select! {
            result = &mut sync, if !synced => {
                tracing::info!(sessions = result?, "connected to world");
                synced = true;
                backoff.reset();
            }
            event = events.message() => match event? {
                Some(event) => handle(shared, event),
                None => return Err(Status::unavailable("world closed the event stream")),
            }
        }
    }
}

fn handle(shared: &Shared, event: GatewayEvent) {
    match event.event {
        Some(gateway_event::Event::Kick(kick)) => match kick.session_id.parse() {
            // The only reason world has.
            Ok(session) => shared.sessions.kick(session, KickReason::LoggedInElsewhere),
            Err(_) => tracing::error!("world sent a kick with a malformed session id"),
        },
        None => tracing::warn!("world sent an unknown event"),
    }
}
