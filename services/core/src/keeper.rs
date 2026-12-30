//! The line to the keeper of items and gold. What the simulation says goes out in
//! order; while there is no line it is dropped, and the simulation is told as soon
//! as there is one again, so that it can say everything that matters once more.

use std::ops::ControlFlow;
use std::time::Duration;

use keeping::{FromKeeper, ToKeeper};
use rpc::keeper::core_frame::Msg;
use rpc::keeper::keeper_client::KeeperClient;
use rpc::keeper::{CoreFrame, Hello};
use svc_common::AttachSecret;
use tokio::sync::mpsc::{self, UnboundedReceiver, UnboundedSender};
use tokio_stream::wrappers::ReceiverStream;
use tonic::service::interceptor::InterceptedService;
use tonic::transport::Channel;
use tonic::Status;

use crate::sim::Control;

type Client = KeeperClient<InterceptedService<Channel, AttachSecret>>;

const RETRY: Duration = Duration::from_millis(500);
const CONNECT_LIMIT: Duration = Duration::from_secs(5);
const CLOSE_LIMIT: Duration = Duration::from_secs(2);
/// Frames that wait to be sent. More than that wait in the channel from the
/// simulation.
const FRAMES: usize = 64;
/// Messages in one frame.
const MOST: usize = 256;

pub fn connect(url: &str, secret: &str) -> anyhow::Result<Client> {
    let channel = svc_common::lazy_channel(url)?;
    Ok(KeeperClient::with_interceptor(
        channel,
        AttachSecret::new(secret)?,
    ))
}

/// Keeps the line until the simulation has ended.
pub async fn keep_line(
    mut client: Client,
    core_id: String,
    mut said: UnboundedReceiver<ToKeeper>,
    sim: UnboundedSender<Control>,
) {
    loop {
        let ended = tokio::select! {
            ended = open(&mut client, &core_id) => ended,
            () = forget(&mut said) => return,
        };
        let reason = match ended {
            Ok((frames, replies)) => {
                tracing::info!("connected to the keeper");
                // Whatever was said until now was for an earlier line.
                while said.try_recv().is_ok() {}
                let _ = sim.send(Control::KeeperBack);
                match talk(frames, replies, &mut said, &sim).await {
                    ControlFlow::Break(()) => return,
                    ControlFlow::Continue(reason) => reason,
                }
            }
            Err(status) => status.message().to_owned(),
        };
        tracing::warn!(reason, "no line to the keeper; items and gold have to wait");
        tokio::select! {
            () = tokio::time::sleep(RETRY) => {}
            () = forget(&mut said) => return,
        }
    }
}

/// Until the simulation has ended.
async fn forget(said: &mut UnboundedReceiver<ToKeeper>) {
    while said.recv().await.is_some() {}
}

type Frames = mpsc::Sender<CoreFrame>;
type Replies = tonic::Streaming<rpc::keeper::KeeperFrame>;

async fn open(client: &mut Client, core_id: &str) -> Result<(Frames, Replies), Status> {
    let (frames, outgoing) = mpsc::channel(FRAMES);
    let hello = Hello {
        core_id: core_id.to_owned(),
    };
    let hello = CoreFrame {
        msg: Some(Msg::Hello(hello)),
    };
    let ended = |_| Status::unavailable("the line has ended");
    frames.try_send(hello).map_err(ended)?;
    let call = client.line(ReceiverStream::new(outgoing));
    let replies = tokio::time::timeout(CONNECT_LIMIT, call).await;
    let replies = replies.map_err(|_| Status::deadline_exceeded("no answer"))??;
    Ok((frames, replies.into_inner()))
}

/// Break: the simulation has ended. Continue: why the line has.
async fn talk(
    frames: Frames,
    mut replies: Replies,
    said: &mut UnboundedReceiver<ToKeeper>,
    sim: &UnboundedSender<Control>,
) -> ControlFlow<(), String> {
    let mut messages = Vec::new();
    loop {
        // Room first: what is taken from the simulation must not be lost here.
        let has_room = async {
            let room = frames.reserve().await.ok()?;
            let count = said.recv_many(&mut messages, MOST).await;
            Some((room, count))
        };
        tokio::select! {
            sent = has_room => match sent {
                None => return ControlFlow::Continue("cut".into()),
                Some((_, 0)) => break,
                Some((room, _)) => {
                    match protocol::encode(&messages) {
                        Ok(payload) => room.send(CoreFrame { msg: Some(Msg::Payload(payload)) }),
                        Err(error) => tracing::error!(%error, "could not pack messages"),
                    }
                    messages.clear();
                }
            },
            reply = replies.message() => {
                let payload = match reply {
                    Ok(Some(frame)) => frame.payload,
                    Ok(None) => return ControlFlow::Continue("closed by the keeper".into()),
                    Err(status) => return ControlFlow::Continue(status.message().to_owned()),
                };
                let messages: Vec<FromKeeper> = match protocol::decode(&payload) {
                    Ok(messages) => messages,
                    Err(error) => {
                        return ControlFlow::Continue(format!("not readable: {error}"))
                    }
                };
                for message in messages {
                    let _ = sim.send(Control::Keeper(message));
                }
            }
        }
    }
    // The keeper hangs up once it has read everything.
    drop(frames);
    let rest = async { while let Ok(Some(_)) = replies.message().await {} };
    let _ = tokio::time::timeout(CLOSE_LIMIT, rest).await;
    ControlFlow::Break(())
}
