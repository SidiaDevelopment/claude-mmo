//! What cores that run areas of the same map need from world: the ownership of a
//! character that walks over a border, and one clock.

use std::time::{SystemTime, UNIX_EPOCH};

use rpc::world::{HandOverCharacterReply, HandOverCharacterRequest};
use tonic::Status;

use crate::registry::Presence;
use crate::sessions_api::{db_status, parse_id};
use crate::transfer::LOCK_PATIENCE;
use crate::{db, Shared};

impl Shared {
    /// Only the ownership moves here. The character itself is on its way from core
    /// to core and is not in the database, so the new owner is not asked to load it.
    ///
    /// An error means that the outcome is not known here; the source core then
    /// looks into the database.
    pub async fn hand_over(
        &self,
        r: HandOverCharacterRequest,
    ) -> Result<HandOverCharacterReply, Status> {
        if !r.x.is_finite() || !r.z.is_finite() {
            return Err(Status::invalid_argument("the position is not finite"));
        }
        let character = parse_id("character_id", &r.character_id)?;
        let refuse = |why: &str, still_owner: bool| {
            tracing::info!(%character, from = r.from_core_id, to = r.to_core_id, epoch = r.owner_epoch, "hand-over refused: {why}");
            Ok(HandOverCharacterReply {
                still_owner,
                ..Default::default()
            })
        };
        if r.from_core_id == r.to_core_id {
            return Err(Status::invalid_argument("both cores are the same"));
        }
        let account = db::account_of(&self.pool, character)
            .await
            .map_err(db_status)?
            .ok_or_else(|| Status::not_found("no such character"))?;
        // Whoever holds the lock may be waiting for the source core to evict this
        // very character. The caller goes on without us and asks again.
        let lock = self.locks.lock(account);
        let Ok(_account) = tokio::time::timeout(LOCK_PATIENCE, lock).await else {
            return refuse("the account is busy", true);
        };
        let Presence::Live(core) = self.registry.presence(&r.to_core_id) else {
            return refuse("the other core is not there", true);
        };
        let moved = db::hand_over(
            &self.pool,
            character,
            &r.from_core_id,
            r.owner_epoch,
            &core.id,
            [r.x, r.z],
        );
        let Some(owner_epoch) = moved.await.map_err(db_status)? else {
            return refuse("the caller is not the owner", false);
        };
        tracing::debug!(%character, from = r.from_core_id, to = core.id, owner_epoch, "character handed over");
        Ok(HandOverCharacterReply {
            moved: true,
            still_owner: false,
            owner_epoch,
            core_grpc_addr: core.grpc_addr,
        })
    }

    /// The time of tick 0 in milliseconds since 1970, the same for ever.
    pub async fn tick_zero(&self) -> Result<u64, Status> {
        let read = || async {
            let now = SystemTime::now().duration_since(UNIX_EPOCH);
            let now = now.map_or(1, |time| {
                i64::try_from(time.as_millis()).unwrap_or(i64::MAX)
            });
            let zero = db::tick_zero(&self.pool, now).await.map_err(db_status)?;
            u64::try_from(zero).map_err(|_| Status::internal("the stored clock is negative"))
        };
        self.tick_zero.get_or_try_init(read).await.copied()
    }
}
