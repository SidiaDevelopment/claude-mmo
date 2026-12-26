//! A stand-in for the chat or the social service. It records what it is told
//! and answers chat with the same text and everything else with a `State`.

use std::collections::HashMap;
use std::net::SocketAddr;
use std::sync::{Arc, Mutex};

use protocol::{ChatScope, SocialEvent, SocialRequest, SocialState};
use rpc::chat::chat_link_server::{ChatLink, ChatLinkServer};
use rpc::edge::{edge_to_gateway, gateway_to_edge::Msg, EdgeToGateway, GatewayToEdge, ToClient};
use rpc::social::social_link_server::{SocialLink, SocialLinkServer};
use svc_common::RequireSecret;
use tokio::net::TcpListener;
use tokio::sync::{mpsc, watch};
use tokio_stream::wrappers::ReceiverStream;
use tonic::transport::server::TcpIncoming;
use tonic::{Request, Response, Status, Streaming};
use uuid::Uuid;

use crate::fake_core::map_key;
use crate::isolated::{Isolated, SECRET};

#[derive(Debug, Clone, PartialEq)]
pub enum EdgeEvent {
    Hello(String),
    Online {
        session: String,
        character: String,
        name: String,
        map: String,
    },
    Offline(String),
    Request(String, SocialRequest),
}

type ToGateway = mpsc::Sender<Result<EdgeToGateway, Status>>;

struct State {
    events: Mutex<Vec<EdgeEvent>>,
    /// Session of each online character name, and the way to it.
    online: Mutex<HashMap<String, (String, ToGateway)>>,
    reading: watch::Sender<bool>,
}

#[derive(Clone)]
struct Api(Arc<State>);

pub struct FakeEdge {
    pub addr: SocketAddr,
    state: Arc<State>,
    host: Isolated,
}

impl FakeEdge {
    pub async fn start(port: u16) -> Self {
        let state = Arc::new(State {
            events: Mutex::default(),
            online: Mutex::default(),
            reading: watch::Sender::new(true),
        });
        let host = Isolated::new();
        let api = Api(state.clone());
        let addr = host
            .run(async move {
                let listener = TcpListener::bind(("127.0.0.1", port)).await.unwrap();
                let addr = listener.local_addr().unwrap();
                let secret = RequireSecret::new(SECRET);
                tokio::spawn(
                    tonic::transport::Server::builder()
                        .add_service(ChatLinkServer::with_interceptor(
                            api.clone(),
                            secret.clone(),
                        ))
                        .add_service(SocialLinkServer::with_interceptor(api, secret))
                        .serve_with_incoming(TcpIncoming::from(listener).with_nodelay(Some(true))),
                );
                addr
            })
            .await;
        Self { addr, state, host }
    }

    pub fn url(&self) -> String {
        format!("http://{}", self.addr)
    }

    pub fn kill(&mut self) {
        self.host.kill();
    }

    /// Starts again on the same port, remembering nothing.
    pub async fn restart(&mut self) {
        self.kill();
        *self = Self::start(self.addr.port()).await;
    }

    pub fn events(&self) -> Vec<EdgeEvent> {
        self.state.events.lock().unwrap().clone()
    }

    pub fn clear_events(&self) {
        self.state.events.lock().unwrap().clear();
    }

    pub fn requests(&self) -> Vec<SocialRequest> {
        self.events()
            .into_iter()
            .filter_map(|e| match e {
                EdgeEvent::Request(_, request) => Some(request),
                _ => None,
            })
            .collect()
    }

    /// (name, map) of every announcement.
    pub fn announced(&self) -> Vec<(String, String)> {
        self.events()
            .into_iter()
            .filter_map(|e| match e {
                EdgeEvent::Online { name, map, .. } => Some((name, map)),
                _ => None,
            })
            .collect()
    }

    /// Stops or resumes reading from the gateway.
    pub fn set_reading(&self, on: bool) {
        self.state.reading.send_replace(on);
    }

    pub fn is_online(&self, name: &str) -> bool {
        self.state.online.lock().unwrap().contains_key(name)
    }

    pub fn session_of(&self, name: &str) -> String {
        self.state.online.lock().unwrap()[name].0.clone()
    }

    pub async fn send_to(&self, name: &str, event: &SocialEvent) {
        let session = self.session_of(name);
        self.send_raw(name, session, protocol::encode(event).unwrap())
            .await;
    }

    /// Over the link of `name`, but to any session.
    pub async fn send_raw(&self, name: &str, session: String, payload: Vec<u8>) {
        let tx = self.state.online.lock().unwrap()[name].1.clone();
        let _ = tx.send(Ok(to_client(session, payload))).await;
    }
}

fn to_client(session_id: String, payload: Vec<u8>) -> EdgeToGateway {
    EdgeToGateway {
        msg: Some(edge_to_gateway::Msg::ToClient(ToClient {
            session_id,
            payload,
        })),
    }
}

impl Api {
    fn serve(&self, mut inbound: Streaming<GatewayToEdge>) -> ReceiverStream<LinkItem> {
        let (tx, rx) = mpsc::channel(256);
        let state = self.0.clone();
        tokio::spawn(async move {
            let mut reading = state.reading.subscribe();
            loop {
                let _ = reading.wait_for(|on| *on).await;
                let Ok(Some(GatewayToEdge { msg: Some(msg) })) = inbound.message().await else {
                    return;
                };
                let event = match msg {
                    Msg::Hello(hello) => EdgeEvent::Hello(hello.gateway_id),
                    Msg::Online(online) => {
                        for id in [&online.session_id, &online.account_id, &online.character_id] {
                            id.parse::<Uuid>().unwrap();
                        }
                        state.online.lock().unwrap().insert(
                            online.character_name.clone(),
                            (online.session_id.clone(), tx.clone()),
                        );
                        EdgeEvent::Online {
                            session: online.session_id,
                            character: online.character_id,
                            name: online.character_name,
                            map: map_key(online.map_id),
                        }
                    }
                    Msg::Offline(offline) => {
                        let mut online = state.online.lock().unwrap();
                        online.retain(|_, (session, _)| *session != offline.session_id);
                        EdgeEvent::Offline(offline.session_id)
                    }
                    Msg::Request(request) => {
                        let decoded = protocol::decode(&request.payload).unwrap();
                        {
                            let answer = match &decoded {
                                SocialRequest::Chat { text, .. } => SocialEvent::Chat {
                                    scope: ChatScope::Global,
                                    from: "echo".into(),
                                    text: text.clone(),
                                },
                                _ => SocialEvent::State(Box::<SocialState>::default()),
                            };
                            let payload = protocol::encode(&answer).unwrap();
                            let _ = tx
                                .send(Ok(to_client(request.session_id.clone(), payload)))
                                .await;
                        }
                        EdgeEvent::Request(request.session_id, decoded)
                    }
                };
                state.events.lock().unwrap().push(event);
            }
        });
        ReceiverStream::new(rx)
    }
}

type LinkItem = Result<EdgeToGateway, Status>;

#[tonic::async_trait]
impl ChatLink for Api {
    type LinkStream = ReceiverStream<LinkItem>;

    async fn link(
        &self,
        request: Request<Streaming<GatewayToEdge>>,
    ) -> Result<Response<Self::LinkStream>, Status> {
        Ok(Response::new(self.serve(request.into_inner())))
    }
}

#[tonic::async_trait]
impl SocialLink for Api {
    type LinkStream = ReceiverStream<LinkItem>;

    async fn link(
        &self,
        request: Request<Streaming<GatewayToEdge>>,
    ) -> Result<Response<Self::LinkStream>, Status> {
        Ok(Response::new(self.serve(request.into_inner())))
    }
}
