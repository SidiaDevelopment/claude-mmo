//! `CoreControl`: requests from the world service.

use std::sync::Arc;
use std::time::Duration;

use rpc::core::core_control_server::CoreControl;
use rpc::core::{
    AdmitCharacterReply, AdmitCharacterRequest, CoreStats, EvictCharacterReply,
    EvictCharacterRequest, GetStatsRequest,
};
use tokio::sync::{mpsc, oneshot};
use tonic::{Request, Response, Status};
use uuid::Uuid;

use crate::sim::{AdmitError, Control};
use crate::stats::Stats;

pub struct ControlService {
    pub sim: mpsc::UnboundedSender<Control>,
    pub stats: Arc<Stats>,
    pub evict_timeout: Duration,
}

#[tonic::async_trait]
impl CoreControl for ControlService {
    async fn admit_character(
        &self,
        request: Request<AdmitCharacterRequest>,
    ) -> Result<Response<AdmitCharacterReply>, Status> {
        let request = request.into_inner();
        let character = parse_character(&request.character_id)?;
        let (reply, answer) = oneshot::channel();
        self.send(Control::Admit {
            character,
            epoch: request.owner_epoch,
            reply,
        })?;
        match answer.await {
            Ok(Ok(map)) => Ok(Response::new(AdmitCharacterReply { map_id: map.into() })),
            Ok(Err(error)) => Err(admit_status(&error)),
            Err(_) => Err(stopped()),
        }
    }

    async fn evict_character(
        &self,
        request: Request<EvictCharacterRequest>,
    ) -> Result<Response<EvictCharacterReply>, Status> {
        let character = parse_character(&request.into_inner().character_id)?;
        let (reply, answer) = oneshot::channel();
        self.send(Control::Evict { character, reply })?;
        match tokio::time::timeout(self.evict_timeout, answer).await {
            Ok(Ok(was_loaded)) => Ok(Response::new(EvictCharacterReply { was_loaded })),
            Ok(Err(_)) => Err(stopped()),
            Err(_) => Err(Status::unavailable(
                "the character is unloaded but could not be saved yet",
            )),
        }
    }

    async fn get_stats(
        &self,
        request: Request<GetStatsRequest>,
    ) -> Result<Response<CoreStats>, Status> {
        Ok(Response::new(
            self.stats.snapshot(request.into_inner().reset),
        ))
    }
}

impl ControlService {
    fn send(&self, message: Control) -> Result<(), Status> {
        self.sim.send(message).map_err(|_| stopped())
    }
}

fn stopped() -> Status {
    Status::unavailable("the core is shutting down")
}

fn parse_character(id: &str) -> Result<Uuid, Status> {
    Uuid::parse_str(id).map_err(|_| Status::invalid_argument("character_id is not a UUID"))
}

fn admit_status(error: &AdmitError) -> Status {
    let message = error.to_string();
    match error {
        AdmitError::NotFound => Status::not_found(message),
        AdmitError::NotOwner | AdmitError::MapNotHosted(_) => Status::failed_precondition(message),
        AdmitError::Superseded => Status::aborted(message),
        AdmitError::Unloading | AdmitError::LoadFailed(_) | AdmitError::ShuttingDown => {
            Status::unavailable(message)
        }
    }
}
