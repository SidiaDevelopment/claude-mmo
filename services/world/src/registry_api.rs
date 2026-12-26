//! gRPC service called by cores.

use std::sync::Arc;

use protocol::MapId;
use rpc::world::world_registry_server::WorldRegistry;
use rpc::world::{
    HeartbeatReply, HeartbeatRequest, RegisterCoreReply, RegisterCoreRequest,
    ReleaseCharacterReply, ReleaseCharacterRequest, TransferCharacterReply,
    TransferCharacterRequest,
};
use tonic::{Request, Response, Status};

use crate::sessions_api::{db_status, detached, parse_id};
use crate::{db, Shared};

pub struct RegistryApi {
    shared: Arc<Shared>,
}

impl RegistryApi {
    pub fn new(shared: Arc<Shared>) -> Self {
        Self { shared }
    }
}

async fn register(shared: Arc<Shared>, request: RegisterCoreRequest) -> Result<(), Status> {
    let RegisterCoreRequest {
        core_id,
        boot_id,
        grpc_addr,
        map_ids,
    } = request;
    let boot = parse_id("boot_id", &boot_id)?;
    if core_id.is_empty() {
        return Err(Status::invalid_argument("core_id is empty"));
    }
    let maps = map_ids.into_iter().map(MapId::try_from);
    let maps: Vec<MapId> = maps
        .collect::<Result<_, _>>()
        .map_err(|e| Status::invalid_argument(format!("map_ids: {e}")))?;
    let registry = &shared.registry;
    let _one_at_a_time = registry.registering.lock().await;
    // The order matters: the release must be done before the core can be
    // given characters again, or it would undo fresh assignments.
    if registry.must_clear(&core_id, boot) {
        let released = db::release_all_of_core(&shared.pool, &core_id)
            .await
            .map_err(db_status)?;
        tracing::warn!(
            core = core_id,
            released,
            "core restarted or was down; its characters were released"
        );
    }
    let names: Vec<_> = maps.iter().map(|map| shared.maps.label(*map)).collect();
    tracing::info!(core = core_id, addr = grpc_addr, maps = ?names, "core registered");
    registry
        .insert(core_id, boot, grpc_addr, maps)
        .map_err(|e| Status::invalid_argument(format!("grpc_addr: {e}")))
}

#[tonic::async_trait]
impl WorldRegistry for RegistryApi {
    async fn register_core(
        &self,
        request: Request<RegisterCoreRequest>,
    ) -> Result<Response<RegisterCoreReply>, Status> {
        detached(register(self.shared.clone(), request.into_inner())).await?;
        Ok(Response::new(RegisterCoreReply {}))
    }

    async fn heartbeat(
        &self,
        request: Request<HeartbeatRequest>,
    ) -> Result<Response<HeartbeatReply>, Status> {
        let request = request.get_ref();
        let boot = parse_id("boot_id", &request.boot_id)?;
        let known = self.shared.registry.heartbeat(&request.core_id, boot);
        tracing::trace!(
            core = request.core_id,
            players = request.players,
            known,
            "heartbeat"
        );
        Ok(Response::new(HeartbeatReply { known }))
    }

    async fn release_character(
        &self,
        request: Request<ReleaseCharacterRequest>,
    ) -> Result<Response<ReleaseCharacterReply>, Status> {
        let request = request.get_ref();
        let character = parse_id("character_id", &request.character_id)?;
        let released = db::release(
            &self.shared.pool,
            character,
            &request.core_id,
            request.owner_epoch,
        )
        .await
        .map_err(db_status)?;
        tracing::debug!(%character, core = request.core_id, epoch = request.owner_epoch, released, "release");
        Ok(Response::new(ReleaseCharacterReply {}))
    }

    async fn transfer_character(
        &self,
        request: Request<TransferCharacterRequest>,
    ) -> Result<Response<TransferCharacterReply>, Status> {
        let shared = self.shared.clone();
        let request = request.into_inner();
        detached(async move { shared.transfer(request).await })
            .await
            .map(Response::new)
    }
}
