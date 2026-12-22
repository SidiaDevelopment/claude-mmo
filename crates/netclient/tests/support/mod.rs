//! A fake backend written from docs/architecture.md and crates/protocol: an
//! HTTPS login endpoint and a QUIC server whose behaviour each test scripts.
//! Also used by the tests of `tools/bots`.
#![allow(dead_code)] // Every test binary uses a different part of it.

use std::future::Future;
use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use bytes::Bytes;
use http_body_util::{BodyExt, Full};
use hyper::body::Incoming;
use hyper::service::service_fn;
use hyper::{Request, Response};
use hyper_util::rt::TokioIo;
use protocol::{
    ClientMsg, FrameReader, ServerMsg, SocialEvent, SocialRequest, MAX_CLIENT_FRAME,
    MAX_SOCIAL_FRAME,
};
use quinn::{Connection, Endpoint, RecvStream, SendStream};
use rustls::pki_types::{pem::PemObject, CertificateDer, PrivateKeyDer};
use tokio::net::TcpListener;
use tokio::task::JoinHandle;

pub fn certs_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../certs")
}

pub struct ServerCert {
    pub chain: Vec<CertificateDer<'static>>,
    pub key: PrivateKeyDer<'static>,
}

impl ServerCert {
    /// The development certificate, signed by `certs/ca.pem`.
    pub fn dev() -> Self {
        let dir = certs_dir();
        let chain = CertificateDer::pem_file_iter(dir.join("server.pem"))
            .expect("certs/server.pem is missing: run the devcert tool")
            .collect::<Result<_, _>>()
            .unwrap();
        let key = PrivateKeyDer::from_pem_file(dir.join("server.key")).unwrap();
        Self { chain, key }
    }

    /// Same names as the development certificate, signed by an unrelated CA.
    pub fn from_other_ca() -> Self {
        Self::signed_by_new_ca(&["localhost", "127.0.0.1"]).0
    }

    /// Returns the certificate and the PEM of the CA that signed it.
    pub fn signed_by_new_ca(names: &[&str]) -> (Self, String) {
        let mut ca = rcgen::CertificateParams::new(Vec::<String>::new()).unwrap();
        ca.is_ca = rcgen::IsCa::Ca(rcgen::BasicConstraints::Constrained(0));
        let ca_key = rcgen::KeyPair::generate().unwrap();
        let ca_pem = ca.self_signed(&ca_key).unwrap().pem();
        let issuer = rcgen::Issuer::new(ca, ca_key);
        let names: Vec<String> = names.iter().map(|n| n.to_string()).collect();
        let params = rcgen::CertificateParams::new(names).unwrap();
        let key = rcgen::KeyPair::generate().unwrap();
        let cert = params.signed_by(&key, &issuer).unwrap();
        let key = PrivateKeyDer::from_pem_slice(key.serialize_pem().as_bytes()).unwrap();
        (
            Self {
                chain: vec![cert.der().clone()],
                key,
            },
            ca_pem,
        )
    }

    fn tls_config(self, alpn: &[&[u8]]) -> rustls::ServerConfig {
        #[allow(deprecated)] // See src/tls.rs.
        let provider = Arc::new(rustls::crypto::ring::default_provider());
        let mut config = rustls::ServerConfig::builder_with_provider(provider)
            .with_safe_default_protocol_versions()
            .unwrap()
            .with_no_client_auth()
            .with_single_cert(self.chain, self.key)
            .unwrap();
        config.alpn_protocols = alpn.iter().map(|p| p.to_vec()).collect();
        config
    }
}

// ---------------------------------------------------------------- login ---

pub struct FakeLogin {
    pub addr: SocketAddr,
    task: JoinHandle<()>,
}

impl FakeLogin {
    /// `answer(path, json)` returns the status and body for each request.
    pub async fn start(
        cert: ServerCert,
        answer: impl Fn(&str, serde_json::Value) -> (u16, String) + Send + Sync + 'static,
    ) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let tls = tokio_rustls::TlsAcceptor::from(Arc::new(cert.tls_config(&[])));
        let answer = Arc::new(answer);
        let task = tokio::spawn(async move {
            while let Ok((tcp, _)) = listener.accept().await {
                let (tls, answer) = (tls.clone(), answer.clone());
                tokio::spawn(async move {
                    let Ok(tls) = tls.accept(tcp).await else {
                        return;
                    };
                    let service = service_fn(move |request: Request<Incoming>| {
                        let answer = answer.clone();
                        async move {
                            assert_eq!(request.method(), "POST");
                            assert_eq!(request.headers()["content-type"], "application/json");
                            let path = request.uri().path().to_owned();
                            let body = request.into_body().collect().await?.to_bytes();
                            let (status, body) =
                                answer(&path, serde_json::from_slice(&body).unwrap());
                            let response = Response::builder()
                                .status(status)
                                .body(Full::new(Bytes::from(body)));
                            Ok::<_, hyper::Error>(response.unwrap())
                        }
                    });
                    let _ = hyper::server::conn::http1::Builder::new()
                        .serve_connection(TokioIo::new(tls), service)
                        .await;
                });
            }
        });
        Self { addr, task }
    }

    pub fn url(&self) -> String {
        format!("https://localhost:{}", self.addr.port())
    }
}

impl Drop for FakeLogin {
    fn drop(&mut self) {
        self.task.abort();
    }
}

// -------------------------------------------------------------- gateway ---

pub struct FakeGateway {
    pub addr: SocketAddr,
    endpoint: Endpoint,
    task: JoinHandle<()>,
}

impl FakeGateway {
    /// Runs `behaviour` for each connection once its first stream is open.
    pub async fn start<F>(
        cert: ServerCert,
        behaviour: impl Fn(FakePeer) -> F + Send + Sync + 'static,
    ) -> Self
    where
        F: Future<Output = ()> + Send + 'static,
    {
        Self::start_with_alpn(cert, protocol::ALPN, behaviour).await
    }

    pub async fn start_with_alpn<F>(
        cert: ServerCert,
        alpn: &[u8],
        behaviour: impl Fn(FakePeer) -> F + Send + Sync + 'static,
    ) -> Self
    where
        F: Future<Output = ()> + Send + 'static,
    {
        let crypto =
            quinn::crypto::rustls::QuicServerConfig::try_from(cert.tls_config(&[alpn])).unwrap();
        let config = quinn::ServerConfig::with_crypto(Arc::new(crypto));
        let endpoint = Endpoint::server(config, "127.0.0.1:0".parse().unwrap()).unwrap();
        let addr = endpoint.local_addr().unwrap();
        let accepting = endpoint.clone();
        let behaviour = Arc::new(behaviour);
        let task = tokio::spawn(async move {
            while let Some(incoming) = accepting.accept().await {
                let behaviour = behaviour.clone();
                tokio::spawn(async move {
                    let Ok(conn) = incoming.await else { return };
                    let Ok((send, recv)) = conn.accept_bi().await else {
                        return;
                    };
                    behaviour(FakePeer {
                        conn,
                        send,
                        recv,
                        frames: FrameReader::new(MAX_CLIENT_FRAME),
                    })
                    .await;
                });
            }
        });
        Self {
            addr,
            endpoint,
            task,
        }
    }

    pub fn address(&self) -> String {
        format!("localhost:{}", self.addr.port())
    }
}

impl Drop for FakeGateway {
    fn drop(&mut self) {
        self.task.abort();
        self.endpoint.close(0u32.into(), b"test over");
    }
}

/// The server's end of one client connection.
pub struct FakePeer {
    pub conn: Connection,
    pub send: SendStream,
    pub recv: RecvStream,
    pub frames: FrameReader,
}

/// The server's end of one social stream.
pub struct FakeSocial {
    pub send: SendStream,
    pub recv: RecvStream,
    frames: FrameReader,
}

impl FakeSocial {
    /// The next request, or `None` once the stream has ended.
    pub async fn read(&mut self) -> Option<SocialRequest> {
        loop {
            if let Some(body) = self
                .frames
                .next_frame()
                .expect("client sent an oversized frame")
            {
                return Some(protocol::decode(&body).expect("client sent an undecodable request"));
            }
            let chunk = self.recv.read_chunk(4096, true).await.ok()??;
            self.frames.push(&chunk.bytes);
        }
    }

    pub async fn write(&mut self, event: &SocialEvent) {
        let frame = protocol::encode_frame(event).unwrap();
        let _ = self.send.write_all(&frame).await;
    }
}

impl FakePeer {
    /// Waits until the client opens a social stream.
    pub async fn accept_social(&self) -> Option<FakeSocial> {
        let (send, recv) = self.conn.accept_bi().await.ok()?;
        Some(FakeSocial {
            send,
            recv,
            frames: FrameReader::new(MAX_SOCIAL_FRAME),
        })
    }

    /// The next message, or `None` once the client is gone.
    pub async fn read(&mut self) -> Option<ClientMsg> {
        loop {
            if let Some(body) = self
                .frames
                .next_frame()
                .expect("client sent an oversized frame")
            {
                return Some(protocol::decode(&body).expect("client sent an undecodable message"));
            }
            let chunk = self.recv.read_chunk(4096, true).await.ok()??;
            self.frames.push(&chunk.bytes);
        }
    }

    pub async fn write(&mut self, msg: &ServerMsg) {
        self.write_raw(&protocol::encode_frame(msg).unwrap()).await;
    }

    pub async fn write_raw(&mut self, bytes: &[u8]) {
        // Failure means the client left, which the test notices by itself.
        let _ = self.send.write_all(bytes).await;
    }

    /// Checks the Hello and accepts it. Returns the ticket.
    pub async fn accept_hello(&mut self) -> String {
        let Some(ClientMsg::Hello {
            protocol_version,
            ticket,
        }) = self.read().await
        else {
            panic!("the first message must be Hello");
        };
        assert_eq!(protocol_version, protocol::PROTOCOL_VERSION);
        self.write(&ServerMsg::HelloOk).await;
        ticket
    }

    /// Lets everything written so far arrive, then closes.
    pub async fn close(mut self, code: u32, reason: &str) {
        let _ = self.send.finish();
        let _ = tokio::time::timeout(Duration::from_secs(1), self.send.stopped()).await;
        self.conn.close(code.into(), reason.as_bytes());
    }
}
