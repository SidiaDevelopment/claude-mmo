//! Finds out whether anything of the water can be seen, or whether it is all behind
//! houses and hills: it needs a copy of the whole scene and a pass of its own.
//!
//! At the end of the scene pass, boxes around the water are compared with the depth of
//! what was drawn, without leaving a trace. The device counts whether anything of them
//! passes, and says so one to three frames later; nobody waits for it. So everything
//! here errs towards drawing: water counts as visible until many answers in a row have
//! said that it is not, one other answer is enough to draw it again, and after a jump
//! or a fast turn of the camera everything starts anew. The boxes are larger than the
//! water, the more so the farther away it is: that much of it can come out from behind
//! a wall before the answer is there.

use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::Arc;

use bytemuck::{Pod, Zeroable};
use glam::Vec3;

use super::targets::{DEPTH_FORMAT, SCENE_FORMAT};

/// Answers in a row that say that nothing is seen, before it is believed.
const BELIEVED: u32 = 8;
/// As long as water is seen, only one frame in so many asks: the boxes cost more than
/// 0.1 ms where water fills the picture. Once an answer says that it is hidden, all do.
const SELDOM: u32 = 8;
/// With more boxes than this the water is all around, and drawn without asking.
pub(super) const MOST_BOXES: usize = 512;
/// Frames whose answers may be on their way.
const SLOTS: usize = 4;
const BYTES: u64 = wgpu::QUERY_SIZE as u64;

/// In one frame, metres of the camera and about the angle that it turns (0.3 degrees):
/// with more, water could come into view that no answer knows about yet.
const JUMP: f32 = 0.5;
const TURN: f32 = 0.005;

/// Metres that a box is larger than what is in it, and what comes on top for each metre
/// that it is away: to the sides, and up and down.
const ASIDE: [f32; 2] = [1.5, 0.08];
const ABOVE: [f32; 2] = [0.3, 0.01];
/// Closer than this to a box, the camera may see it from inside.
const CLOSE: f32 = 0.5;

/// Lowest and highest corner.
#[derive(Debug, Clone, Copy, PartialEq, Pod, Zeroable)]
#[repr(C)]
pub(super) struct WaterBox {
    low: [f32; 3],
    high: [f32; 3],
}

impl WaterBox {
    /// Around water between these corners, for a camera there.
    pub fn around(low: Vec3, high: Vec3, eye: Vec3) -> Self {
        let away = eye.distance(eye.clamp(low, high));
        let more = |[least, part]: [f32; 2]| least + part * away;
        let more = Vec3::new(more(ASIDE), more(ABOVE), more(ASIDE));
        Self {
            low: (low - more).to_array(),
            high: (high + more).to_array(),
        }
    }

    fn is_around(&self, eye: Vec3) -> bool {
        let (low, high) = (Vec3::from(self.low), Vec3::from(self.high));
        eye.distance(eye.clamp(low, high)) < CLOSE
    }
}

/// What the answers depend on.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct View {
    pub eye: Vec3,
    pub forward: Vec3,
    pub fov: f32,
    /// Another number is another water, or another picture.
    pub what: [u64; 4],
    pub level: f32,
}

impl View {
    /// Whether what was hidden one frame ago is still about as hidden.
    fn follows(&self, last: &View) -> bool {
        self.what == last.what
            && self.eye.distance(last.eye) <= JUMP
            && self.forward.distance(last.forward) <= TURN
            && (self.fov - last.fov).abs() <= TURN
            && (self.level - last.level).abs() <= 0.02
    }
}

/// What is known from the answers.
#[derive(Debug, Default)]
pub(super) struct Tracker {
    /// Answers to questions from before this do not count any more.
    since: u64,
    /// Answers in a row that nothing is seen.
    hidden: u32,
    last: Option<View>,
    /// Frames since one asked.
    quiet: u32,
}

impl Tracker {
    /// The water counts as visible again.
    pub fn forget(&mut self) {
        self.since += 1;
        self.hidden = 0;
        self.last = None;
    }

    /// Call in every frame that has water in front of the camera.
    pub fn follow(&mut self, view: View) {
        if !self.last.is_some_and(|last| view.follows(&last)) {
            self.forget();
        }
        self.last = Some(view);
    }

    /// `asked`: what `since` was then.
    fn hear(&mut self, asked: u64, seen: bool) {
        if asked != self.since {
            return;
        }
        self.hidden = if seen { 0 } else { self.hidden + 1 };
    }

    /// Whether this frame is to ask. Call once in each that could.
    pub fn is_due(&mut self) -> bool {
        self.quiet += 1;
        let due = self.hidden > 0 || self.quiet >= SELDOM;
        if due {
            self.quiet = 0;
        }
        due
    }

    pub fn is_hidden(&self) -> bool {
        self.hidden >= BELIEVED
    }
}

const FREE: u8 = 0;
const WAITING: u8 = 1;
const READY: u8 = 2;

struct Slot {
    buffer: wgpu::Buffer,
    state: Arc<AtomicU8>,
    asked: u64,
}

/// Asks the device.
pub(super) struct WaterSeen {
    pipeline: wgpu::RenderPipeline,
    boxes: wgpu::Buffer,
    set: wgpu::QuerySet,
    resolved: wgpu::Buffer,
    slots: [Slot; SLOTS],
    /// The slot of this frame and the number of boxes, if it asks.
    current: Option<(usize, u32)>,
}

impl WaterSeen {
    /// `globals`: layout of group 0. `samples`: of the scene.
    pub fn new(device: &wgpu::Device, globals: &wgpu::BindGroupLayout, samples: u32) -> Self {
        let buffer = |label, size, usage| {
            device.create_buffer(&wgpu::BufferDescriptor {
                label: Some(label),
                size,
                usage,
                mapped_at_creation: false,
            })
        };
        Self {
            pipeline: pipeline(device, globals, samples),
            boxes: buffer(
                "boxes around water",
                (MOST_BOXES * size_of::<WaterBox>()) as u64,
                wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
            ),
            set: device.create_query_set(&wgpu::QuerySetDescriptor {
                label: Some("water seen"),
                ty: wgpu::QueryType::Occlusion,
                count: 1,
            }),
            resolved: buffer(
                "water seen",
                BYTES,
                wgpu::BufferUsages::QUERY_RESOLVE | wgpu::BufferUsages::COPY_SRC,
            ),
            slots: std::array::from_fn(|_| Slot {
                buffer: buffer(
                    "water seen to read",
                    BYTES,
                    wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
                ),
                state: Arc::new(AtomicU8::new(FREE)),
                asked: 0,
            }),
            current: None,
        }
    }

    pub fn buffer_bytes(&self) -> u64 {
        self.boxes.size() + BYTES * (1 + SLOTS as u64)
    }

    /// Call once in every frame, before anything else: passes on what has arrived.
    pub fn hear(&mut self, tracker: &mut Tracker) {
        self.current = None;
        // Whatever the order in which they arrive, one that has seen it wins.
        let mut seen = false;
        for slot in &self.slots {
            if slot.state.load(Ordering::Acquire) != READY {
                continue;
            }
            // What cannot be read could have been anything.
            let visible = slot
                .buffer
                .get_mapped_range(..)
                .map_or(true, |bytes| bytes.iter().any(|b| *b != 0));
            slot.buffer.unmap();
            slot.state.store(FREE, Ordering::Release);
            seen |= visible && slot.asked == tracker.since;
            tracker.hear(slot.asked, visible);
        }
        if seen {
            tracker.hear(tracker.since, true);
        }
    }

    /// Prepares the question of this frame, if there can be an answer.
    pub fn ask(
        &mut self,
        queue: &wgpu::Queue,
        tracker: &mut Tracker,
        boxes: &[WaterBox],
        eye: Vec3,
    ) {
        if boxes.is_empty()
            || boxes.len() > MOST_BOXES
            || !eye.is_finite()
            || boxes.iter().any(|b| b.is_around(eye))
        {
            tracker.forget();
            return;
        }
        // If the device is far behind, this frame does not ask.
        let free = |slot: &Slot| slot.state.load(Ordering::Acquire) == FREE;
        let Some(slot) = self.slots.iter().position(free) else {
            return;
        };
        self.slots[slot].asked = tracker.since;
        queue.write_buffer(&self.boxes, 0, bytemuck::cast_slice(boxes));
        self.current = Some((slot, boxes.len() as u32));
    }

    /// For the descriptor of the scene pass.
    pub fn queries(&self) -> Option<&wgpu::QuerySet> {
        self.current.map(|_| &self.set)
    }

    /// In the scene pass, after everything that hides water. Group 0 has to be there.
    pub fn draw(&self, pass: &mut wgpu::RenderPass<'_>) {
        let Some((_, count)) = self.current else {
            return;
        };
        pass.set_pipeline(&self.pipeline);
        pass.set_vertex_buffer(0, self.boxes.slice(..));
        pass.begin_occlusion_query(0);
        pass.draw(0..36, 0..count);
        pass.end_occlusion_query();
    }

    /// After that pass.
    pub fn resolve(&self, encoder: &mut wgpu::CommandEncoder) {
        if let Some((slot, _)) = self.current {
            let to = &self.slots[slot].buffer;
            encoder.resolve_query_set(&self.set, 0..1, &self.resolved, 0);
            encoder.copy_buffer_to_buffer(&self.resolved, 0, to, 0, BYTES);
        }
    }

    /// Call after the commands were submitted. The device reports with one of the next
    /// submissions that the answer can be read.
    pub fn submitted(&mut self) {
        let Some((slot, _)) = self.current.take() else {
            return;
        };
        let slot = &self.slots[slot];
        slot.state.store(WAITING, Ordering::Release);
        let state = slot.state.clone();
        slot.buffer
            .map_async(wgpu::MapMode::Read, .., move |result| {
                let next = if result.is_ok() { READY } else { FREE };
                state.store(next, Ordering::Release);
            });
    }
}

fn pipeline(
    device: &wgpu::Device,
    globals: &wgpu::BindGroupLayout,
    samples: u32,
) -> wgpu::RenderPipeline {
    let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some("boxes around water"),
        source: wgpu::ShaderSource::Wgsl(
            concat!(
                include_str!("tone.wgsl"),
                include_str!("common.wgsl"),
                include_str!("water_box.wgsl")
            )
            .into(),
        ),
    });
    let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
        label: Some("boxes around water"),
        bind_group_layouts: &[Some(globals)],
        immediate_size: 0,
    });
    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some("boxes around water"),
        layout: Some(&layout),
        vertex: wgpu::VertexState {
            module: &shader,
            entry_point: Some("vs_box"),
            compilation_options: Default::default(),
            buffers: &[Some(wgpu::VertexBufferLayout {
                array_stride: size_of::<WaterBox>() as u64,
                step_mode: wgpu::VertexStepMode::Instance,
                attributes: &wgpu::vertex_attr_array![0 => Float32x3, 1 => Float32x3],
            })],
        },
        // Both sides of each box: the camera may cut off the front.
        primitive: Default::default(),
        depth_stencil: Some(wgpu::DepthStencilState {
            format: DEPTH_FORMAT,
            depth_write_enabled: Some(false),
            depth_compare: Some(wgpu::CompareFunction::Less),
            stencil: Default::default(),
            bias: Default::default(),
        }),
        multisample: wgpu::MultisampleState {
            count: samples,
            ..Default::default()
        },
        fragment: Some(wgpu::FragmentState {
            module: &shader,
            entry_point: Some("fs_box"),
            compilation_options: Default::default(),
            targets: &[Some(wgpu::ColorTargetState {
                format: SCENE_FORMAT,
                blend: None,
                write_mask: wgpu::ColorWrites::empty(),
            })],
        }),
        multiview_mask: None,
        cache: None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn view(eye: Vec3, forward: Vec3) -> View {
        View {
            eye,
            forward,
            fov: 1.0,
            what: [1, 2, 3, 4],
            level: 0.5,
        }
    }

    fn hear(tracker: &mut Tracker, seen: bool, times: u32) {
        for _ in 0..times {
            tracker.hear(tracker.since, seen);
        }
    }

    #[test]
    fn it_is_hidden_after_many_answers_and_visible_after_one() {
        let mut tracker = Tracker::default();
        assert!(!tracker.is_hidden(), "nothing is known");
        hear(&mut tracker, false, BELIEVED - 1);
        assert!(!tracker.is_hidden());
        hear(&mut tracker, true, 1);
        hear(&mut tracker, false, BELIEVED - 1);
        assert!(!tracker.is_hidden(), "not in a row");
        hear(&mut tracker, false, 1);
        assert!(tracker.is_hidden());
        hear(&mut tracker, true, 1);
        assert!(!tracker.is_hidden());
    }

    #[test]
    fn it_asks_seldom_while_it_is_seen() {
        let mut tracker = Tracker::default();
        let asked = |tracker: &mut Tracker| (0..SELDOM * 4).filter(|_| tracker.is_due()).count();
        assert_eq!(asked(&mut tracker), 4);
        hear(&mut tracker, false, 1);
        assert_eq!(asked(&mut tracker), SELDOM as usize * 4);
        hear(&mut tracker, true, 1);
        assert_eq!(asked(&mut tracker), 4);
    }

    #[test]
    fn a_jump_or_a_turn_makes_it_visible() {
        let still = view(Vec3::ZERO, Vec3::X);
        for (next, hidden) in [
            (still, true),
            (view(Vec3::Z * 0.2, Vec3::X), true),
            (view(Vec3::Z * 3.0, Vec3::X), false),
            (view(Vec3::ZERO, Vec3::new(1.0, 0.001, 0.0)), true),
            (view(Vec3::ZERO, Vec3::new(0.99, 0.1, 0.0)), false),
            (View { fov: 0.8, ..still }, false),
            (
                View {
                    level: 0.8,
                    ..still
                },
                false,
            ),
            (
                View {
                    what: [1, 2, 3, 5],
                    ..still
                },
                false,
            ),
            (view(Vec3::NAN, Vec3::X), false),
        ] {
            let mut tracker = Tracker::default();
            tracker.follow(still);
            hear(&mut tracker, false, BELIEVED);
            assert!(tracker.is_hidden());
            let before = tracker.since;
            tracker.follow(next);
            assert_eq!(tracker.is_hidden(), hidden, "{next:?}");
            if !hidden {
                // What was asked before the jump says nothing about what is seen now.
                for _ in 0..BELIEVED {
                    tracker.hear(before, false);
                }
                assert!(!tracker.is_hidden());
            }
        }
    }

    #[test]
    fn boxes_are_larger_far_away() {
        let (low, high) = (Vec3::ZERO, Vec3::new(10.0, 1.0, 10.0));
        let near = WaterBox::around(low, high, Vec3::new(5.0, 3.0, 5.0));
        let far = WaterBox::around(low, high, Vec3::new(5.0, 1.0, 210.0));
        assert!(near.low[0] < -1.5 && near.high[1] > 1.3);
        assert!((far.low[0] + 17.5).abs() < 1e-3, "{far:?}");
        assert!((far.high[1] - 3.3).abs() < 1e-3, "{far:?}");
        assert!(near.is_around(Vec3::new(5.0, 1.5, 5.0)));
        assert!(!near.is_around(Vec3::new(5.0, 3.0, 5.0)));
    }

    /// On a pretend device, which still checks the shader and the commands.
    #[test]
    fn a_question_is_asked_only_where_it_makes_sense() {
        let (device, queue) = crate::render::gpu::noop();
        let globals = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: None,
            entries: &[wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Uniform,
                    has_dynamic_offset: false,
                    min_binding_size: None,
                },
                count: None,
            }],
        });
        let mut tracker = Tracker::default();
        for samples in [1, 4] {
            let mut water = WaterSeen::new(&device, &globals, samples);
            let eye = Vec3::new(5.0, 6.0, 5.0);
            let shape = WaterBox::around(Vec3::ZERO, Vec3::ONE, eye);
            water.ask(&queue, &mut tracker, &[], eye);
            assert!(water.queries().is_none());
            water.ask(&queue, &mut tracker, &vec![shape; MOST_BOXES + 1], eye);
            assert!(water.queries().is_none());
            water.ask(&queue, &mut tracker, &[shape], Vec3::ZERO);
            assert!(water.queries().is_none(), "from inside");
            water.ask(&queue, &mut tracker, &[shape], eye);
            assert!(water.queries().is_some());
            // The next frame, which has not looked yet.
            water.hear(&mut tracker);
            assert!(water.queries().is_none());
        }
    }
}
