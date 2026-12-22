//! The only trust root: a CA file chosen by the caller.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use rustls::pki_types::{pem::PemObject, CertificateDer};
use rustls::{ClientConfig, RootCertStore};

#[derive(Debug, Clone, thiserror::Error)]
pub enum CaError {
    #[error("cannot load the CA file {path}: {reason}")]
    File { path: PathBuf, reason: String },
    #[error("invalid CA certificate: {0}")]
    Invalid(String),
}

/// The certificate authority whose servers are trusted; nothing else is.
#[derive(Clone)]
pub struct TrustedCa {
    roots: Arc<RootCertStore>,
}

impl TrustedCa {
    pub fn from_file(path: impl AsRef<Path>) -> Result<Self, CaError> {
        let path = path.as_ref();
        let file_error = |reason: String| CaError::File {
            path: path.to_owned(),
            reason,
        };
        let pem = std::fs::read(path).map_err(|e| file_error(e.to_string()))?;
        Self::from_pem(&pem).map_err(|e| file_error(e.to_string()))
    }

    pub fn from_pem(pem: &[u8]) -> Result<Self, CaError> {
        let mut roots = RootCertStore::empty();
        for cert in CertificateDer::pem_slice_iter(pem) {
            let cert = cert.map_err(|e| CaError::Invalid(e.to_string()))?;
            roots
                .add(cert)
                .map_err(|e| CaError::Invalid(e.to_string()))?;
        }
        if roots.is_empty() {
            return Err(CaError::Invalid("no certificate found".into()));
        }
        Ok(Self {
            roots: Arc::new(roots),
        })
    }

    pub(crate) fn client_config(&self, alpn: Option<&[u8]>) -> Result<ClientConfig, rustls::Error> {
        // The provider is named explicitly so that nothing depends on (or
        // changes) process-wide state. rustls deprecates ring only because it
        // lacks post-quantum key exchange; the workspace uses ring because the
        // alternative needs a C toolchain with CMake/NASM.
        #[allow(deprecated)]
        let provider = Arc::new(rustls::crypto::ring::default_provider());
        let mut config = ClientConfig::builder_with_provider(provider)
            .with_safe_default_protocol_versions()?
            .with_root_certificates(self.roots.clone())
            .with_no_client_auth();
        config.alpn_protocols = alpn.map(<[u8]>::to_vec).into_iter().collect();
        Ok(config)
    }
}
