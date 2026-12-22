//! Keeps the room's [`Context`]s up to date with the social service. Nothing
//! else in this service ever waits for social.

use std::sync::Arc;
use std::time::Duration;

use edge_link::Hub;
use futures_util::{stream, StreamExt};
use rpc::social::social_directory_client::SocialDirectoryClient;
use rpc::social::{ChatContext, GetChatContextRequest, WatchChatContextsRequest};
use svc_common::AttachSecret;
use tokio::sync::Notify;
use tokio::time::{sleep, timeout, timeout_at, Instant};
use tonic::service::interceptor::InterceptedService;
use tonic::transport::Channel;
use tonic::{Code, Status};
use uuid::Uuid;

use crate::room::{Context, Room};

pub type Directory = SocialDirectoryClient<InterceptedService<Channel, AttachSecret>>;

const CALLS_AT_ONCE: usize = 16;
/// Limit for one round of fetching. Private messages may be held
/// back for a round, so this also limits how long.
const ROUND_TIMEOUT: Duration = Duration::from_secs(2);
const CONNECT_TIMEOUT: Duration = Duration::from_secs(5);
const FIRST_DELAY: Duration = Duration::from_millis(200);
const MAX_DELAY: Duration = Duration::from_secs(5);

pub fn connect(url: &str, secret: AttachSecret) -> anyhow::Result<Directory> {
    let channel = svc_common::lazy_channel(url)?;
    Ok(SocialDirectoryClient::with_interceptor(channel, secret))
}

/// Fetches the contexts of the characters the room has marked, in rounds.
/// A character marked during a round is fetched again in the next one, so
/// the last answer is never older than the last change.
pub async fn refresh(social: Directory, hub: Hub<Room>, changed: Arc<Notify>) {
    let mut delay = FIRST_DELAY;
    loop {
        changed.notified().await;
        let characters = hub.with(|_, room| room.start_round());
        let mut failed = characters.clone();
        let deadline = Instant::now() + ROUND_TIMEOUT;
        let mut answers = stream::iter(characters)
            .map(|character| {
                let social = social.clone();
                async move { (character, fetch(social, character).await) }
            })
            .buffer_unordered(CALLS_AT_ONCE);
        let mut problem = None;
        while let Ok(Some((character, answer))) = timeout_at(deadline, answers.next()).await {
            match answer {
                Ok(context) => {
                    failed.retain(|c| *c != character);
                    hub.with(|players, room| room.set_context(players, character, context));
                }
                Err(status) => problem = Some(status),
            }
        }
        drop(answers);
        let missing = failed.len();
        hub.with(|players, room| room.finish_round(players, failed));
        if missing == 0 {
            delay = FIRST_DELAY;
        } else {
            let reason = problem.map_or_else(|| "timeout".to_owned(), |s| s.to_string());
            tracing::warn!(missing, "cannot fetch chat contexts: {reason}");
            // A new mark may mean that social is back: try at once.
            let _ = timeout(delay, changed.notified()).await;
            delay = (delay * 2).min(MAX_DELAY);
            changed.notify_one();
        }
    }
}

async fn fetch(mut social: Directory, character: Uuid) -> Result<Context, Status> {
    let request = GetChatContextRequest {
        character_id: character.to_string(),
    };
    match social.get_chat_context(request).await {
        Ok(reply) => Ok(context(reply.into_inner())),
        // Not in any group, ignores nobody.
        Err(status) if status.code() == Code::NotFound => Ok(Context::default()),
        Err(status) => Err(status),
    }
}

fn context(reply: ChatContext) -> Context {
    Context {
        party: reply.party_id.parse().ok(),
        guild: reply.guild_id.parse().ok(),
        ignores: reply
            .ignored_character_ids
            .iter()
            .filter_map(|id| id.parse().ok())
            .collect(),
    }
}

/// Follows the changes social reports, for as long as the service runs.
pub async fn watch(mut social: Directory, hub: Hub<Room>) {
    let mut delay = FIRST_DELAY;
    loop {
        let call = social.watch_chat_contexts(WatchChatContextsRequest {});
        match timeout(CONNECT_TIMEOUT, call).await {
            Ok(Ok(stream)) => {
                tracing::info!("following changes from social");
                delay = FIRST_DELAY;
                // Only now: from here on no change is missed.
                hub.with(|players, room| room.following(players));
                let mut changes = stream.into_inner();
                while let Ok(Some(change)) = changes.message().await {
                    if let Ok(character) = change.character_id.parse() {
                        hub.with(|players, room| room.context_changed(players, character));
                    }
                }
                hub.with(|players, room| room.not_following(players));
                tracing::warn!("lost the connection to social; no party, guild or whisper chat");
            }
            Ok(Err(status)) => tracing::warn!("social is not reachable: {status}"),
            Err(_) => tracing::warn!("social does not answer"),
        }
        sleep(delay).await;
        delay = (delay * 2).min(MAX_DELAY);
    }
}
