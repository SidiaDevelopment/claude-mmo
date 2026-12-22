//! A client that does not follow the rules: it writes arbitrary bytes to the
//! gateway and reports how the server ends the connection.

use std::net::{Ipv4Addr, Ipv6Addr, SocketAddr};
use std::time::Duration;

use anyhow::{bail, Context, Result};
use protocol::{
    encode_frame, ClientDatagram, ClientMsg, FrameReader, KickReason, MoveInput, MoveInputs,
    ServerDatagram, ServerMsg, MAX_SERVER_FRAME, PROTOCOL_VERSION,
};
use quinn::{Connection, ConnectionError, Endpoint, RecvStream, SendStream};
use tokio::time::{timeout_at, Instant};

use crate::backend::Backend;
use crate::view::WorldView;

/// One UDP socket from which many hostile connections can be opened.
#[derive(Clone)]
pub struct Door {
    endpoint: Endpoint,
    pub addr: SocketAddr,
    host: String,
}

/// How a connection ended.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum End {
    Kicked(KickReason),
    /// Closed without a message; the code is the gateway's.
    Closed(u64),
    Lost(String),
    StillOpen,
}

pub struct Raw {
    pub conn: Connection,
    send: SendStream,
    recv: RecvStream,
    frames: FrameReader,
    pub view: WorldView,
    kicked: Option<KickReason>,
}

impl Door {
    pub async fn new(backend: &Backend, gateway: &str) -> Result<Self> {
        let gateway = backend.gateway.as_deref().unwrap_or(gateway);
        let (host, _) = gateway
            .rsplit_once(':')
            .context("the gateway address has no port")?;
        let mut addrs = tokio::net::lookup_host(gateway).await?.collect::<Vec<_>>();
        addrs.sort_by_key(SocketAddr::is_ipv6);
        let addr = *addrs.first().context("the gateway host has no address")?;
        let local: SocketAddr = if addr.is_ipv4() {
            (Ipv4Addr::UNSPECIFIED, 0).into()
        } else {
            (Ipv6Addr::UNSPECIFIED, 0).into()
        };
        let mut endpoint = Endpoint::client(local)?;
        endpoint.set_default_client_config(netclient::quic_config(&backend.ca)?);
        Ok(Self {
            endpoint,
            addr,
            host: host.trim_matches(['[', ']']).to_owned(),
        })
    }

    /// Only the QUIC handshake.
    pub async fn connect(&self) -> Result<Connection> {
        Ok(self.endpoint.connect(self.addr, &self.host)?.await?)
    }

    /// Handshake and an open stream, on which nothing has been sent.
    pub async fn knock(&self) -> Result<Raw> {
        let conn = self.connect().await?;
        let (send, recv) = conn.open_bi().await?;
        let frames = FrameReader::new(MAX_SERVER_FRAME);
        Ok(Raw {
            conn,
            send,
            recv,
            frames,
            view: WorldView::default(),
            kicked: None,
        })
    }

    /// A connection with a completed `Hello`.
    pub async fn enter(&self, ticket: &str) -> Result<Raw> {
        let mut raw = self.knock().await?;
        raw.msg(&hello(ticket)).await?;
        match raw.next_msg(Duration::from_secs(10)).await? {
            ServerMsg::HelloOk => Ok(raw),
            other => bail!("expected HelloOk, got {other:?}"),
        }
    }
}

pub fn hello(ticket: &str) -> ClientMsg {
    ClientMsg::Hello {
        protocol_version: PROTOCOL_VERSION,
        ticket: ticket.to_owned(),
    }
}

impl Raw {
    /// Writing to a connection the server has closed is not an error here:
    /// `end` tells what happened.
    pub async fn write(&mut self, bytes: &[u8]) {
        if let Err(error) = self.send.write_all(bytes).await {
            tracing::debug!(%error, "hostile write");
        }
    }

    pub async fn msg(&mut self, msg: &ClientMsg) -> Result<()> {
        let frame = encode_frame(msg)?;
        self.write(&frame).await;
        Ok(())
    }

    /// Ends the sending direction, even in the middle of a frame.
    pub fn finish(&mut self) {
        // Fails only if the stream is closed already.
        let _ = self.send.finish();
    }

    /// Opens a second stream, as for social requests, and writes to it.
    pub async fn on_social_stream(&mut self, bytes: &[u8]) -> Result<SendStream> {
        let (mut send, _) = self.conn.open_bi().await?;
        if let Err(error) = send.write_all(bytes).await {
            tracing::debug!(%error, "hostile social write");
        }
        Ok(send)
    }

    pub fn datagram(&self, bytes: Vec<u8>) {
        if let Err(error) = self.conn.send_datagram(bytes.into()) {
            tracing::debug!(%error, "hostile datagram");
        }
    }

    pub fn moves(&self, inputs: Vec<MoveInput>) -> Result<()> {
        self.datagram(protocol::encode(&ClientDatagram::Move(MoveInputs {
            inputs,
        }))?);
        Ok(())
    }

    /// The next message, or `None` once the connection or stream has ended.
    /// Movement updates that arrive meanwhile go into `view`.
    async fn next(
        &mut self,
        deadline: Instant,
    ) -> Result<Option<ServerMsg>, tokio::time::error::Elapsed> {
        let mut buffer = [0; 4096];
        loop {
            if let Ok(Some(body)) = self.frames.next_frame() {
                let Ok(msg) = protocol::decode::<ServerMsg>(&body) else {
                    return Ok(None);
                };
                self.view.apply_msg(&msg);
                if let ServerMsg::Kicked { reason } = &msg {
                    self.kicked = Some(reason.clone());
                }
                return Ok(Some(msg));
            }
            let read = async {
                tokio::select! {
                    read = self.recv.read(&mut buffer) => Some(read),
                    datagram = self.conn.read_datagram() => {
                        if let Ok(Ok(ServerDatagram::Move(update))) = datagram.map(|d| protocol::decode(&d)) {
                            self.view.apply_move(&update);
                        }
                        None
                    }
                }
            };
            match timeout_at(deadline, read).await? {
                Some(Ok(Some(n))) => self.frames.push(&buffer[..n]),
                Some(_) => return Ok(None),
                None => {}
            }
        }
    }

    pub async fn next_msg(&mut self, limit: Duration) -> Result<ServerMsg> {
        match self.next(Instant::now() + limit).await {
            Ok(Some(msg)) => Ok(msg),
            Ok(None) => bail!(
                "the connection ended: {:?}",
                self.end(Duration::from_secs(3)).await
            ),
            Err(_) => bail!("no message within {} s", limit.as_secs()),
        }
    }

    /// Waits for a message `pick` accepts.
    pub async fn wait<T>(
        &mut self,
        limit: Duration,
        pick: impl Fn(&ServerMsg) -> Option<T>,
    ) -> Result<T> {
        let deadline = Instant::now() + limit;
        loop {
            let msg = self
                .next_msg(deadline.saturating_duration_since(Instant::now()))
                .await?;
            if let Some(found) = pick(&msg) {
                return Ok(found);
            }
        }
    }

    /// Receives until `until`; returns the messages.
    pub async fn listen(&mut self, until: Instant) -> Vec<ServerMsg> {
        let mut heard = Vec::new();
        while let Ok(Some(msg)) = self.next(until).await {
            heard.push(msg);
        }
        heard
    }

    /// Whether the server still answers.
    pub async fn is_alive(&mut self) -> bool {
        let sent: u32 = rand::random();
        if self.msg(&ClientMsg::Ping { nonce: sent }).await.is_err() {
            return false;
        }
        let pong = |msg: &ServerMsg| {
            matches!(msg, ServerMsg::Pong { nonce } if *nonce == sent).then_some(())
        };
        self.wait(Duration::from_secs(5), pong).await.is_ok()
    }

    /// Waits until the server has closed the connection and says how.
    pub async fn end(&mut self, limit: Duration) -> End {
        let deadline = Instant::now() + limit;
        while let Ok(Some(_)) = self.next(deadline).await {}
        let closed = timeout_at(deadline, self.conn.closed()).await;
        match (closed, &self.kicked) {
            // Kicked but left open is not good enough.
            (Err(_), _) => End::StillOpen,
            (Ok(_), Some(reason)) => End::Kicked(reason.clone()),
            (Ok(error), None) => ended(error),
        }
    }
}

pub fn ended(error: ConnectionError) -> End {
    match error {
        ConnectionError::ApplicationClosed(close) => End::Closed(close.error_code.into_inner()),
        other => End::Lost(other.to_string()),
    }
}
