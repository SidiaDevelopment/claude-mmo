//! Tests of the login service over real sockets and a real database.

#[path = "support/https.rs"]
mod https;

use std::net::SocketAddr;
use std::time::Duration;

use https::{post, repo_file, request};
use login_service::{Config, Login};
use rpc::login::login_internal_client::LoginInternalClient;
use rpc::login::{RedeemTicketReply, RedeemTicketRequest};
use serde_json::json;
use sqlx::PgPool;
use svc_common::AttachSecret;
use tokio::sync::oneshot;
use tonic::{Code, Status};

const SECRET: &str = "test-secret-0123456789";

struct Server {
    https: SocketAddr,
    grpc: String,
    stop: oneshot::Sender<()>,
    task: tokio::task::JoinHandle<anyhow::Result<()>>,
}

fn config() -> Config {
    let any = SocketAddr::from(([127, 0, 0, 1], 0));
    Config {
        https_addr: any,
        grpc_addr: any,
        tls_cert_path: repo_file("certs/server.pem"),
        tls_key_path: repo_file("certs/server.key"),
        public_gateway_addr: "localhost:4433".into(),
        internal_secret: SECRET.into(),
        ticket_lifetime: Duration::from_secs(30),
        ticket_cleanup_interval: Duration::from_secs(30),
        requests_per_ip_per_minute: 1000,
        requests_per_username_per_minute: 1000,
    }
}

async fn start(config: Config, pool: PgPool) -> Server {
    let login = Login::bind(config, pool).await.unwrap();
    let https = login.https_addr().unwrap();
    let grpc = format!("http://{}", login.grpc_addr().unwrap());
    let (stop, stopped) = oneshot::channel::<()>();
    let task = tokio::spawn(login.run(async {
        let _ = stopped.await;
    }));
    Server {
        https,
        grpc,
        stop,
        task,
    }
}

impl Server {
    async fn register(&self, username: &str, password: &str) -> (u16, serde_json::Value) {
        post(
            self.https,
            "/v1/register",
            json!({ "username": username, "password": password }),
        )
        .await
    }
    async fn login(&self, username: &str, password: &str) -> (u16, serde_json::Value) {
        post(
            self.https,
            "/v1/login",
            json!({ "username": username, "password": password }),
        )
        .await
    }
    async fn ticket(&self, username: &str, password: &str) -> String {
        let (status, body) = self.login(username, password).await;
        assert_eq!(status, 200, "{body}");
        body["ticket"].as_str().unwrap().to_owned()
    }
    async fn redeem(&self, ticket: &str) -> Result<RedeemTicketReply, Status> {
        let channel = svc_common::lazy_channel(&self.grpc).unwrap();
        LoginInternalClient::with_interceptor(channel, AttachSecret::new(SECRET).unwrap())
            .redeem_ticket(RedeemTicketRequest {
                ticket: ticket.into(),
            })
            .await
            .map(|r| r.into_inner())
    }
}

fn error(code: &str) -> serde_json::Value {
    json!({ "error": code })
}

#[sqlx::test(migrations = "../../migrations")]
async fn register_login_and_redeem_once(pool: PgPool) {
    let server = start(config(), pool.clone()).await;
    assert_eq!(
        server.register("Alice", "password1").await,
        (201, json!({}))
    );
    let (status, body) = server.login("alice", "password1").await;
    assert_eq!(status, 200, "names are case-insensitive: {body}");
    assert_eq!(body["gateway_addr"], "localhost:4433");
    assert_eq!(body["expires_in_secs"], 30);
    let ticket = body["ticket"].as_str().unwrap();
    assert_eq!(ticket.len(), 43);

    let account: uuid::Uuid = sqlx::query_scalar("SELECT id FROM accounts")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(
        server.redeem(ticket).await.unwrap().account_id,
        account.to_string()
    );
    assert_eq!(
        server.redeem(ticket).await.unwrap_err().code(),
        Code::NotFound
    );

    let hash: String = sqlx::query_scalar("SELECT password_hash FROM accounts")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert!(hash.starts_with("$argon2id$"));
}

#[sqlx::test(migrations = "../../migrations")]
async fn duplicate_username_is_refused(pool: PgPool) {
    let server = start(config(), pool.clone()).await;
    assert_eq!(server.register("Bob", "password1").await.0, 201);
    assert_eq!(
        server.register("bOB", "password2").await,
        (409, error("username_taken"))
    );
    // The race: both pass the first check, the constraint decides.
    let results = tokio::join!(
        server.register("Carol", "password1"),
        server.register("carol", "password1"),
        server.register("CAROL", "password1"),
    );
    let mut codes = [results.0 .0, results.1 .0, results.2 .0];
    codes.sort_unstable();
    assert_eq!(codes, [201, 409, 409]);
}

#[sqlx::test(migrations = "../../migrations")]
async fn wrong_password_and_unknown_user_look_the_same(pool: PgPool) {
    let server = start(config(), pool.clone()).await;
    server.register("Alice", "password1").await;
    let expected = (401, error("invalid_credentials"));
    assert_eq!(server.login("Alice", "password2").await, expected);
    assert_eq!(server.login("Nobody", "password1").await, expected);
    assert_eq!(server.login("no such name!\0", "password1").await, expected);

    // Same time too. Minimum of several runs, generous margin.
    let mut fastest = [Duration::MAX; 2];
    for _ in 0..5 {
        for (i, name) in ["Alice", "Nobody"].into_iter().enumerate() {
            let t = std::time::Instant::now();
            server.login(name, "password2").await;
            fastest[i] = fastest[i].min(t.elapsed());
        }
    }
    let ratio = fastest[0].as_secs_f64() / fastest[1].as_secs_f64();
    assert!((0.5..2.0).contains(&ratio), "{fastest:?}");
}

#[sqlx::test(migrations = "../../migrations")]
async fn invalid_input_is_refused(pool: PgPool) {
    let server = start(config(), pool.clone()).await;
    for name in [
        "",
        "ab",
        "abcdefghijklmnopq",
        "1abc",
        "with space",
        "söder",
        "a'; --",
    ] {
        assert_eq!(
            server.register(name, "password1").await,
            (400, error("invalid_username")),
            "{name:?}"
        );
    }
    for password in ["", "short12", &"x".repeat(129)] {
        assert_eq!(
            server.register("Alice", password).await,
            (400, error("invalid_password")),
            "{password:?}"
        );
    }
    assert_eq!(
        server.register("Alice", &"ä".repeat(128)).await.0,
        201,
        "length counts characters"
    );

    let raw = |body: &'static [u8]| request(server.https, "POST", "/v1/login", body);
    for body in [
        &b""[..],
        b"{",
        b"[]",
        b"{\"username\":\"Alice\"}",
        b"{\"username\":1,\"password\":2}",
        b"\xff\xfe",
    ] {
        assert_eq!(raw(body).await.0, 400);
    }
    let big = json!({ "username": "Alice", "password": "x".repeat(5000) }).to_string();
    assert_eq!(
        request(server.https, "POST", "/v1/login", big.as_bytes())
            .await
            .0,
        413
    );
    assert_eq!(request(server.https, "GET", "/v1/login", b"").await.0, 405);
    assert_eq!(request(server.https, "GET", "/healthz", b"").await.0, 200);
}

#[sqlx::test(migrations = "../../migrations")]
async fn rate_limits_per_username_and_per_address(pool: PgPool) {
    let limits = Config {
        requests_per_username_per_minute: 3,
        requests_per_ip_per_minute: 10,
        ..config()
    };
    let server = start(limits, pool.clone()).await;
    for _ in 0..3 {
        assert_eq!(server.login("Alice", "password1").await.0, 401);
    }
    assert_eq!(
        server.login("ALICE", "password1").await,
        (429, error("rate_limited"))
    );
    assert_eq!(
        server.login("Bob", "password1").await.0,
        401,
        "another name is still allowed"
    );
    // 5 requests so far; the address limit is 10.
    for i in 0..5 {
        assert_eq!(server.login(&format!("Name{i}"), "password1").await.0, 401);
    }
    assert_eq!(
        server.login("Fresh", "password1").await,
        (429, error("rate_limited"))
    );
    assert_eq!(
        server.register("Fresh", "password1").await,
        (429, error("rate_limited"))
    );
}

#[sqlx::test(migrations = "../../migrations")]
async fn expired_ticket_is_refused_and_cleaned_up(pool: PgPool) {
    let short = Config {
        ticket_lifetime: Duration::from_millis(300),
        ticket_cleanup_interval: Duration::from_millis(1500),
        ..config()
    };
    let server = start(short, pool.clone()).await;
    server.register("Alice", "password1").await;
    let ticket = server.ticket("Alice", "password1").await;
    tokio::time::sleep(Duration::from_millis(400)).await;
    assert_eq!(
        server.redeem(&ticket).await.unwrap_err().code(),
        Code::NotFound
    );

    let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
    loop {
        let left: i64 = sqlx::query_scalar("SELECT count(*) FROM session_tickets")
            .fetch_one(&pool)
            .await
            .unwrap();
        if left == 0 {
            break;
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "expired ticket was never removed"
        );
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
}

#[sqlx::test(migrations = "../../migrations")]
async fn concurrent_redeems_have_one_winner(pool: PgPool) {
    let server = start(config(), pool.clone()).await;
    server.register("Alice", "password1").await;
    for _ in 0..10 {
        let ticket = server.ticket("Alice", "password1").await;
        let (a, b, c) = tokio::join!(
            server.redeem(&ticket),
            server.redeem(&ticket),
            server.redeem(&ticket)
        );
        let wins = [&a, &b, &c].iter().filter(|r| r.is_ok()).count();
        assert_eq!(wins, 1, "{a:?} {b:?} {c:?}");
    }
}

#[sqlx::test(migrations = "../../migrations")]
async fn malformed_tickets_are_not_found(pool: PgPool) {
    let server = start(config(), pool.clone()).await;
    for ticket in [
        "",
        "x",
        &"A".repeat(43),
        &"!".repeat(43),
        &"A".repeat(100_000),
    ] {
        assert_eq!(
            server.redeem(ticket).await.unwrap_err().code(),
            Code::NotFound
        );
    }
}

#[sqlx::test(migrations = "../../migrations")]
async fn internal_api_needs_the_secret_but_health_does_not(pool: PgPool) {
    let server = start(config(), pool.clone()).await;
    let request = || RedeemTicketRequest {
        ticket: "A".repeat(43),
    };
    let channel = svc_common::lazy_channel(&server.grpc).unwrap();
    let without = LoginInternalClient::new(channel.clone())
        .redeem_ticket(request())
        .await;
    assert_eq!(without.unwrap_err().code(), Code::Unauthenticated);
    let wrong = LoginInternalClient::with_interceptor(
        channel,
        AttachSecret::new("wrong-secret-0123456789").unwrap(),
    )
    .redeem_ticket(request())
    .await;
    assert_eq!(wrong.unwrap_err().code(), Code::Unauthenticated);
    assert!(svc_common::check_health(&server.grpc).await);
}

#[sqlx::test(migrations = "../../migrations")]
async fn stalled_connections_do_not_block_others_and_shutdown_finishes(pool: PgPool) {
    let server = start(config(), pool.clone()).await;
    let mut stalled = Vec::new();
    for _ in 0..50 {
        stalled.push(tokio::net::TcpStream::connect(server.https).await.unwrap());
    }
    assert_eq!(server.register("Alice", "password1").await.0, 201);
    server.stop.send(()).unwrap();
    let result = tokio::time::timeout(Duration::from_secs(10), server.task).await;
    result.expect("shutdown must not hang").unwrap().unwrap();
}

#[tokio::test]
async fn database_down_answers_unavailable() {
    let pool = login_service::connect_pool("postgres://nobody:x@127.0.0.1:1/none").unwrap();
    let server = start(config(), pool).await;
    assert_eq!(
        server.login("Alice", "password1").await,
        (503, error("unavailable"))
    );
    assert_eq!(
        server.redeem(&"A".repeat(43)).await.unwrap_err().code(),
        Code::Unavailable
    );
    assert!(svc_common::check_health(&server.grpc).await);
}
