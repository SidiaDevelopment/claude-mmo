//! gRPC service called by gateways.

use std::future::Future;
use std::sync::Arc;

use rpc::world::world_sessions_server::WorldSessions;
use rpc::world::{
    CharacterInfo, CloseSessionReply, CloseSessionRequest, CreateCharacterReply,
    CreateCharacterRequest, EnterWorldReply, EnterWorldRequest, GatewayEvent, ListCharactersReply,
    ListCharactersRequest, OpenSessionReply, OpenSessionRequest, SyncSessionsReply,
    SyncSessionsRequest, WatchGatewayRequest,
};
use tokio_stream::wrappers::ReceiverStream;
use tonic::{Request, Response, Status};
use uuid::Uuid;

use crate::{db, Shared};

pub struct SessionsApi {
    shared: Arc<Shared>,
}

impl SessionsApi {
    pub fn new(shared: Arc<Shared>) -> Self {
        Self { shared }
    }
}

pub fn parse_id(field: &str, value: &str) -> Result<Uuid, Status> {
    value
        .parse()
        .map_err(|_| Status::invalid_argument(format!("{field} is not a UUID")))
}

pub fn db_status(e: sqlx::Error) -> Status {
    tracing::error!("database request failed: {e}");
    // Only services see this text; the gateway sends players a bare error code.
    let unavailable = Status::unavailable(format!("database unavailable: {e}"));
    match e {
        sqlx::Error::Io(_)
        | sqlx::Error::Tls(_)
        | sqlx::Error::PoolTimedOut
        | sqlx::Error::PoolClosed => unavailable,
        // Class 57 is "operator intervention": PostgreSQL is stopping or
        // starting. Class 53: it has run out of something, mostly connections.
        sqlx::Error::Database(d)
            if d.code()
                .is_some_and(|c| ["57", "53", "08"].iter().any(|class| c.starts_with(class))) =>
        {
            unavailable
        }
        _ => Status::internal("database error"),
    }
}

/// Runs a multi-step operation to its end even if the caller hangs up in the
/// middle. Otherwise a cancelled call could leave a character assigned to a
/// core that was never asked to load it, or an account without a session.
pub async fn detached<T: Send + 'static>(
    operation: impl Future<Output = Result<T, Status>> + Send + 'static,
) -> Result<T, Status> {
    tokio::spawn(operation).await.unwrap_or_else(|e| {
        tracing::error!("operation failed: {e}");
        Err(Status::internal("operation failed"))
    })
}

fn info(row: db::CharacterRow) -> CharacterInfo {
    CharacterInfo {
        id: row.id.to_string(),
        name: row.name,
        map_id: row.map_id.into(),
    }
}

async fn open_session(
    shared: Arc<Shared>,
    account: Uuid,
    session: Uuid,
    gateway: String,
) -> Result<(), Status> {
    let _account = shared.locks.lock(account).await;
    match shared.sessions.account_of(session) {
        Some(owner) if owner == account => return Ok(()),
        Some(_) => return Err(Status::invalid_argument("session_id is in use")),
        None => {}
    }
    shared.evict_account(account).await?;
    shared.sessions.open(account, session, gateway);
    Ok(())
}

async fn close_session(shared: Arc<Shared>, session: Uuid) -> Result<(), Status> {
    if let Some(account) = shared.sessions.account_of(session) {
        let _account = shared.locks.lock(account).await;
        shared.sessions.close(session);
    }
    Ok(())
}

async fn create_character(
    shared: Arc<Shared>,
    account: Uuid,
    name: String,
) -> Result<CharacterInfo, Status> {
    if !protocol::is_valid_name(&name) {
        return Err(Status::invalid_argument("invalid character name"));
    }
    // The lock also makes "count, then insert" safe.
    let _account = shared.locks.lock(account).await;
    let count = db::count_characters(&shared.pool, account)
        .await
        .map_err(db_status)?;
    if usize::try_from(count).unwrap_or(usize::MAX) >= protocol::MAX_CHARACTERS_PER_ACCOUNT {
        return Err(Status::resource_exhausted(
            "the account has the maximum number of characters",
        ));
    }
    match db::insert_character(&shared.pool, account, &name, &shared.new_character).await {
        Ok(Some(row)) => {
            tracing::info!(%account, character = %row.id, name, "character created");
            Ok(info(row))
        }
        Ok(None) => Err(Status::already_exists("the name is taken")),
        Err(sqlx::Error::Database(e)) if e.is_foreign_key_violation() => {
            Err(Status::not_found("no such account"))
        }
        Err(e) => Err(db_status(e)),
    }
}

async fn enter_world(
    shared: Arc<Shared>,
    account: Uuid,
    session: Uuid,
    character: Uuid,
) -> Result<EnterWorldReply, Status> {
    let _account = shared.locks.lock(account).await;
    if !shared.sessions.is_current(account, session) {
        return Err(Status::failed_precondition(
            "not the current session of the account",
        ));
    }
    shared.enter_world(account, character).await
}

#[tonic::async_trait]
impl WorldSessions for SessionsApi {
    async fn open_session(
        &self,
        request: Request<OpenSessionRequest>,
    ) -> Result<Response<OpenSessionReply>, Status> {
        let request = request.into_inner();
        let account = parse_id("account_id", &request.account_id)?;
        let session = parse_id("session_id", &request.session_id)?;
        detached(open_session(
            self.shared.clone(),
            account,
            session,
            request.gateway_id,
        ))
        .await?;
        Ok(Response::new(OpenSessionReply {}))
    }

    async fn close_session(
        &self,
        request: Request<CloseSessionRequest>,
    ) -> Result<Response<CloseSessionReply>, Status> {
        let session = parse_id("session_id", &request.get_ref().session_id)?;
        detached(close_session(self.shared.clone(), session)).await?;
        Ok(Response::new(CloseSessionReply {}))
    }

    async fn sync_sessions(
        &self,
        request: Request<SyncSessionsRequest>,
    ) -> Result<Response<SyncSessionsReply>, Status> {
        let request = request.into_inner();
        let reported = request
            .sessions
            .iter()
            .map(|s| {
                Ok((
                    parse_id("session_id", &s.session_id)?,
                    parse_id("account_id", &s.account_id)?,
                ))
            })
            .collect::<Result<Vec<_>, Status>>()?;
        self.shared.sessions.sync(&request.gateway_id, &reported);
        Ok(Response::new(SyncSessionsReply {}))
    }

    type WatchGatewayStream = ReceiverStream<Result<GatewayEvent, Status>>;

    async fn watch_gateway(
        &self,
        request: Request<WatchGatewayRequest>,
    ) -> Result<Response<Self::WatchGatewayStream>, Status> {
        let gateway = request.into_inner().gateway_id;
        tracing::info!(gateway, "gateway connected");
        Ok(Response::new(ReceiverStream::new(
            self.shared.sessions.watch(gateway),
        )))
    }

    async fn list_characters(
        &self,
        request: Request<ListCharactersRequest>,
    ) -> Result<Response<ListCharactersReply>, Status> {
        let account = parse_id("account_id", &request.get_ref().account_id)?;
        let rows = db::list_characters(&self.shared.pool, account)
            .await
            .map_err(db_status)?;
        Ok(Response::new(ListCharactersReply {
            characters: rows.into_iter().map(info).collect(),
        }))
    }

    async fn create_character(
        &self,
        request: Request<CreateCharacterRequest>,
    ) -> Result<Response<CreateCharacterReply>, Status> {
        let request = request.into_inner();
        let account = parse_id("account_id", &request.account_id)?;
        let character =
            detached(create_character(self.shared.clone(), account, request.name)).await?;
        Ok(Response::new(CreateCharacterReply {
            character: Some(character),
        }))
    }

    async fn enter_world(
        &self,
        request: Request<EnterWorldRequest>,
    ) -> Result<Response<EnterWorldReply>, Status> {
        let request = request.get_ref();
        let account = parse_id("account_id", &request.account_id)?;
        let session = parse_id("session_id", &request.session_id)?;
        let character = parse_id("character_id", &request.character_id)?;
        detached(enter_world(
            self.shared.clone(),
            account,
            session,
            character,
        ))
        .await
        .map(Response::new)
    }
}
