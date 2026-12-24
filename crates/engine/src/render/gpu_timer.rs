//! Measures how long the graphics device works on each pass. It writes the
//! time at the beginning and the end of a pass; the numbers can be read a few
//! frames later.

use std::cell::RefCell;
use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::Arc;
use std::time::Duration;

use super::stats::{GpuTimes, GpuTiming, PostTimes};

/// Frames whose results may be on their way. If the device is further behind,
/// some frames are not measured.
const SLOTS: usize = 4;

/// The passes that are measured. Several passes of the same kind add up.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) enum Pass {
    Shadows,
    /// Of local lights.
    LocalShadows,
    Depth,
    AmbientOcclusion,
    /// When the sun has moved; see `surroundings.rs`.
    Surroundings,
    /// Of the sky, before the scene.
    Clouds,
    Scene,
    /// With the copy of the scene that it needs.
    Water,
    Particles,
    Bloom,
    Finish,
    Ui,
}

/// More than a frame ever has.
const PASSES: usize = 16;
const TIMESTAMPS: u32 = PASSES as u32 * 2;
const BYTES: u64 = TIMESTAMPS as u64 * wgpu::QUERY_SIZE as u64;

const FREE: u8 = 0;
const WAITING: u8 = 1;
const READY: u8 = 2;

struct Slot {
    buffer: wgpu::Buffer,
    state: Arc<AtomicU8>,
    /// What the timestamps belong to, two for each.
    passes: Vec<Pass>,
}

struct Queries {
    set: wgpu::QuerySet,
    resolved: wgpu::Buffer,
    slots: [Slot; SLOTS],
    /// Nanoseconds per step of the device's clock.
    period: f32,
}

pub(super) struct GpuTimer {
    /// `None` if the device cannot do it.
    queries: Option<Queries>,
    on: bool,
    /// Slot of the frame that is being recorded, if it is measured.
    current: Option<usize>,
    /// The passes of that frame so far. Not every frame has the same ones, and
    /// timestamps that were never written must not be read, so the timestamps
    /// are handed out in the order in which they are asked for.
    recorded: RefCell<Vec<Pass>>,
    latest: Option<(GpuTimes, PostTimes)>,
    /// The part of `GpuTimes::shadows` that is for local lights.
    local_shadows: Duration,
    /// The part of `GpuTimes::scene` that is for clouds.
    clouds: Duration,
    /// The part of `GpuTimes::scene` that is for water.
    water: Duration,
}

impl GpuTimer {
    pub fn new(device: &wgpu::Device, queue: &wgpu::Queue) -> Self {
        let supported = device.features().contains(wgpu::Features::TIMESTAMP_QUERY);
        let buffer = |label, usage| {
            device.create_buffer(&wgpu::BufferDescriptor {
                label: Some(label),
                size: BYTES,
                usage,
                mapped_at_creation: false,
            })
        };
        let queries = supported.then(|| Queries {
            set: device.create_query_set(&wgpu::QuerySetDescriptor {
                label: Some("pass times"),
                ty: wgpu::QueryType::Timestamp,
                count: TIMESTAMPS,
            }),
            resolved: buffer(
                "pass times",
                wgpu::BufferUsages::QUERY_RESOLVE | wgpu::BufferUsages::COPY_SRC,
            ),
            slots: std::array::from_fn(|_| Slot {
                buffer: buffer(
                    "pass times to read",
                    wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
                ),
                state: Arc::new(AtomicU8::new(FREE)),
                passes: Vec::new(),
            }),
            period: queue.get_timestamp_period(),
        });
        Self {
            queries,
            on: false,
            current: None,
            recorded: RefCell::default(),
            latest: None,
            local_shadows: Duration::ZERO,
            clouds: Duration::ZERO,
            water: Duration::ZERO,
        }
    }

    pub fn set_on(&mut self, on: bool) {
        if !on {
            self.latest = None;
        }
        self.on = on;
    }

    /// Call before the passes of a frame are recorded: reads what has arrived
    /// and decides whether this frame is measured.
    pub fn begin_frame(&mut self) {
        self.current = None;
        self.recorded.get_mut().clear();
        let Some(queries) = &self.queries else {
            return;
        };
        for slot in &queries.slots {
            if slot.state.load(Ordering::Acquire) == READY {
                let times = slot.read(queries.period);
                let local = slot.read_one(Pass::LocalShadows, queries.period);
                let clouds = slot.read_one(Pass::Clouds, queries.period);
                let water = slot.read_one(Pass::Water, queries.period);
                slot.buffer.unmap();
                slot.state.store(FREE, Ordering::Release);
                if self.on && times.is_some() {
                    self.latest = times;
                    self.local_shadows = local;
                    self.clouds = clouds;
                    self.water = water;
                }
            }
        }
        if self.on {
            let free = |slot: &Slot| slot.state.load(Ordering::Acquire) == FREE;
            self.current = queries.slots.iter().position(free);
        }
    }

    /// For the descriptor of a pass that is certainly recorded. `None` costs
    /// nothing.
    pub fn writes(&self, pass: Pass) -> Option<wgpu::RenderPassTimestampWrites<'_>> {
        self.current?;
        let mut recorded = self.recorded.borrow_mut();
        if recorded.len() == PASSES {
            return None;
        }
        let first = recorded.len() as u32 * 2;
        recorded.push(pass);
        Some(wgpu::RenderPassTimestampWrites {
            query_set: &self.queries.as_ref()?.set,
            beginning_of_pass_write_index: Some(first),
            end_of_pass_write_index: Some(first + 1),
        })
    }

    /// The same for a pass that only calculates.
    pub fn compute_writes(&self, pass: Pass) -> Option<wgpu::ComputePassTimestampWrites<'_>> {
        let writes = self.writes(pass)?;
        Some(wgpu::ComputePassTimestampWrites {
            query_set: writes.query_set,
            beginning_of_pass_write_index: writes.beginning_of_pass_write_index,
            end_of_pass_write_index: writes.end_of_pass_write_index,
        })
    }

    /// For several passes in a row that are measured as one: the first and the
    /// last of them.
    pub fn span(
        &self,
        pass: Pass,
    ) -> (
        Option<wgpu::RenderPassTimestampWrites<'_>>,
        Option<wgpu::RenderPassTimestampWrites<'_>>,
    ) {
        let Some(both) = self.writes(pass) else {
            return (None, None);
        };
        let begin = wgpu::RenderPassTimestampWrites {
            end_of_pass_write_index: None,
            ..both.clone()
        };
        let end = wgpu::RenderPassTimestampWrites {
            beginning_of_pass_write_index: None,
            ..both
        };
        (Some(begin), Some(end))
    }

    /// Call after the last pass.
    pub fn end_frame(&mut self, encoder: &mut wgpu::CommandEncoder) {
        let (Some(queries), Some(slot)) = (&mut self.queries, self.current) else {
            return;
        };
        let recorded = self.recorded.get_mut();
        let written = recorded.len() as u32 * 2;
        encoder.resolve_query_set(&queries.set, 0..written, &queries.resolved, 0);
        let slot = &mut queries.slots[slot];
        slot.passes.clone_from(recorded);
        encoder.copy_buffer_to_buffer(&queries.resolved, 0, &slot.buffer, 0, BYTES);
    }

    /// Call after the commands were submitted. The device reports with one of
    /// the next submissions that the numbers can be read.
    pub fn submitted(&mut self) {
        let (Some(queries), Some(slot)) = (&self.queries, self.current.take()) else {
            return;
        };
        let slot = &queries.slots[slot];
        slot.state.store(WAITING, Ordering::Release);
        let state = slot.state.clone();
        slot.buffer
            .map_async(wgpu::MapMode::Read, .., move |result| {
                let next = if result.is_ok() { READY } else { FREE };
                state.store(next, Ordering::Release);
            });
    }

    pub fn timing(&self) -> GpuTiming {
        match (&self.queries, self.latest) {
            _ if !self.on => GpuTiming::Off,
            (None, _) => GpuTiming::Unsupported,
            (_, None) => GpuTiming::Pending,
            (_, Some((times, _))) => GpuTiming::Measured(times),
        }
    }

    /// Zero while nothing is measured.
    pub fn post_times(&self) -> PostTimes {
        self.latest.map(|(_, post)| post).unwrap_or_default()
    }

    /// Zero while nothing is measured.
    pub fn local_shadows(&self) -> Duration {
        self.latest.map_or(Duration::ZERO, |_| self.local_shadows)
    }

    /// Zero while nothing is measured.
    pub fn clouds(&self) -> Duration {
        self.latest.map_or(Duration::ZERO, |_| self.clouds)
    }

    /// Zero while nothing is measured.
    pub fn water(&self) -> Duration {
        self.latest.map_or(Duration::ZERO, |_| self.water)
    }
}

impl Slot {
    fn read(&self, period: f32) -> Option<(GpuTimes, PostTimes)> {
        let bytes = self.buffer.get_mapped_range(..).ok()?;
        let (stamps, _) = bytes.as_chunks::<8>();
        Some(times(
            |i| stamps.get(i).map_or(0, |s| u64::from_le_bytes(*s)),
            period,
            &self.passes,
        ))
    }

    /// All passes of this kind together.
    fn read_one(&self, pass: Pass, period: f32) -> Duration {
        let Ok(bytes) = self.buffer.get_mapped_range(..) else {
            return Duration::ZERO;
        };
        let stamp = |i: usize| {
            let stamp = bytes.as_chunks::<8>().0.get(i);
            stamp.map_or(0, |s| u64::from_le_bytes(*s))
        };
        let places = self.passes.iter().enumerate().filter(|(_, p)| **p == pass);
        let steps: u64 = places
            .map(|(place, _)| {
                // As in `times`, without what it waits for the pass before it.
                let before = place.checked_sub(1).map_or(0, |i| stamp(i * 2 + 1));
                stamp(place * 2 + 1).saturating_sub(stamp(place * 2).max(before))
            })
            .sum();
        Duration::from_nanos((steps as f64 * f64::from(period)) as u64)
    }
}

fn times(stamp: impl Fn(usize) -> u64, period: f32, passes: &[Pass]) -> (GpuTimes, PostTimes) {
    let mut times = GpuTimes::default();
    let mut post = PostTimes::default();
    let mut previous_end = 0;
    for (i, pass) in passes.iter().enumerate() {
        let (begin, end) = (stamp(i * 2), stamp(i * 2 + 1));
        // A pass counts as begun while it still waits for what the one before
        // it draws. That time belongs to the other pass.
        let begin = begin.max(previous_end);
        previous_end = begin.max(end);
        // Some drivers restart their clock now and then.
        let steps = end.saturating_sub(begin);
        let time = Duration::from_nanos((steps as f64 * f64::from(period)) as u64);
        *match pass {
            Pass::Shadows | Pass::LocalShadows => &mut times.shadows,
            Pass::Depth => &mut times.depth,
            Pass::AmbientOcclusion | Pass::Surroundings => &mut times.ambient_occlusion,
            Pass::Clouds | Pass::Scene | Pass::Water => &mut times.scene,
            Pass::Particles => &mut post.particles,
            Pass::Bloom => &mut post.bloom,
            Pass::Finish => &mut post.finish,
            Pass::Ui => &mut times.ui,
        } += time;
    }
    times.scene += post.total();
    (times, post)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn timestamps_become_times() {
        let stamps = [
            1_000, 3_000, 3_000, 3_500, 3_200, 3_750, 4_000, 5_000, 5_000, 5_250, 900, 100,
        ];
        let passes = [
            Pass::Shadows,
            Pass::AmbientOcclusion,
            Pass::AmbientOcclusion,
            Pass::Scene,
            Pass::Bloom,
            Pass::Ui,
        ];
        let (measured, post) = times(|i| stamps[i], 2.0, &passes);
        assert_eq!(measured.shadows, Duration::from_micros(4));
        // The second pass waited for the first until 3500.
        assert_eq!(measured.ambient_occlusion, Duration::from_nanos(1500));
        assert_eq!(post.bloom, Duration::from_nanos(500));
        assert_eq!(post.total(), post.bloom);
        assert_eq!(measured.scene, Duration::from_nanos(2500), "with bloom");
        assert_eq!(measured.ui, Duration::ZERO, "the clock went back");
        assert_eq!(measured.depth, Duration::ZERO, "there was no such pass");
        assert_eq!(measured.total(), Duration::from_nanos(8000));
    }

    #[test]
    fn a_device_that_cannot_measure_says_so() {
        let (device, queue) = wgpu::Device::noop(&wgpu::DeviceDescriptor::default());
        let mut timer = GpuTimer::new(&device, &queue);
        assert_eq!(timer.timing(), GpuTiming::Off);
        timer.set_on(true);
        timer.begin_frame();
        assert!(timer.writes(Pass::Scene).is_none());
        let mut encoder = device.create_command_encoder(&Default::default());
        timer.end_frame(&mut encoder);
        timer.submitted();
        assert_eq!(timer.timing(), GpuTiming::Unsupported);
    }
}
