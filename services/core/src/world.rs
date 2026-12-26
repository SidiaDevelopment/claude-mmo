//! Client side of the world service: registration, heartbeat, releasing
//! characters and moving them to other maps. The simulation runs on whether or not world is reachable.

use protocol::MapId;
use std::collections::VecDeque;
use std::future::Future;
use std::sync::Arc;
use std::time::Duration;

use protocol::Vec3;
use rpc::world::world_registry_client::WorldRegistryClient;
use rpc::world::{
    HeartbeatRequest, RegisterCoreRequest, ReleaseCharacterRequest, TransferCharacterReply,
    TransferCharacterRequest,
};
use svc_common::AttachSecret;
use tokio::sync::mpsc;
use tonic::service::interceptor::InterceptedService;
use tonic::transport::Channel;
use tonic::{Code, Response, Status};
use uuid::Uuid;

use crate::persistence::StayId;
use crate::sim::Control;
use crate::stats::Stats;

pub type Client = WorldRegistryClient<InterceptedService<Channel, AttachSecret>>;

const CALL_TIMEOUT: Duration = Duration::from_secs(4);
const RETRY_FIRST: Duration = Duration::from_millis(250);
const RETRY_LONGEST: Duration = Duration::from_secs(5);

/// A character that was saved and unloaded.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Release {
    pub character: Uuid,
    pub epoch: i64,
}

pub fn connect(url: &str, secret: &str) -> anyhow::Result<Client> {
    Ok(WorldRegistryClient::with_interceptor(
        svc_common::lazy_channel(url)?,
        AttachSecret::new(secret)?,
    ))
}

/// Registers the core and sends heartbeats, for ever.
pub async fn keep_registered(
    mut client: Client,
    registration: RegisterCoreRequest,
    stats: Arc<Stats>,
    interval: Duration,
) {
    let mut registered = false;
    let mut retry = RETRY_FIRST;
    loop {
        let result = if registered {
            let beat = HeartbeatRequest {
                core_id: registration.core_id.clone(),
                boot_id: registration.boot_id.clone(),
                players: stats.players(),
            };
            limited(client.heartbeat(beat))
                .await
                .map(|reply| reply.into_inner().known)
        } else {
            limited(client.register_core(registration.clone()))
                .await
                .map(|_| {
                    tracing::info!(core = %registration.core_id, "registered with world");
                    true
                })
        };
        let wait = match result {
            Ok(known) => {
                retry = RETRY_FIRST;
                registered = known;
                // Not known: register again at once.
                if known {
                    interval
                } else {
                    Duration::ZERO
                }
            }
            Err(error) => {
                tracing::warn!(%error, registered, "world is not reachable");
                let wait = if registered {
                    retry.min(interval)
                } else {
                    retry
                };
                retry = (retry * 2).min(RETRY_LONGEST);
                wait
            }
        };
        tokio::time::sleep(wait).await;
    }
}

/// Reports released characters, retrying each until world has answered.
/// Returns when the simulation has ended and everything is reported.
pub async fn report_releases(
    mut client: Client,
    core_id: String,
    mut releases: mpsc::UnboundedReceiver<Release>,
) {
    let mut queue = VecDeque::new();
    let mut retry = RETRY_FIRST;
    loop {
        if queue.is_empty() {
            match releases.recv().await {
                Some(release) => queue.push_back(release),
                None => return,
            }
        }
        while let Ok(release) = releases.try_recv() {
            queue.push_back(release);
        }
        let Some(release) = queue.pop_front() else {
            continue;
        };
        let request = ReleaseCharacterRequest {
            core_id: core_id.clone(),
            character_id: release.character.to_string(),
            owner_epoch: release.epoch,
        };
        match limited(client.release_character(request)).await {
            Ok(_) => retry = RETRY_FIRST,
            // World understood and refused; repeating cannot help. A
            // character that stays assigned to us is harmless.
            Err(e)
                if matches!(
                    e.code(),
                    Code::InvalidArgument | Code::NotFound | Code::FailedPrecondition
                ) =>
            {
                tracing::warn!(character = %release.character, error = %e, "world refused a release");
            }
            Err(e) => {
                tracing::warn!(character = %release.character, error = %e, "could not release; trying again");
                queue.push_back(release);
                tokio::time::sleep(retry).await;
                retry = (retry * 2).min(RETRY_LONGEST);
            }
        }
    }
}

/// A frozen and saved character that shall go to another map.
#[derive(Debug, Clone, PartialEq)]
pub struct TransferCall {
    pub stay: StayId,
    pub epoch: i64,
    pub source_map: MapId,
    pub source: Vec3,
    pub target_map: MapId,
    pub target: [f32; 2],
}

/// The answers of `WorldRegistry.TransferCharacter`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TransferOutcome {
    Moved {
        core_grpc_addr: String,
        epoch: i64,
    },
    StillOwner,
    /// No longer ours, but not on the target map either.
    Lost,
    /// No answer. Only the database knows.
    Unknown,
}

/// Carries out transfers, each on its own. Ends with the simulation.
pub async fn transfer_characters(
    client: Client,
    core_id: String,
    limit: Duration,
    mut calls: mpsc::UnboundedReceiver<TransferCall>,
    sim: mpsc::UnboundedSender<Control>,
) {
    while let Some(call) = calls.recv().await {
        let (mut client, sim) = (client.clone(), sim.clone());
        let request = TransferCharacterRequest {
            core_id: core_id.clone(),
            character_id: call.stay.character.to_string(),
            owner_epoch: call.epoch,
            target_map_id: call.target_map.into(),
            target_x: call.target[0],
            target_z: call.target[1],
            source_map_id: call.source_map.into(),
            source_x: call.source.x,
            source_z: call.source.z,
        };
        tokio::spawn(async move {
            let answer = tokio::time::timeout(limit, client.transfer_character(request))
                .await
                .unwrap_or_else(|_| Err(Status::deadline_exceeded("no answer")));
            let outcome = match answer.map(Response::into_inner) {
                Ok(TransferCharacterReply {
                    moved: true,
                    core_grpc_addr,
                    owner_epoch: epoch,
                    ..
                }) => TransferOutcome::Moved {
                    core_grpc_addr,
                    epoch,
                },
                Ok(reply) if reply.still_owner => TransferOutcome::StillOwner,
                Ok(_) => TransferOutcome::Lost,
                Err(error) => {
                    tracing::warn!(character = %call.stay.character, %error, "transfer without an answer");
                    TransferOutcome::Unknown
                }
            };
            let _ = sim.send(Control::Transferred {
                stay: call.stay,
                outcome,
            });
        });
    }
}

async fn limited<T>(
    call: impl Future<Output = Result<Response<T>, Status>>,
) -> Result<Response<T>, Status> {
    tokio::time::timeout(CALL_TIMEOUT, call)
        .await
        .unwrap_or_else(|_| Err(Status::deadline_exceeded("no answer")))
}
