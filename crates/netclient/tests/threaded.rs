//! The facade for the render loop. These are plain tests without a runtime on
//! the calling thread, like the game client.
mod support;

use std::time::{Duration, Instant};

use netclient::{
    CloseReason, ConnectError, Event, LoginError, NetClient, Pending, SendError, Session, TrustedCa,
};
use protocol::*;
use support::{certs_dir, FakeGateway, FakeLogin, FakePeer, ServerCert};
use tokio::runtime::Runtime;

/// No call may take longer than this, whatever the server does. A call that
/// waited for a stalled server would take seconds; this leaves room for the
/// test thread being paused on a machine that is busy with other work.
const PROMPT: Duration = Duration::from_millis(250);
/// What nearly every call must achieve; a frame at 60 Hz is 16 ms.
const FAST: Duration = Duration::from_millis(2);
const LIMIT: Duration = Duration::from_secs(5);

fn net() -> NetClient {
    NetClient::new(TrustedCa::from_file(certs_dir().join("ca.pem")).unwrap()).unwrap()
}

#[track_caller]
fn prompt<T>(call: impl FnOnce() -> T) -> T {
    let start = Instant::now();
    let result = call();
    let took = start.elapsed();
    assert!(took < PROMPT, "a call blocked for {took:?}");
    result
}

/// Polls like a render loop.
#[track_caller]
fn frames_until<T>(mut frame: impl FnMut() -> Option<T>) -> T {
    let start = Instant::now();
    loop {
        if let Some(result) = prompt(&mut frame) {
            return result;
        }
        assert!(start.elapsed() < LIMIT, "nothing happened in time");
        std::thread::sleep(Duration::from_millis(5));
    }
}

fn hello_then<F>(
    runtime: &Runtime,
    then: impl Fn(FakePeer) -> F + Send + Sync + Copy + 'static,
) -> FakeGateway
where
    F: std::future::Future<Output = ()> + Send + 'static,
{
    runtime.block_on(FakeGateway::start(
        ServerCert::dev(),
        move |mut peer| async move {
            peer.accept_hello().await;
            then(peer).await;
        },
    ))
}

fn connect(net: &NetClient, gateway: &FakeGateway) -> Session {
    let mut pending = prompt(|| net.connect(&gateway.address(), "ticket"));
    let session = frames_until(|| pending.poll()).unwrap();
    assert!(pending.poll().is_none(), "the result is delivered once");
    session
}

#[test]
fn login_connect_and_talk() {
    let runtime = Runtime::new().unwrap();
    let login = runtime.block_on(FakeLogin::start(ServerCert::dev(), |path, _| match path {
        "/v1/register" => (201, "{}".into()),
        _ => (
            200,
            r#"{"ticket":"ticket","gateway_addr":"localhost:1","expires_in_secs":30}"#.into(),
        ),
    }));
    let gateway = hello_then(&runtime, |mut peer| async move {
        while let Some(ClientMsg::Ping { nonce }) = peer.read().await {
            peer.write(&ServerMsg::Pong { nonce }).await;
        }
    });
    let net = net();
    let mut register = prompt(|| net.register(&login.url(), "Alice", "password"));
    frames_until(|| register.poll()).unwrap();
    let mut ticket = prompt(|| net.login(&login.url(), "Alice", "password"));
    assert_eq!(frames_until(|| ticket.poll()).unwrap().ticket, "ticket");

    let mut session = connect(&net, &gateway);
    prompt(|| session.send(&ClientMsg::Ping { nonce: 5 })).unwrap();
    assert_eq!(
        frames_until(|| session.try_event()),
        Event::Msg(ServerMsg::Pong { nonce: 5 })
    );
    prompt(|| session.disconnect());
    assert_eq!(
        frames_until(|| session.try_event()),
        Event::Closed(CloseReason::Local)
    );
    assert_eq!(session.try_event(), None);
}

#[test]
fn errors_are_polled_like_results() {
    let net = net();
    let mut bad_url = prompt(|| net.login("nonsense", "Alice", "password"));
    assert!(matches!(
        frames_until(|| bad_url.poll()),
        Err(LoginError::BadAddress(_))
    ));
    let mut bad_addr = prompt(|| net.connect("nonsense", "ticket"));
    assert!(matches!(
        frames_until(|| bad_addr.poll()),
        Err(ConnectError::BadAddress(_))
    ));
}

#[test]
fn nothing_blocks_while_the_servers_stall() {
    let net = net();

    // A login server that accepts connections and then says nothing.
    let silent = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let mut login = prompt(|| {
        net.login(
            &format!("https://{}", silent.local_addr().unwrap()),
            "Alice",
            "password",
        )
    });
    // A gateway that does not answer at all.
    let mute = std::net::UdpSocket::bind("127.0.0.1:0").unwrap();
    let mut connecting = prompt(|| net.connect(&mute.local_addr().unwrap().to_string(), "ticket"));
    for _ in 0..50 {
        assert!(prompt(|| login.poll()).is_none());
        assert!(prompt(|| connecting.poll()).is_none());
        std::thread::sleep(Duration::from_millis(5));
    }
    prompt(|| drop(login));
    prompt(|| drop(connecting));

    // A gateway that accepts and then never reads its stream: the client's
    // sends fill up and are refused, but never wait.
    let runtime = Runtime::new().unwrap();
    let gateway = hello_then(&runtime, |peer| async move {
        peer.conn.closed().await;
    });
    let mut session = connect(&net, &gateway);
    let big = ClientMsg::CreateCharacter {
        name: "x".repeat(MAX_CLIENT_FRAME - 100),
    };
    let mut refused = false;
    const ROUNDS: u32 = 20_000;
    let mut slow = 0;
    for seq in 0..ROUNDS {
        let start = Instant::now();
        match prompt(|| session.send(&big)) {
            Ok(()) => {}
            Err(SendError::QueueFull) => refused = true,
            Err(other) => panic!("{other}"),
        }
        prompt(|| {
            session.send_moves(&[MoveInput {
                seq,
                dir: [1.0, 0.0],
                yaw: 0.0,
            }])
        })
        .unwrap();
        assert_eq!(prompt(|| session.try_event()), None);
        slow += u32::from(start.elapsed() > FAST);
    }
    assert!(
        slow <= ROUNDS / 200,
        "{slow} of {ROUNDS} rounds took longer than {FAST:?}"
    );
    assert!(refused, "the send queue must be bounded");
    prompt(|| drop(session));
}

#[test]
fn dropping_the_client_says_goodbye_and_ends_everything() {
    let runtime = Runtime::new().unwrap();
    let (closed_tx, closed) = std::sync::mpsc::channel();
    let gateway = runtime.block_on(FakeGateway::start(ServerCert::dev(), move |mut peer| {
        let closed = closed_tx.clone();
        async move {
            peer.accept_hello().await;
            closed.send(peer.conn.closed().await).unwrap();
        }
    }));
    let net = net();
    let mut session = connect(&net, &gateway);
    let mute = std::net::UdpSocket::bind("127.0.0.1:0").unwrap();
    let mut unfinished: Pending<_, _> =
        net.connect(&mute.local_addr().unwrap().to_string(), "ticket");

    let start = Instant::now();
    drop(net);
    assert!(
        start.elapsed() < Duration::from_millis(400),
        "took {:?}",
        start.elapsed()
    );
    closed
        .recv_timeout(Duration::from_secs(2))
        .expect("the server must be told");
    assert_eq!(
        frames_until(|| session.try_event()),
        Event::Closed(CloseReason::Local)
    );
    assert!(matches!(
        frames_until(|| unfinished.poll()),
        Err(ConnectError::Interrupted)
    ));
}
