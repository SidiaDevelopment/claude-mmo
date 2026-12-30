//! Runs the keeper: the lines to the cores, and the one task that has the
//! [`Book`] and writes.

use std::collections::HashMap;
use std::future::Future;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use anyhow::Context;
use gamedata::GameData;
use keeping::{FromKeeper, ToKeeper};
use rpc::keeper::core_frame::Msg;
use rpc::keeper::keeper_server::{Keeper, KeeperServer};
use rpc::keeper::{CoreFrame, GetStatsRequest, KeeperFrame, KeeperStats};
use svc_common::{tonic_health, RequireSecret};
use tokio::net::TcpListener;
use tokio::sync::{mpsc, oneshot};
use tokio::time::MissedTickBehavior;
use tokio_stream::wrappers::ReceiverStream;
use tonic::transport::server::TcpIncoming;
use tonic::transport::Server;
use tonic::{Request, Response, Status, Streaming};

use crate::book::{Book, Lookup};
use crate::ledger::{Ledger, Reader};
use crate::write::{Stored, WriteError};

/// Messages of all cores that wait for their turn. When it is full the lines
/// wait, which slows the cores' requests down.
const INCOMING: usize = 64 * 1024;
/// Frames that wait for a core that does not read. When it is full the line is
/// cut.
const OUTGOING: usize = 4096;
const HELLO_LIMIT: Duration = Duration::from_secs(5);
/// How long a core may be gone before the trades of its characters end.
const LOST_AFTER: Duration = Duration::from_secs(5);
const SWEEP: Duration = Duration::from_millis(250);
const CLEAN: Duration = Duration::from_secs(60);
const RETRY: Duration = Duration::from_secs(1);
const CLOSE_LIMIT: Duration = Duration::from_secs(3);

pub struct Config {
    pub database_url: String,
    pub secret: String,
    pub data_dir: PathBuf,
    pub grouping: Grouping,
}

/// How requests are put together in one transaction.
#[derive(Debug, Clone, Copy)]
pub struct Grouping {
    /// How long the first one waits for others.
    pub window: Duration,
    /// At most so many.
    pub most: usize,
}

impl Default for Grouping {
    fn default() -> Self {
        Self {
            window: Duration::from_millis(20),
            most: 500,
        }
    }
}

impl Config {
    pub fn from_env() -> anyhow::Result<Self> {
        let usual = Grouping::default();
        let window = svc_common::env_parse("KEEPER_WINDOW_MS", usual.window.as_millis() as u64)?;
        Ok(Self {
            database_url: svc_common::env_required("DATABASE_URL")?,
            secret: svc_common::internal_secret()?,
            data_dir: GameData::locate_dir()
                .context("the data directory was not found; set MMO_DATA_DIR")?,
            grouping: Grouping {
                window: Duration::from_millis(window),
                most: svc_common::env_parse("KEEPER_MAX_BATCH", usual.most)?,
            },
        })
    }
}

/// What a line tells the task with the book.
enum Event {
    Opened {
        core: Arc<str>,
        line: u64,
        out: mpsc::Sender<Result<KeeperFrame, Status>>,
    },
    Closed {
        core: Arc<str>,
        line: u64,
    },
    Said {
        core: Arc<str>,
        line: u64,
        at: Instant,
        messages: Vec<ToKeeper>,
    },
}

struct Line {
    number: u64,
    /// None: cut, since then.
    out: Option<mpsc::Sender<Result<KeeperFrame, Status>>>,
    since: Instant,
}

type Shared = Arc<Mutex<KeeperStats>>;

fn lock(stats: &Shared) -> MutexGuard<'_, KeeperStats> {
    // Plain numbers, valid even if a holder panicked.
    stats.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Runs a keeper until `shutdown` resolves.
pub async fn run(
    config: Config,
    listener: TcpListener,
    shutdown: impl Future<Output = ()>,
) -> anyhow::Result<()> {
    let data = GameData::load(&config.data_dir).context("loading the game data")?;
    let mut ledger = Ledger::at(&config.database_url).context("DATABASE_URL")?;
    let reader = Reader::at(&config.database_url).context("DATABASE_URL")?;
    let mut shutdown = std::pin::pin!(shutdown);

    // What was written last has to be known before the first request.
    let done = loop {
        match ledger.done().await {
            Ok(done) => break done,
            Err(error) => tracing::warn!(%error, "waiting for the database"),
        }
        tokio::select! {
            () = tokio::time::sleep(RETRY) => {}
            () = &mut shutdown => return Ok(()),
        }
    };
    tracing::info!(requests = done.len(), "remembered from before the start");
    let book = Book::new(Arc::new(data), done);

    let (events, incoming) = mpsc::channel(INCOMING);
    let stats = Shared::default();
    let (stop, stopped) = oneshot::channel();
    let desk = Desk {
        book,
        ledger,
        reader,
        grouping: config.grouping,
        lines: HashMap::new(),
        stats: stats.clone(),
    };
    let mut desk = tokio::spawn(desk.run(incoming, stopped));

    let (health, health_service) = tonic_health::server::health_reporter();
    health
        .set_service_status("", tonic_health::ServingStatus::Serving)
        .await;
    let address = listener.local_addr()?;
    let service = KeeperService {
        events,
        stats,
        last_line: Arc::default(),
    };
    let (stop_serving, serving_stopped) = oneshot::channel::<()>();
    let mut server = tokio::spawn(
        Server::builder()
            .http2_keepalive_interval(Some(Duration::from_secs(5)))
            .http2_keepalive_timeout(Some(Duration::from_secs(5)))
            .add_service(health_service)
            .add_service(KeeperServer::with_interceptor(
                service,
                RequireSecret::new(&config.secret),
            ))
            .serve_with_incoming_shutdown(
                TcpIncoming::from(listener).with_nodelay(Some(true)),
                async {
                    let _ = serving_stopped.await;
                },
            ),
    );
    tracing::info!(%address, grouping = ?config.grouping, "keeper started");

    let result = tokio::select! {
        () = &mut shutdown => {
            tracing::info!("stopping");
            // Writes what it has begun, and nothing more: the cores repeat the rest.
            let _ = stop.send(());
            (&mut desk).await.context("the keeper died while stopping")?
        }
        ended = &mut desk => ended.context("the keeper died")?,
        ended = &mut server => anyhow::bail!("the gRPC server stopped unexpectedly: {ended:?}"),
    };
    let _ = stop_serving.send(());
    if tokio::time::timeout(CLOSE_LIMIT, &mut server)
        .await
        .is_err()
    {
        server.abort();
    }
    tracing::info!("stopped");
    result
}

/// The task that has the book.
struct Desk {
    book: Book,
    ledger: Ledger,
    reader: Reader,
    grouping: Grouping,
    lines: HashMap<Arc<str>, Line>,
    stats: Shared,
}

impl Desk {
    async fn run(
        mut self,
        mut incoming: mpsc::Receiver<Event>,
        mut stop: oneshot::Receiver<()>,
    ) -> anyhow::Result<()> {
        let (read, mut reads) =
            mpsc::unbounded_channel::<(Lookup, Result<Option<Stored>, String>)>();
        let mut sweep = tokio::time::interval(SWEEP);
        sweep.set_missed_tick_behavior(MissedTickBehavior::Delay);
        let mut cleaned = Instant::now();
        // When the oldest message that is waiting came.
        let mut oldest: Option<Instant> = None;
        let mut write_time = Duration::ZERO;
        loop {
            // Whoever comes first waits for others, unless enough are there.
            let due = oldest.map(|at| tokio::time::Instant::from_std(at + self.grouping.window));
            tokio::select! {
                biased;
                _ = &mut stop => return Ok(()),
                Some((lookup, result)) = reads.recv() => {
                    self.book.looked_up(lookup, result);
                    oldest = oldest.or(Some(Instant::now()));
                }
                _ = sweep.tick() => {
                    let now = Instant::now();
                    self.sweep(now);
                    if self.book.is_waiting() {
                        oldest = oldest.or(Some(now));
                    }
                    if now - cleaned >= CLEAN {
                        cleaned = now;
                        if let Err(error) = self.ledger.clean().await {
                            tracing::warn!(%error, "could not forget old requests");
                        }
                    }
                    self.publish(write_time);
                }
                event = incoming.recv() => {
                    let Some(event) = event else { return Ok(()) };
                    let mut next = Some(event);
                    // Bounded, so that a flood cannot keep anything from being written.
                    for _ in 0..INCOMING {
                        let Some(event) = next.take() else { break };
                        if let Some(at) = self.heed(event) {
                            oldest = oldest.or(Some(at));
                        }
                        next = incoming.try_recv().ok();
                    }
                    if let Some(at) = next.and_then(|event| self.heed(event)) {
                        oldest = oldest.or(Some(at));
                    }
                }
                () = async { tokio::time::sleep_until(due.unwrap_or_else(tokio::time::Instant::now)).await },
                    if due.is_some() => {}
            }
            let window_over = oldest.is_some_and(|at| at.elapsed() >= self.grouping.window);
            if !window_over && self.book.waiting() < self.grouping.most {
                continue;
            }
            oldest = None;
            // Everything that is there now. What arrives meanwhile has its own window.
            while let Some(writes) = self.book.plan(self.grouping.most, Instant::now()) {
                let result = if writes.is_empty() {
                    Ok(())
                } else {
                    let begun = Instant::now();
                    let result = self.ledger.write(&writes).await;
                    write_time += begun.elapsed();
                    result
                };
                anyhow::ensure!(!self.ledger.is_deposed(), "another keeper has taken over");
                self.report(&result);
                self.book.written(result);
                self.send_replies();
            }
            // Of messages about characters that are not known.
            self.send_replies();
            for lookup in self.book.lookups() {
                let (reader, read) = (self.reader.clone(), read.clone());
                tokio::spawn(async move {
                    let result = reader.look_up(lookup.character).await;
                    let _ = read.send((lookup, result));
                });
            }
        }
    }

    fn report(&self, result: &Result<(), WriteError>) {
        if let Err(error) = result {
            tracing::warn!(%error, "a batch was not written");
        }
    }

    /// Returns when it came, if it is something for the book.
    fn heed(&mut self, event: Event) -> Option<Instant> {
        match event {
            Event::Opened { core, line, out } => {
                tracing::info!(%core, "a core is on the line");
                let entry = Line {
                    number: line,
                    out: Some(out),
                    since: Instant::now(),
                };
                self.lines.insert(core, entry);
                None
            }
            Event::Closed { core, line } => {
                let known = self.lines.get_mut(&core).filter(|l| l.number == line)?;
                (known.out, known.since) = (None, Instant::now());
                tracing::warn!(%core, "the line to a core was cut");
                None
            }
            Event::Said {
                core,
                line,
                at,
                messages,
            } => {
                // What an earlier line of the same core still brings is outdated: that
                // core says everything again.
                self.lines.get(&core).filter(|l| l.number == line)?;
                for message in messages {
                    self.book.take(&core, message);
                }
                Some(at)
            }
        }
    }

    fn sweep(&mut self, now: Instant) {
        self.book.sweep(now);
        let lost = |line: &Line| line.out.is_none() && now - line.since >= LOST_AFTER;
        for (core, _) in self.lines.extract_if(|_, line| lost(line)) {
            tracing::warn!(%core, "the core has not come back; its characters are forgotten");
            self.book.lost(&core);
        }
    }

    /// All that is to be said now, in one frame for each core.
    fn send_replies(&mut self) {
        let mut frames: HashMap<Arc<str>, Vec<FromKeeper>> = HashMap::new();
        for (core, reply) in self.book.replies() {
            frames.entry(core).or_default().push(reply);
        }
        for (core, replies) in frames {
            let Some(line) = self.lines.get_mut(&core) else {
                continue;
            };
            let payload = match protocol::encode(&replies) {
                Ok(payload) => payload,
                Err(error) => {
                    tracing::error!(%error, "could not pack replies");
                    continue;
                }
            };
            let sent = line.out.as_ref();
            let sent = sent.is_some_and(|out| out.try_send(Ok(KeeperFrame { payload })).is_ok());
            // What is missing now would never come: the core has to begin again.
            if !sent && line.out.take().is_some() {
                line.since = Instant::now();
                tracing::warn!(%core, "a core does not read; line cut");
            }
        }
    }

    fn publish(&self, write_time: Duration) {
        let counts = self.book.counts();
        *lock(&self.stats) = KeeperStats {
            requests: counts.requests,
            repeated: counts.repeated,
            refused: counts.refused,
            transactions: counts.transactions,
            written: counts.written,
            fallbacks: counts.fallbacks,
            characters: u32::try_from(self.book.character_count()).unwrap_or(u32::MAX),
            trades: u32::try_from(self.book.trade_count()).unwrap_or(u32::MAX),
            write_micros: u64::try_from(write_time.as_micros()).unwrap_or(u64::MAX),
        };
    }
}

// ---------------------------------------------------------------- lines ---

struct KeeperService {
    events: mpsc::Sender<Event>,
    stats: Shared,
    last_line: Arc<std::sync::atomic::AtomicU64>,
}

#[tonic::async_trait]
impl Keeper for KeeperService {
    type LineStream = ReceiverStream<Result<KeeperFrame, Status>>;

    async fn line(
        &self,
        request: Request<Streaming<CoreFrame>>,
    ) -> Result<Response<Self::LineStream>, Status> {
        let mut frames = request.into_inner();
        let core: Arc<str> = match tokio::time::timeout(HELLO_LIMIT, frames.message()).await {
            Ok(Ok(Some(CoreFrame {
                msg: Some(Msg::Hello(hello)),
            }))) if !hello.core_id.is_empty() => hello.core_id.into(),
            _ => return Err(Status::invalid_argument("the first message must be Hello")),
        };
        let order = std::sync::atomic::Ordering::Relaxed;
        let line = self.last_line.fetch_add(1, order) + 1;
        let (out, replies) = mpsc::channel(OUTGOING);
        let gone = |_| Status::unavailable("the keeper is stopping");
        let opened = Event::Opened {
            core: core.clone(),
            line,
            out: out.clone(),
        };
        self.events.send(opened).await.map_err(gone)?;
        let events = self.events.clone();
        // The desk alone keeps the line open: when it lets go, the core hears that it has ended.
        let open = out.downgrade();
        drop(out);
        tokio::spawn(async move {
            relay(&events, &core, line, frames, open).await;
            let _ = events.send(Event::Closed { core, line }).await;
        });
        Ok(Response::new(ReceiverStream::new(replies)))
    }

    async fn get_stats(
        &self,
        _: Request<GetStatsRequest>,
    ) -> Result<Response<KeeperStats>, Status> {
        Ok(Response::new(*lock(&self.stats)))
    }
}

/// Passes on what a core says until its line ends, or the core does not read any
/// more.
async fn relay(
    events: &mpsc::Sender<Event>,
    core: &Arc<str>,
    line: u64,
    mut frames: Streaming<CoreFrame>,
    out: mpsc::WeakSender<Result<KeeperFrame, Status>>,
) {
    loop {
        let frame = tokio::select! {
            frame = frames.message() => frame,
            // The book has let go of the line.
            () = closed(&out) => return,
        };
        let Ok(Some(CoreFrame { msg: Some(msg) })) = frame else {
            return;
        };
        let Msg::Payload(payload) = msg else { return };
        let messages = match protocol::decode(&payload) {
            Ok(messages) => messages,
            Err(error) => {
                tracing::error!(%core, %error, "a message of a core is not readable; line cut");
                return;
            }
        };
        let said = Event::Said {
            core: core.clone(),
            line,
            at: Instant::now(),
            messages,
        };
        if events.send(said).await.is_err() {
            return;
        }
    }
}

async fn closed(out: &mpsc::WeakSender<Result<KeeperFrame, Status>>) {
    loop {
        // No strong one is left: the desk has dropped it, or a newer line has.
        match out.upgrade() {
            None => return,
            Some(out) if out.is_closed() => return,
            Some(_) => tokio::time::sleep(SWEEP).await,
        }
    }
}
