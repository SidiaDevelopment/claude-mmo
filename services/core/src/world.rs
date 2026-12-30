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
    CorePeer, GetClockRequest, HandOverCharacterRequest, HeartbeatRequest, RegisterCoreRequest,
    ReleaseCharacterRequest, TransferCharacterReply, TransferCharacterRequest,
};
use svc_common::AttachSecret;
use tokio::sync::{mpsc, watch};
use tonic::service::interceptor::InterceptedService;
use tonic::transport::Channel;
use tonic::{Code, Response, Status};
use uuid::Uuid;

use crate::area::{HandOverAnswer, HandOverCall, HandOverOutcome, HandOverPort};
use crate::border_link::{Peer, Peers};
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

/// Asks world for the time of tick 0, until it answers.
pub async fn shared_clock(mut client: Client) -> u64 {
    let mut retry = RETRY_FIRST;
    loop {
        match limited(client.get_clock(GetClockRequest {})).await {
            Ok(reply) => return reply.into_inner().tick_zero_unix_ms,
            Err(error) => {
                tracing::warn!(%error, "waiting for world to tell the time of tick 0");
                tokio::time::sleep(retry).await;
                retry = (retry * 2).min(RETRY_LONGEST);
            }
        }
    }
}

/// Where a core that runs an area learns about the others.
pub struct PeerWatch {
    pub peers: watch::Sender<Peers>,
    /// How many there are when all are up.
    pub expected: usize,
}

/// While cores are missing, world is asked for them this often.
const LOOK_FOR_PEERS: Duration = Duration::from_millis(500);

impl PeerWatch {
    /// Whoever world does not name any more is kept: its line may be fine, and if not, trying
    /// to reach it does no harm.
    fn update(&self, named: Vec<CorePeer>) {
        self.peers.send_if_modified(|peers| {
            let before = peers.clone();
            for peer in named {
                let Ok(area) = u8::try_from(peer.area) else {
                    continue;
                };
                let known = Peer {
                    core_id: peer.core_id,
                    boot_id: peer.boot_id,
                    grpc_addr: peer.grpc_addr,
                };
                peers.insert(area, known);
            }
            *peers != before
        });
    }

    fn is_complete(&self) -> bool {
        self.peers.borrow().len() >= self.expected
    }
}

/// Registers the core and sends heartbeats, for ever.
pub async fn keep_registered(
    mut client: Client,
    registration: RegisterCoreRequest,
    stats: Arc<Stats>,
    interval: Duration,
    peer_watch: Option<PeerWatch>,
) {
    let learn = |named| {
        if let Some(watch) = &peer_watch {
            watch.update(named);
        }
    };
    let mut registered = false;
    let mut retry = RETRY_FIRST;
    loop {
        let result = if registered {
            let beat = HeartbeatRequest {
                core_id: registration.core_id.clone(),
                boot_id: registration.boot_id.clone(),
                players: stats.players(),
            };
            limited(client.heartbeat(beat)).await.map(|reply| {
                let reply = reply.into_inner();
                learn(reply.peers);
                reply.known
            })
        } else {
            limited(client.register_core(registration.clone()))
                .await
                .map(|reply| {
                    learn(reply.into_inner().peers);
                    tracing::info!(core = %registration.core_id, "registered with world");
                    true
                })
        };
        let wait = match result {
            Ok(known) => {
                retry = RETRY_FIRST;
                registered = known;
                // Not known: register again at once.
                if !known {
                    Duration::ZERO
                } else if peer_watch.as_ref().is_none_or(PeerWatch::is_complete) {
                    interval
                } else {
                    interval.min(LOOK_FOR_PEERS)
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

// ------------------------------------------- handing over between areas ---

/// The simulation's way to ask world for a [`HandOverCall`].
pub struct HandOvers {
    calls: mpsc::UnboundedSender<HandOverCall>,
    answers: mpsc::UnboundedReceiver<HandOverAnswer>,
}

impl HandOverPort for HandOvers {
    fn ask(&mut self, call: HandOverCall) {
        if self.calls.send(call).is_err() {
            tracing::error!("the worker for hand-overs is gone");
        }
    }

    fn answers(&mut self) -> Vec<HandOverAnswer> {
        std::iter::from_fn(|| self.answers.try_recv().ok()).collect()
    }
}

/// Starts the worker that carries out the calls, each on its own. It ends with the simulation.
pub fn hand_overs(
    client: Client,
    core_id: String,
    limit: Duration,
    peers: watch::Receiver<Peers>,
) -> HandOvers {
    let (calls, mut asked) = mpsc::unbounded_channel::<HandOverCall>();
    let (done, answers) = mpsc::unbounded_channel();
    tokio::spawn(async move {
        while let Some(call) = asked.recv().await {
            let to_core = peers.borrow().get(&call.to_area).map(|p| p.core_id.clone());
            let (client, core_id, done) = (client.clone(), core_id.clone(), done.clone());
            tokio::spawn(async move {
                let outcome = match to_core {
                    Some(to_core) => hand_over(client, core_id, to_core, limit, &call).await,
                    None => HandOverOutcome::StillOwner,
                };
                let _ = done.send(HandOverAnswer { call, outcome });
            });
        }
    });
    HandOvers { calls, answers }
}

async fn hand_over(
    mut client: Client,
    from_core_id: String,
    to_core_id: String,
    limit: Duration,
    call: &HandOverCall,
) -> HandOverOutcome {
    let request = HandOverCharacterRequest {
        from_core_id,
        to_core_id,
        character_id: call.stay.character.to_string(),
        owner_epoch: call.epoch,
        x: call.x,
        z: call.z,
    };
    let answer = tokio::time::timeout(limit, client.hand_over_character(request))
        .await
        .unwrap_or_else(|_| Err(Status::deadline_exceeded("no answer")));
    match answer.map(Response::into_inner) {
        Ok(reply) if reply.moved => HandOverOutcome::Moved {
            epoch: reply.owner_epoch,
            core_grpc_addr: reply.core_grpc_addr,
        },
        Ok(reply) if reply.still_owner => HandOverOutcome::StillOwner,
        Ok(_) => HandOverOutcome::NotOwner,
        Err(error) => {
            tracing::warn!(character = %call.stay.character, %error, "hand-over without an answer");
            HandOverOutcome::Unknown
        }
    }
}

async fn limited<T>(
    call: impl Future<Output = Result<Response<T>, Status>>,
) -> Result<Response<T>, Status> {
    tokio::time::timeout(CALL_TIMEOUT, call)
        .await
        .unwrap_or_else(|_| Err(Status::deadline_exceeded("no answer")))
}
