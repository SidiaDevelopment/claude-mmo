//! Measures how long the graphics device works on each pass. It writes the
//! time at the beginning and the end of a pass; the numbers can be read a few
//! frames later.

use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::Arc;
use std::time::Duration;

use super::stats::{GpuTimes, GpuTiming};

/// Frames whose results may be on their way. If the device is further behind,
/// some frames are not measured.
const SLOTS: usize = 4;

/// The passes that are measured, with the number of their first timestamp.
/// Shadows come last, because a frame may have none, and timestamps that were
/// never written must not be read.
#[derive(Debug, Clone, Copy)]
pub(super) enum Pass {
    Scene = 0,
    Ui = 2,
    Shadows = 4,
}

const TIMESTAMPS: u32 = 6;
const BYTES: u64 = TIMESTAMPS as u64 * wgpu::QUERY_SIZE as u64;

const FREE: u8 = 0;
const WAITING: u8 = 1;
const READY: u8 = 2;

struct Slot {
    buffer: wgpu::Buffer,
    state: Arc<AtomicU8>,
    shadows: bool,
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
    latest: Option<GpuTimes>,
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
                shadows: false,
            }),
            period: queue.get_timestamp_period(),
        });
        Self {
            queries,
            on: false,
            current: None,
            latest: None,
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
        let Some(queries) = &self.queries else {
            return;
        };
        for slot in &queries.slots {
            if slot.state.load(Ordering::Acquire) == READY {
                let times = slot.read(queries.period);
                slot.buffer.unmap();
                slot.state.store(FREE, Ordering::Release);
                if self.on && times.is_some() {
                    self.latest = times;
                }
            }
        }
        if self.on {
            let free = |slot: &Slot| slot.state.load(Ordering::Acquire) == FREE;
            self.current = queries.slots.iter().position(free);
        }
    }

    /// For the descriptor of a pass. `None` costs nothing.
    pub fn writes(&self, pass: Pass) -> Option<wgpu::RenderPassTimestampWrites<'_>> {
        self.current?;
        let first = pass as u32;
        Some(wgpu::RenderPassTimestampWrites {
            query_set: &self.queries.as_ref()?.set,
            beginning_of_pass_write_index: Some(first),
            end_of_pass_write_index: Some(first + 1),
        })
    }

    /// Call after the last pass. `shadows`: there was a shadow pass.
    pub fn end_frame(&mut self, encoder: &mut wgpu::CommandEncoder, shadows: bool) {
        let (Some(queries), Some(slot)) = (&mut self.queries, self.current) else {
            return;
        };
        let written = if shadows {
            TIMESTAMPS
        } else {
            Pass::Shadows as u32
        };
        encoder.resolve_query_set(&queries.set, 0..written, &queries.resolved, 0);
        let slot = &mut queries.slots[slot];
        slot.shadows = shadows;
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
            (_, Some(times)) => GpuTiming::Measured(times),
        }
    }
}

impl Slot {
    fn read(&self, period: f32) -> Option<GpuTimes> {
        let bytes = self.buffer.get_mapped_range(..).ok()?;
        let (stamps, _) = bytes.as_chunks::<8>();
        Some(times(
            |i| stamps.get(i).map_or(0, |s| u64::from_le_bytes(*s)),
            period,
            self.shadows,
        ))
    }
}

fn times(stamp: impl Fn(usize) -> u64, period: f32, shadows: bool) -> GpuTimes {
    let time = |pass: Pass| {
        let first = pass as usize;
        // Some drivers restart their clock now and then.
        let steps = stamp(first + 1).saturating_sub(stamp(first));
        Duration::from_nanos((steps as f64 * f64::from(period)) as u64)
    };
    GpuTimes {
        shadows: if shadows {
            time(Pass::Shadows)
        } else {
            Duration::ZERO
        },
        scene: time(Pass::Scene),
        ui: time(Pass::Ui),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn timestamps_become_times() {
        let stamps = [1_000, 3_000, 5_000, 4_000, 0, 500];
        let measured = times(|i| stamps[i], 2.0, true);
        assert_eq!(measured.scene, Duration::from_micros(4));
        assert_eq!(measured.ui, Duration::ZERO, "the clock went back");
        assert_eq!(measured.shadows, Duration::from_micros(1));
        assert_eq!(measured.total(), Duration::from_micros(5));
        let without = times(|i| stamps[i], 2.0, false);
        assert_eq!(without.shadows, Duration::ZERO, "left from an older frame");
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
        timer.end_frame(&mut encoder, true);
        timer.submitted();
        assert_eq!(timer.timing(), GpuTiming::Unsupported);
    }
}
