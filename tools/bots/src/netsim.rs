//! UDP relay that adds delay, jitter and loss in both directions.
//!
//! Receiving uses Tokio. Sending happens on one ordinary thread, because
//! Tokio's timers are only accurate to about 16 ms on Windows, which would
//! distort the simulated delay, while `std::thread::sleep` is accurate to
//! about a millisecond.
//!
//! Each packet is delayed by `delay` ± `jitter` independently, so packets
//! overtake each other only if they were received less than `2 × jitter`
//! apart. Without jitter the order never changes.

use std::cmp::Reverse;
use std::collections::{hash_map::Entry, BinaryHeap, HashMap};
use std::fmt;
use std::io::{self, ErrorKind};
use std::net::{Ipv4Addr, Ipv6Addr, SocketAddr, UdpSocket as StdUdpSocket};
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::sync::{mpsc, Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use rand::RngExt;
use socket2::{Domain, Protocol, Socket, Type};
use tokio::net::UdpSocket;
use tokio::task::JoinSet;

/// A client that was silent this long (both ways) is forgotten.
const CLIENT_IDLE: Duration = Duration::from_secs(60);
/// Room for bursts of many clients, so that only the configured loss occurs.
const SOCKET_BUFFER: usize = 4 * 1024 * 1024;
const MAX_PACKET: usize = 65_535;

#[derive(Debug, Clone, Copy)]
pub struct Config {
    pub listen: SocketAddr,
    pub upstream: SocketAddr,
    /// One way.
    pub delay: Duration,
    pub jitter: Duration,
    /// Probability per packet and direction, 0..=1.
    pub loss: f64,
}

#[derive(Default)]
struct Direction {
    received: AtomicU64,
    lost: AtomicU64,
    /// Could not be sent; not part of the simulation.
    failed: AtomicU64,
}

#[derive(Default)]
pub struct Counters {
    to_server: Direction,
    to_client: Direction,
    clients: AtomicU64,
}

impl Counters {
    /// Packets dropped on purpose: from clients to the server, and back.
    pub fn lost(&self) -> (u64, u64) {
        (
            self.to_server.lost.load(Relaxed),
            self.to_client.lost.load(Relaxed),
        )
    }
}

impl fmt::Display for Counters {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "clients {}", self.clients.load(Relaxed))?;
        for (name, d) in [
            ("client->server", &self.to_server),
            ("server->client", &self.to_client),
        ] {
            let (received, lost, failed) = (
                d.received.load(Relaxed),
                d.lost.load(Relaxed),
                d.failed.load(Relaxed),
            );
            write!(f, " | {name}: {received} packets, {lost} lost")?;
            if failed > 0 {
                write!(f, ", {failed} FAILED TO SEND")?;
            }
        }
        Ok(())
    }
}

/// A running relay; stops when dropped.
pub struct Relay {
    local_addr: SocketAddr,
    counters: Arc<Counters>,
    task: tokio::task::JoinHandle<()>,
}

impl Relay {
    /// Must be called inside a Tokio runtime.
    pub fn start(config: Config) -> anyhow::Result<Self> {
        anyhow::ensure!(
            (0.0..=1.0).contains(&config.loss),
            "loss must be between 0 and 1"
        );
        anyhow::ensure!(
            config.jitter <= config.delay,
            "jitter must not be larger than the delay"
        );
        let (listen, listen_out) = open_socket(config.listen)?;
        let local_addr = listen.local_addr()?;
        let counters = Arc::new(Counters::default());
        let (line, packets) = mpsc::channel();
        let thread_counters = counters.clone();
        // Ends when every sender (all inside `task`) is gone.
        std::thread::Builder::new()
            .name("netsim".into())
            .spawn(move || delay_line(&packets, &thread_counters))?;
        let link = Link {
            config,
            counters: counters.clone(),
            line,
        };
        let task = tokio::spawn(relay(listen, Arc::new(listen_out), link));
        Ok(Self {
            local_addr,
            counters,
            task,
        })
    }

    pub fn local_addr(&self) -> SocketAddr {
        self.local_addr
    }

    pub fn counters(&self) -> &Counters {
        &self.counters
    }
}

impl Drop for Relay {
    fn drop(&mut self) {
        self.task.abort();
    }
}

/// One socket as two handles: Tokio's for receiving, and one for the sending
/// thread.
fn open_socket(addr: SocketAddr) -> io::Result<(UdpSocket, StdUdpSocket)> {
    let socket = Socket::new(Domain::for_address(addr), Type::DGRAM, Some(Protocol::UDP))?;
    socket.set_recv_buffer_size(SOCKET_BUFFER)?;
    socket.set_send_buffer_size(SOCKET_BUFFER)?;
    socket.set_nonblocking(true)?;
    socket.bind(&addr.into())?;
    let receive: StdUdpSocket = socket.into();
    let send = receive.try_clone()?;
    Ok((UdpSocket::from_std(receive)?, send))
}

async fn receive(socket: &UdpSocket, buf: &mut [u8]) -> (usize, SocketAddr) {
    loop {
        match socket.recv_from(buf).await {
            Ok(received) => return received,
            // Windows reports here that an earlier packet we sent found
            // nobody listening (the server or a client is gone). Harmless.
            Err(e) if e.kind() == ErrorKind::ConnectionReset => {}
            Err(e) => {
                eprintln!("netsim: receive: {e}");
                tokio::time::sleep(Duration::from_millis(100)).await;
            }
        }
    }
}

// ------------------------------------------------------------ receiving ---

#[derive(Clone)]
struct Link {
    config: Config,
    counters: Arc<Counters>,
    line: mpsc::Sender<Packet>,
}

impl Link {
    /// Decides the fate of one packet.
    fn pass(&self, to_server: bool, socket: &Arc<StdUdpSocket>, to: SocketAddr, data: &[u8]) {
        let now = Instant::now();
        let direction = if to_server {
            &self.counters.to_server
        } else {
            &self.counters.to_client
        };
        direction.received.fetch_add(1, Relaxed);
        let mut rng = rand::rng();
        if rng.random_bool(self.config.loss) {
            direction.lost.fetch_add(1, Relaxed);
            return;
        }
        let earliest = now + self.config.delay - self.config.jitter;
        let due = earliest + (self.config.jitter * 2).mul_f64(rng.random::<f64>());
        // Fails only while shutting down.
        let _ = self.line.send(Packet {
            due,
            to_server,
            to,
            socket: socket.clone(),
            data: data.to_vec(),
        });
    }
}

struct Client {
    /// Each client gets its own port towards the server, so that the server
    /// can tell them apart.
    out: Arc<StdUdpSocket>,
    last_heard: Arc<Mutex<Instant>>,
}

async fn relay(listen: UdpSocket, listen_out: Arc<StdUdpSocket>, link: Link) {
    let mut clients: HashMap<SocketAddr, Client> = HashMap::new();
    // Dropped (and thereby stopped) together with this task.
    let mut from_server: JoinSet<SocketAddr> = JoinSet::new();
    let mut buf = vec![0; MAX_PACKET];
    loop {
        let (len, addr) = tokio::select! {
            received = receive(&listen, &mut buf) => received,
            Some(done) = from_server.join_next() => {
                if let Ok(addr) = done {
                    clients.remove(&addr);
                }
                link.counters.clients.store(clients.len() as u64, Relaxed);
                continue;
            }
        };
        if let Entry::Vacant(slot) = clients.entry(addr) {
            let any = if link.config.upstream.is_ipv4() {
                (Ipv4Addr::UNSPECIFIED, 0).into()
            } else {
                (Ipv6Addr::UNSPECIFIED, 0).into()
            };
            let (receive, out) = match open_socket(any) {
                Ok(sockets) => sockets,
                Err(e) => {
                    eprintln!("netsim: no socket for {addr}: {e}");
                    link.counters.to_server.failed.fetch_add(1, Relaxed);
                    continue;
                }
            };
            let last_heard = Arc::new(Mutex::new(Instant::now()));
            from_server.spawn(relay_back(
                receive,
                listen_out.clone(),
                addr,
                last_heard.clone(),
                link.clone(),
            ));
            slot.insert(Client {
                out: Arc::new(out),
                last_heard,
            });
            link.counters.clients.store(clients.len() as u64, Relaxed);
        }
        if let (Some(client), Some(data)) = (clients.get(&addr), buf.get(..len)) {
            *client
                .last_heard
                .lock()
                .unwrap_or_else(PoisonError::into_inner) = Instant::now();
            link.pass(true, &client.out, link.config.upstream, data);
        }
    }
}

/// Server to one client. Returns the client's address once it is idle.
async fn relay_back(
    socket: UdpSocket,
    listen_out: Arc<StdUdpSocket>,
    client: SocketAddr,
    last_heard: Arc<Mutex<Instant>>,
    link: Link,
) -> SocketAddr {
    let mut buf = vec![0; MAX_PACKET];
    loop {
        match tokio::time::timeout(CLIENT_IDLE, receive(&socket, &mut buf)).await {
            Ok((len, from)) if from == link.config.upstream => {
                link.pass(
                    false,
                    &listen_out,
                    client,
                    buf.get(..len).unwrap_or_default(),
                );
            }
            Ok(_) => {} // Not from the server.
            Err(_) => {
                let heard = *last_heard.lock().unwrap_or_else(PoisonError::into_inner);
                if heard.elapsed() >= CLIENT_IDLE {
                    return client;
                }
            }
        }
    }
}

// -------------------------------------------------------------- sending ---

struct Packet {
    due: Instant,
    to_server: bool,
    to: SocketAddr,
    socket: Arc<StdUdpSocket>,
    data: Vec<u8>,
}

/// A packet with its arrival number, ordered by due time, then arrival.
struct Queued(u64, Packet);

impl Queued {
    fn key(&self) -> (Instant, u64) {
        (self.1.due, self.0)
    }
}
impl PartialEq for Queued {
    fn eq(&self, other: &Self) -> bool {
        self.key() == other.key()
    }
}
impl Eq for Queued {}
impl PartialOrd for Queued {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}
impl Ord for Queued {
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        self.key().cmp(&other.key())
    }
}

fn delay_line(packets: &mpsc::Receiver<Packet>, counters: &Counters) {
    let mut waiting = BinaryHeap::new();
    let mut arrivals = 0;
    loop {
        if waiting.is_empty() {
            let Ok(packet) = packets.recv() else { return };
            waiting.push(Reverse(Queued(arrivals, packet)));
            arrivals += 1;
        }
        while let Ok(packet) = packets.try_recv() {
            waiting.push(Reverse(Queued(arrivals, packet)));
            arrivals += 1;
        }
        let now = Instant::now();
        while waiting
            .peek()
            .is_some_and(|Reverse(next)| next.1.due <= now)
        {
            if let Some(Reverse(Queued(_, packet))) = waiting.pop() {
                send(&packet, counters);
            }
        }
        if let Some(Reverse(next)) = waiting.peek() {
            // At most a millisecond, because a new packet may be due earlier
            // than all the waiting ones.
            let pause = next.1.due.saturating_duration_since(Instant::now());
            std::thread::sleep(pause.min(Duration::from_millis(1)));
        }
    }
}

fn send(packet: &Packet, counters: &Counters) {
    // The first call may report an old "nobody was listening" (see
    // `receive`) instead of sending.
    let sent = packet
        .socket
        .send_to(&packet.data, packet.to)
        .or_else(|e| match e.kind() {
            ErrorKind::ConnectionReset => packet.socket.send_to(&packet.data, packet.to),
            _ => Err(e),
        });
    if sent.is_err() {
        let direction = if packet.to_server {
            &counters.to_server
        } else {
            &counters.to_client
        };
        direction.failed.fetch_add(1, Relaxed);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const DELAY: Duration = Duration::from_millis(40);

    async fn echo_server() -> SocketAddr {
        let socket = open_socket("127.0.0.1:0".parse().unwrap()).unwrap().0;
        let addr = socket.local_addr().unwrap();
        tokio::spawn(async move {
            let mut buf = [0; 2048];
            loop {
                let (len, from) = receive(&socket, &mut buf).await;
                socket.send_to(&buf[..len], from).await.unwrap();
            }
        });
        addr
    }

    async fn relay_with(jitter: Duration, loss: f64) -> Relay {
        let listen = "127.0.0.1:0".parse().unwrap();
        Relay::start(Config {
            listen,
            upstream: echo_server().await,
            delay: DELAY,
            jitter,
            loss,
        })
        .unwrap()
    }

    /// Sends numbered packets through the relay to the echo server. Returns
    /// (number, time sent, round trip) in the order the echoes came back.
    async fn echoes(relay: &Relay, count: u32) -> Vec<(u32, Instant, Duration)> {
        let (socket, sender) = open_socket("127.0.0.1:0".parse().unwrap()).unwrap();
        let to = relay.local_addr();
        let start = Instant::now();
        // A plain thread, for an even rate of about 1000 packets per second.
        let sending = std::thread::spawn(move || {
            for number in 0..count {
                let mut packet = number.to_le_bytes().to_vec();
                packet.extend((start.elapsed().as_nanos() as u64).to_le_bytes());
                sender.send_to(&packet, to).unwrap();
                std::thread::sleep(Duration::from_millis(1));
            }
        });
        let mut result = Vec::new();
        let mut buf = [0; 2048];
        while let Ok((len, _)) =
            tokio::time::timeout(Duration::from_secs(1), receive(&socket, &mut buf)).await
        {
            assert_eq!(len, 12);
            let number = u32::from_le_bytes(buf[..4].try_into().unwrap());
            let sent =
                start + Duration::from_nanos(u64::from_le_bytes(buf[4..12].try_into().unwrap()));
            result.push((number, sent, sent.elapsed()));
            if result.len() == count as usize {
                break;
            }
        }
        sending.join().unwrap();
        result
    }

    fn median(echoes: &[(u32, Instant, Duration)]) -> Duration {
        let mut times: Vec<Duration> = echoes.iter().map(|e| e.2).collect();
        times.sort();
        times[times.len() / 2]
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn without_loss_everything_arrives_in_order_and_on_time() {
        let relay = relay_with(Duration::ZERO, 0.0).await;
        let echoes = echoes(&relay, 1000).await;
        assert!(
            echoes.iter().map(|e| e.0).eq(0..1000),
            "lost or reordered: got {}",
            echoes.len()
        );
        assert!(
            echoes.iter().all(|e| e.2 >= DELAY * 2),
            "a packet was too early"
        );
        let median = median(&echoes);
        assert!(
            median < DELAY * 2 + Duration::from_millis(8),
            "median round trip {median:?}"
        );
        let text = relay.counters().to_string();
        assert_eq!(text, "clients 1 | client->server: 1000 packets, 0 lost | server->client: 1000 packets, 0 lost");
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn jitter_spreads_the_delay_and_reorders_only_within_its_range() {
        let jitter = Duration::from_millis(10);
        let relay = relay_with(jitter, 0.0).await;
        let echoes = echoes(&relay, 1000).await;
        assert_eq!(echoes.len(), 1000);
        let (min, max) = (
            echoes.iter().map(|e| e.2).min().unwrap(),
            echoes.iter().map(|e| e.2).max().unwrap(),
        );
        assert!(min >= (DELAY - jitter) * 2, "{min:?}");
        assert!(
            max - min > jitter,
            "the delay hardly varies: {min:?}..{max:?}"
        );
        let median = median(&echoes);
        assert!(
            median > DELAY * 2 - Duration::from_millis(4),
            "median round trip {median:?}"
        );
        assert!(
            median < DELAY * 2 + Duration::from_millis(8),
            "median round trip {median:?}"
        );
        // A packet can overtake another by at most 2 x jitter per direction
        // (plus scheduling noise of a busy test machine).
        let allowed = jitter * 4 + Duration::from_millis(15);
        for pair in echoes.windows(2) {
            assert!(pair[1].1 + allowed >= pair[0].1, "{pair:?}");
        }
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn loss_is_near_the_configured_value() {
        let relay = relay_with(Duration::ZERO, 0.1).await;
        let arrived = echoes(&relay, 3000).await.len() as f64 / 3000.0;
        // Both ways: 0.9 x 0.9. The tolerance is over 5 standard deviations.
        assert!((arrived - 0.81).abs() < 0.04, "{arrived} arrived");
        let to_server = &relay.counters().to_server;
        let lost = to_server.lost.load(Relaxed) as f64 / to_server.received.load(Relaxed) as f64;
        assert!(
            (lost - 0.1).abs() < 0.03,
            "{lost} lost on the way to the server"
        );
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn many_clients_get_their_own_answers() {
        let relay = relay_with(Duration::ZERO, 0.0).await;
        let mut clients = JoinSet::new();
        for id in 0..60u32 {
            let to = relay.local_addr();
            clients.spawn(async move {
                let socket = UdpSocket::bind("127.0.0.1:0").await.unwrap();
                let mut buf = [0; 16];
                for round in 0..20u32 {
                    let packet = [id.to_le_bytes(), round.to_le_bytes()].concat();
                    socket.send_to(&packet, to).await.unwrap();
                    let answer =
                        tokio::time::timeout(Duration::from_secs(5), socket.recv_from(&mut buf));
                    let (len, _) = answer.await.expect("no answer").unwrap();
                    assert_eq!(buf[..len], packet);
                }
            });
        }
        while let Some(result) = clients.join_next().await {
            result.unwrap();
        }
        assert!(relay.counters().to_string().starts_with("clients 60 "));
    }

    #[tokio::test]
    async fn impossible_settings_are_refused() {
        let any: SocketAddr = "127.0.0.1:0".parse().unwrap();
        let ok = Config {
            listen: any,
            upstream: any,
            delay: DELAY,
            jitter: DELAY,
            loss: 1.0,
        };
        assert!(Relay::start(ok).is_ok());
        assert!(Relay::start(Config { loss: 1.1, ..ok }).is_err());
        assert!(Relay::start(Config {
            loss: f64::NAN,
            ..ok
        })
        .is_err());
        assert!(Relay::start(Config {
            jitter: DELAY * 2,
            ..ok
        })
        .is_err());
    }
}
