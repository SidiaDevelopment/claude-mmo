//! The whole keeper: cores on their lines, the database behind it. Needs
//! `DATABASE_URL`.

mod common;

use std::time::Duration;

use common::*;
use keeper_service::service::{self, Grouping};
use keeping::{Act, EnterError, FromKeeper, Refusal, ToKeeper};
use rpc::keeper::core_frame::Msg;
use rpc::keeper::keeper_client::KeeperClient;
use rpc::keeper::{CoreFrame, GetStatsRequest, Hello, KeeperFrame, KeeperStats};
use sqlx::PgPool;
use svc_common::AttachSecret;
use tokio::net::TcpListener;
use tokio::sync::{mpsc, oneshot, watch};
use tokio::task::JoinHandle;
use tokio_stream::wrappers::ReceiverStream;
use tonic::service::interceptor::InterceptedService;
use tonic::transport::Channel;
use tonic::Streaming;
use uuid::Uuid;

const SECRET: &str = "a-secret-for-tests-only";
const CORE: &str = "core-test";
const WAIT: Duration = Duration::from_secs(10);

type Client = KeeperClient<InterceptedService<Channel, AttachSecret>>;

struct Keeper {
    url: String,
    stop: Option<oneshot::Sender<()>>,
    running: JoinHandle<anyhow::Result<()>>,
}

impl Keeper {
    async fn start(database_url: String) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let config = service::Config {
            database_url,
            secret: SECRET.into(),
            data_dir: data_dir(),
            grouping: Grouping::default(),
        };
        let (stop, stopped) = oneshot::channel::<()>();
        let running = tokio::spawn(service::run(config, listener, async {
            let _ = stopped.await;
        }));
        Self {
            url,
            stop: Some(stop),
            running,
        }
    }

    fn client(&self, secret: &str) -> Client {
        let channel = svc_common::lazy_channel(&self.url).unwrap();
        KeeperClient::with_interceptor(channel, AttachSecret::new(secret).unwrap())
    }

    async fn stats(&self) -> KeeperStats {
        // Published now and then.
        tokio::time::sleep(Duration::from_millis(600)).await;
        let stats = self.client(SECRET).get_stats(GetStatsRequest {}).await;
        stats.unwrap().into_inner()
    }

    async fn stop(mut self) {
        let _ = self.stop.take().unwrap().send(());
        self.running.await.unwrap().unwrap();
    }
}

struct Line {
    out: mpsc::Sender<CoreFrame>,
    replies: Streaming<KeeperFrame>,
    waiting: Vec<FromKeeper>,
}

impl Line {
    async fn open(keeper: &Keeper, core: &str) -> Self {
        let (out, frames) = mpsc::channel(1000);
        let hello = Hello {
            core_id: core.into(),
        };
        out.send(CoreFrame {
            msg: Some(Msg::Hello(hello)),
        })
        .await
        .unwrap();
        let mut client = keeper.client(SECRET);
        let line = client.line(ReceiverStream::new(frames));
        let replies = line.await.unwrap().into_inner();
        Self {
            out,
            replies,
            waiting: Vec::new(),
        }
    }

    async fn say(&self, messages: Vec<ToKeeper>) {
        self.send(protocol::encode(&messages).unwrap()).await;
    }

    async fn send(&self, payload: Vec<u8>) {
        let msg = Some(Msg::Payload(payload));
        self.out.send(CoreFrame { msg }).await.unwrap();
    }

    /// None: the line is cut.
    async fn next(&mut self) -> Option<FromKeeper> {
        while self.waiting.is_empty() {
            let frame = tokio::time::timeout(WAIT, self.replies.message()).await;
            let frame = frame.expect("an answer in time").ok()??;
            self.waiting = protocol::decode(&frame.payload).unwrap();
        }
        Some(self.waiting.remove(0))
    }

    async fn enter(&mut self, character: Uuid) -> Result<keeping::Standing, EnterError> {
        self.say(vec![enter(character, 1)]).await;
        loop {
            if let FromKeeper::Entered { result, .. } = self.next().await.unwrap() {
                return result;
            }
        }
    }

    async fn result(&mut self, wanted: Uuid) -> Result<(), Refusal> {
        loop {
            match self.next().await.expect("the line stays") {
                FromKeeper::Answer { id, result, .. } if id == wanted => return result,
                _ => {}
            }
        }
    }
}

/// `DATABASE_URL` with the name of the test's own database, and its server.
fn database_url(pool: &PgPool) -> (String, String) {
    let url = std::env::var("DATABASE_URL").unwrap();
    let database = pool.connect_options().get_database().unwrap().to_owned();
    let (base, _) = url.rsplit_once('/').unwrap();
    let server = base.rsplit_once('@').unwrap().1.to_owned();
    (format!("{base}/{database}"), server)
}

#[sqlx::test(migrations = "../../migrations")]
async fn requests_of_several_cores_share_transactions(pool: PgPool) {
    let keeper = Keeper::start(database_url(&pool).0).await;
    let mut lines = Vec::new();
    for core in ["core-a", "core-b", "core-c"] {
        let mut line = Line::open(&keeper, core).await;
        let mut characters = Vec::new();
        for n in 0..5 {
            let c = create_character(&pool, &format!("{core}{n}"), core, 0).await;
            assert_eq!(line.enter(c).await.unwrap().gold, 0);
            characters.push(c);
        }
        lines.push((line, characters));
    }
    let before = keeper.stats().await;
    let mut wanted = Vec::new();
    for (line, characters) in &lines {
        for _ in 0..20 {
            let asks = characters.iter().map(|c| ask(*c, 1, Act::Earn { gold: 1 }));
            let asks: Vec<_> = asks.collect();
            wanted.extend(asks.iter().map(|ask| ask.id));
            line.say(asks.into_iter().map(ToKeeper::Ask).collect())
                .await;
        }
    }
    for (n, id) in wanted.iter().enumerate() {
        assert_eq!(lines[n / 100].0.result(*id).await, Ok(()));
    }
    let after = keeper.stats().await;
    let transactions = after.transactions - before.transactions;
    println!("300 requests in {transactions} transactions");
    assert_eq!(after.written - before.written, 300);
    assert!(transactions < 20, "{transactions}");
    for (_, characters) in &lines {
        for c in characters {
            assert_eq!(gold_of(&pool, *c).await, 20);
        }
    }
    assert_audit_clean(&pool).await;
    keeper.stop().await;
}

#[sqlx::test(migrations = "../../migrations")]
async fn strangers_and_nonsense_are_turned_away(pool: PgPool) {
    let keeper = Keeper::start(database_url(&pool).0).await;
    let c = create_character(&pool, "Alice", CORE, 0).await;
    let (_out, frames) = mpsc::channel(1);
    let mut stranger = keeper.client("something-else-altogether-wrong");
    let refused = stranger.line(ReceiverStream::new(frames)).await;
    assert_eq!(refused.unwrap_err().code(), tonic::Code::Unauthenticated);
    // Before anybody has said who it is.
    let (out, frames) = mpsc::channel(1);
    let msg = Some(Msg::Payload(vec![1, 2, 3]));
    out.send(CoreFrame { msg }).await.unwrap();
    let refused = keeper
        .client(SECRET)
        .line(ReceiverStream::new(frames))
        .await;
    assert_eq!(refused.unwrap_err().code(), tonic::Code::InvalidArgument);

    let mut good = Line::open(&keeper, CORE).await;
    good.enter(c).await.unwrap();
    for seed in 0..50u64 {
        let mut random = seed.wrapping_mul(0x9e37_79b9_7f4a_7c15);
        let junk = (0..40).map(|_| {
            random ^= random << 13;
            random ^= random >> 7;
            random ^= random << 17;
            random as u8
        });
        let other = Line::open(&keeper, "other").await;
        other.send(junk.collect()).await;
    }
    let earn = ask(c, 1, Act::Earn { gold: 1 });
    let id = earn.id;
    good.say(vec![ToKeeper::Ask(earn)]).await;
    assert_eq!(good.result(id).await, Ok(()));
    keeper.stop().await;
}

/// A newer line of a core takes the place of the older one.
#[sqlx::test(migrations = "../../migrations")]
async fn a_core_has_one_line(pool: PgPool) {
    let keeper = Keeper::start(database_url(&pool).0).await;
    let c = create_character(&pool, "Alice", CORE, 0).await;
    let mut old = Line::open(&keeper, CORE).await;
    old.enter(c).await.unwrap();
    let mut new = Line::open(&keeper, CORE).await;
    new.say(vec![ToKeeper::Present(vec![(c, 1)])]).await;
    assert_eq!(old.next().await, None);
    let earn = ask(c, 1, Act::Earn { gold: 1 });
    let id = earn.id;
    new.say(vec![ToKeeper::Ask(earn)]).await;
    assert_eq!(new.result(id).await, Ok(()));
    keeper.stop().await;
}

/// It stops in the middle of many requests, and another one starts: everything is
/// done once.
#[sqlx::test(migrations = "../../migrations")]
async fn a_restart_in_the_middle_loses_and_doubles_nothing(pool: PgPool) {
    let c = create_character(&pool, "Alice", CORE, 0).await;
    let asks: Vec<_> = (0..3000)
        .map(|_| ask(c, 1, Act::Earn { gold: 1 }))
        .collect();
    let all: Vec<_> = asks.iter().cloned().map(ToKeeper::Ask).collect();
    for wait in [15, 40, 70, 0] {
        let keeper = Keeper::start(database_url(&pool).0).await;
        let mut line = Line::open(&keeper, CORE).await;
        line.enter(c).await.unwrap();
        for part in all.chunks(100) {
            line.say(part.to_vec()).await;
        }
        if wait == 0 {
            for ask in &asks {
                assert_eq!(line.result(ask.id).await, Ok(()));
            }
        } else {
            // Without warning.
            tokio::time::sleep(Duration::from_millis(wait)).await;
            keeper.running.abort();
            let _ = keeper.running.await;
            println!("{} written", gold_of(&pool, c).await);
        }
    }
    assert_eq!(gold_of(&pool, c).await, 3000);
    assert_audit_clean(&pool).await;
}

/// PostgreSQL disappears and comes back.
#[sqlx::test(migrations = "../../migrations")]
async fn it_recovers_with_the_database(pool: PgPool) {
    let (url, server) = database_url(&pool);
    let gate = watch::Sender::new(true);
    let address = proxy(server.clone(), gate.subscribe()).await;
    let keeper = Keeper::start(url.replace(&server, &address)).await;
    let [a, b] = [
        create_character(&pool, "Alice", CORE, 50).await,
        create_character(&pool, "Bob", CORE, 0).await,
    ];
    let mut line = Line::open(&keeper, CORE).await;
    line.enter(a).await.unwrap();
    gate.send_replace(false);
    let buy = Act::Buy {
        item: item("health_potion"),
        quantity: 1,
    };
    let (buy, earn) = (ask(a, 1, buy), ask(a, 1, Act::Earn { gold: 7 }));
    let both = vec![ToKeeper::Ask(buy.clone()), ToKeeper::Ask(earn.clone())];
    line.say(both.clone()).await;
    assert_eq!(line.result(buy.id).await, Err(Refusal::Failed));
    assert_eq!(line.result(earn.id).await, Err(Refusal::Failed));
    assert_eq!(line.enter(b).await, Err(EnterError::Unavailable));
    gate.send_replace(true);
    tokio::time::sleep(Duration::from_millis(600)).await;
    line.say(both).await;
    // The player was told that it failed; what was earned is asked for again.
    assert_eq!(line.result(buy.id).await, Err(Refusal::Failed));
    assert_eq!(line.result(earn.id).await, Ok(()));
    assert_eq!(line.enter(b).await.unwrap().gold, 0);
    assert_eq!(gold_of(&pool, a).await, 57);
    assert_audit_clean(&pool).await;
}

/// Stands before PostgreSQL and lets nothing through while the gate is closed.
async fn proxy(server: String, gate: watch::Receiver<bool>) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap().to_string();
    tokio::spawn(async move {
        while let Ok((mut client, _)) = listener.accept().await {
            let (mut gate, server) = (gate.clone(), server.clone());
            tokio::spawn(async move {
                if !*gate.borrow_and_update() {
                    return;
                }
                let upstream = tokio::net::TcpStream::connect(server).await;
                let Ok(mut upstream) = upstream else { return };
                tokio::select! {
                    _ = tokio::io::copy_bidirectional(&mut client, &mut upstream) => {}
                    _ = gate.wait_for(|open| !open) => {}
                }
            });
        }
    });
    address
}
