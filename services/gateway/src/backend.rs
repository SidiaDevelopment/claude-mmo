//! Calls to the login and world services, with time limits, and the
//! translation of their errors for the client.

use std::future::Future;
use std::time::Duration;

use protocol::{CharacterSummary, MapId, WorldError};
use rpc::login::login_internal_client::LoginInternalClient;
use rpc::login::RedeemTicketRequest;
use rpc::world::world_sessions_client::WorldSessionsClient;
use rpc::world::{
    CharacterInfo, CloseSessionRequest, CreateCharacterRequest, EnterWorldReply, EnterWorldRequest,
    GatewayEvent, ListCharactersRequest, OpenSessionRequest, SessionInfo, SyncSessionsRequest,
    WatchGatewayRequest,
};
use svc_common::AttachSecret;
use tonic::service::interceptor::InterceptedService;
use tonic::transport::Channel;
use tonic::{Code, Response, Status, Streaming};
use uuid::Uuid;

use crate::Config;

type Internal = InterceptedService<Channel, AttachSecret>;

const QUICK: Duration = Duration::from_secs(5);
/// Opening a session and entering the world include calls from world to a
/// core, which have their own limits: 12 s to evict and 5 s to admit.
const SLOW: Duration = Duration::from_secs(25);

pub struct Backend {
    gateway_id: String,
    login: LoginInternalClient<Internal>,
    world: WorldSessionsClient<Internal>,
}

async fn within<T>(
    limit: Duration,
    call: impl Future<Output = Result<Response<T>, Status>>,
) -> Result<T, Status> {
    match tokio::time::timeout(limit, call).await {
        Ok(result) => result.map(Response::into_inner),
        Err(_) => Err(Status::deadline_exceeded("no answer in time")),
    }
}

fn world_error(status: Status) -> WorldError {
    let error = match status.code() {
        Code::InvalidArgument => WorldError::InvalidName,
        Code::AlreadyExists => WorldError::NameTaken,
        Code::ResourceExhausted => WorldError::TooManyCharacters,
        Code::NotFound => WorldError::NoSuchCharacter,
        // FailedPrecondition: this session is not current. Either a kick is
        // on its way, or world restarted and has not been synced yet.
        Code::Unavailable
        | Code::DeadlineExceeded
        | Code::Cancelled
        | Code::Unknown
        | Code::Aborted
        | Code::FailedPrecondition => WorldError::Unavailable,
        _ => WorldError::Internal,
    };
    if matches!(error, WorldError::Unavailable | WorldError::Internal) {
        tracing::warn!("world request failed: {status}");
    }
    error
}

fn summary(info: CharacterInfo) -> Result<CharacterSummary, WorldError> {
    let id = info.id.parse().map_err(|_| WorldError::Internal)?;
    let map = MapId::try_from(info.map_id).map_err(|_| WorldError::Internal)?;
    Ok(CharacterSummary {
        id,
        name: info.name,
        map,
    })
}

impl Backend {
    pub fn new(config: &Config, secret: AttachSecret) -> anyhow::Result<Self> {
        let login = svc_common::lazy_channel(&config.login_grpc_url)?;
        let world = svc_common::lazy_channel(&config.world_grpc_url)?;
        Ok(Self {
            gateway_id: config.gateway_id.clone(),
            login: LoginInternalClient::with_interceptor(login, secret.clone()),
            world: WorldSessionsClient::with_interceptor(world, secret),
        })
    }

    /// The account a ticket belongs to; `None` if the ticket is not valid.
    pub async fn redeem_ticket(&self, ticket: String) -> Result<Option<Uuid>, Status> {
        match within(
            QUICK,
            self.login
                .clone()
                .redeem_ticket(RedeemTicketRequest { ticket }),
        )
        .await
        {
            Ok(reply) => reply
                .account_id
                .parse()
                .map(Some)
                .map_err(|_| Status::internal("login sent a bad account id")),
            Err(e) if matches!(e.code(), Code::NotFound | Code::InvalidArgument) => Ok(None),
            Err(e) => Err(e),
        }
    }

    pub async fn open_session(&self, session: Uuid, account: Uuid) -> Result<(), Status> {
        let request = OpenSessionRequest {
            gateway_id: self.gateway_id.clone(),
            session_id: session.to_string(),
            account_id: account.to_string(),
        };
        within(SLOW, self.world.clone().open_session(request))
            .await
            .map(drop)
    }

    pub async fn close_session(&self, session: Uuid, limit: Duration) -> Result<(), Status> {
        let request = CloseSessionRequest {
            gateway_id: self.gateway_id.clone(),
            session_id: session.to_string(),
        };
        within(limit, self.world.clone().close_session(request))
            .await
            .map(drop)
    }

    pub async fn sync_sessions(&self, sessions: Vec<SessionInfo>) -> Result<(), Status> {
        let request = SyncSessionsRequest {
            gateway_id: self.gateway_id.clone(),
            sessions,
        };
        within(QUICK, self.world.clone().sync_sessions(request))
            .await
            .map(drop)
    }

    pub async fn watch(&self) -> Result<Streaming<GatewayEvent>, Status> {
        let request = WatchGatewayRequest {
            gateway_id: self.gateway_id.clone(),
        };
        within(QUICK, self.world.clone().watch_gateway(request)).await
    }

    pub async fn list_characters(
        &self,
        account: Uuid,
    ) -> Result<Vec<CharacterSummary>, WorldError> {
        let request = ListCharactersRequest {
            account_id: account.to_string(),
        };
        let reply = within(QUICK, self.world.clone().list_characters(request))
            .await
            .map_err(world_error)?;
        reply.characters.into_iter().map(summary).collect()
    }

    pub async fn create_character(
        &self,
        account: Uuid,
        name: String,
    ) -> Result<CharacterSummary, WorldError> {
        let request = CreateCharacterRequest {
            account_id: account.to_string(),
            name,
        };
        let reply = within(QUICK, self.world.clone().create_character(request))
            .await
            .map_err(world_error)?;
        reply
            .character
            .ok_or(WorldError::Internal)
            .and_then(summary)
    }

    pub async fn enter_world(
        &self,
        account: Uuid,
        session: Uuid,
        character: Uuid,
    ) -> Result<EnterWorldReply, WorldError> {
        let request = EnterWorldRequest {
            account_id: account.to_string(),
            session_id: session.to_string(),
            character_id: character.to_string(),
        };
        within(SLOW, self.world.clone().enter_world(request))
            .await
            .map_err(world_error)
    }
}
