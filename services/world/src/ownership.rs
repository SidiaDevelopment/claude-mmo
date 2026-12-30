//! Moving characters between cores (architecture section 4). Everything here
//! runs while the caller holds the account's lock, so the only concurrent
//! writers of the same rows are releases (which only ever clear an owner).

use std::error::Error;
use std::time::Duration;

use gamedata::areas::{AreaGrid, WORLD_KEY};
use protocol::MapId;
use rpc::core::{AdmitCharacterRequest, EvictCharacterRequest};
use rpc::world::EnterWorldReply;
use tonic::{Code, Status};
use uuid::Uuid;

use crate::registry::{Core, Presence};
use crate::sessions_api::db_status;
use crate::transfer::Spot;
use crate::{db, Shared};

enum Eviction {
    /// The core has saved and unloaded the character (or did not have it).
    Done,
    /// World has not heard from the core for too long. Whatever it still
    /// writes fails the epoch check.
    Down,
    /// The core seemed alive, but nobody answered. Treated as down.
    Unreachable,
}

impl Shared {
    async fn call_core<T>(
        &self,
        limit: Duration,
        call: impl std::future::Future<Output = Result<tonic::Response<T>, Status>>,
    ) -> Result<T, Status> {
        match tokio::time::timeout(limit, call).await {
            Ok(result) => result.map(tonic::Response::into_inner),
            Err(_) => Err(Status::deadline_exceeded("the core did not answer in time")),
        }
    }

    /// An error means that the character must stay with its core for now:
    /// taking it away would lose what the core has not saved yet.
    async fn evict(&self, core_id: &str, character: Uuid) -> Result<Eviction, Status> {
        let mut core = match self.registry.presence(core_id) {
            Presence::Live(core) => core,
            Presence::Down => return Ok(Eviction::Down),
            Presence::Unknown => {
                return Err(Status::unavailable(
                    "world has just started and waits for the character's core",
                ))
            }
        };
        let request = EvictCharacterRequest {
            character_id: character.to_string(),
        };
        let awake_since = self.registry.awake_since();
        match self
            .call_core(self.evict_timeout, core.client.evict_character(request))
            .await
        {
            Ok(_) => Ok(Eviction::Done),
            Err(_) if self.registry.awake_since() != awake_since => Err(Status::unavailable(
                "world stalled while the core was asked to evict",
            )),
            Err(e)
                // Only errors of the connection have a source. Without one the
                // core itself has answered, whatever the code: a core whose
                // database is slow says UNAVAILABLE.
                if e.source().is_some() || e.code() == Code::DeadlineExceeded =>
            {
                tracing::warn!(core = core_id, %character, "core unreachable for eviction: {e}");
                Ok(Eviction::Unreachable)
            }
            // The core is alive and still has the character, but could not
            // save it. Taking it away now would lose progress.
            Err(e) => {
                tracing::error!(core = core_id, %character, "core failed to evict: {e}");
                Err(Status::unavailable(
                    "the character could not be saved by its core",
                ))
            }
        }
    }

    /// Takes every character of the account out of the world.
    pub async fn evict_account(&self, account: Uuid) -> Result<(), Status> {
        for row in db::owned_characters(&self.pool, account)
            .await
            .map_err(db_status)?
        {
            let Some(core) = row.owner_core else { continue };
            // If the core cannot do it now, the ownership stays as it is and
            // the next EnterWorld tries again; the new login must not wait.
            if let Ok(Eviction::Done) = self.evict(&core, row.id).await {
                db::release(&self.pool, row.id, &core, row.owner_epoch)
                    .await
                    .map_err(db_status)?;
            }
        }
        Ok(())
    }

    /// The live core that runs this place: that of the map, or of the area of the
    /// map that the place is in.
    pub fn host_at(&self, at: &Spot) -> Option<Core> {
        let grid = self.maps.get(at.map).and_then(AreaGrid::of);
        let area = grid.map(|grid| grid.index_at(at.x, at.z));
        self.registry.host_of(at.map, area)
    }

    /// Where a character goes whose map nobody hosts: the spawn of the large
    /// map, if any core runs that. A map of which only the needed area is without
    /// a core is not given up.
    fn refuge_from(&self, map: MapId) -> Option<Spot> {
        let world = self.maps.iter().find(|m| m.key == WORLD_KEY)?;
        let lost = !self.registry.is_hosted(map) && self.registry.is_hosted(world.id);
        let [x, z] = world.spawn;
        lost.then_some(Spot {
            map: world.id,
            x,
            z,
        })
    }

    pub async fn enter_world(
        &self,
        account: Uuid,
        character: Uuid,
    ) -> Result<EnterWorldReply, Status> {
        let no_such_character = || Status::not_found("no such character on this account");
        // A release by the old core can slip in between reading the epoch and
        // assigning. That is no conflict, so look again a few times.
        for _ in 0..3 {
            let mut row = db::ownership(&self.pool, account, character)
                .await
                .map_err(db_status)?
                .ok_or_else(no_such_character)?;
            let mut evicted = false;
            let mut was_down = false;
            if let Some(owner) = &row.owner_core {
                match self.evict(owner, character).await? {
                    Eviction::Done => evicted = true,
                    Eviction::Down => was_down = true,
                    Eviction::Unreachable => {}
                }
                // The core has just saved: map and epoch may have changed.
                row = db::ownership(&self.pool, account, character)
                    .await
                    .map_err(db_status)?
                    .ok_or_else(no_such_character)?;
            }

            let refuge = self.refuge_from(row.map_id);
            let place = refuge.unwrap_or(Spot {
                map: row.map_id,
                x: row.pos_x,
                z: row.pos_z,
            });
            let Some(core) = self.host_at(&place) else {
                if let (true, Some(owner)) = (evicted, &row.owner_core) {
                    db::release(&self.pool, character, owner, row.owner_epoch)
                        .await
                        .map_err(db_status)?;
                }
                return Err(Status::unavailable("no live core hosts the map"));
            };
            // The owner may have registered since it was found to be down, and
            // may even be the core just chosen. Then it can be asked to evict.
            if let (true, Some(owner)) = (was_down, &row.owner_core) {
                if matches!(self.registry.presence(owner), Presence::Live(_)) {
                    continue;
                }
            }
            let assigned = db::assign(
                &self.pool,
                character,
                &core.id,
                row.owner_epoch,
                refuge.as_ref(),
            );
            let Some(epoch) = assigned.await.map_err(db_status)? else {
                continue;
            };
            return match self.admit(core.clone(), account, character, epoch).await {
                Ok(map_id) => {
                    tracing::info!(%character, core = core.id, epoch, "character entered the world");
                    Ok(EnterWorldReply {
                        core_id: core.id,
                        core_grpc_addr: core.grpc_addr,
                        owner_epoch: epoch,
                        map_id,
                        character_name: row.name,
                    })
                }
                Err(e) => {
                    tracing::warn!(%character, core = core.id, epoch, "core did not admit the character: {e}");
                    // If this fails too, the character stays assigned to a core
                    // that does not have it; the next EnterWorld repairs that.
                    if let Err(e) = db::release(&self.pool, character, &core.id, epoch).await {
                        tracing::error!(%character, "cannot release after a failed admit: {e}");
                    }
                    Err(Status::unavailable("the core did not admit the character"))
                }
            };
        }
        Err(Status::aborted(
            "the ownership of the character changed concurrently",
        ))
    }

    /// Asks a core to load a character it has just been made the owner of.
    /// Returns the map it is on, as the core says it.
    pub async fn admit(
        &self,
        mut core: Core,
        account: Uuid,
        character: Uuid,
        epoch: i64,
    ) -> Result<u32, Status> {
        let request = AdmitCharacterRequest {
            character_id: character.to_string(),
            owner_epoch: epoch,
            account_id: account.to_string(),
        };
        self.call_core(self.core_call_timeout, core.client.admit_character(request))
            .await
            .map(|reply| reply.map_id)
    }
}
