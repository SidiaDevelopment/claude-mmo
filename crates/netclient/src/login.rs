//! Login HTTPS API (docs/architecture.md, section 9).

use std::fmt;
use std::sync::Arc;
use std::time::Duration;

use bytes::Bytes;
use http_body_util::{BodyExt, Full, Limited};
use hyper::{header, Request, StatusCode};
use hyper_util::rt::TokioIo;
use rustls::pki_types::ServerName;
use serde::{Deserialize, Serialize};
use tokio::net::TcpStream;
use tokio_rustls::TlsConnector;

use crate::address::{first_success, BadAddress, HostPort};
use crate::{TrustedCa, DEFAULT_TIMEOUT};

const MAX_RESPONSE: usize = 64 * 1024;

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum LoginError {
    #[error("the user name is not allowed")]
    InvalidUsername,
    #[error("the password is not allowed")]
    InvalidPassword,
    #[error("the user name is already taken")]
    UsernameTaken,
    #[error("wrong user name or password")]
    InvalidCredentials,
    #[error("too many attempts, try again later")]
    RateLimited,
    /// Any answer the API contract does not define, for example a 500.
    #[error("the login server answered with status {status}: {body}")]
    UnexpectedAnswer { status: u16, body: String },
    #[error(transparent)]
    BadAddress(#[from] BadAddress),
    /// Includes a certificate that the given CA did not sign, or that is not
    /// valid for the host in the URL.
    #[error("no secure connection to the login server: {0}")]
    Tls(String),
    #[error("cannot reach the login server: {0}")]
    Unreachable(String),
    #[error("the login server did not answer in time")]
    Timeout,
    #[error("the request was interrupted")]
    Interrupted,
}

/// What a successful login returns.
#[derive(Clone, Deserialize)]
pub struct Ticket {
    /// Works once, for `expires_in_secs` seconds.
    pub ticket: String,
    pub gateway_addr: String,
    pub expires_in_secs: u64,
}

/// Does not print the ticket: it is a credential.
impl fmt::Debug for Ticket {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Ticket")
            .field("gateway_addr", &self.gateway_addr)
            .field("expires_in_secs", &self.expires_in_secs)
            .finish_non_exhaustive()
    }
}

#[derive(Serialize)]
struct Credentials<'a> {
    username: &'a str,
    password: &'a str,
}

/// Talks to one login server. Cheap to clone.
#[derive(Clone)]
pub struct LoginClient {
    server: HostPort,
    tls: TlsConnector,
    timeout: Duration,
}

impl LoginClient {
    /// `url` is `https://host[:port]`, without a path.
    pub fn new(ca: &TrustedCa, url: &str) -> Result<Self, LoginError> {
        let bad = |problem| BadAddress {
            address: url.to_owned(),
            problem,
        };
        let authority = url
            .strip_prefix("https://")
            .ok_or_else(|| bad("must start with https://"))?;
        let server = HostPort::parse(authority.strip_suffix('/').unwrap_or(authority), Some(443))
            .map_err(|e| bad(e.problem))?;
        let config = ca
            .client_config(None)
            .map_err(|e| LoginError::Tls(e.to_string()))?;
        Ok(Self {
            server,
            tls: TlsConnector::from(Arc::new(config)),
            timeout: DEFAULT_TIMEOUT,
        })
    }

    pub fn with_timeout(mut self, timeout: Duration) -> Self {
        self.timeout = timeout;
        self
    }

    pub async fn register(&self, username: &str, password: &str) -> Result<(), LoginError> {
        let (status, body) = self
            .post("/v1/register", &Credentials { username, password })
            .await?;
        match status {
            StatusCode::CREATED => Ok(()),
            _ => Err(refusal(status, &body)),
        }
    }

    pub async fn login(&self, username: &str, password: &str) -> Result<Ticket, LoginError> {
        let (status, body) = self
            .post("/v1/login", &Credentials { username, password })
            .await?;
        if status != StatusCode::OK {
            return Err(refusal(status, &body));
        }
        // The body is not quoted in the error: it may contain a ticket.
        serde_json::from_slice(&body).map_err(|e| LoginError::UnexpectedAnswer {
            status: status.as_u16(),
            body: format!("not a valid login answer ({e})"),
        })
    }

    async fn post(
        &self,
        path: &str,
        body: &Credentials<'_>,
    ) -> Result<(StatusCode, Bytes), LoginError> {
        tokio::time::timeout(self.timeout, self.post_inner(path, body))
            .await
            .map_err(|_| LoginError::Timeout)?
    }

    async fn post_inner(
        &self,
        path: &str,
        body: &Credentials<'_>,
    ) -> Result<(StatusCode, Bytes), LoginError> {
        let unreachable = |e: &dyn fmt::Display| LoginError::Unreachable(e.to_string());

        let addrs = self.server.resolve().await.map_err(|e| unreachable(&e))?;
        let tcp = first_success(addrs, TcpStream::connect, |_| false)
            .await
            .ok_or_else(|| unreachable(&"the host has no address"))?
            .map_err(|e| unreachable(&e))?;
        let name = ServerName::try_from(self.server.host.clone())
            .map_err(|e| LoginError::Tls(e.to_string()))?;
        let tls = self.tls.connect(name, tcp).await.map_err(|e| {
            // rustls reports its own errors wrapped in an io::Error.
            match e
                .get_ref()
                .and_then(|inner| inner.downcast_ref::<rustls::Error>())
            {
                Some(tls) => LoginError::Tls(tls.to_string()),
                None => unreachable(&e),
            }
        })?;

        let json = serde_json::to_vec(body).map_err(|e| unreachable(&e))?;
        let host = &self.server.host;
        let host = if host.contains(':') {
            format!("[{host}]")
        } else {
            host.clone()
        };
        let request = Request::post(path)
            .header(header::HOST, format!("{host}:{}", self.server.port))
            .header(header::CONTENT_TYPE, "application/json")
            .header(header::CONNECTION, "close")
            .body(Full::new(Bytes::from(json)))
            .map_err(|e| unreachable(&e))?;
        let (mut sender, connection) = hyper::client::conn::http1::handshake(TokioIo::new(tls))
            .await
            .map_err(|e| unreachable(&e))?;
        // Ends by itself once `sender` and the response are gone.
        tokio::spawn(connection);
        let response = sender
            .send_request(request)
            .await
            .map_err(|e| unreachable(&e))?;
        let status = response.status();
        let body = Limited::new(response.into_body(), MAX_RESPONSE)
            .collect()
            .await
            .map_err(|e| unreachable(&format!("incomplete answer: {e}")))?;
        Ok((status, body.to_bytes()))
    }
}

/// Status and code must both match the contract, so that a server that drifts
/// from it is noticed instead of being interpreted generously.
fn refusal(status: StatusCode, body: &[u8]) -> LoginError {
    #[derive(Deserialize)]
    struct ErrorBody {
        error: String,
    }
    let code = serde_json::from_slice::<ErrorBody>(body)
        .map(|b| b.error)
        .unwrap_or_default();
    match (status.as_u16(), code.as_str()) {
        (400, "invalid_username") => LoginError::InvalidUsername,
        (400, "invalid_password") => LoginError::InvalidPassword,
        (409, "username_taken") => LoginError::UsernameTaken,
        (401, "invalid_credentials") => LoginError::InvalidCredentials,
        (429, "rate_limited") => LoginError::RateLimited,
        (status, _) => {
            let body = String::from_utf8_lossy(body).chars().take(200).collect();
            LoginError::UnexpectedAnswer { status, body }
        }
    }
}
