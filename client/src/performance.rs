//! Collects the numbers of the performance window: how evenly frames come, what
//! they cost, and how the connection does. Frame times and ping are always
//! collected, so that the window has a past to show when it is opened.

use std::collections::VecDeque;
use std::time::Duration;

use cpu_time::ProcessTime;
use engine::{CpuTimes, GpuTimes, GpuTiming, RenderStats};

/// The numbers are renewed this often, in seconds.
const PERIOD: f64 = 0.5;
/// Seconds that percentiles, lows and the worst ping look back.
const LOOK_BACK: f32 = 10.0;
/// Seconds that the graph looks back.
pub const GRAPH_SECONDS: f32 = 4.0;
/// Bars of the graph.
pub const BARS: usize = 100;
/// Enough for [`LOOK_BACK`]: the engine draws at most 1000 frames per second.
const FRAMES: usize = 10_000;
const PINGS: usize = (LOOK_BACK as f64 / PERIOD) as usize;

/// The times of the last frames in a ring, in seconds.
pub struct FrameTimes {
    ring: Box<[f32]>,
    next: usize,
    len: usize,
    /// Kept to sort in.
    sorted: Vec<f32>,
}

impl Default for FrameTimes {
    fn default() -> Self {
        Self {
            ring: vec![0.0; FRAMES].into(),
            next: 0,
            len: 0,
            sorted: Vec::with_capacity(FRAMES),
        }
    }
}

/// Times are in seconds.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FrameSummary {
    pub average: f32,
    /// 95 % of the frames took no longer than this.
    pub p95: f32,
    pub p99: f32,
    /// Average of the slowest 1 % of the frames; of at least one frame.
    pub slowest_1: f32,
    pub slowest_01: f32,
    pub worst: f32,
}

impl FrameTimes {
    pub fn push(&mut self, seconds: f32) {
        if !seconds.is_finite() || seconds <= 0.0 {
            return;
        }
        self.ring[self.next] = seconds;
        self.next = (self.next + 1) % self.ring.len();
        self.len = (self.len + 1).min(self.ring.len());
    }

    /// Newest first, as many as began within the last `seconds`.
    fn recent(&self, seconds: f32) -> impl Iterator<Item = f32> + '_ {
        let size = self.ring.len();
        let mut age = 0.0;
        (1..=self.len)
            .map(move |back| self.ring[(self.next + size - back) % size])
            .take_while(move |time| {
                let within = age < seconds;
                age += time;
                within
            })
    }

    pub fn summary(&mut self) -> Option<FrameSummary> {
        let mut sorted = std::mem::take(&mut self.sorted);
        sorted.clear();
        sorted.extend(self.recent(LOOK_BACK));
        sorted.sort_unstable_by(f32::total_cmp);
        let summary = summarize(&sorted);
        self.sorted = sorted;
        summary
    }

    /// The slowest frame in each part of the last [`GRAPH_SECONDS`], oldest
    /// first. Parts in which no frame ended repeat the frame that covers them.
    pub fn graph(&self) -> [f32; BARS] {
        let mut bars = [0.0_f32; BARS];
        let mut age = 0.0;
        for time in self.recent(GRAPH_SECONDS) {
            let bar = |age: f32| (age / GRAPH_SECONDS * BARS as f32) as usize;
            let (first, last) = (bar(age), bar(age + time).min(BARS - 1));
            for i in first..=last {
                if let Some(value) = bars.get_mut(BARS - 1 - i) {
                    *value = value.max(time);
                }
            }
            age += time;
        }
        bars
    }
}

/// `sorted`: shortest first.
fn summarize(sorted: &[f32]) -> Option<FrameSummary> {
    let worst = *sorted.last()?;
    let average = |times: &[f32]| times.iter().sum::<f32>() / times.len() as f32;
    // Whole numbers: 5 % of 100 frames must not become 6 by rounding.
    let part = |per_mille: usize| (sorted.len() * per_mille).div_ceil(1000).max(1);
    let percentile = |per_mille| sorted[part(per_mille) - 1];
    let slowest = |per_mille| average(&sorted[sorted.len() - part(per_mille)..]);
    Some(FrameSummary {
        average: average(sorted),
        p95: percentile(950),
        p99: percentile(990),
        slowest_1: slowest(10),
        slowest_01: slowest(1),
        worst,
    })
}

/// What has gone through the connection since it was opened.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Traffic {
    pub ping: Duration,
    pub sent: Volume,
    pub received: Volume,
    pub packets_sent: u64,
    pub packets_lost: u64,
}

#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Volume {
    pub datagrams: u64,
    pub bytes: u64,
}

/// Per second.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Rate {
    pub datagrams: f64,
    pub bytes: f64,
}

impl Volume {
    fn rate(self, before: Self, seconds: f64) -> Rate {
        Rate {
            datagrams: self.datagrams.saturating_sub(before.datagrams) as f64 / seconds,
            bytes: self.bytes.saturating_sub(before.bytes) as f64 / seconds,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Connection {
    pub ping: Duration,
    pub average_ping: Duration,
    pub worst_ping: Duration,
    /// `None` until there are two samples to compare.
    pub rates: Option<(Rate, Rate)>,
    pub packets_sent: u64,
    pub packets_lost: u64,
}

/// The average frame of a period.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Costs {
    /// The game without its user interface.
    pub game: Duration,
    pub ui: Duration,
    pub render: Duration,
    pub present: Duration,
    /// `Measured` holds the average.
    pub gpu: GpuTiming,
}

/// Everything that is averaged or compared over time.
#[derive(Debug, Clone, Default)]
pub struct Report {
    pub costs: Costs,
    /// Processor time of the whole client, 1 is one core.
    pub process: Option<f64>,
    /// `None` without a connection.
    pub connection: Option<Connection>,
    /// Movement messages of the server per second.
    pub updates: f64,
}

/// Sums of the running period.
#[derive(Default)]
struct Sums {
    frames: u32,
    game: Duration,
    ui: Duration,
    render: Duration,
    present: Duration,
    gpu: GpuTimes,
    gpu_frames: u32,
    updates: u32,
}

#[derive(Default)]
pub struct Performance {
    pub frames: FrameTimes,
    pub report: Report,
    sums: Sums,
    /// Start of the running period.
    since: Option<f64>,
    process: Option<ProcessTime>,
    traffic: Option<Traffic>,
    pings: VecDeque<Duration>,
}

impl Performance {
    /// Call once per frame, with the numbers of the previous one. `widgets`:
    /// how much of the game's time was spent on its user interface.
    pub fn frame(&mut self, dt: f32, cpu: CpuTimes, widgets: Duration, stats: &RenderStats) {
        self.frames.push(dt);
        let sums = &mut self.sums;
        sums.frames += 1;
        sums.game += cpu.app.saturating_sub(widgets);
        sums.ui += cpu.ui + widgets;
        sums.render += cpu.render;
        sums.present += cpu.present;
        if let GpuTiming::Measured(times) = stats.gpu {
            sums.gpu.shadows += times.shadows;
            sums.gpu.depth += times.depth;
            sums.gpu.ambient_occlusion += times.ambient_occlusion;
            sums.gpu.scene += times.scene;
            sums.gpu.ui += times.ui;
            sums.gpu_frames += 1;
        }
        self.report.costs.gpu = match (self.report.costs.gpu, stats.gpu) {
            // Keeps the average until the end of the period.
            (average @ GpuTiming::Measured(_), GpuTiming::Measured(_)) => average,
            (_, now) => now,
        };
    }

    /// The server has said where something is.
    pub fn server_update(&mut self) {
        self.sums.updates += 1;
    }

    /// True if the numbers were renewed, about twice a second. `traffic` is
    /// only asked for then.
    pub fn renew(&mut self, now: f64, traffic: impl FnOnce() -> Option<Traffic>) -> bool {
        let since = *self.since.get_or_insert(now);
        let seconds = now - since;
        if seconds < PERIOD {
            return false;
        }
        self.since = Some(now);
        let sums = std::mem::take(&mut self.sums);
        let frames = sums.frames.max(1);
        self.report.costs = Costs {
            game: sums.game / frames,
            ui: sums.ui / frames,
            render: sums.render / frames,
            present: sums.present / frames,
            gpu: if sums.gpu_frames > 0 {
                GpuTiming::Measured(GpuTimes {
                    shadows: sums.gpu.shadows / sums.gpu_frames,
                    depth: sums.gpu.depth / sums.gpu_frames,
                    ambient_occlusion: sums.gpu.ambient_occlusion / sums.gpu_frames,
                    scene: sums.gpu.scene / sums.gpu_frames,
                    ui: sums.gpu.ui / sums.gpu_frames,
                })
            } else {
                self.report.costs.gpu
            },
        };
        self.report.updates = f64::from(sums.updates) / seconds;
        let process = ProcessTime::try_now().ok();
        self.report.process = process.zip(self.process).map(|(now, before)| {
            let used = now.as_duration().saturating_sub(before.as_duration());
            used.as_secs_f64() / seconds
        });
        self.process = process;
        self.report.connection = self.connection(traffic(), seconds);
        true
    }

    fn connection(&mut self, traffic: Option<Traffic>, seconds: f64) -> Option<Connection> {
        let before = std::mem::replace(&mut self.traffic, traffic);
        let Some(traffic) = traffic else {
            self.pings.clear();
            return None;
        };
        if self.pings.len() == PINGS {
            self.pings.pop_front();
        }
        self.pings.push_back(traffic.ping);
        Some(Connection {
            ping: traffic.ping,
            average_ping: self.pings.iter().sum::<Duration>() / self.pings.len() as u32,
            worst_ping: self.pings.iter().copied().max().unwrap_or_default(),
            rates: before.map(|before| {
                (
                    traffic.received.rate(before.received, seconds),
                    traffic.sent.rate(before.sent, seconds),
                )
            }),
            packets_sent: traffic.packets_sent,
            packets_lost: traffic.packets_lost,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn close(a: f32, b: f32) -> bool {
        (a - b).abs() < 1e-5
    }

    #[test]
    fn percentiles_and_lows() {
        let mut frames = FrameTimes::default();
        assert_eq!(frames.summary(), None);
        // 1000 frames, in no order: 980 of 5 ms, 15 of 10, 4 of 20, 1 of 60.
        for i in 0..1000 {
            frames.push(match i * 7 % 1000 {
                0..980 => 0.005,
                980..995 => 0.010,
                995..999 => 0.020,
                _ => 0.060,
            });
        }
        let s = frames.summary().unwrap();
        assert!(close(s.p95, 0.005) && close(s.p99, 0.010), "{s:?}");
        // The slowest ten: 60, four times 20, five times 10.
        assert!(close(s.slowest_1, 0.019), "{s:?}");
        assert!(close(s.slowest_01, 0.060) && close(s.worst, 0.060), "{s:?}");
        assert!(close(s.average, 0.00519), "{s:?}");
    }

    #[test]
    fn few_frames_still_give_numbers() {
        let mut frames = FrameTimes::default();
        frames.push(0.016);
        frames.push(f32::NAN);
        frames.push(0.0);
        frames.push(0.032);
        let s = frames.summary().unwrap();
        assert!(close(s.average, 0.024) && close(s.slowest_1, 0.032));
        assert!(close(s.p95, 0.032) && close(s.slowest_01, 0.032));
    }

    #[test]
    fn only_the_last_ten_seconds_count() {
        let mut frames = FrameTimes::default();
        frames.push(0.5);
        for _ in 0..99 {
            frames.push(0.1);
        }
        assert!(close(frames.summary().unwrap().worst, 0.5));
        frames.push(0.1);
        frames.push(0.1);
        assert!(close(frames.summary().unwrap().worst, 0.1));
        // More frames than there is room for.
        for _ in 0..FRAMES + 5 {
            frames.push(0.0005);
        }
        assert!(close(frames.summary().unwrap().worst, 0.0005));
        assert_eq!(frames.sorted.capacity(), FRAMES, "nothing was allocated");
    }

    #[test]
    fn the_graph_shows_every_spike() {
        let mut frames = FrameTimes::default();
        for _ in 0..1000 {
            frames.push(0.001);
        }
        frames.push(0.1);
        for _ in 0..1000 {
            frames.push(0.001);
        }
        // The spike took from 1.1 to 1.0 s ago, a bar is 40 ms, and two
        // seconds of the graph are still empty.
        let graph = frames.graph();
        let slow = graph.iter().filter(|t| **t > 0.05).count();
        assert!((3..=4).contains(&slow), "{graph:?}");
        assert!(graph[BARS - 27] > 0.05 && graph[0] == 0.0 && graph[BARS - 1] > 0.0);
    }

    #[test]
    fn rates_and_ping() {
        let mut p = Performance::default();
        let traffic = |ping, n| Traffic {
            ping: Duration::from_millis(ping),
            received: Volume {
                datagrams: n,
                bytes: n * 100,
            },
            ..Default::default()
        };
        assert!(!p.renew(10.0, || panic!("too early")));
        assert!(p.renew(10.5, || Some(traffic(20, 5))));
        assert_eq!(p.report.connection.unwrap().rates, None);
        for _ in 0..10 {
            p.server_update();
        }
        assert!(p.renew(11.0, || Some(traffic(40, 15))));
        let connection = p.report.connection.unwrap();
        let (received, sent) = connection.rates.unwrap();
        assert_eq!((received.datagrams, received.bytes), (20.0, 2000.0));
        assert_eq!(sent, Rate::default());
        assert_eq!(connection.average_ping, Duration::from_millis(30));
        assert_eq!(connection.worst_ping, Duration::from_millis(40));
        assert_eq!(p.report.updates, 20.0);
        assert!(p.renew(11.5, || None));
        assert_eq!(p.report.connection, None);
    }

    #[test]
    fn costs_are_averaged() {
        let mut p = Performance::default();
        let ms = Duration::from_millis;
        p.renew(0.0, || None);
        for scene in [2, 4] {
            let cpu = CpuTimes {
                app: ms(5),
                ui: ms(1),
                render: ms(scene),
                present: ms(0),
            };
            let stats = RenderStats {
                gpu: GpuTiming::Measured(GpuTimes {
                    scene: ms(scene),
                    ..Default::default()
                }),
                ..Default::default()
            };
            p.frame(0.01, cpu, ms(2), &stats);
        }
        p.renew(1.0, || None);
        let costs = p.report.costs;
        assert_eq!((costs.game, costs.ui, costs.render), (ms(3), ms(3), ms(3)));
        let GpuTiming::Measured(gpu) = costs.gpu else {
            panic!("{costs:?}");
        };
        assert_eq!(gpu.total(), ms(3));
        p.frame(0.01, CpuTimes::default(), ms(0), &RenderStats::default());
        assert_eq!(p.report.costs.gpu, GpuTiming::Off);
    }
}
