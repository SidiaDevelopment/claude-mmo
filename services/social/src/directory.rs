//! `SocialDirectory`: what cores and the chat service read, and the streams
//! that tell them about changes.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use rpc::social::social_directory_server::SocialDirectory;
use rpc::social::{
    party_update::Update, ChatContext, ChatContextChanged, GetChatContextRequest, PartyMembership,
    PartySnapshot, PartyUpdate, WatchChatContextsRequest, WatchPartiesRequest,
};
use sqlx::PgPool;
use tokio::sync::mpsc;
use tokio::task::JoinHandle;
use tokio_stream::wrappers::ReceiverStream;
use tonic::{Request, Response, Status};
use uuid::Uuid;

/// Updates waiting for a watcher that does not read. Beyond this its stream
/// ends; it reconnects and starts from the current state.
const WATCHER_CAPACITY: usize = 4096;
const RETRY: Duration = Duration::from_secs(1);

type Sender<T> = mpsc::Sender<Result<T, Status>>;

enum PartyEvent {
    Changed(Vec<Uuid>),
    Watch(Sender<PartyUpdate>),
}

#[derive(Clone)]
pub struct Directory {
    pool: PgPool,
    party_events: mpsc::UnboundedSender<PartyEvent>,
    /// `None` once the service is stopping.
    context_watchers: Arc<Mutex<Option<Vec<Sender<ChatContextChanged>>>>>,
}

impl Directory {
    pub fn start(pool: PgPool) -> (Self, JoinHandle<()>) {
        let (party_events, events) = mpsc::unbounded_channel();
        let publisher = tokio::spawn(publish_parties(pool.clone(), events));
        let directory = Self {
            pool,
            party_events,
            context_watchers: Arc::new(Mutex::new(Some(Vec::new()))),
        };
        (directory, publisher)
    }

    /// These characters may have joined or left a party.
    pub fn parties_changed(&self, characters: Vec<Uuid>) {
        if !characters.is_empty() {
            // Fails only while the service stops.
            let _ = self.party_events.send(PartyEvent::Changed(characters));
        }
    }

    /// The chat contexts of these characters may have changed.
    pub fn context_changed(&self, characters: impl IntoIterator<Item = Uuid>) {
        let mut watchers = self.watchers();
        let Some(watchers) = watchers.as_mut() else {
            return;
        };
        for character in characters {
            let changed = ChatContextChanged {
                character_id: character.to_string(),
            };
            watchers.retain(|w| w.try_send(Ok(changed.clone())).is_ok());
        }
    }

    pub fn close(&self) {
        *self.watchers() = None;
    }

    fn watchers(&self) -> MutexGuard<'_, Option<Vec<Sender<ChatContextChanged>>>> {
        self.context_watchers
            .lock()
            .unwrap_or_else(|e| e.into_inner())
    }
}

/// The only task that sends to the watchers of parties. Changes are read
/// back from the database here, one after the other: transactions may report
/// in another order than they were committed, but what is read later is
/// never older.
async fn publish_parties(pool: PgPool, mut events: mpsc::UnboundedReceiver<PartyEvent>) {
    let mut watchers: Vec<Sender<PartyUpdate>> = Vec::new();
    while let Some(event) = events.recv().await {
        match event {
            PartyEvent::Changed(characters) => {
                let parties: HashMap<Uuid, Uuid> = until_read(|| {
                    sqlx::query_as(
                        "SELECT character_id, party_id FROM party_members
                         WHERE character_id = ANY($1)",
                    )
                    .bind(&characters)
                    .fetch_all(&pool)
                })
                .await
                .into_iter()
                .collect();
                for character in &characters {
                    let update = PartyUpdate {
                        update: Some(Update::Membership(membership(
                            *character,
                            parties.get(character).copied(),
                        ))),
                    };
                    watchers.retain(|w| w.try_send(Ok(update.clone())).is_ok());
                }
            }
            PartyEvent::Watch(watcher) => {
                let rows: Vec<(Uuid, Uuid)> = until_read(|| {
                    sqlx::query_as("SELECT character_id, party_id FROM party_members")
                        .fetch_all(&pool)
                })
                .await;
                let members = rows.into_iter().map(|(c, p)| membership(c, Some(p)));
                let snapshot = PartyUpdate {
                    update: Some(Update::Snapshot(PartySnapshot {
                        members: members.collect(),
                    })),
                };
                watchers.retain(|w| !w.is_closed());
                if watcher.try_send(Ok(snapshot)).is_ok() {
                    watchers.push(watcher);
                }
            }
        }
    }
}

/// Repeats a query until the database answers.
async fn until_read<T, F>(query: impl Fn() -> F) -> T
where
    F: std::future::Future<Output = sqlx::Result<T>>,
{
    loop {
        match query().await {
            Ok(value) => return value,
            Err(e) => {
                tracing::warn!("cannot read parties: {e}");
                tokio::time::sleep(RETRY).await;
            }
        }
    }
}

fn membership(character: Uuid, party: Option<Uuid>) -> PartyMembership {
    PartyMembership {
        character_id: character.to_string(),
        party_id: id_or_empty(party),
    }
}

fn id_or_empty(id: Option<Uuid>) -> String {
    id.map(|id| id.to_string()).unwrap_or_default()
}

#[tonic::async_trait]
impl SocialDirectory for Directory {
    type WatchPartiesStream = ReceiverStream<Result<PartyUpdate, Status>>;
    type WatchChatContextsStream = ReceiverStream<Result<ChatContextChanged, Status>>;

    async fn watch_parties(
        &self,
        request: Request<WatchPartiesRequest>,
    ) -> Result<Response<Self::WatchPartiesStream>, Status> {
        tracing::info!(
            core = request.into_inner().core_id,
            "a core watches parties"
        );
        let (tx, rx) = mpsc::channel(WATCHER_CAPACITY);
        self.party_events
            .send(PartyEvent::Watch(tx))
            .map_err(|_| Status::unavailable("stopping"))?;
        Ok(Response::new(ReceiverStream::new(rx)))
    }

    async fn get_chat_context(
        &self,
        request: Request<GetChatContextRequest>,
    ) -> Result<Response<ChatContext>, Status> {
        let id = request.into_inner().character_id;
        let id: Uuid = id
            .parse()
            .map_err(|_| Status::invalid_argument("character_id is not a UUID"))?;
        // One statement, so that the parts fit together.
        let row: Option<(Option<Uuid>, Option<Uuid>, Vec<Uuid>)> = sqlx::query_as(
            "SELECT p.party_id, g.guild_id,
                    ARRAY(SELECT ignored_id FROM ignores WHERE character_id = c.id)
             FROM characters c
             LEFT JOIN party_members p ON p.character_id = c.id
             LEFT JOIN guild_members g ON g.character_id = c.id
             WHERE c.id = $1",
        )
        .bind(id)
        .fetch_optional(&self.pool)
        .await
        .map_err(|e| {
            tracing::warn!("cannot read a chat context: {e}");
            Status::unavailable("database unavailable")
        })?;
        let (party, guild, ignored) = row.ok_or_else(|| Status::not_found("no such character"))?;
        Ok(Response::new(ChatContext {
            character_id: id.to_string(),
            party_id: id_or_empty(party),
            guild_id: id_or_empty(guild),
            ignored_character_ids: ignored.iter().map(Uuid::to_string).collect(),
        }))
    }

    async fn watch_chat_contexts(
        &self,
        _: Request<WatchChatContextsRequest>,
    ) -> Result<Response<Self::WatchChatContextsStream>, Status> {
        let (tx, rx) = mpsc::channel(WATCHER_CAPACITY);
        match self.watchers().as_mut() {
            Some(watchers) => {
                watchers.retain(|w| !w.is_closed());
                watchers.push(tx);
            }
            None => return Err(Status::unavailable("stopping")),
        }
        Ok(Response::new(ReceiverStream::new(rx)))
    }
}
