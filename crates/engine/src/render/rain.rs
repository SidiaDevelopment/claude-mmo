//! Draws the rain near the camera, its splashes and bolts of lightning, after the
//! water and before the particles, whose way of blending it shares. Drops are not
//! uploaded: `rain.wgsl` calculates each from its number.
//!
//! Nothing of this exists before the game has set a [`Weather`] that needs it, and
//! there is no pass while there is neither rain nor a bolt.

use bytemuck::{Pod, Zeroable};
use glam::{DVec3, Vec3};
use wgpu::util::DeviceExt;

use super::gpu_timer::{GpuTimer, Pass};
use super::sky::SkyPass;
use super::targets::{Targets, DEPTH_FORMAT, SAMPLES, SCENE_FORMAT};
use crate::weather::{bolt, part, BoltPart};
use crate::{Camera, RainQuality, Weather};

/// Sides of the boxes with drops around the camera, in metres. Each has as many
/// drops as the others, so that there are more of them where they are seen well.
const SIDES: [f32; 4] = [9.0, 18.0, 32.0, 54.0];
/// How fast the drops of each fall, compared with each other: rain in step would
/// look like a picture that is pulled down.
const SPEEDS: [f32; 4] = [1.0, 0.93, 1.07, 0.97];
/// Metres per second.
const FALL: f32 = 9.0;
/// Seconds after which the splashes begin anew; 32 bits are not enough for all.
const SPLASH_TIME: f64 = 2048.0;
/// Of a bolt, compared with a white surface in the sun.
const BOLT: Vec3 = Vec3::new(17.0, 19.0, 24.0);

/// Drops and splashes in a cloudburst.
fn most(quality: RainQuality) -> (u32, u32) {
    match quality {
        RainQuality::Off => (0, 0),
        RainQuality::Low => (6_000, 1_200),
        RainQuality::Medium => (15_000, 3_000),
        RainQuality::High => (30_000, 6_000),
    }
}

/// See `Rain` in the shader.
#[derive(Clone, Copy, Default, Debug, Pod, Zeroable)]
#[repr(C)]
struct Model {
    layers: [[f32; 4]; 4],
    fall: [f32; 4],
    look: [f32; 4],
    cover: [f32; 4],
    flash: [f32; 4],
}

/// How far the drops of each layer have come, as a part of the side of their box.
/// Added up, or a wind that changes would move all of them at once.
#[derive(Default)]
struct Drift {
    passed: [DVec3; 4],
    clock: Option<f64>,
}

impl Drift {
    fn go_on(&mut self, velocity: Vec3, fixed: Option<f64>, clock: f64) -> [[f32; 4]; 4] {
        let seconds = match (fixed, self.clock) {
            (Some(time), _) => {
                self.passed = Default::default();
                self.clock = None;
                time
            }
            (None, last) => {
                self.clock = Some(clock);
                (clock - last.unwrap_or(clock)).clamp(0.0, 1.0)
            }
        };
        let mut layers = [[0.0; 4]; 4];
        for (i, layer) in layers.iter_mut().enumerate() {
            let step = velocity.as_dvec3() * f64::from(SPEEDS[i]) * seconds;
            let passed = self.passed[i] + step / f64::from(SIDES[i]);
            self.passed[i] = passed - passed.floor();
            *layer = self.passed[i].as_vec3().extend(SIDES[i]).to_array();
        }
        layers
    }
}

struct Pipelines {
    /// Each without and with local lights.
    streaks: [wgpu::RenderPipeline; 2],
    splashes: [wgpu::RenderPipeline; 2],
    bolt: wgpu::RenderPipeline,
    layout: wgpu::BindGroupLayout,
    model: wgpu::Buffer,
    bind_group: wgpu::BindGroup,
    /// Of the [`RainCover`](crate::RainCover) in `bind_group`; 0 is none.
    cover: u64,
    cover_bytes: u64,
}

#[derive(Default)]
pub(super) struct RainPass {
    made: Option<Pipelines>,
    drift: Drift,
    drops: u32,
    splashes: u32,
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
    pub fn buffer_bytes(&self) -> u64 {
        self.made.as_ref().map_or(0, |m| m.model.size())
            + self.bolt_parts.as_ref().map_or(0, |(b, _)| b.size())
    }

    pub fn texture_bytes(&self) -> u64 {
        self.made.as_ref().map_or(0, |m| m.cover_bytes)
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
        let flash = weather.lightning.filter(|l| has_sky && part(l.light) > 0.0);
        let shape = flash.and_then(|l| l.bolt.map(|shape| (l.place, shape)));
        self.has_bolt = shape.is_some();
        let needed = self.drops > 0 || self.has_bolt;
        // With a cover rain will come some day: better now than when it does.
        if self.made.is_none() && (needed || weather.cover.is_some()) {
            self.made = Some(Pipelines::new(device, layouts));
        }
        if !needed {
            self.drift.clock = None;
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
        let light = flash.map_or(0.0, |l| part(l.light));
        let model = Model {
            layers: self.drift.go_on(velocity, weather.time, clock),
            fall: velocity.normalize().extend(velocity.length()).to_array(),
            look: [
                2.0 * (camera.fov_y * 0.5).tan() / height.max(1) as f32,
                seconds.rem_euclid(SPLASH_TIME) as f32,
                // A drizzle has smaller drops as well.
                0.36 + 0.26 * amount,
                f32::from(u8::from(weather.cover.is_some())),
            ],
            cover: weather.cover.as_ref().map_or([0.0; 4], |c| c.place()),
            flash: (BOLT * light).extend(0.0).to_array(),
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
        if let (true, Some((parts, count))) = (self.has_bolt, &self.bolt_parts) {
            pass.set_pipeline(&made.bolt);
            pass.set_vertex_buffer(0, parts.slice(..));
            pass.draw(0..6, 0..*count);
        }
        for (pipelines, count) in [(&made.splashes, self.splashes), (&made.streaks, self.drops)] {
            if count > 0 {
                pass.set_pipeline(&pipelines[usize::from(lamps)]);
                pass.draw(0..6, 0..count);
            }
        }
    }
}

impl Pipelines {
    fn new(device: &wgpu::Device, layouts: &Layouts) -> Self {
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
        let none = cover_texture(device, (1, 1));
        Self {
            streaks: both(["vs_streak", "fs_streak"]),
            splashes: both(["vs_splash", "fs_splash"]),
            bolt: pipeline(["vs_bolt", "fs_bolt"], false, &bolt_buffer),
            bind_group: bind_group(device, &layout, &model, &none),
            layout,
            model,
            cover: 0,
            cover_bytes: 4,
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
                bytes_per_row: Some(size.0 * 4),
                rows_per_image: None,
            },
            texture.size(),
        );
        self.cover_bytes = u64::from(size.0) * u64::from(size.1) * 4;
        self.bind_group = bind_group(device, &self.layout, &self.model, &texture);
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
        format: wgpu::TextureFormat::R32Float,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
    })
}

fn bind_group(
    device: &wgpu::Device,
    layout: &wgpu::BindGroupLayout,
    model: &wgpu::Buffer,
    cover: &wgpu::Texture,
) -> wgpu::BindGroup {
    let cover = cover.create_view(&Default::default());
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
                resource: wgpu::BindingResource::TextureView(&cover),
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
    fn more_quality_is_more_drops() {
        use RainQuality::{High, Low, Medium, Off};
        assert_eq!(most(Off), (0, 0));
        let drops = [Off, Low, Medium, High].map(|q| most(q).0);
        assert!(drops.is_sorted_by(|a, b| a < b));
    }
}
