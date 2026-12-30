//! QUIC server settings: TLS, ALPN and per-connection resource limits.

use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use anyhow::Context;
use quinn::crypto::rustls::QuicServerConfig;
use quinn::{IdleTimeout, ServerConfig, TransportConfig, VarInt};
use rustls::pki_types::pem::PemObject;
use rustls::pki_types::{CertificateDer, PrivateKeyDer};

/// A silent peer is considered gone after this long.
const IDLE_TIMEOUT: VarInt = VarInt::from_u32(15_000);
const KEEP_ALIVE: Duration = Duration::from_secs(5);

pub fn server_config(cert: &Path, key: &Path) -> anyhow::Result<ServerConfig> {
    let certs = CertificateDer::pem_file_iter(cert)
        .and_then(|certs| certs.collect::<Result<Vec<_>, _>>())
        .with_context(|| format!("cannot read TLS certificate {}", cert.display()))?;
    let key = PrivateKeyDer::from_pem_file(key)
        .with_context(|| format!("cannot read TLS key {}", key.display()))?;
    let mut tls = rustls::ServerConfig::builder_with_provider(Arc::new(crypto_provider()))
        .with_protocol_versions(&[&rustls::version::TLS13])?
        .with_no_client_auth()
        .with_single_cert(certs, key)
        .context("TLS certificate and key do not fit together")?;
    tls.alpn_protocols = vec![protocol::ALPN.to_vec()];

    let mut transport = TransportConfig::default();
    transport
        // The gameplay stream and the social stream.
        .max_concurrent_bidi_streams(VarInt::from_u32(2))
        .max_concurrent_uni_streams(VarInt::from_u32(0))
        // Bounds what a client can make the gateway buffer.
        .stream_receive_window(VarInt::from_u32(32 * 1024))
        .receive_window(VarInt::from_u32(64 * 1024))
        .datagram_receive_buffer_size(Some(32 * 1024))
        // When this is full, quinn drops the oldest datagrams, which is what
        // outdated positions deserve. Small, so that a slow line gets new ones: they go
        // out before what happens in a fight. A few updates of a crowd fit.
        .datagram_send_buffer_size(16 * 1024)
        .max_idle_timeout(Some(IdleTimeout::from(IDLE_TIMEOUT)))
        .keep_alive_interval(Some(KEEP_ALIVE));

    let mut server = ServerConfig::with_crypto(Arc::new(QuicServerConfig::try_from(tls)?));
    server.transport_config(Arc::new(transport));
    Ok(server)
}

/// Named explicitly because the process default is ambiguous as soon as some
/// dependency enables a second one. rustls marks `ring` as deprecated only
/// because it lacks post-quantum key exchange; it is the workspace's choice.
#[allow(deprecated)]
fn crypto_provider() -> rustls::crypto::CryptoProvider {
    rustls::crypto::ring::default_provider()
}
