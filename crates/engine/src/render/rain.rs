//! Draws the rain, its splashes and bolts of lightning, after the water and before the
//! particles, whose way of blending it shares. Drops near the camera are not uploaded:
//! `rain.wgsl` calculates each from its number. Farther away they are a texture that
//! falls on cylinders around the camera.
//!
//! Nothing of this exists before the game has set a [`Weather`] that needs it, and
//! there is no pass while there is neither rain nor a bolt.

use std::thread::JoinHandle;

use bytemuck::{Pod, Zeroable};
use glam::{DVec2, DVec3, Vec2, Vec3};
use wgpu::util::DeviceExt;

use super::gpu_timer::{GpuTimer, Pass};
use super::sky::SkyPass;
use super::targets::{Targets, DEPTH_FORMAT, SAMPLES, SCENE_FORMAT};
use crate::weather::{bolt, part, BoltPart};
use crate::{Camera, RainQuality, Weather};

/// Sides of the boxes with drops around the camera, in metres. How many of the drops
/// are in each is in the shader.
const SIDES: [f32; 3] = [5.0, 11.0, 23.0];
/// How fast the drops of each fall, compared with each other: rain in step would
/// look like a picture that is pulled down.
const SPEEDS: [f32; 3] = [1.0, 0.93, 1.06];
/// Metres per second.
const FALL: f32 = 8.0;
/// Seconds that a picture is exposed for, as long as a frame of a film: that far a drop
/// falls in it. Not that of the game, or rain would look different at another rate.
const EXPOSURE: f32 = 1.0 / 60.0;
/// How much of the movement of the camera is seen in the drops, and up to which speed
/// in metres per second.
const RUNNING: f32 = 0.5;
const FASTEST: f32 = 12.0;
/// Pixels of the texture with drops, and the metres that it covers; both also in the
/// shader.
const SHEET_SIDE: usize = 512;
const SHEET: f64 = 5.12;
/// After so many metres what the wind carries begins anew.
const CARRIED: f64 = 30_000.0;
/// Seconds after which the splashes begin anew; 32 bits are not enough for all.
const SPLASH_TIME: f64 = 2048.0;
/// Of a bolt, compared with a white surface in the sun.
const BOLT: Vec3 = Vec3::new(17.0, 19.0, 24.0);

/// Drops and splashes in a cloudburst.
fn most(quality: RainQuality) -> (u32, u32) {
    match quality {
        RainQuality::Off => (0, 0),
        RainQuality::Low => (9_000, 1_600),
        RainQuality::Medium => (22_000, 4_000),
        RainQuality::High => (44_000, 8_000),
    }
}

/// How many of the cylinders there are, the farthest first.
fn veils(quality: RainQuality) -> u32 {
    match quality {
        RainQuality::Off => 0,
        RainQuality::Low => 1,
        RainQuality::Medium => 2,
        RainQuality::High => 3,
    }
}

/// See `Rain` in the shader.
#[derive(Clone, Copy, Default, Debug, Pod, Zeroable)]
#[repr(C)]
struct Model {
    layers: [[f32; 4]; 3],
    streak: [f32; 4],
    look: [f32; 4],
    cover: [f32; 4],
    flash: [f32; 4],
    veil: [f32; 4],
    carried: [f32; 4],
    distant: [f32; 4],
}

/// How far the drops of each layer have come, as a part of the side of their box.
/// Added up, or a wind that changes would move all of them at once.
#[derive(Default)]
struct Drift {
    passed: [DVec3; 3],
    /// Metres of the sheets: down, and along X and Z.
    fallen: f64,
    carried: DVec2,
    clock: Option<f64>,
    /// Where the camera was, and how fast it moves, smoothed.
    eye: Option<Vec3>,
    running: Vec3,
}

impl Drift {
    fn go_on(&mut self, velocity: Vec3, fixed: Option<f64>, clock: f64) -> [[f32; 4]; 3] {
        let seconds = match (fixed, self.clock) {
            (Some(time), _) => {
                *self = Self::default();
                time
            }
            (None, last) => {
                self.clock = Some(clock);
                (clock - last.unwrap_or(clock)).clamp(0.0, 1.0)
            }
        };
        let wind = velocity.as_dvec3() * seconds;
        self.fallen = (self.fallen - wind.y).rem_euclid(SHEET);
        let carried = self.carried + DVec2::new(wind.x, wind.z);
        self.carried = carried % CARRIED;
        let mut layers = [[0.0; 4]; 3];
        for (i, layer) in layers.iter_mut().enumerate() {
            let step = velocity.as_dvec3() * f64::from(SPEEDS[i]) * seconds;
            let passed = self.passed[i] + step / f64::from(SIDES[i]);
            self.passed[i] = passed - passed.floor();
            *layer = self.passed[i].as_vec3().extend(SIDES[i]).to_array();
        }
        layers
    }

    /// How fast the camera moves, for drops that seem to come from ahead.
    fn run(&mut self, eye: Vec3, seconds: f32) -> Vec3 {
        let before = self.eye.replace(eye);
        if seconds <= 0.0 {
            return self.running;
        }
        let speed = before.map_or(Vec3::ZERO, |before| (eye - before) / seconds);
        // A camera that jumps is not a fast one.
        let speed = if speed.is_finite() && speed.length() < 60.0 {
            speed.clamp_length_max(FASTEST)
        } else {
            Vec3::ZERO
        };
        let part = 1.0 - (-seconds / 0.12).exp();
        self.running += (speed - self.running) * part;
        self.running
    }
}

struct Pipelines {
    /// Each without and with local lights.
    streaks: [wgpu::RenderPipeline; 2],
    splashes: [wgpu::RenderPipeline; 2],
    veil: wgpu::RenderPipeline,
    distant: wgpu::RenderPipeline,
    bolt: wgpu::RenderPipeline,
    layout: wgpu::BindGroupLayout,
    model: wgpu::Buffer,
    bind_group: wgpu::BindGroup,
    /// Drops for the veils.
    falling: wgpu::TextureView,
    /// Of the [`RainCover`](crate::RainCover) in `bind_group`; 0 is none.
    cover: u64,
    cover_bytes: u64,
}

#[derive(Default)]
pub(super) struct RainPass {
    made: Option<Pipelines>,
    /// They are being made before they are needed.
    warming: Option<JoinHandle<Pipelines>>,
    drift: Drift,
    drops: u32,
    splashes: u32,
    veils: u32,
    has_distant: bool,
    /// The bolt that was uploaded last: where, and its shape.
    known_bolt: Option<([f32; 3], u32)>,
    bolt_parts: Option<(wgpu::Buffer, u32)>,
    has_bolt: bool,
}

/// What it needs of the other passes when it is made.
pub(super) struct Layouts<'a> {
    pub globals: &'a wgpu::BindGroupLayout,
    pub arriving: &'a wgpu::BindGroupLayout,
    pub sky: &'a wgpu::BindGroupLayout,
}

impl RainPass {
    /// Makes what rain needs on another thread: the shaders take long.
    pub fn warm_up(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, layouts: &Layouts) {
        if self.made.is_some() || self.warming.is_some() {
            return;
        }
        let (device, queue) = (device.clone(), queue.clone());
        let globals = layouts.globals.clone();
        let (arriving, sky) = (layouts.arriving.clone(), layouts.sky.clone());
        self.warming = Some(std::thread::spawn(move || {
            let layouts = Layouts {
                globals: &globals,
                arriving: &arriving,
                sky: &sky,
            };
            Pipelines::new(&device, &queue, &layouts)
        }));
    }

    pub fn is_warm(&self) -> bool {
        self.warming.as_ref().is_none_or(JoinHandle::is_finished)
    }

    pub fn buffer_bytes(&self) -> u64 {
        self.made.as_ref().map_or(0, |m| m.model.size())
            + self.bolt_parts.as_ref().map_or(0, |(b, _)| b.size())
    }

    pub fn texture_bytes(&self) -> u64 {
        self.made
            .as_ref()
            .map_or(0, |m| m.cover_bytes + SHEET_BYTES)
    }

    /// Call before the scene is drawn. Returns whether there will be something to
    /// draw. `has_sky`: bolts belong into a calculated one.
    #[allow(clippy::too_many_arguments)]
    pub fn prepare(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        weather: &Weather,
        camera: &Camera,
        height: u32,
        clock: f64,
        has_sky: bool,
        layouts: &Layouts,
    ) -> bool {
        let amount = part(weather.rain);
        let (drops, splashes) = most(weather.quality);
        let count = |most: u32| (most as f32 * amount) as u32;
        (self.drops, self.splashes) = (count(drops), count(splashes));
        self.veils = if amount > 0.0 {
            veils(weather.quality)
        } else {
            0
        };
        let distant = weather
            .distant
            .filter(|d| has_sky && part(d.amount) > 0.0 && d.to.is_finite() && d.metres.is_finite())
            .filter(|_| weather.quality != RainQuality::Off);
        self.has_distant = distant.is_some();
        let flash = weather.lightning.filter(|l| has_sky && part(l.light) > 0.0);
        let flash = flash.or(weather
            .lightning
            .filter(|l| has_sky && part(l.channel) > 0.0));
        let lit = flash.filter(|l| part(l.channel) > 0.0);
        let shape = lit.and_then(|l| l.bolt.map(|shape| (l.place, shape)));
        self.has_bolt = shape.is_some();
        let needed = self.drops > 0 || self.has_bolt || self.has_distant;
        // With a cover rain will come some day: better now than when it does.
        if self.made.is_none() && (needed || weather.cover.is_some()) {
            // If it failed, it fails again here, where it is seen.
            let warm = self.warming.take().and_then(|warming| warming.join().ok());
            self.made = Some(warm.unwrap_or_else(|| Pipelines::new(device, queue, layouts)));
        }
        if !needed {
            self.drift.clock = None;
            self.drift.eye = None;
            return false;
        }
        let Some(made) = &mut self.made else {
            return false;
        };
        made.set_cover(device, queue, weather);
        if let Some((place, shape)) = shape {
            let wanted = (place.to_array(), shape);
            if self.known_bolt.replace(wanted) != Some(wanted) {
                let parts = bolt(place, shape);
                let buffer = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                    label: Some("bolt"),
                    contents: bytemuck::cast_slice(&parts),
                    usage: wgpu::BufferUsages::VERTEX,
                });
                self.bolt_parts = Some((buffer, parts.len() as u32));
            }
        }
        let wind = weather.wind;
        let wind = if wind.is_finite() {
            wind.clamp_length_max(20.0)
        } else {
            Default::default()
        };
        let velocity = Vec3::new(wind.x, -FALL, wind.y);
        let seconds = weather.time.unwrap_or(clock);
        let light = lit.map_or(0.0, |l| part(l.channel));
        let passed = self.drift.clock.map_or(0.0, |last| clock - last);
        let running = if weather.time.is_some() {
            Vec3::ZERO
        } else {
            self.drift.run(camera.position, passed as f32)
        };
        let streak = (velocity - running * RUNNING) * EXPOSURE;
        let slope = wind / FALL;
        let model = Model {
            layers: self.drift.go_on(velocity, weather.time, clock),
            streak: streak
                .normalize_or(Vec3::NEG_Y)
                .extend(streak.length())
                .to_array(),
            look: [
                2.0 * (camera.fov_y * 0.5).tan() / height.max(1) as f32,
                seconds.rem_euclid(SPLASH_TIME) as f32,
                // A drizzle has smaller drops as well.
                0.30 + 0.25 * amount,
                f32::from(u8::from(weather.cover.is_some())),
            ],
            cover: weather.cover.as_ref().map_or([0.0; 4], |c| c.place()),
            flash: (BOLT * light)
                .extend(lit.map_or(0.0, |l| part(l.branches)))
                .to_array(),
            distant: distant.map_or([0.0; 4], |d| {
                let to = d.to.normalize_or(Vec2::X);
                // To the clouds, but not up to the middle of the sky.
                let up = (CLOUDS / d.metres.max(100.0)).min(0.5);
                [to.x, to.y, part(d.amount), up]
            }),
            ..Model::default()
        };
        // Known only after the drops have moved.
        let model = Model {
            veil: [self.drift.fallen as f32, amount.powf(0.8), slope.x, slope.y],
            carried: [
                self.drift.carried.x as f32,
                self.drift.carried.y as f32,
                (seconds / 400.0).rem_euclid(100.0) as f32,
                0.0,
            ],
            ..model
        };
        queue.write_buffer(&made.model, 0, bytemuck::bytes_of(&model));
        true
    }

    /// Only call it if [`prepare`](Self::prepare) has said so.
    pub fn record(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        targets: &Targets,
        [globals, arriving]: [&wgpu::BindGroup; 2],
        sky: &SkyPass,
        lamps: bool,
        timer: &GpuTimer,
    ) {
        let Some(made) = &self.made else {
            return;
        };
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("rain"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: targets.color_msaa(),
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Load,
                    store: wgpu::StoreOp::Store,
                },
            })],
            depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                view: targets.depth(),
                depth_ops: None,
                stencil_ops: None,
            }),
            // Together with the particles: there are not many timestamps left.
            timestamp_writes: timer.writes(Pass::Particles),
            ..Default::default()
        });
        pass.set_bind_group(0, globals, &[]);
        pass.set_bind_group(1, &made.bind_group, &[]);
        pass.set_bind_group(2, arriving, &[]);
        pass.set_bind_group(3, sky.bind_group(), &[]);
        if self.has_distant {
            pass.set_pipeline(&made.distant);
            pass.draw(0..16 * 6, 0..1);
        }
        if let (true, Some((parts, count))) = (self.has_bolt, &self.bolt_parts) {
            pass.set_pipeline(&made.bolt);
            pass.set_vertex_buffer(0, parts.slice(..));
            pass.draw(0..6, 0..*count);
        }
        if self.veils > 0 {
            pass.set_pipeline(&made.veil);
            pass.draw(0..PIECES * 6, 0..self.veils);
        }
        for (pipelines, count) in [(&made.splashes, self.splashes), (&made.streaks, self.drops)] {
            if count > 0 {
                pass.set_pipeline(&pipelines[usize::from(lamps)]);
                pass.draw(0..6, 0..count);
            }
        }
    }
}

/// Of each cylinder with a veil; also in the shader.
const PIECES: u32 = 64;
/// Where distant rain begins, in metres.
const CLOUDS: f32 = 900.0;
/// With all its smaller versions.
const SHEET_BYTES: u64 = (SHEET_SIDE * SHEET_SIDE) as u64 * 4 / 3;

/// Drops for the veils: short soft lines, thick and thin ones, that go on at the other
/// side.
fn sheet() -> Vec<u8> {
    let mut random = 0x2545_f491_u32;
    let mut unit = || {
        random ^= random << 13;
        random ^= random >> 17;
        random ^= random << 5;
        (random >> 8) as f32 / (1u32 << 24) as f32
    };
    let mut light = vec![0.0f32; SHEET_SIDE * SHEET_SIDE];
    // As long as they fall in `EXPOSURE`, in pixels.
    let long = f64::from(FALL * EXPOSURE) / SHEET * SHEET_SIDE as f64;
    for _ in 0..2600 {
        let size = unit() * unit();
        let half = long as f32 * (0.4 + 0.4 * size);
        let (x, y) = (unit() * SHEET_SIDE as f32, unit() * SHEET_SIDE as f32);
        let strength = 0.25 + 0.75 * size;
        let rows = half.ceil() as i32;
        for down in -rows..=rows {
            for right in -1..=1 {
                let (px, py) = (x.floor() as i32 + right, y.floor() as i32 + down);
                let across = (px as f32 + 0.5 - x).abs();
                let along = (py as f32 + 0.5 - y) / half;
                let there = (1.0 - across).max(0.0) * (1.0 - along * along).max(0.0);
                let side = SHEET_SIDE as i32;
                let at = py.rem_euclid(side) * side + px.rem_euclid(side);
                light[at as usize] += there * strength;
            }
        }
    }
    light.iter().map(|l| (l.min(1.0) * 255.0) as u8).collect()
}

fn sheet_texture(device: &wgpu::Device, queue: &wgpu::Queue) -> wgpu::TextureView {
    let levels = SHEET_SIDE.ilog2() + 1;
    let texture = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("falling rain"),
        size: wgpu::Extent3d {
            width: SHEET_SIDE as u32,
            height: SHEET_SIDE as u32,
            depth_or_array_layers: 1,
        },
        mip_level_count: levels,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::R8Unorm,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
    });
    let mut pixels = sheet();
    let mut side = SHEET_SIDE;
    for level in 0..levels {
        queue.write_texture(
            wgpu::TexelCopyTextureInfo {
                mip_level: level,
                ..texture.as_image_copy()
            },
            &pixels,
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(side as u32),
                rows_per_image: None,
            },
            wgpu::Extent3d {
                width: side as u32,
                height: side as u32,
                depth_or_array_layers: 1,
            },
        );
        let half = side / 2;
        pixels = (0..half * half)
            .map(|i| {
                let first = i / half * 2 * side + i % half * 2;
                let four = [first, first + 1, first + side, first + side + 1];
                let sum: u16 = four.iter().map(|i| u16::from(pixels[*i])).sum();
                ((sum + 2) / 4) as u8
            })
            .collect();
        side = half;
    }
    texture.create_view(&Default::default())
}

impl Pipelines {
    fn new(device: &wgpu::Device, queue: &wgpu::Queue, layouts: &Layouts) -> Self {
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("rain"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: wgpu::BufferSize::new(size_of::<Model>() as u64),
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::VERTEX,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: false },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 2,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
            ],
        });
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("rain"),
            source: wgpu::ShaderSource::Wgsl(
                concat!(
                    include_str!("tone.wgsl"),
                    include_str!("common.wgsl"),
                    include_str!("sky.wgsl"),
                    include_str!("shadow.wgsl"),
                    include_str!("lights.wgsl"),
                    include_str!("rain.wgsl")
                )
                .into(),
            ),
        });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("rain"),
            bind_group_layouts: &[
                Some(layouts.globals),
                Some(&layout),
                Some(layouts.arriving),
                Some(layouts.sky),
            ],
            immediate_size: 0,
        });
        let bolt_buffer = [Some(wgpu::VertexBufferLayout {
            array_stride: size_of::<BoltPart>() as u64,
            step_mode: wgpu::VertexStepMode::Instance,
            attributes: &wgpu::vertex_attr_array![0 => Float32x4, 1 => Float32x4],
        })];
        let pipeline = |entries: [&str; 2], lamps: bool, buffers: &[_]| {
            let constants = [("LAMPS", 1.0)];
            let options = wgpu::PipelineCompilationOptions {
                constants: if lamps { &constants } else { &[] },
                ..Default::default()
            };
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some(entries[1]),
                layout: Some(&pipeline_layout),
                vertex: wgpu::VertexState {
                    module: &shader,
                    entry_point: Some(entries[0]),
                    compilation_options: options.clone(),
                    buffers,
                },
                primitive: Default::default(),
                depth_stencil: Some(wgpu::DepthStencilState {
                    format: DEPTH_FORMAT,
                    depth_write_enabled: Some(false),
                    depth_compare: Some(wgpu::CompareFunction::Less),
                    stencil: Default::default(),
                    bias: Default::default(),
                }),
                multisample: wgpu::MultisampleState {
                    count: SAMPLES,
                    ..Default::default()
                },
                fragment: Some(wgpu::FragmentState {
                    module: &shader,
                    entry_point: Some(entries[1]),
                    compilation_options: options.clone(),
                    targets: &[Some(wgpu::ColorTargetState {
                        // Bolts have no alpha: they only add light.
                        blend: Some(wgpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING),
                        ..SCENE_FORMAT.into()
                    })],
                }),
                multiview_mask: None,
                cache: None,
            })
        };
        let both = |entries| [false, true].map(|lamps| pipeline(entries, lamps, &[]));
        let model = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("rain"),
            size: size_of::<Model>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let none = cover_texture(device, (1, 1)).create_view(&Default::default());
        let falling = sheet_texture(device, queue);
        Self {
            streaks: both(["vs_streak", "fs_streak"]),
            splashes: both(["vs_splash", "fs_splash"]),
            veil: pipeline(["vs_veil", "fs_veil"], false, &[]),
            distant: pipeline(["vs_distant", "fs_distant"], false, &[]),
            bolt: pipeline(["vs_bolt", "fs_bolt"], false, &bolt_buffer),
            bind_group: bind_group(device, &layout, &model, [&none, &falling]),
            falling,
            layout,
            model,
            cover: 0,
            cover_bytes: 8,
        }
    }

    /// Uploads it once.
    fn set_cover(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, weather: &Weather) {
        let Some(cover) = weather.cover.as_ref().filter(|c| c.id() != self.cover) else {
            return;
        };
        self.cover = cover.id();
        let size = cover.size();
        let texture = cover_texture(device, size);
        queue.write_texture(
            texture.as_image_copy(),
            bytemuck::cast_slice(cover.heights()),
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(size.0 * 8),
                rows_per_image: None,
            },
            texture.size(),
        );
        self.cover_bytes = u64::from(size.0) * u64::from(size.1) * 8;
        let view = texture.create_view(&Default::default());
        self.bind_group = bind_group(device, &self.layout, &self.model, [&view, &self.falling]);
    }
}

fn cover_texture(device: &wgpu::Device, size: (u32, u32)) -> wgpu::Texture {
    device.create_texture(&wgpu::TextureDescriptor {
        label: Some("rain cover"),
        size: wgpu::Extent3d {
            width: size.0,
            height: size.1,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Rg32Float,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
    })
}

fn bind_group(
    device: &wgpu::Device,
    layout: &wgpu::BindGroupLayout,
    model: &wgpu::Buffer,
    textures: [&wgpu::TextureView; 2],
) -> wgpu::BindGroup {
    device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("rain"),
        layout,
        entries: &[
            wgpu::BindGroupEntry {
                binding: 0,
                resource: model.as_entire_binding(),
            },
            wgpu::BindGroupEntry {
                binding: 1,
                resource: wgpu::BindingResource::TextureView(textures[0]),
            },
            wgpu::BindGroupEntry {
                binding: 2,
                resource: wgpu::BindingResource::TextureView(textures[1]),
            },
        ],
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn drops_do_not_jump_when_the_wind_changes() {
        let mut drift = Drift::default();
        let calm = Vec3::new(0.0, -9.0, 0.0);
        drift.go_on(calm, None, 5000.0);
        let before = drift.go_on(calm, None, 5000.01);
        let after = drift.go_on(calm.with_x(6.0), None, 5000.02);
        for (a, b) in before.iter().zip(after) {
            assert!((a[0] - b[0]).abs() * a[3] < 0.1, "{a:?} {b:?}");
        }
        // The same time is always the same place.
        let fixed = drift.go_on(calm, Some(77.5), 1.0);
        drift.go_on(calm, None, 900.0);
        assert_eq!(drift.go_on(calm, Some(77.5), 2.0), fixed);
        assert!(fixed.iter().flatten().all(|n| n.is_finite()));
    }

    #[test]
    fn a_camera_that_jumps_is_not_running() {
        let mut drift = Drift::default();
        for i in 0..60 {
            drift.run(Vec3::X * (i as f32 * 0.1), 1.0 / 60.0);
        }
        assert!((drift.running.x - 6.0).abs() < 0.1, "{}", drift.running);
        drift.run(Vec3::Z * 900.0, 1.0 / 60.0);
        assert!(drift.running.length() < 6.0);
        assert_eq!(drift.run(Vec3::ZERO, 0.0), drift.running);
    }

    #[test]
    fn the_sheet_has_drops_and_mostly_air() {
        let sheet = sheet();
        assert_eq!(sheet.len(), SHEET_SIDE * SHEET_SIDE);
        let drops = sheet.iter().filter(|p| **p > 40).count() as f32 / sheet.len() as f32;
        assert!((0.02..0.3).contains(&drops), "{drops}");
    }

    #[test]
    fn more_quality_is_more_drops() {
        use RainQuality::{High, Low, Medium, Off};
        assert_eq!(most(Off), (0, 0));
        let drops = [Off, Low, Medium, High].map(|q| most(q).0);
        assert!(drops.is_sorted_by(|a, b| a < b));
    }
}
