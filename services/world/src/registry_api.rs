//! gRPC service called by cores.

use std::sync::Arc;

use gamedata::areas::AreaGrid;
use protocol::MapId;
use rpc::world::world_registry_server::WorldRegistry;
use rpc::world::{
    GetClockReply, GetClockRequest, HandOverCharacterReply, HandOverCharacterRequest,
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
        area,
    } = request;
    let boot = parse_id("boot_id", &boot_id)?;
    if core_id.is_empty() {
        return Err(Status::invalid_argument("core_id is empty"));
    }
    let maps = map_ids.into_iter().map(MapId::try_from);
    let maps: Vec<MapId> = maps
        .collect::<Result<_, _>>()
        .map_err(|e| Status::invalid_argument(format!("map_ids: {e}")))?;
    let area = area
        .map(|area| check_area(&shared, &maps, area))
        .transpose()?;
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
    tracing::info!(core = core_id, addr = grpc_addr, maps = ?names, ?area, "core registered");
    registry
        .insert(core_id, boot, grpc_addr, maps, area)
        .map_err(|e| Status::invalid_argument(format!("grpc_addr: {e}")))
}

/// An area only makes sense for a core with one map, which has that area.
fn check_area(shared: &Shared, maps: &[MapId], area: u32) -> Result<u8, Status> {
    let grid = match maps {
        [map] => shared.maps.get(*map).and_then(AreaGrid::of),
        _ => None,
    };
    let found = u8::try_from(area)
        .ok()
        .filter(|a| grid.is_some_and(|g| *a < g.count()));
    found.ok_or_else(|| Status::invalid_argument("area: no such area of the core's one map"))
}

#[tonic::async_trait]
impl WorldRegistry for RegistryApi {
    async fn register_core(
        &self,
        request: Request<RegisterCoreRequest>,
    ) -> Result<Response<RegisterCoreReply>, Status> {
        let request = request.into_inner();
        let core_id = request.core_id.clone();
        detached(register(self.shared.clone(), request)).await?;
        let peers = self.shared.registry.peers_of(&core_id);
        Ok(Response::new(RegisterCoreReply { peers }))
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
        let peers = if known {
            self.shared.registry.peers_of(&request.core_id)
        } else {
            Vec::new()
        };
        Ok(Response::new(HeartbeatReply { known, peers }))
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

    async fn hand_over_character(
        &self,
        request: Request<HandOverCharacterRequest>,
    ) -> Result<Response<HandOverCharacterReply>, Status> {
        let shared = self.shared.clone();
        let request = request.into_inner();
        detached(async move { shared.hand_over(request).await })
            .await
            .map(Response::new)
    }

    async fn get_clock(
        &self,
        _: Request<GetClockRequest>,
    ) -> Result<Response<GetClockReply>, Status> {
        let tick_zero_unix_ms = self.shared.tick_zero().await?;
        Ok(Response::new(GetClockReply { tick_zero_unix_ms }))
    }
}
