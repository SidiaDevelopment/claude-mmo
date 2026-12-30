//! The public HTTP API (architecture section 9).

use std::sync::Arc;
use std::time::Instant;

use axum::body::Bytes;
use axum::extract::rejection::BytesRejection;
use axum::extract::{DefaultBodyLimit, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Extension, Json, Router};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use sqlx::PgPool;
use uuid::Uuid;

use crate::keys;
use crate::login_limits::LoginLimits;
use crate::password::{Overloaded, Passwords};
use crate::rate_limit::{ip_key, RateLimiter};
use crate::tickets;
use crate::tls::ClientIp;
use crate::Config;

const MAX_BODY: usize = 4096;

pub struct App {
    pool: PgPool,
    passwords: Passwords,
    gateway_addr: String,
    ticket_lifetime: std::time::Duration,
    key_lifetime: std::time::Duration,
    per_ip: RateLimiter,
    registrations: RateLimiter,
    logins: LoginLimits,
}

impl App {
    pub fn new(config: &Config, pool: PgPool, passwords: Passwords) -> Self {
        Self {
            pool,
            passwords,
            gateway_addr: config.public_gateway_addr.clone(),
            ticket_lifetime: config.ticket_lifetime,
            key_lifetime: config.key_lifetime,
            per_ip: RateLimiter::per_minute(
                config.requests_per_ip_per_minute,
                config.max_tracked_keys,
            ),
            registrations: RateLimiter::per_minute(
                config.registrations_per_username_per_minute,
                config.max_tracked_keys,
            ),
            logins: LoginLimits::new(
                config.failed_logins_per_source_per_minute,
                config.failed_logins_per_username_per_minute,
                config.max_tracked_keys,
            ),
        }
    }
}

pub fn router(app: App) -> Router {
    Router::new()
        .route("/v1/register", post(register))
        .route("/v1/login", post(login))
        .route("/v1/login/key", post(login_with_key))
        .route("/v1/logout", post(logout))
        .route("/healthz", get(|| async { StatusCode::OK }))
        .layer(DefaultBodyLimit::max(MAX_BODY))
        .with_state(Arc::new(app))
}

// No Debug: a password must never end up in a log line.
#[derive(Deserialize)]
struct Credentials {
    username: String,
    password: String,
    /// Asks a login for a key to stay logged in with.
    #[serde(default)]
    stay: bool,
}

// No Debug: it is worth as much as a password.
#[derive(Deserialize)]
struct Key {
    key: String,
}

#[derive(Serialize)]
struct LoginReply<'a> {
    ticket: String,
    gateway_addr: &'a str,
    expires_in_secs: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    key: Option<String>,
}

enum ApiError {
    InvalidRequest,
    BodyTooLarge,
    InvalidUsername,
    InvalidPassword,
    UsernameTaken,
    InvalidCredentials,
    InvalidKey,
    RateLimited,
    Unavailable,
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        let (status, code) = match self {
            Self::InvalidRequest => (StatusCode::BAD_REQUEST, "invalid_request"),
            Self::BodyTooLarge => (StatusCode::PAYLOAD_TOO_LARGE, "body_too_large"),
            Self::InvalidUsername => (StatusCode::BAD_REQUEST, "invalid_username"),
            Self::InvalidPassword => (StatusCode::BAD_REQUEST, "invalid_password"),
            Self::UsernameTaken => (StatusCode::CONFLICT, "username_taken"),
            Self::InvalidCredentials => (StatusCode::UNAUTHORIZED, "invalid_credentials"),
            Self::InvalidKey => (StatusCode::UNAUTHORIZED, "invalid_key"),
            Self::RateLimited => (StatusCode::TOO_MANY_REQUESTS, "rate_limited"),
            Self::Unavailable => (StatusCode::SERVICE_UNAVAILABLE, "unavailable"),
        };
        (status, Json(serde_json::json!({ "error": code }))).into_response()
    }
}

impl From<sqlx::Error> for ApiError {
    fn from(e: sqlx::Error) -> Self {
        tracing::error!("database request failed: {e}");
        Self::Unavailable
    }
}

impl From<Overloaded> for ApiError {
    fn from(_: Overloaded) -> Self {
        tracing::warn!("password hashing is overloaded");
        Self::Unavailable
    }
}

/// Applies the limit per address and parses the body. The address is checked
/// before anything else so that a flood costs as little as possible.
fn accept<T: DeserializeOwned>(
    app: &App,
    ip: ClientIp,
    body: Result<Bytes, BytesRejection>,
) -> Result<T, ApiError> {
    if !app.per_ip.allow(&ip_key(ip.0), Instant::now()) {
        return Err(ApiError::RateLimited);
    }
    let body = body.map_err(|e| match e.status() {
        StatusCode::PAYLOAD_TOO_LARGE => ApiError::BodyTooLarge,
        _ => ApiError::InvalidRequest,
    })?;
    serde_json::from_slice(&body).map_err(|_| ApiError::InvalidRequest)
}

async fn register(
    State(app): State<Arc<App>>,
    Extension(ip): Extension<ClientIp>,
    body: Result<Bytes, BytesRejection>,
) -> Result<Response, ApiError> {
    let Credentials {
        username, password, ..
    } = accept(&app, ip, body)?;
    if !protocol::is_valid_name(&username) {
        return Err(ApiError::InvalidUsername);
    }
    if !app
        .registrations
        .allow(&username.to_ascii_lowercase(), Instant::now())
    {
        return Err(ApiError::RateLimited);
    }
    if !(8..=128).contains(&password.chars().count()) {
        return Err(ApiError::InvalidPassword);
    }
    // Saves the expensive hash for names that are obviously taken; the UNIQUE
    // constraint below decides for real.
    let taken: bool = sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM accounts WHERE username_lower = lower($1))",
    )
    .bind(&username)
    .fetch_one(&app.pool)
    .await?;
    if taken {
        return Err(ApiError::UsernameTaken);
    }
    let hash = app.passwords.hash(password).await?;
    let inserted: Option<Uuid> = sqlx::query_scalar(
        "INSERT INTO accounts (username, password_hash) VALUES ($1, $2) \
         ON CONFLICT ON CONSTRAINT accounts_username_unique DO NOTHING RETURNING id",
    )
    .bind(&username)
    .bind(&hash)
    .fetch_optional(&app.pool)
    .await?;
    let account = inserted.ok_or(ApiError::UsernameTaken)?;
    tracing::info!(%account, "account registered");
    Ok((StatusCode::CREATED, Json(serde_json::json!({}))).into_response())
}

async fn login(
    State(app): State<Arc<App>>,
    Extension(ip): Extension<ClientIp>,
    body: Result<Bytes, BytesRejection>,
) -> Result<Response, ApiError> {
    let Credentials {
        username,
        password,
        stay,
    } = accept(&app, ip, body)?;
    if !protocol::is_valid_name(&username) {
        // No account can have such a name, so there is nothing to protect
        // and nothing to keep in the limiter's tables. Takes the usual time.
        app.passwords.verify(password, None).await?;
        return Err(ApiError::InvalidCredentials);
    }
    let attempt = app
        .logins
        .begin(&username, ip.0, Instant::now())
        .ok_or(ApiError::RateLimited)?;
    let account = match check_password(&app, &username, password).await {
        Ok(Some(account)) => {
            app.logins.succeeded(attempt, Instant::now());
            account
        }
        Ok(None) => return Err(ApiError::InvalidCredentials),
        Err(e) => {
            app.logins.undecided(attempt);
            return Err(e);
        }
    };

    let key = if stay {
        let key = keys::issue(&app.pool, account, app.key_lifetime).await;
        Some(key.map_err(cannot_issue)?)
    } else {
        None
    };
    tracing::info!(%account, stay, "logged in");
    let_in(&app, account, key).await
}

/// Without a limit per account: a key cannot be guessed.
async fn login_with_key(
    State(app): State<Arc<App>>,
    Extension(ip): Extension<ClientIp>,
    body: Result<Bytes, BytesRejection>,
) -> Result<Response, ApiError> {
    let Key { key } = accept(&app, ip, body)?;
    let account = keys::renew(&app.pool, &key, app.key_lifetime)
        .await?
        .ok_or(ApiError::InvalidKey)?;
    tracing::info!(%account, "logged in with a key");
    let_in(&app, account, None).await
}

/// Ends a key. The answer does not tell whether there was one.
async fn logout(
    State(app): State<Arc<App>>,
    Extension(ip): Extension<ClientIp>,
    body: Result<Bytes, BytesRejection>,
) -> Result<Response, ApiError> {
    let Key { key } = accept(&app, ip, body)?;
    keys::revoke(&app.pool, &key).await?;
    Ok(Json(serde_json::json!({})).into_response())
}

fn cannot_issue(e: anyhow::Error) -> ApiError {
    tracing::error!("cannot issue a ticket or key: {e}");
    ApiError::Unavailable
}

async fn let_in(app: &App, account: Uuid, key: Option<String>) -> Result<Response, ApiError> {
    let ticket = tickets::issue(&app.pool, account, app.ticket_lifetime)
        .await
        .map_err(cannot_issue)?;
    let reply = LoginReply {
        ticket,
        gateway_addr: &app.gateway_addr,
        expires_in_secs: app.ticket_lifetime.as_secs(),
        key,
    };
    Ok(Json(reply).into_response())
}

/// The account, if it exists and the password is correct.
async fn check_password(
    app: &App,
    username: &str,
    password: String,
) -> Result<Option<Uuid>, ApiError> {
    let account: Option<(Uuid, String)> =
        sqlx::query_as("SELECT id, password_hash FROM accounts WHERE username_lower = lower($1)")
            .bind(username)
            .fetch_optional(&app.pool)
            .await?;
    let (account, hash) = account.unzip();
    // Without an account this verifies against a dummy hash, so the response
    // time does not reveal which usernames exist.
    let correct = app.passwords.verify(password, hash).await?;
    Ok(account.filter(|_| correct))
}
