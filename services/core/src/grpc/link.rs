//! `CoreLink`: the stream each gateway keeps open to this core.
//!
//! Payloads come from clients. They are decoded here, outside the simulation
//! thread, and whatever does not decode is dropped.

use std::sync::atomic::{AtomicU64, Ordering};

use protocol::{GameRequest, MoveInputs, ServerMsg, MAX_CLIENT_FRAME, MAX_INPUTS_PER_DATAGRAM};
use rpc::core::core_link_server::CoreLink;
use rpc::core::gateway_to_core::Msg;
use rpc::core::{
    core_to_gateway, Attach, CoreToGateway, DropReason, Dropped, GatewayToCore, ToClient,
};
use tokio::sync::{mpsc, oneshot};
use tokio_stream::wrappers::ReceiverStream;
use tonic::{Request, Response, Status, Streaming};
use uuid::Uuid;

use crate::sim::outbox::{LinkId, LinkSender, LINK_QUEUE};
use crate::sim::FromLink;

pub struct LinkService {
    sim: mpsc::Sender<FromLink>,
    info: ServerMsg,
    last_link: AtomicU64,
}

impl LinkService {
    /// `area` and `core` are what a client with the debug view is told.
    pub fn new(sim: mpsc::Sender<FromLink>, area: Option<u8>, core: &str) -> Self {
        Self {
            sim,
            info: ServerMsg::CoreInfo {
                area: area.unwrap_or(0),
                core: core.to_owned(),
            },
            last_link: AtomicU64::new(0),
        }
    }
}

#[tonic::async_trait]
impl CoreLink for LinkService {
    type LinkStream = ReceiverStream<Result<CoreToGateway, Status>>;

    async fn link(
        &self,
        request: Request<Streaming<GatewayToCore>>,
    ) -> Result<Response<Self::LinkStream>, Status> {
        let link = self.last_link.fetch_add(1, Ordering::Relaxed) + 1;
        let (sender, receiver) = mpsc::channel(LINK_QUEUE);
        let (sim, info) = (self.sim.clone(), self.info.clone());
        // Answer at once: a gateway may wait for the response before it
        // sends its first message.
        tokio::spawn(async move { serve(link, request.into_inner(), sender, sim, info).await });
        Ok(Response::new(ReceiverStream::new(receiver)))
    }
}

async fn serve(
    link: LinkId,
    mut stream: Streaming<GatewayToCore>,
    sender: LinkSender,
    sim: mpsc::Sender<FromLink>,
    info: ServerMsg,
) {
    match stream.message().await {
        Ok(Some(GatewayToCore {
            msg: Some(Msg::Hello(hello)),
        })) => {
            tracing::info!(link, gateway = %hello.gateway_id, "gateway link opened");
        }
        _ => {
            let _ = sender.try_send(Err(Status::invalid_argument(
                "the first message must be LinkHello",
            )));
            return;
        }
    }
    let (open, mut closed) = oneshot::channel();
    if sim
        .send(FromLink::Opened {
            link,
            sender: sender.clone(),
            open,
        })
        .await
        .is_err()
    {
        let _ = sender.try_send(Err(Status::unavailable("the core is shutting down")));
        return;
    }
    loop {
        let message = tokio::select! {
            message = stream.message() => message,
            // The simulation gave up on this link or has shut down. Returning
            // drops `sender`, which ends the stream once it is drained.
            _ = &mut closed => break,
        };
        let message = match message {
            Ok(Some(message)) => message,
            Ok(None) => break,
            Err(error) => {
                tracing::info!(link, %error, "gateway link failed");
                break;
            }
        };
        if let Some(Msg::DebugCores(debug)) = &message.msg {
            // Before the simulation can send the owners.
            if debug.on {
                tell(&sender, &debug.session_id, &info);
            }
        }
        let Some(command) = message.msg.and_then(|m| translate(link, m, &sender)) else {
            continue;
        };
        if sim.send(command).await.is_err() {
            return;
        }
    }
    let _ = sim.send(FromLink::Closed { link }).await;
}

/// Turns a message into a command for the simulation. None if there is
/// nothing (valid) to do.
fn translate(link: LinkId, message: Msg, sender: &LinkSender) -> Option<FromLink> {
    match message {
        Msg::Hello(_) => None,
        Msg::Attach(attach) => match Uuid::parse_str(&attach.character_id) {
            Ok(character) => {
                let (epoch, session) = (attach.owner_epoch, attach.session_id.into());
                Some(if attach.handed_over {
                    FromLink::AttachHandedOver {
                        link,
                        character,
                        epoch,
                        session,
                    }
                } else {
                    FromLink::Attach {
                        link,
                        character,
                        epoch,
                        session,
                    }
                })
            }
            Err(_) => {
                refuse(attach, sender);
                None
            }
        },
        Msg::DebugCores(debug) => Some(FromLink::DebugCores {
            character: Uuid::parse_str(&debug.character_id).ok()?,
            session: debug.session_id.into(),
            on: debug.on,
        }),
        Msg::Detach(detach) => Some(FromLink::Detach {
            character: Uuid::parse_str(&detach.character_id).ok()?,
            session: detach.session_id.into(),
        }),
        Msg::Move(movement) => {
            let character = Uuid::parse_str(&movement.character_id).ok()?;
            let inputs = decode::<MoveInputs>(&movement.payload)?.inputs;
            if inputs.len() > MAX_INPUTS_PER_DATAGRAM {
                return None;
            }
            Some(FromLink::Move {
                character,
                session: movement.session_id.into(),
                inputs,
            })
        }
        Msg::Game(game) => Some(FromLink::Game {
            character: Uuid::parse_str(&game.character_id).ok()?,
            session: game.session_id.into(),
            request: decode::<GameRequest>(&game.payload)?,
        }),
    }
}

fn decode<T: serde::de::DeserializeOwned>(payload: &[u8]) -> Option<T> {
    if payload.len() > MAX_CLIENT_FRAME {
        return None;
    }
    protocol::decode(payload).ok()
}

fn tell(sender: &LinkSender, session: &str, message: &ServerMsg) {
    if let Ok(payload) = protocol::encode(message) {
        let _ = sender.try_send(Ok(CoreToGateway {
            msg: Some(core_to_gateway::Msg::ToClient(ToClient {
                session_id: session.to_owned(),
                payload,
            })),
        }));
    }
}

fn refuse(attach: Attach, sender: &LinkSender) {
    let dropped = Dropped {
        session_id: attach.session_id,
        character_id: attach.character_id,
        reason: DropReason::NotOwner as i32,
    };
    let _ = sender.try_send(Ok(CoreToGateway {
        msg: Some(core_to_gateway::Msg::Dropped(dropped)),
    }));
}
