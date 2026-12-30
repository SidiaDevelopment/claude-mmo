//! The line to the cores of the other areas over gRPC (`BorderLink` in proto/core.proto).
//!
//! Every core opens a line to every other one and sends on it. An area is reachable while the
//! lines in both directions are up. A line that breaks, or whose queue is full because the other
//! side does not read, is closed as a whole and opened again after [`RETRY_FIRST`] at the
//! earliest. So the simulation never misses a single frame in the middle: whenever frames were
//! lost, the area has been unreachable for several ticks on both sides.
//!
//! The simulation thread only ever touches queues. It never waits for the network.

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use protocol::MapId;
use rpc::core::border_frame::Msg;
use rpc::core::border_link_client::BorderLinkClient;
use rpc::core::border_link_server::BorderLink;
use rpc::core::{BorderEnd, BorderFrame, BorderHello};
use svc_common::AttachSecret;
use tokio::sync::{mpsc, oneshot, watch};
use tokio::task::JoinSet;
use tokio_stream::wrappers::ReceiverStream;
use tonic::service::interceptor::InterceptedService;
use tonic::transport::{Channel, Endpoint};
use tonic::{Request, Response, Status, Streaming};

use crate::border::BorderPort;

/// Frames waiting for one core that does not read: many ticks full of them.
const OUTGOING: usize = 4096;
/// Frames of all other cores waiting for the next tick. When it is full the lines wait, which
/// fills the queues at the other ends.
const INCOMING: usize = 64 * 1024;
/// Larger ones are a mistake of the simulation; the receiver would refuse them (4 MB).
const MAX_PAYLOAD: usize = 2 * 1024 * 1024;

const CONNECT_TIMEOUT: Duration = Duration::from_secs(3);
/// Long enough for both simulations to notice that the line was down.
const RETRY_FIRST: Duration = Duration::from_millis(300);
const RETRY_LONGEST: Duration = Duration::from_secs(2);

/// The core of another area, as world knows it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Peer {
    pub core_id: String,
    /// A new one means that the core was started again.
    pub boot_id: String,
    pub grpc_addr: String,
}

/// By area.
pub type Peers = BTreeMap<u8, Peer>;

/// Which core this is.
#[derive(Debug, Clone)]
pub struct Identity {
    pub core_id: String,
    pub boot_id: String,
    pub map: MapId,
    pub area: u8,
    /// Number of areas of the map.
    pub areas: u8,
}

/// Both directions of the connection to one area.
#[derive(Default)]
struct Line {
    /// Set while our line to that core is up. Taking it closes the line.
    outgoing: Mutex<Option<mpsc::Sender<BorderFrame>>>,
    /// Set while that core's line to us is up: its number, and what ends it when dropped.
    incoming: Mutex<Option<(u64, oneshot::Sender<()>)>>,
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|e| e.into_inner())
}

struct Shared {
    identity: Identity,
    lines: Vec<Line>,
    inbox: mpsc::Sender<(u8, Vec<u8>)>,
    accepted: AtomicU64,
    closed: AtomicBool,
}

impl Shared {
    fn is_up(&self, area: u8) -> bool {
        area != self.identity.area
            && self.lines.get(usize::from(area)).is_some_and(|line| {
                lock(&line.outgoing).is_some() && lock(&line.incoming).is_some()
            })
    }
}

/// The line of this core: the end for the simulation, the gRPC service for the other cores, and
/// the tasks that keep the lines to them open.
pub struct Border {
    pub port: GrpcBorder,
    pub service: BorderService,
    pub lines: Lines,
}

/// Starts connecting to whoever is in `peers`, now and later.
pub fn start(
    identity: Identity,
    secret: &str,
    peers: watch::Receiver<Peers>,
) -> anyhow::Result<Border> {
    let secret = AttachSecret::new(secret)?;
    let (inbox, arrived) = mpsc::channel(INCOMING);
    let shared = Arc::new(Shared {
        lines: (0..identity.areas).map(|_| Line::default()).collect(),
        identity,
        inbox,
        accepted: AtomicU64::new(0),
        closed: AtomicBool::new(false),
    });
    let mut tasks = JoinSet::new();
    for area in (0..shared.identity.areas).filter(|area| *area != shared.identity.area) {
        tasks.spawn(keep_line(
            shared.clone(),
            area,
            secret.clone(),
            peers.clone(),
        ));
    }
    Ok(Border {
        port: GrpcBorder {
            shared: shared.clone(),
            arrived,
        },
        service: BorderService {
            shared: shared.clone(),
        },
        lines: Lines { shared, tasks },
    })
}

/// Keeps the lines open until it is closed or dropped.
pub struct Lines {
    shared: Arc<Shared>,
    tasks: JoinSet<()>,
}

impl Lines {
    /// Ends all lines, so that the gRPC server can stop.
    pub fn close(mut self) {
        self.tasks.abort_all();
        self.shared.closed.store(true, Ordering::SeqCst);
        for line in &self.shared.lines {
            lock(&line.outgoing).take();
            lock(&line.incoming).take();
        }
    }
}

// ------------------------------------------------------- for the simulation ---

pub struct GrpcBorder {
    shared: Arc<Shared>,
    arrived: mpsc::Receiver<(u8, Vec<u8>)>,
}

impl BorderPort for GrpcBorder {
    fn send(&mut self, to_area: u8, payload: Vec<u8>) {
        if payload.len() > MAX_PAYLOAD {
            tracing::error!(
                to_area,
                bytes = payload.len(),
                "a border frame is too large; dropped"
            );
            return;
        }
        if !self.shared.is_up(to_area) {
            return;
        }
        let Some(line) = self.shared.lines.get(usize::from(to_area)) else {
            return;
        };
        let mut outgoing = lock(&line.outgoing);
        let Some(sender) = outgoing.as_ref() else {
            return;
        };
        let frame = BorderFrame {
            msg: Some(Msg::Payload(payload)),
        };
        if sender.try_send(frame).is_err() {
            tracing::warn!(to_area, "the core of this area does not read; line closed");
            *outgoing = None;
        }
    }

    fn drain(&mut self) -> Vec<(u8, Vec<u8>)> {
        // Only what is there now: with fast senders this could go on for ever.
        let count = self.arrived.len();
        let mut frames = Vec::with_capacity(count);
        while frames.len() < count {
            let Ok(frame) = self.arrived.try_recv() else {
                break;
            };
            frames.push(frame);
        }
        frames
    }

    fn reachable(&self, area: u8) -> bool {
        self.shared.is_up(area)
    }
}

// ------------------------------------------------------------- our lines ---

type Client = BorderLinkClient<InterceptedService<Channel, AttachSecret>>;

fn client(peer: &Peer, secret: AttachSecret) -> anyhow::Result<Client> {
    // Notices a frozen core much sooner than the channels to the other services do.
    let channel = Endpoint::from_shared(peer.grpc_addr.clone())?
        .connect_timeout(CONNECT_TIMEOUT)
        .tcp_nodelay(true)
        .http2_keep_alive_interval(Duration::from_secs(2))
        .keep_alive_timeout(Duration::from_secs(3))
        .keep_alive_while_idle(true)
        .connect_lazy();
    Ok(BorderLinkClient::with_interceptor(channel, secret))
}

/// The line to one area, for ever.
async fn keep_line(
    shared: Arc<Shared>,
    area: u8,
    secret: AttachSecret,
    mut peers: watch::Receiver<Peers>,
) {
    let mut retry = RETRY_FIRST;
    let mut quiet = false;
    loop {
        let known = peers.wait_for(|peers| peers.contains_key(&area)).await;
        let Some(peer) = known.ok().and_then(|peers| peers.get(&area).cloned()) else {
            return; // The core is stopping.
        };
        match hold_line(&shared, area, &peer, &secret, &mut peers).await {
            Ok(why) => {
                tracing::warn!(area, core = peer.core_id, why, "border line down");
                (retry, quiet) = (RETRY_FIRST, false);
            }
            Err(error) => {
                if !std::mem::replace(&mut quiet, true) {
                    tracing::warn!(area, core = peer.core_id, %error, "no border line; trying again");
                }
            }
        }
        tokio::time::sleep(retry).await;
        retry = (retry * 2).min(RETRY_LONGEST);
    }
}

/// One line from its beginning to its end. An error: it never was one.
async fn hold_line(
    shared: &Shared,
    area: u8,
    peer: &Peer,
    secret: &AttachSecret,
    peers: &mut watch::Receiver<Peers>,
) -> anyhow::Result<&'static str> {
    let line = &shared.lines[usize::from(area)];
    let (sender, frames) = mpsc::channel(OUTGOING);
    let me = &shared.identity;
    sender.try_send(BorderFrame {
        msg: Some(Msg::Hello(BorderHello {
            core_id: me.core_id.clone(),
            boot_id: me.boot_id.clone(),
            map_id: me.map.into(),
            from_area: me.area.into(),
        })),
    })?;
    let mut client = client(peer, secret.clone())?;
    let answer = client.line(ReceiverStream::new(frames));
    let mut end = tokio::time::timeout(CONNECT_TIMEOUT, answer)
        .await??
        .into_inner();
    *lock(&line.outgoing) = Some(sender);
    if shared.closed.load(Ordering::SeqCst) {
        lock(&line.outgoing).take();
    }
    tracing::info!(area, core = peer.core_id, "border line up");
    let why = tokio::select! {
        _ = end.message() => "the line ended",
        // The entry of a core that world does not hear from is kept.
        _ = peers.wait_for(|peers| peers.get(&area).is_some_and(|now| now != peer)) => {
            "another core runs the area now"
        }
    };
    lock(&line.outgoing).take();
    Ok(why)
}

// ----------------------------------------------------- lines of the others ---

#[derive(Clone)]
pub struct BorderService {
    shared: Arc<Shared>,
}

#[tonic::async_trait]
impl BorderLink for BorderService {
    type LineStream = ReceiverStream<Result<BorderEnd, Status>>;

    async fn line(
        &self,
        request: Request<Streaming<BorderFrame>>,
    ) -> Result<Response<Self::LineStream>, Status> {
        let mut frames = request.into_inner();
        let hello = match tokio::time::timeout(CONNECT_TIMEOUT, frames.message()).await {
            Ok(Ok(Some(BorderFrame {
                msg: Some(Msg::Hello(hello)),
            }))) => hello,
            _ => {
                return Err(Status::invalid_argument(
                    "the first message must be BorderHello",
                ))
            }
        };
        let me = &self.shared.identity;
        if hello.map_id != u32::from(me.map) {
            return Err(Status::failed_precondition("this core runs another map"));
        }
        let area = u8::try_from(hello.from_area)
            .ok()
            .filter(|area| *area < me.areas && *area != me.area)
            .ok_or_else(|| Status::invalid_argument("from_area is not a neighbour"))?;

        let number = self.shared.accepted.fetch_add(1, Ordering::Relaxed) + 1;
        let (keep, replaced) = oneshot::channel();
        // Drops the token of an older line, which ends it.
        *lock(&self.shared.lines[usize::from(area)].incoming) = Some((number, keep));
        if self.shared.closed.load(Ordering::SeqCst) {
            lock(&self.shared.lines[usize::from(area)].incoming).take();
        }
        tracing::info!(area, core = hello.core_id, "border line accepted");
        let (open, end) = mpsc::channel(1);
        tokio::spawn(receive(
            self.shared.clone(),
            area,
            number,
            frames,
            replaced,
            open,
        ));
        Ok(Response::new(ReceiverStream::new(end)))
    }
}

/// Puts what arrives on one line into the inbox. `_open` ends the answer when it is dropped.
async fn receive(
    shared: Arc<Shared>,
    area: u8,
    number: u64,
    mut frames: Streaming<BorderFrame>,
    mut replaced: oneshot::Receiver<()>,
    _open: mpsc::Sender<Result<BorderEnd, Status>>,
) {
    let relay = async {
        while let Ok(Some(frame)) = frames.message().await {
            if let Some(Msg::Payload(payload)) = frame.msg {
                if shared.inbox.send((area, payload)).await.is_err() {
                    return; // The simulation has ended.
                }
            }
        }
    };
    tokio::select! {
        biased;
        _ = &mut replaced => return,
        () = relay => {}
    }
    let mut incoming = lock(&shared.lines[usize::from(area)].incoming);
    if incoming.as_ref().is_some_and(|(n, _)| *n == number) {
        *incoming = None;
    }
}

#[cfg(test)]
mod tests {
    use std::net::SocketAddr;
    use std::time::Instant;

    use rpc::core::border_link_server::BorderLinkServer;
    use svc_common::RequireSecret;
    use tokio::net::TcpListener;
    use tonic::transport::server::TcpIncoming;

    use super::*;

    const SECRET: &str = "test-secret-0123456789";
    const PATIENCE: Duration = Duration::from_secs(20);

    struct Core {
        port: GrpcBorder,
        lines: Lines,
        server: tokio::task::JoinHandle<()>,
        addr: SocketAddr,
        tell: watch::Sender<Peers>,
    }

    impl Core {
        async fn start(area: u8, at: Option<SocketAddr>) -> Self {
            let any = SocketAddr::from(([127, 0, 0, 1], 0));
            let listener = TcpListener::bind(at.unwrap_or(any)).await.unwrap();
            let addr = listener.local_addr().unwrap();
            let (tell, peers) = watch::channel(Peers::new());
            let identity = Identity {
                core_id: format!("core-a{area}"),
                boot_id: "1".into(),
                map: MapId(3),
                area,
                areas: 3,
            };
            let border = super::start(identity, SECRET, peers).unwrap();
            let service =
                BorderLinkServer::with_interceptor(border.service, RequireSecret::new(SECRET));
            let server = tokio::spawn(async move {
                let _ = tonic::transport::Server::builder()
                    .add_service(service)
                    .serve_with_incoming(TcpIncoming::from(listener).with_nodelay(Some(true)))
                    .await;
            });
            Self {
                port: border.port,
                lines: border.lines,
                server,
                addr,
                tell,
            }
        }

        fn meet(&self, area: u8, other: &Core, boot: &str) {
            self.tell.send_modify(|peers| {
                let peer = Peer {
                    core_id: format!("core-a{area}"),
                    boot_id: boot.into(),
                    grpc_addr: format!("http://{}", other.addr),
                };
                peers.insert(area, peer);
            });
        }

        /// Dies like a process: everything is closed at once.
        async fn die(self) -> SocketAddr {
            self.lines.close();
            self.server.abort();
            let _ = self.server.await;
            self.addr
        }
    }

    async fn until(what: &str, mut done: impl FnMut() -> bool) {
        let start = Instant::now();
        while !done() {
            assert!(start.elapsed() < PATIENCE, "never: {what}");
            tokio::time::sleep(Duration::from_millis(2)).await;
        }
    }

    async fn pair() -> (Core, Core) {
        let (a, b) = (Core::start(0, None).await, Core::start(1, None).await);
        a.meet(1, &b, "1");
        b.meet(0, &a, "1");
        until("both see each other", || {
            a.port.reachable(1) && b.port.reachable(0)
        })
        .await;
        (a, b)
    }

    async fn receive(core: &mut Core, count: usize) -> Vec<(u8, Vec<u8>)> {
        let mut got = Vec::new();
        until("all frames arrive", || {
            got.extend(core.port.drain());
            got.len() >= count
        })
        .await;
        got
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn frames_arrive_in_order_in_both_directions() {
        let (mut a, mut b) = pair().await;
        assert!(!a.port.reachable(0) && !a.port.reachable(2) && !a.port.reachable(200));
        for n in 0..1000u32 {
            a.port.send(1, n.to_le_bytes().to_vec());
            b.port.send(0, (n + 5000).to_le_bytes().to_vec());
        }
        a.port.send(2, vec![1]); // Nobody there.
        let numbered = |from: u8, first: u32| -> Vec<_> {
            (first..first + 1000)
                .map(|n| (from, n.to_le_bytes().to_vec()))
                .collect()
        };
        assert_eq!(receive(&mut b, 1000).await, numbered(0, 0));
        assert_eq!(receive(&mut a, 1000).await, numbered(1, 5000));
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_core_that_comes_back_is_reached_again() {
        let (mut a, b) = pair().await;
        let addr = b.die().await;
        until("the loss is noticed", || !a.port.reachable(1)).await;
        // Lost, and not delivered to the next life of that core.
        a.port.send(1, vec![1]);

        let mut b = Core::start(1, Some(addr)).await;
        b.meet(0, &a, "1");
        a.meet(1, &b, "2");
        until("both see each other again", || {
            a.port.reachable(1) && b.port.reachable(0)
        })
        .await;
        a.port.send(1, vec![2]);
        b.port.send(0, vec![3]);
        assert_eq!(receive(&mut b, 1).await, [(0, vec![2])]);
        assert_eq!(receive(&mut a, 1).await, [(1, vec![3])]);
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_core_that_does_not_read_never_blocks_the_sender() {
        let (mut a, b) = pair().await;
        // B's simulation stands still: its inbox, the network and the queue fill up.
        let started = Instant::now();
        let mut longest = Duration::ZERO;
        while a.port.reachable(1) {
            assert!(started.elapsed() < PATIENCE, "the queue has no end");
            let one = Instant::now();
            a.port.send(1, vec![0; 16 * 1024]);
            longest = longest.max(one.elapsed());
        }
        assert!(longest < Duration::from_millis(500), "{longest:?}");
        drop(b);
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn strangers_are_refused() {
        let core = Core::start(0, None).await;
        let peer = Peer {
            core_id: "x".into(),
            boot_id: "x".into(),
            grpc_addr: format!("http://{}", core.addr),
        };
        let ask = async |secret: &str, map_id: u32, from_area: u32| {
            let mut client = client(&peer, AttachSecret::new(secret).unwrap()).unwrap();
            let hello = BorderFrame {
                msg: Some(Msg::Hello(BorderHello {
                    core_id: "x".into(),
                    boot_id: "x".into(),
                    map_id,
                    from_area,
                })),
            };
            let answer = client.line(tokio_stream::iter([hello])).await;
            answer.map(|_| ()).map_err(|e| e.code())
        };
        use tonic::Code;
        let wrong = ask("another-secret-0123456789", 3, 1).await;
        assert_eq!(wrong, Err(Code::Unauthenticated));
        assert_eq!(ask(SECRET, 2, 1).await, Err(Code::FailedPrecondition));
        for area in [0, 3, 256, u32::MAX] {
            assert_eq!(ask(SECRET, 3, area).await, Err(Code::InvalidArgument));
        }
        assert_eq!(ask(SECRET, 3, 1).await, Ok(()));
    }
}
