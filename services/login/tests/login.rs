//! Tests of the login service over real sockets and a real database.

#[path = "support/https.rs"]
mod https;

use std::net::SocketAddr;
use std::time::Duration;

use https::{post, repo_file, request, request_from};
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
        key_lifetime: Duration::from_secs(3600),
        ticket_cleanup_interval: Duration::from_secs(30),
        requests_per_ip_per_minute: 1000,
        registrations_per_username_per_minute: 1000,
        failed_logins_per_source_per_minute: 1000,
        failed_logins_per_username_per_minute: 10_000,
        max_tracked_keys: 10_000,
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
    /// Status code of a login from another client address, 127.0.0.`host`.
    async fn login_from(&self, host: u8, username: &str, password: &str) -> u16 {
        let body = json!({ "username": username, "password": password }).to_string();
        let source = [127, 0, 0, host];
        request_from(source, self.https, "POST", "/v1/login", body.as_bytes())
            .await
            .0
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

/// The limits as shipped.
fn default_limits() -> Config {
    Config {
        requests_per_ip_per_minute: 60,
        registrations_per_username_per_minute: 10,
        failed_logins_per_source_per_minute: 10,
        failed_logins_per_username_per_minute: 100,
        ..config()
    }
}

/// Asserts that `count` is `budget`, plus what trickled in since `start`.
fn assert_budget(count: usize, budget: usize, start: std::time::Instant) {
    let refill = start.elapsed().as_secs_f64() * budget as f64 / 60.0;
    let most = budget + refill.ceil() as usize;
    assert!(
        (budget..=most).contains(&count),
        "{count} attempts passed, expected {budget}..={most}"
    );
}

#[sqlx::test(migrations = "../../migrations")]
async fn wrong_passwords_do_not_lock_the_owner_out(pool: PgPool) {
    let server = start(default_limits(), pool.clone()).await;
    // The reported attack: register, 9 wrong passwords, then the owner. It
    // works even from one address.
    server.register("Alice", "password1").await;
    for _ in 0..9 {
        assert_eq!(server.login("Alice", "wrong password").await.0, 401);
    }
    assert_eq!(server.login("Alice", "password1").await.0, 200);

    // An attacker elsewhere who never stops. The owner has not logged in
    // from this address (127.0.0.3) before.
    server.register("Bob", "password1").await;
    let start = std::time::Instant::now();
    let mut checked = 0;
    for _ in 0..55 {
        match server.login_from(2, "Bob", "wrong password").await {
            401 => checked += 1,
            code => assert_eq!(code, 429),
        }
    }
    assert_budget(checked, 10, start);
    assert_eq!(server.login_from(3, "Bob", "password1").await, 200);
    assert_eq!(server.login_from(3, "bob", "password1").await, 200);
}

#[sqlx::test(migrations = "../../migrations")]
async fn guessing_from_one_address_is_cut_off(pool: PgPool) {
    let server = start(default_limits(), pool.clone()).await;
    server.register("Alice", "password1").await;
    // All at once, so none can wait for the outcome of another. An unknown
    // name is limited just the same, or the limit would tell them apart.
    for name in ["Alice", "Nobody"] {
        let host = name.len() as u8;
        let start = std::time::Instant::now();
        let guess = || server.login_from(host, name, "wrong password");
        let codes = tokio::join!(
            async { [guess().await, guess().await, guess().await, guess().await] },
            async { [guess().await, guess().await, guess().await, guess().await] },
            async { [guess().await, guess().await, guess().await, guess().await] },
            async { [guess().await, guess().await, guess().await, guess().await] },
            async { [guess().await, guess().await, guess().await, guess().await] },
            async { [guess().await, guess().await, guess().await, guess().await] },
        );
        let codes = [codes.0, codes.1, codes.2, codes.3, codes.4, codes.5].concat();
        assert!(codes.iter().all(|c| [401, 429].contains(c)), "{codes:?}");
        assert_budget(codes.iter().filter(|c| **c == 401).count(), 10, start);
    }
}

#[sqlx::test(migrations = "../../migrations")]
async fn a_right_guess_is_not_revealed_once_cut_off(pool: PgPool) {
    let limits = Config {
        failed_logins_per_source_per_minute: 2,
        ..config()
    };
    let server = start(limits, pool.clone()).await;
    server.register("Alice", "password1").await;
    for _ in 0..2 {
        assert_eq!(server.login("Alice", "wrong password").await.0, 401);
    }
    let refused = (429, error("rate_limited"));
    assert_eq!(server.login("Alice", "wrong password").await, refused);
    assert_eq!(server.login("ALICE", "password1").await, refused);
}

#[sqlx::test(migrations = "../../migrations")]
async fn guessing_from_many_addresses_is_slowed(pool: PgPool) {
    let limits = Config {
        failed_logins_per_source_per_minute: 5,
        failed_logins_per_username_per_minute: 30,
        ..config()
    };
    let server = start(limits, pool.clone()).await;
    server.register("Alice", "password1").await;
    assert_eq!(server.login_from(1, "Alice", "password1").await, 200);
    let start = std::time::Instant::now();
    let mut checked = 0;
    // 100 guesses from 20 addresses, each within its own budget.
    for round in 0..5 {
        for host in 10..30 {
            match server.login_from(host, "Alice", "wrong password").await {
                401 => checked += 1,
                code => assert_eq!(code, 429, "round {round}"),
            }
        }
    }
    assert_budget(checked, 30, start);
    // The owner still gets in where they have logged in before.
    assert_eq!(server.login_from(1, "Alice", "password1").await, 200);
    // From then on, 30 per minute: one every 2 seconds.
    let mut later = 0;
    while start.elapsed() < Duration::from_secs(12) {
        for host in 30..40 {
            later += usize::from(server.login_from(host, "Alice", "wrong").await == 401);
        }
    }
    assert!(later >= 3);
    assert_budget(checked + later, 30, start);
}

#[sqlx::test(migrations = "../../migrations")]
async fn successful_logins_are_not_counted(pool: PgPool) {
    let server = start(default_limits(), pool.clone()).await;
    server.register("Alice", "password1").await;
    for _ in 0..30 {
        assert_eq!(server.login("Alice", "password1").await.0, 200);
    }
}

#[sqlx::test(migrations = "../../migrations")]
async fn per_address_limit_covers_every_request(pool: PgPool) {
    let limits = Config {
        requests_per_ip_per_minute: 10,
        ..default_limits()
    };
    let server = start(limits, pool.clone()).await;
    server.register("Alice", "password1").await;
    for i in 0..4 {
        assert_eq!(server.login("Alice", "password1").await.0, 200);
        assert_eq!(server.login(&format!("Name{i}"), "password1").await.0, 401);
    }
    assert_eq!(server.login("not a name", "password1").await.0, 401);
    let refused = (429, error("rate_limited"));
    assert_eq!(server.login("Alice", "password1").await, refused);
    assert_eq!(server.register("Fresh", "password1").await, refused);
    assert_eq!(server.login_from(2, "Alice", "password1").await, 200);
}

#[sqlx::test(migrations = "../../migrations")]
async fn registration_limit_per_username(pool: PgPool) {
    let server = start(default_limits(), pool.clone()).await;
    assert_eq!(server.register("Alice", "password1").await.0, 201);
    for _ in 0..9 {
        assert_eq!(server.register("alice", "password1").await.0, 409);
    }
    let refused = (429, error("rate_limited"));
    assert_eq!(server.register("ALICE", "password1").await, refused);
    assert_eq!(server.register("Bob", "password1").await.0, 201);
    // Nor can registration attempts lock the owner out of logging in.
    assert_eq!(server.login("Alice", "password1").await.0, 200);
}

/// The tables hold 20 entries here. Inventing names must neither lock
/// others out nor make the server forget who is being guessed.
#[sqlx::test(migrations = "../../migrations")]
async fn invented_names_do_not_disturb_the_limits(pool: PgPool) {
    let limits = Config {
        failed_logins_per_source_per_minute: 3,
        max_tracked_keys: 20,
        ..config()
    };
    let server = start(limits, pool.clone()).await;
    server.register("Alice", "password1").await;
    for _ in 0..3 {
        assert_eq!(server.login_from(2, "Alice", "wrong").await, 401);
    }
    let started = std::time::Instant::now();
    for i in 0..100 {
        assert_eq!(server.login_from(2, &format!("Fake{i}"), "x").await, 401);
    }
    assert_eq!(server.login_from(3, "Alice", "password1").await, 200);
    assert!(
        started.elapsed() < Duration::from_secs(20),
        "too slow to tell"
    );
    assert_eq!(server.login_from(2, "Alice", "wrong").await, 429);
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
    let limits = Config {
        failed_logins_per_source_per_minute: 1,
        ..config()
    };
    let server = start(limits, pool).await;
    // Twice: an attempt that could not be checked is not a wrong password.
    for _ in 0..2 {
        assert_eq!(
            server.login("Alice", "password1").await,
            (503, error("unavailable"))
        );
    }
    assert_eq!(
        server.redeem(&"A".repeat(43)).await.unwrap_err().code(),
        Code::Unavailable
    );
    assert!(svc_common::check_health(&server.grpc).await);
}

impl Server {
    async fn stay(&self, username: &str, password: &str) -> String {
        let body = json!({ "username": username, "password": password, "stay": true });
        let (status, body) = post(self.https, "/v1/login", body).await;
        assert_eq!(status, 200, "{body}");
        body["key"].as_str().unwrap().to_owned()
    }
    async fn login_with(&self, key: &str) -> (u16, serde_json::Value) {
        post(self.https, "/v1/login/key", json!({ "key": key })).await
    }
}

#[sqlx::test(migrations = "../../migrations")]
async fn a_key_logs_in_until_it_is_revoked(pool: PgPool) {
    let server = start(config(), pool.clone()).await;
    server.register("Alice", "password1").await;
    let (_, body) = server.login("Alice", "password1").await;
    assert!(body.get("key").is_none(), "only for who asks");

    let home = server.stay("Alice", "password1").await;
    let laptop = server.stay("Alice", "password1").await;
    assert_ne!(home, laptop);
    let account: uuid::Uuid = sqlx::query_scalar("SELECT id FROM accounts")
        .fetch_one(&pool)
        .await
        .unwrap();
    // Again and again, each time with a new ticket.
    for _ in 0..2 {
        let (status, body) = server.login_with(&home).await;
        assert_eq!(status, 200, "{body}");
        assert!(body.get("key").is_none());
        let ticket = body["ticket"].as_str().unwrap();
        let redeemed = server.redeem(ticket).await.unwrap();
        assert_eq!(redeemed.account_id, account.to_string());
    }
    // A key is no ticket, and the database does not know it.
    assert!(server.redeem(&home).await.is_err());
    let stored: Vec<Vec<u8>> = sqlx::query_scalar("SELECT key_hash FROM login_keys")
        .fetch_all(&pool)
        .await
        .unwrap();
    assert!(stored.iter().all(|hash| hash != home.as_bytes()));

    for _ in 0..2 {
        let answer = post(server.https, "/v1/logout", json!({ "key": home })).await;
        assert_eq!(answer, (200, json!({})), "also when it is gone already");
    }
    assert_eq!(server.login_with(&home).await, (401, error("invalid_key")));
    assert_eq!(server.login_with(&laptop).await.0, 200, "only that one");
    for wrong in ["", "short", &"x".repeat(43), &"!".repeat(43)] {
        assert_eq!(server.login_with(wrong).await, (401, error("invalid_key")));
    }
}

#[sqlx::test(migrations = "../../migrations")]
async fn a_key_lasts_from_its_last_use(pool: PgPool) {
    let server = start(config(), pool.clone()).await;
    server.register("Alice", "password1").await;
    let key = server.stay("Alice", "password1").await;
    let left = "UPDATE login_keys SET expires_at = now() + make_interval(secs => $1)";
    let set = |secs: f64| sqlx::query(left).bind(secs).execute(&pool);
    set(60.0).await.unwrap();
    assert_eq!(server.login_with(&key).await.0, 200);
    let renewed: bool =
        sqlx::query_scalar("SELECT expires_at > now() + interval '50 minutes' FROM login_keys")
            .fetch_one(&pool)
            .await
            .unwrap();
    assert!(renewed);
    set(-1.0).await.unwrap();
    assert_eq!(server.login_with(&key).await, (401, error("invalid_key")));
}

#[sqlx::test(migrations = "../../migrations")]
async fn an_account_has_at_most_ten_keys(pool: PgPool) {
    let server = start(config(), pool.clone()).await;
    server.register("Alice", "password1").await;
    server.register("Bob", "password1").await;
    let other = server.stay("Bob", "password1").await;
    let first = server.stay("Alice", "password1").await;
    let second = server.stay("Alice", "password1").await;
    for _ in 0..8 {
        server.stay("Alice", "password1").await;
    }
    // Used: now the second one is the oldest.
    assert_eq!(server.login_with(&first).await.0, 200);
    let newest = server.stay("Alice", "password1").await;
    assert_eq!(server.login_with(&second).await.0, 401);
    for key in [first, newest, other] {
        assert_eq!(server.login_with(&key).await.0, 200);
    }
}
