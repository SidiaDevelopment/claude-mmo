//! Portal transfers between maps (architecture section 15).
//!
//! The order of the steps is what makes a crash harmless. Until the one
//! database update commits, the source core owns the character on the source
//! map; from then on the destination core owns it on the target map. A world
//! that dies later leaves it owned by a core that may not have it loaded,
//! which the next `EnterWorld` repairs like any other lost core.

use std::time::Duration;

use protocol::MapId;
use rpc::world::{TransferCharacterReply, TransferCharacterRequest};
use tonic::Status;
use uuid::Uuid;

use crate::sessions_api::{db_status, parse_id};
use crate::{db, Shared};

/// How long a transfer waits for another operation on the same account.
/// Whoever holds the lock may be waiting for the source core to evict this
/// very character, and that core may be waiting for our answer, so this must
/// be much shorter than the limit for calls to cores.
pub const LOCK_PATIENCE: Duration = Duration::from_millis(500);

/// A place on a map.
#[derive(Debug, Clone, Copy)]
pub struct Spot {
    pub map: MapId,
    pub x: f32,
    pub z: f32,
}

struct Transfer {
    source_core: String,
    character: Uuid,
    epoch: i64,
    from: Spot,
    to: Spot,
}

impl TryFrom<TransferCharacterRequest> for Transfer {
    type Error = Status;

    fn try_from(r: TransferCharacterRequest) -> Result<Self, Status> {
        let numbers = [r.source_x, r.source_z, r.target_x, r.target_z];
        if !numbers.iter().all(|n| n.is_finite()) {
            return Err(Status::invalid_argument("a position is not finite"));
        }
        // 0 is no map; it is refused below like any other unknown one.
        let map = |number| MapId::try_from(number).unwrap_or(MapId(0));
        Ok(Self {
            character: parse_id("character_id", &r.character_id)?,
            source_core: r.core_id,
            epoch: r.owner_epoch,
            from: Spot {
                map: map(r.source_map_id),
                x: r.source_x,
                z: r.source_z,
            },
            to: Spot {
                map: map(r.target_map_id),
                x: r.target_x,
                z: r.target_z,
            },
        })
    }
}

/// Nothing has changed; the source core carries on.
fn refused() -> TransferCharacterReply {
    TransferCharacterReply {
        still_owner: true,
        ..Default::default()
    }
}

impl Shared {
    /// An error means that the outcome is not known here; the source core
    /// then looks into the database.
    pub async fn transfer(
        &self,
        request: TransferCharacterRequest,
    ) -> Result<TransferCharacterReply, Status> {
        let t = Transfer::try_from(request)?;
        let character = t.character;
        let map = self.maps.label(t.to.map);
        let refuse = |why: &str| {
            tracing::info!(%character, core = t.source_core, epoch = t.epoch, %map, "transfer refused: {why}");
            Ok(refused())
        };
        // The database must never name a map that does not exist, not even
        // when a core claims to host it.
        if !self.maps.contains(t.to.map) || !self.maps.contains(t.from.map) {
            return refuse("unknown map");
        }
        let account = db::account_of(&self.pool, character)
            .await
            .map_err(db_status)?
            .ok_or_else(|| Status::not_found("no such character"))?;
        let Ok(_account) = tokio::time::timeout(LOCK_PATIENCE, self.locks.lock(account)).await
        else {
            return refuse("the account is busy");
        };
        let Some(core) = self.host_at(&t.to) else {
            return refuse("no live core hosts the map");
        };

        let moved = db::transfer(
            &self.pool,
            character,
            &t.source_core,
            t.epoch,
            &core.id,
            &t.to,
        );
        let Some(epoch) = moved.await.map_err(db_status)? else {
            return refuse("the caller is not the owner");
        };
        match self.admit(core.clone(), account, character, epoch).await {
            Ok(_) => {
                tracing::info!(%character, from = t.source_core, to = core.id, %map, epoch, "character transferred");
                Ok(TransferCharacterReply {
                    moved: true,
                    still_owner: false,
                    core_id: core.id,
                    core_grpc_addr: core.grpc_addr,
                    owner_epoch: epoch,
                })
            }
            Err(e) => {
                tracing::warn!(%character, core = core.id, epoch, "destination did not admit the character: {e}");
                // If this fails too, the character stays on the target map,
                // assigned to a core that may not have it; the next
                // EnterWorld repairs that.
                match db::put_back(&self.pool, character, &core.id, epoch, &t.from).await {
                    Ok(true) => {}
                    Ok(false) => {
                        tracing::error!(%character, "ownership changed during a transfer");
                    }
                    Err(e) => {
                        tracing::error!(%character, "cannot put back after a failed transfer: {e}");
                    }
                }
                Ok(TransferCharacterReply::default())
            }
        }
    }
}
