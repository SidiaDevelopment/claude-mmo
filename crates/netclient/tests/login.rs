mod support;

use std::time::Duration;

use netclient::{LoginClient, LoginError, TrustedCa};
use support::{certs_dir, FakeLogin, ServerCert};

fn dev_ca() -> TrustedCa {
    TrustedCa::from_file(certs_dir().join("ca.pem")).unwrap()
}

async fn answering(status: u16, body: &'static str) -> (FakeLogin, LoginClient) {
    let server = FakeLogin::start(ServerCert::dev(), move |_, _| (status, body.to_owned())).await;
    let client = LoginClient::new(&dev_ca(), &server.url()).unwrap();
    (server, client)
}

#[tokio::test]
async fn register_and_login_send_the_contract_and_succeed() {
    let server = FakeLogin::start(ServerCert::dev(), |path, body| {
        assert_eq!(
            body,
            serde_json::json!({ "username": "Alice", "password": "pass\"word 1" })
        );
        match path {
            "/v1/register" => (201, "{}".into()),
            "/v1/login" => (
                200,
                r#"{"ticket":"abc_-","gateway_addr":"localhost:4433","expires_in_secs":30}"#.into(),
            ),
            other => panic!("unexpected path {other}"),
        }
    })
    .await;
    let client = LoginClient::new(&dev_ca(), &server.url()).unwrap();
    client.register("Alice", "pass\"word 1").await.unwrap();
    let ticket = client.login("Alice", "pass\"word 1").await.unwrap();
    assert_eq!(ticket.ticket, "abc_-");
    assert_eq!(ticket.gateway_addr, "localhost:4433");
    assert_eq!(ticket.expires_in_secs, 30);
    assert!(
        !format!("{ticket:?}").contains("abc_-"),
        "the ticket must not be printed"
    );

    // The certificate also covers the plain IP address.
    let by_ip = LoginClient::new(&dev_ca(), &format!("https://{}", server.addr)).unwrap();
    by_ip.register("Alice", "pass\"word 1").await.unwrap();
}

#[tokio::test]
async fn every_error_code_is_distinguished() {
    for (status, body, expected) in [
        (
            400,
            r#"{"error":"invalid_username"}"#,
            LoginError::InvalidUsername,
        ),
        (
            400,
            r#"{"error":"invalid_password"}"#,
            LoginError::InvalidPassword,
        ),
        (
            409,
            r#"{"error":"username_taken"}"#,
            LoginError::UsernameTaken,
        ),
        (429, r#"{"error":"rate_limited"}"#, LoginError::RateLimited),
    ] {
        let (_server, client) = answering(status, body).await;
        assert_eq!(client.register("Alice", "password").await, Err(expected));
    }
    for (status, body, expected) in [
        (
            401,
            r#"{"error":"invalid_credentials"}"#,
            LoginError::InvalidCredentials,
        ),
        (401, r#"{"error":"invalid_key"}"#, LoginError::InvalidKey),
        (429, r#"{"error":"rate_limited"}"#, LoginError::RateLimited),
    ] {
        let (_server, client) = answering(status, body).await;
        assert_eq!(client.login_with_key("k").await.unwrap_err(), expected);
        assert_eq!(
            client.login("Alice", "password").await.unwrap_err(),
            expected
        );
    }
}

#[tokio::test]
async fn answers_outside_the_contract_are_errors() {
    for (status, body) in [
        (500, "oops"),
        (200, "{}"),
        (200, "not json"),
        (
            200,
            r#"{"ticket":5,"gateway_addr":"x","expires_in_secs":1}"#,
        ),
        (
            201,
            r#"{"ticket":"t","gateway_addr":"x","expires_in_secs":1}"#,
        ),
        (409, r#"{"error":"invalid_credentials"}"#),
        (401, r#"{"error":"something_new"}"#),
    ] {
        let (_server, client) = answering(status, body).await;
        let error = client.login("Alice", "password").await.unwrap_err();
        assert!(
            matches!(&error, LoginError::UnexpectedAnswer { status: s, .. } if *s == status),
            "{body}: {error:?}"
        );
    }
    // Register is only successful with 201.
    let (_server, client) = answering(200, "{}").await;
    assert!(matches!(
        client.register("Alice", "password").await,
        Err(LoginError::UnexpectedAnswer { .. })
    ));
}

#[tokio::test]
async fn an_endless_answer_is_cut_off() {
    let server = FakeLogin::start(ServerCert::dev(), |_, _| (200, "x".repeat(1_000_000))).await;
    let client = LoginClient::new(&dev_ca(), &server.url()).unwrap();
    assert!(matches!(
        client.login("Alice", "password").await,
        Err(LoginError::Unreachable(_))
    ));
}

#[tokio::test]
async fn a_certificate_from_another_ca_is_refused() {
    let server = FakeLogin::start(ServerCert::from_other_ca(), |_, _| {
        panic!("the request must not be sent")
    })
    .await;
    let client = LoginClient::new(&dev_ca(), &server.url()).unwrap();
    let error = client.login("Alice", "password").await.unwrap_err();
    assert!(
        matches!(&error, LoginError::Tls(why) if why.contains("UnknownIssuer")),
        "{error:?}"
    );
}

#[tokio::test]
async fn a_certificate_for_another_host_is_refused() {
    let (cert, ca) = ServerCert::signed_by_new_ca(&["elsewhere.test"]);
    let server = FakeLogin::start(cert, |_, _| panic!("the request must not be sent")).await;
    let client =
        LoginClient::new(&TrustedCa::from_pem(ca.as_bytes()).unwrap(), &server.url()).unwrap();
    let error = client.login("Alice", "password").await.unwrap_err();
    assert!(matches!(&error, LoginError::Tls(_)), "{error:?}");
}

#[tokio::test]
async fn unreachable_and_silent_servers() {
    let free_port = std::net::TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port();
    let client = LoginClient::new(&dev_ca(), &format!("https://127.0.0.1:{free_port}")).unwrap();
    assert!(matches!(
        client.login("Alice", "password").await,
        Err(LoginError::Unreachable(_))
    ));

    // Accepts TCP connections but never speaks.
    let silent = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("https://{}", silent.local_addr().unwrap());
    let client = LoginClient::new(&dev_ca(), &url)
        .unwrap()
        .with_timeout(Duration::from_millis(300));
    assert_eq!(
        client.login("Alice", "password").await.unwrap_err(),
        LoginError::Timeout
    );
}

#[test]
fn bad_urls_and_ca_files_are_refused() {
    for url in [
        "http://localhost:8443",
        "localhost:8443",
        "https://",
        "https://localhost:8443/v1",
        "https://a:b",
    ] {
        assert!(
            matches!(
                LoginClient::new(&dev_ca(), url),
                Err(LoginError::BadAddress(_))
            ),
            "{url}"
        );
    }
    assert!(TrustedCa::from_file("does/not/exist.pem").is_err());
    assert!(TrustedCa::from_pem(b"").is_err());
    assert!(
        TrustedCa::from_pem(b"-----BEGIN CERTIFICATE-----\nAAAA\n-----END CERTIFICATE-----\n")
            .is_err()
    );
}

#[tokio::test]
async fn a_key_replaces_the_password() {
    let server = FakeLogin::start(ServerCert::dev(), |path, body| {
        let ticket = r#""ticket":"t1","gateway_addr":"localhost:4433","expires_in_secs":30"#;
        let key = serde_json::json!({ "key": "secret-key" });
        match path {
            "/v1/login" => {
                let expected = serde_json::json!(
                    { "username": "Alice", "password": "password1", "stay": true }
                );
                assert_eq!(body, expected);
                (200, format!(r#"{{{ticket},"key":"secret-key"}}"#))
            }
            "/v1/login/key" => {
                assert_eq!(body, key);
                (200, format!("{{{ticket}}}"))
            }
            "/v1/logout" => {
                assert_eq!(body, key);
                (200, "{}".into())
            }
            other => panic!("unexpected path {other}"),
        }
    })
    .await;
    let client = LoginClient::new(&dev_ca(), &server.url()).unwrap();
    let first = client.login_to_stay("Alice", "password1").await.unwrap();
    assert!(!format!("{first:?}").contains("secret-key"));
    let key = first.key.unwrap();
    let again = client.login_with_key(&key).await.unwrap();
    assert_eq!((again.ticket.as_str(), again.key), ("t1", None));
    client.revoke_key(&key).await.unwrap();
}
