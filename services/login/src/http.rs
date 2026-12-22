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
use serde::{Deserialize, Serialize};
use sqlx::PgPool;
use uuid::Uuid;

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
    per_ip: RateLimiter,
    per_username: RateLimiter,
}

impl App {
    pub fn new(config: &Config, pool: PgPool, passwords: Passwords) -> Self {
        Self {
            pool,
            passwords,
            gateway_addr: config.public_gateway_addr.clone(),
            ticket_lifetime: config.ticket_lifetime,
            per_ip: RateLimiter::per_minute(config.requests_per_ip_per_minute),
            per_username: RateLimiter::per_minute(config.requests_per_username_per_minute),
        }
    }
}

pub fn router(app: App) -> Router {
    Router::new()
        .route("/v1/register", post(register))
        .route("/v1/login", post(login))
        .route("/healthz", get(|| async { StatusCode::OK }))
        .layer(DefaultBodyLimit::max(MAX_BODY))
        .with_state(Arc::new(app))
}

// No Debug: a password must never end up in a log line.
#[derive(Deserialize)]
struct Credentials {
    username: String,
    password: String,
}

#[derive(Serialize)]
struct LoginReply<'a> {
    ticket: String,
    gateway_addr: &'a str,
    expires_in_secs: u64,
}

enum ApiError {
    InvalidRequest,
    BodyTooLarge,
    InvalidUsername,
    InvalidPassword,
    UsernameTaken,
    InvalidCredentials,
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

/// Applies the rate limits and parses the body. The address is checked before
/// anything else so that a flood costs as little as possible.
fn accept(
    app: &App,
    ip: ClientIp,
    body: Result<Bytes, BytesRejection>,
) -> Result<Credentials, ApiError> {
    let now = Instant::now();
    if !app.per_ip.allow(&ip_key(ip.0), now) {
        return Err(ApiError::RateLimited);
    }
    let body = body.map_err(|e| match e.status() {
        StatusCode::PAYLOAD_TOO_LARGE => ApiError::BodyTooLarge,
        _ => ApiError::InvalidRequest,
    })?;
    let credentials: Credentials =
        serde_json::from_slice(&body).map_err(|_| ApiError::InvalidRequest)?;
    // Only well-formed names are tracked: no account can have another one,
    // and it keeps the limiter's keys short.
    if protocol::is_valid_name(&credentials.username)
        && !app
            .per_username
            .allow(&credentials.username.to_ascii_lowercase(), now)
    {
        return Err(ApiError::RateLimited);
    }
    Ok(credentials)
}

async fn register(
    State(app): State<Arc<App>>,
    Extension(ip): Extension<ClientIp>,
    body: Result<Bytes, BytesRejection>,
) -> Result<Response, ApiError> {
    let Credentials { username, password } = accept(&app, ip, body)?;
    if !protocol::is_valid_name(&username) {
        return Err(ApiError::InvalidUsername);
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
    let Credentials { username, password } = accept(&app, ip, body)?;
    let account: Option<(Uuid, String)> = if protocol::is_valid_name(&username) {
        sqlx::query_as("SELECT id, password_hash FROM accounts WHERE username_lower = lower($1)")
            .bind(&username)
            .fetch_optional(&app.pool)
            .await?
    } else {
        None
    };
    let (account, hash) = account.unzip();
    // Without an account this verifies against a dummy hash, so the response
    // time does not reveal which usernames exist.
    let correct = app.passwords.verify(password, hash).await?;
    let account = account
        .filter(|_| correct)
        .ok_or(ApiError::InvalidCredentials)?;

    let ticket = tickets::issue(&app.pool, account, app.ticket_lifetime)
        .await
        .map_err(|e| {
            tracing::error!("cannot issue a ticket: {e}");
            ApiError::Unavailable
        })?;
    tracing::info!(%account, "logged in");
    let reply = LoginReply {
        ticket,
        gateway_addr: &app.gateway_addr,
        expires_in_secs: app.ticket_lifetime.as_secs(),
    };
    Ok(Json(reply).into_response())
}
