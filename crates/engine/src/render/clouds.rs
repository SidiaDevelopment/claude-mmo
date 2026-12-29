//! Clouds with a thickness, for a calculated sky. In each frame a quarter of the
//! pixels of a smaller picture is calculated by walking through the clouds
//! (`clouds.wgsl`); the others come from the last frames, each from where it was
//! seen then (`clouds_join.wgsl`). The pass of the sky lays the result behind the
//! scene (`sky_volume.wgsl`). A second small picture has the shadows on the ground.
//!
//! Exists only while the game has set a [`Cloudscape`].

use bytemuck::{Pod, Zeroable};
use glam::{DVec2, Vec2, Vec3};

use super::gpu_timer::{GpuTimer, Pass};
use super::stats::texture_bytes;
use crate::sky::SkyLight;
use crate::{Camera, CloudQuality, Cloudscape, Night, Sky};

/// Of the pictures with three dimensions, along each side.
const SHAPE_SIDE: u32 = 128;
const DETAIL_SIDE: u32 = 64;
const NOISE_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::R8Unorm;
const COLOR_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba16Float;
const DISTANCE_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::R32Float;
const KNOWN_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::R8Unorm;
/// Metres after which each repeats; the same is in the shader.
const MAP_LARGE: f64 = 26000.0;
const MAP_SMALL: f64 = 9400.0;
const SHAPE: f64 = 3900.0;
const DETAIL: f64 = 640.0;
/// The picture of the shadows: pixels along a side, and metres of one (also in the
/// shader).
const SHADOW_SIDE: u32 = 512;
const SHADOW_PIXEL: f32 = 2000.0 / SHADOW_SIDE as f32;
/// Shadows fade out from this part of the way to the edge on (also in `sky.wgsl`).
const SHADOW_FULL: f32 = 0.8;
/// Metres beyond the end of the fog that still have shadows: with a low sun, what is
/// high up looks for its shadow that far aside.
const SHADOW_MARGIN: f32 = 100.0;
/// How much light a metre of the thickest cloud takes away. Less than in reality,
/// where nothing at all shines through a small cumulus.
const TAKEN: f32 = 0.030;
/// How much of an old pixel a new one replaces at least while something moves.
const REPLACED: f32 = 0.1;
/// If the clouds moved further than this between two frames, in metres, it is
/// another time.
const JUMP: f64 = 60.0;

/// See `CloudModel` in the shader.
#[derive(Clone, Copy, Default, Debug, PartialEq, Pod, Zeroable)]
#[repr(C)]
struct CloudModel {
    layer: [f32; 4],
    map_offsets: [f32; 4],
    shape_offset: [f32; 4],
    detail_offset: [f32; 4],
    to_light: [f32; 4],
    light: [f32; 4],
    sizes: [f32; 4],
    now: [f32; 4],
    steps: [f32; 4],
    shadow: [f32; 4],
    slope: [f32; 4],
    moved: [f32; 4],
    old_forward: [f32; 4],
    old_right: [f32; 4],
    old_up: [f32; 4],
    front: [f32; 4],
    sides: [f32; 4],
}

/// What `sky.wgsl` needs to know of the shadows.
#[derive(Clone, Copy, Default, Debug, PartialEq, Pod, Zeroable)]
#[repr(C)]
pub(super) struct ShadowPlace {
    middle: [f32; 4],
    slope: [f32; 4],
}

/// How many pixels of the picture of the shadows are needed along a side if one sees no
/// further than `sight`. An even number, so that the pixels stay in their places.
fn shadow_side(sight: f32) -> u32 {
    let metres = 2.0 * (sight + SHADOW_MARGIN) / SHADOW_FULL;
    let side = (metres / SHADOW_PIXEL)
        .ceil()
        .clamp(2.0, SHADOW_SIDE as f32) as u32;
    side.next_multiple_of(2)
}

/// What a frame looks like from where.
#[derive(Clone, Copy)]
struct View {
    position: Vec3,
    /// To the edges of the picture, at a distance of 1.
    forward: Vec3,
    right: Vec3,
    up: Vec3,
}

impl View {
    fn new(camera: &Camera, size: (u32, u32)) -> Self {
        let forward = (camera.target - camera.position).normalize_or(Vec3::NEG_Z);
        let right = forward.cross(camera.up).normalize_or(Vec3::X);
        let tan = (camera.fov_y * 0.5).tan();
        Self {
            position: camera.position,
            forward,
            right: right * tan * (size.0 as f32 / size.1 as f32),
            up: right.cross(forward) * tan,
        }
    }
}

/// Everything about the clouds that comes from the scene.
pub(super) struct CloudInput<'a> {
    pub settings: &'a Cloudscape,
    pub sky: &'a Sky,
    pub night: Option<&'a Night>,
    pub to_sun: Vec3,
    /// To what throws the shadows of the scene.
    pub to_main_light: Vec3,
    pub light: &'a SkyLight,
    /// Whether the light is another one all of a sudden.
    pub new_light: bool,
    pub camera: &'a Camera,
    /// Metres beyond which fog hides everything; infinite without fog.
    pub sight: f32,
    /// Of the window.
    pub size: (u32, u32),
    /// Where the wind in the grass blows to.
    pub wind: Vec2,
    pub clock: f64,
}

/// How far the clouds have moved. With a clock that runs it is added up, so that a
/// wind that turns does not move them all at once.
#[derive(Debug, Default)]
struct Drift {
    metres: DVec2,
    /// Seconds for which they have changed their shape.
    changed: f64,
    clock: Option<f64>,
}

impl Drift {
    /// Returns how far that was since the last time.
    fn go_on(&mut self, velocity: Vec2, evolution: f32, fixed: Option<f64>, clock: f64) -> DVec2 {
        let before = self.metres;
        let velocity = velocity.as_dvec2();
        let evolution = f64::from(evolution);
        match (fixed, self.clock) {
            (Some(time), _) => {
                self.metres = velocity * time;
                self.changed = evolution * time;
                self.clock = None;
            }
            (None, Some(last)) => {
                let seconds = (clock - last).max(0.0);
                self.metres += velocity * seconds;
                self.changed += evolution * seconds;
                self.clock = Some(clock);
            }
            (None, None) => {
                self.metres = velocity * clock;
                self.changed = evolution * clock;
                self.clock = Some(clock);
            }
        }
        self.metres - before
    }
}

struct Level {
    /// Part of the resolution of the window.
    scale: f32,
    steps: f32,
    light_steps: f32,
}

fn level(quality: CloudQuality) -> Option<Level> {
    let level = |scale, steps, light_steps| {
        Some(Level {
            scale,
            steps,
            light_steps,
        })
    };
    match quality {
        CloudQuality::Off => None,
        CloudQuality::Low => level(0.5, 40.0, 4.0),
        CloudQuality::Medium => level(2.0 / 3.0, 64.0, 4.0),
        CloudQuality::High => level(1.0, 96.0, 5.0),
    }
}

/// The new pixels of each 2 x 2, frame after frame.
const ORDER: [[f32; 2]; 4] = [[0.0, 0.0], [1.0, 1.0], [1.0, 0.0], [0.0, 1.0]];

struct Pictures {
    /// Of the joined picture and of the part of it that is new in each frame.
    size: (u32, u32),
    new_size: (u32, u32),
    new_color: wgpu::TextureView,
    new_distance: wgpu::TextureView,
    /// This frame's and the last one's, taking turns.
    joined: [[wgpu::TextureView; 2]; 2],
    /// For writing the first or the second of them.
    inputs: [wgpu::BindGroup; 2],
    /// For drawing the sky with the first or the second.
    results: [wgpu::BindGroup; 2],
    bytes: u64,
}

pub(super) struct Clouds {
    model: wgpu::Buffer,
    /// Group 1 of the passes in here.
    own: wgpu::BindGroup,
    nothing: wgpu::BindGroup,
    join_layout: wgpu::BindGroupLayout,
    result_layout: wgpu::BindGroupLayout,
    smoothly: wgpu::Sampler,
    walk: wgpu::RenderPipeline,
    join: wgpu::RenderPipeline,
    shade: wgpu::RenderPipeline,
    draw: wgpu::RenderPipeline,
    shadow: wgpu::TextureView,
    pictures: Option<Pictures>,
    noise_bytes: u64,
    drift: Drift,
    /// Frames since there is a picture to continue.
    frames: u64,
    last_view: Option<View>,
    last_settings: Option<Cloudscape>,
    /// What the last frame was calculated with, without what changes always.
    last_model: Option<CloudModel>,
    /// Which of the two pictures the last frame wrote.
    written: usize,
}

fn texture(
    device: &wgpu::Device,
    label: &str,
    size: [u32; 3],
    dimension: wgpu::TextureDimension,
    format: wgpu::TextureFormat,
) -> wgpu::Texture {
    device.create_texture(&wgpu::TextureDescriptor {
        label: Some(label),
        size: wgpu::Extent3d {
            width: size[0],
            height: size[1],
            depth_or_array_layers: size[2],
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension,
        format,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::RENDER_ATTACHMENT,
        view_formats: &[],
    })
}

fn pipeline(
    device: &wgpu::Device,
    shader: &wgpu::ShaderModule,
    layout: &wgpu::PipelineLayout,
    entries: [&str; 2],
    formats: &[wgpu::TextureFormat],
    constants: &[(&str, f64)],
) -> wgpu::RenderPipeline {
    let targets: Vec<_> = formats
        .iter()
        .map(|format| Some((*format).into()))
        .collect();
    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some(entries[1]),
        layout: Some(layout),
        vertex: wgpu::VertexState {
            module: shader,
            entry_point: Some(entries[0]),
            compilation_options: Default::default(),
            buffers: &[],
        },
        primitive: Default::default(),
        depth_stencil: None,
        multisample: Default::default(),
        fragment: Some(wgpu::FragmentState {
            module: shader,
            entry_point: Some(entries[1]),
            compilation_options: wgpu::PipelineCompilationOptions {
                constants,
                ..Default::default()
            },
            targets: &targets,
        }),
        multiview_mask: None,
        cache: None,
    })
}

fn picture_entry(
    binding: u32,
    view_dimension: wgpu::TextureViewDimension,
    filterable: bool,
) -> wgpu::BindGroupLayoutEntry {
    wgpu::BindGroupLayoutEntry {
        binding,
        visibility: wgpu::ShaderStages::FRAGMENT,
        ty: wgpu::BindingType::Texture {
            sample_type: wgpu::TextureSampleType::Float { filterable },
            view_dimension,
            multisampled: false,
        },
        count: None,
    }
}

fn sampler_entry(binding: u32) -> wgpu::BindGroupLayoutEntry {
    wgpu::BindGroupLayoutEntry {
        binding,
        visibility: wgpu::ShaderStages::FRAGMENT,
        ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
        count: None,
    }
}

fn attachment(
    view: &wgpu::TextureView,
    slice: Option<u32>,
) -> Option<wgpu::RenderPassColorAttachment<'_>> {
    Some(wgpu::RenderPassColorAttachment {
        view,
        depth_slice: slice,
        resolve_target: None,
        ops: wgpu::Operations {
            load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
            store: wgpu::StoreOp::Store,
        },
    })
}

/// Fills the two pictures with three dimensions, on the graphics card.
pub(super) fn make_noise(
    device: &wgpu::Device,
    encoder: &mut wgpu::CommandEncoder,
) -> [wgpu::Texture; 2] {
    let shader = device.create_shader_module(wgpu::include_wgsl!("cloud_noise.wgsl"));
    let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
        label: Some("cloud noise"),
        bind_group_layouts: &[],
        immediate_size: 0,
    });
    [
        ("cloud shapes", "fs_shape", SHAPE_SIDE),
        ("cloud details", "fs_detail", DETAIL_SIDE),
    ]
    .map(|(label, entry, side)| {
        let picture = texture(
            device,
            label,
            [side; 3],
            wgpu::TextureDimension::D3,
            NOISE_FORMAT,
        );
        let view = picture.create_view(&Default::default());
        let fill = pipeline(
            device,
            &shader,
            &layout,
            ["vs_slice", entry],
            &[NOISE_FORMAT],
            &[("SIDE", f64::from(side))],
        );
        for slice in 0..side {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some(label),
                color_attachments: &[attachment(&view, Some(slice))],
                ..Default::default()
            });
            pass.set_pipeline(&fill);
            pass.draw(0..3, slice..slice + 1);
        }
        picture
    })
}

impl Clouds {
    /// Layouts of group 0 and 3. `samples`: of the scene that they are drawn into.
    pub fn new(
        device: &wgpu::Device,
        encoder: &mut wgpu::CommandEncoder,
        [globals, sky]: [&wgpu::BindGroupLayout; 2],
        samples: u32,
    ) -> Self {
        let layout = |label, entries: &[wgpu::BindGroupLayoutEntry]| {
            device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                label: Some(label),
                entries,
            })
        };
        use wgpu::TextureViewDimension::{D2, D3};
        let own_layout = layout(
            "clouds",
            &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: wgpu::BufferSize::new(size_of::<CloudModel>() as u64),
                    },
                    count: None,
                },
                picture_entry(1, D3, true),
                picture_entry(2, D3, true),
                sampler_entry(3),
            ],
        );
        let join_layout = layout(
            "joining clouds",
            &[
                picture_entry(0, D2, true),
                picture_entry(1, D2, false),
                picture_entry(2, D2, true),
                picture_entry(3, D2, true),
                sampler_entry(4),
            ],
        );
        let result_layout = layout("cloud picture", &[picture_entry(0, D2, true)]);
        // See `SkyPass::nothing`.
        let no_entries = layout("nothing", &[]);
        let nothing = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("nothing"),
            layout: &no_entries,
            entries: &[],
        });

        let noise = make_noise(device, encoder);
        let model = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("clouds"),
            size: size_of::<CloudModel>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let sampler = |label, address_mode| {
            device.create_sampler(&wgpu::SamplerDescriptor {
                label: Some(label),
                address_mode_u: address_mode,
                address_mode_v: address_mode,
                address_mode_w: address_mode,
                mag_filter: wgpu::FilterMode::Linear,
                min_filter: wgpu::FilterMode::Linear,
                ..Default::default()
            })
        };
        let repeating = sampler("clouds", wgpu::AddressMode::Repeat);
        let views = noise.each_ref().map(|t| t.create_view(&Default::default()));
        let own = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("clouds"),
            layout: &own_layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: model.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::TextureView(&views[0]),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: wgpu::BindingResource::TextureView(&views[1]),
                },
                wgpu::BindGroupEntry {
                    binding: 3,
                    resource: wgpu::BindingResource::Sampler(&repeating),
                },
            ],
        });

        let module = |label, source: &'static str| {
            device.create_shader_module(wgpu::ShaderModuleDescriptor {
                label: Some(label),
                source: wgpu::ShaderSource::Wgsl(source.into()),
            })
        };
        let walking = module(
            "clouds",
            concat!(
                include_str!("tone.wgsl"),
                include_str!("common.wgsl"),
                include_str!("sky.wgsl"),
                include_str!("clouds.wgsl")
            ),
        );
        let joining = module(
            "joining clouds",
            concat!(
                include_str!("tone.wgsl"),
                include_str!("common.wgsl"),
                include_str!("sky.wgsl"),
                include_str!("clouds.wgsl"),
                include_str!("cloud_sharp.wgsl"),
                include_str!("clouds_join.wgsl")
            ),
        );
        let pipeline_layout = |second: &wgpu::BindGroupLayout| {
            device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some("clouds"),
                bind_group_layouts: &[Some(globals), Some(&own_layout), Some(second), Some(sky)],
                immediate_size: 0,
            })
        };
        let alone = pipeline_layout(&no_entries);
        let shadow = texture(
            device,
            "cloud shadows",
            [SHADOW_SIDE, SHADOW_SIDE, 1],
            wgpu::TextureDimension::D2,
            NOISE_FORMAT,
        );
        Self {
            walk: pipeline(
                device,
                &walking,
                &alone,
                ["vs_full", "fs_walk"],
                &[COLOR_FORMAT, DISTANCE_FORMAT],
                &[],
            ),
            shade: pipeline(
                device,
                &walking,
                &alone,
                ["vs_full", "fs_shadow"],
                &[NOISE_FORMAT],
                &[],
            ),
            join: pipeline(
                device,
                &joining,
                &pipeline_layout(&join_layout),
                ["vs_full", "fs_join"],
                &[COLOR_FORMAT, KNOWN_FORMAT],
                &[],
            ),
            draw: super::sky::volume_pipeline(
                device,
                [globals, &result_layout, &no_entries, sky],
                samples,
            ),
            noise_bytes: noise.iter().map(texture_bytes).sum::<u64>() + texture_bytes(&shadow),
            shadow: shadow.create_view(&Default::default()),
            smoothly: sampler("cloud picture", wgpu::AddressMode::ClampToEdge),
            model,
            own,
            nothing,
            join_layout,
            result_layout,
            pictures: None,
            drift: Drift::default(),
            frames: 0,
            last_view: None,
            last_settings: None,
            last_model: None,
            written: 0,
        }
    }

    pub fn shadow(&self) -> &wgpu::TextureView {
        &self.shadow
    }

    pub fn buffer_bytes(&self) -> u64 {
        self.model.size()
    }

    /// Number and bytes.
    pub fn textures(&self) -> (usize, u64) {
        let pictures = self.pictures.as_ref();
        (
            3 + pictures.map_or(0, |_| 6),
            self.noise_bytes + pictures.map_or(0, |p| p.bytes),
        )
    }

    fn make_pictures(&self, device: &wgpu::Device, size: (u32, u32)) -> Pictures {
        let new_size = (size.0.div_ceil(2), size.1.div_ceil(2));
        let mut bytes = 0;
        let mut picture = |label, size: (u32, u32), format| {
            let size = [size.0, size.1, 1];
            let made = texture(device, label, size, wgpu::TextureDimension::D2, format);
            bytes += texture_bytes(&made);
            made.create_view(&Default::default())
        };
        let new_color = picture("new clouds", new_size, COLOR_FORMAT);
        let new_distance = picture("distance of new clouds", new_size, DISTANCE_FORMAT);
        let joined = [0, 1].map(|_| {
            [
                picture("clouds", size, COLOR_FORMAT),
                picture("known clouds", size, KNOWN_FORMAT),
            ]
        });
        let inputs = [0, 1].map(|i| {
            let [old_color, old_known] = &joined[1 - i];
            let views = [&new_color, &new_distance, old_color, old_known];
            let views = views.map(wgpu::BindingResource::TextureView);
            let sampler = [wgpu::BindingResource::Sampler(&self.smoothly)];
            let mut entries = Vec::new();
            for (binding, resource) in (0..).zip(views.into_iter().chain(sampler)) {
                entries.push(wgpu::BindGroupEntry { binding, resource });
            }
            device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("joining clouds"),
                layout: &self.join_layout,
                entries: &entries,
            })
        });
        let results = [0, 1].map(|i| {
            device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("cloud picture"),
                layout: &self.result_layout,
                entries: &[wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(&joined[i][0]),
                }],
            })
        });
        Pictures {
            size,
            new_size,
            new_color,
            new_distance,
            joined,
            inputs,
            results,
            bytes,
        }
    }

    /// Call when there will be no clouds in this frame.
    pub fn pause(&mut self) {
        self.frames = 0;
        self.pictures = None;
    }

    /// Calculates the clouds of a frame. `groups`: globals and the sky, without
    /// what is written here. Returns where the shadows are.
    pub fn record(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        input: &CloudInput,
        groups: [&wgpu::BindGroup; 2],
        timer: &GpuTimer,
    ) -> ShadowPlace {
        let Some(level) = level(input.settings.quality) else {
            return ShadowPlace::default();
        };
        let part = |pixels: u32| ((pixels as f32 * level.scale).ceil() as u32).max(2);
        let size = (part(input.size.0), part(input.size.1));
        let pictures = match self.pictures.take() {
            Some(pictures) if pictures.size == size => pictures,
            _ => {
                self.frames = 0;
                self.make_pictures(device, size)
            }
        };
        let model = self.advance(input, &level, &pictures);
        queue.write_buffer(&self.model, 0, bytemuck::bytes_of(&model));

        let has_shadows = model.shadow[3] > 0.0;
        // Of the picture of the shadows only what is not behind the fog.
        let side = model.shadow[2] / SHADOW_PIXEL;
        let mut run = |label,
                       side: Option<f32>,
                       pipeline: &wgpu::RenderPipeline,
                       second: &wgpu::BindGroup,
                       attachments: &[Option<wgpu::RenderPassColorAttachment>],
                       timestamp_writes| {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some(label),
                color_attachments: attachments,
                timestamp_writes,
                ..Default::default()
            });
            if let Some(side) = side {
                pass.set_viewport(0.0, 0.0, side, side, 0.0, 1.0);
            }
            pass.set_pipeline(pipeline);
            pass.set_bind_group(0, groups[0], &[]);
            pass.set_bind_group(1, &self.own, &[]);
            pass.set_bind_group(2, second, &[]);
            pass.set_bind_group(3, groups[1], &[]);
            pass.draw(0..3, 0..1);
        };
        if has_shadows {
            let to = [attachment(&self.shadow, None)];
            run(
                "cloud shadows",
                Some(side),
                &self.shade,
                &self.nothing,
                &to,
                timer.writes(Pass::CloudShadows),
            );
        }
        let (begin, end) = timer.span(Pass::Clouds);
        let to = [
            attachment(&pictures.new_color, None),
            attachment(&pictures.new_distance, None),
        ];
        run("clouds", None, &self.walk, &self.nothing, &to, begin);
        self.written = 1 - self.written;
        let [color, known] = &pictures.joined[self.written];
        let to = [attachment(color, None), attachment(known, None)];
        let second = &pictures.inputs[self.written];
        run("joining clouds", None, &self.join, second, &to, end);
        self.pictures = Some(pictures);
        if has_shadows {
            ShadowPlace {
                middle: [
                    model.shadow[0],
                    model.shadow[1],
                    1.0 / model.shadow[2],
                    side / SHADOW_SIDE as f32,
                ],
                slope: model.slope,
            }
        } else {
            ShadowPlace::default()
        }
    }

    /// One frame further.
    fn advance(&mut self, input: &CloudInput, level: &Level, pictures: &Pictures) -> CloudModel {
        let number = |value: f32, low: f32, high: f32| {
            if value.is_finite() {
                value.clamp(low, high)
            } else {
                low
            }
        };
        let settings = input.settings;
        let clouds = &input.sky.clouds;
        let velocity = settings
            .velocity
            .unwrap_or_else(|| input.wind.normalize_or(Vec2::X) * clouds.velocity.length());
        let velocity = if velocity.is_finite() {
            velocity
        } else {
            Vec2::ZERO
        };
        let evolution = number(settings.evolution, 0.0, 100.0);
        let mut shift = self
            .drift
            .go_on(velocity, evolution, clouds.time, input.clock);
        let view = View::new(input.camera, input.size);
        let mut last = self.last_view.replace(view).unwrap_or(view);
        let same = self.last_settings.replace(*settings) == Some(*settings);
        if !same || input.new_light || shift.length() > JUMP {
            self.frames = 0;
        }
        let now = ORDER[(self.frames % 4) as usize];
        let between = ((self.frames / 4) as f64 * 0.618_033_988_75).fract() as f32;
        let has_old = self.frames > 0;
        if !has_old {
            (last, shift) = (view, DVec2::ZERO);
        }
        self.frames += 1;

        // Of the two only one has light worth mentioning at any time.
        let sun = input.light.cloud_lit * SUN;
        let moon = input.light.cloud_moonlit * MOON;
        let (to_light, light) = match input.night {
            Some(night) if moon.max_element() > sun.max_element() => (night.to_moon(), moon),
            _ => (input.to_sun, sun),
        };
        // Lower, the shadows would come from clouds far away.
        let to_main = input.to_main_light;
        let slope = Vec2::new(to_main.x, to_main.z) / to_main.y.max(0.12);
        // Under a closed layer `Sky::light` is weak already.
        let cover = number(clouds.cover, 0.0, 1.0);
        let shadows = number(settings.shadows, 0.0, 1.0)
            * (1.0 - cover.powi(3))
            * ((to_main.y - 0.03) / 0.12).clamp(0.0, 1.0);
        // It moves in whole pixels, so that the edges of the shadows stand still.
        let pixel = SHADOW_PIXEL;
        let middle = (Vec2::new(view.position.x, view.position.z) / pixel).round() * pixel;
        let shadow_size = shadow_side(input.sight) as f32 * pixel;

        // Only the part of the way within a picture, which repeats: 32 bits are
        // not enough for all of it.
        let drift = self.drift.metres;
        let scale = number(settings.scale, 0.1, 10.0);
        let along =
            |way: f64, metres: f64| -(way / (metres * f64::from(scale))).rem_euclid(1.0) as f32;
        let base = number(settings.base, -1e4, 1e5);
        let top = number(settings.top, base + 50.0, base + 2e4);
        // They change by sinking through the noise.
        let sunk = -self.drift.changed * 1.6;
        let mut model = CloudModel {
            layer: [
                base,
                top,
                TAKEN * number(settings.density, 0.0, 20.0),
                cover,
            ],
            map_offsets: [
                along(drift.x, MAP_LARGE),
                along(drift.y, MAP_LARGE),
                along(drift.x * 1.06, MAP_SMALL),
                along(drift.y * 1.06, MAP_SMALL),
            ],
            shape_offset: [
                along(drift.x, SHAPE),
                along(sunk, SHAPE),
                along(drift.y, SHAPE),
                0.0,
            ],
            detail_offset: [
                along(drift.x, DETAIL),
                along(sunk * 1.7, DETAIL),
                along(drift.y, DETAIL),
                0.0,
            ],
            to_light: below(to_light).extend(0.0).to_array(),
            light: light.extend(0.0).to_array(),
            sizes: [
                pictures.size.0 as f32,
                pictures.size.1 as f32,
                pictures.new_size.0 as f32,
                pictures.new_size.1 as f32,
            ],
            now: [0.0; 4],
            steps: [
                level.steps,
                level.light_steps,
                // Metres after which a third of a cloud is left in the haze.
                24000.0 / (0.6 + 0.4 * number(input.sky.haze, 0.0, 20.0)),
                0.0,
            ],
            shadow: [middle.x, middle.y, shadow_size, shadows],
            slope: [slope.x, slope.y, view.position.y, scale],
            moved: (view.position - last.position - Vec3::new(shift.x as f32, 0.0, shift.y as f32))
                .extend(0.0)
                .to_array(),
            old_forward: last.forward.extend(0.0).to_array(),
            old_right: last.right.extend(0.0).to_array(),
            old_up: last.up.extend(0.0).to_array(),
            ..front_of(clouds)
        };
        let still = self.last_model.replace(model) == Some(model);
        model.now = [
            now[0],
            now[1],
            f32::from(u8::from(has_old)),
            if still { 0.0 } else { REPLACED },
        ];
        model.steps[3] = between;
        model.light[3] = ((self.frames / 4) as f64 * 0.754_877_666).fract() as f32;
        model
    }

    /// In the scene pass, instead of the sky without them.
    pub fn draw(&self, pass: &mut wgpu::RenderPass<'_>) -> bool {
        let Some(pictures) = &self.pictures else {
            return false;
        };
        pass.set_pipeline(&self.draw);
        pass.set_bind_group(1, &pictures.results[self.written], &[]);
        pass.set_bind_group(2, &self.nothing, &[]);
        pass.draw(0..3, 0..1);
        true
    }
}

/// The part of the model that is about a [`CloudFront`](crate::CloudFront).
fn front_of(clouds: &crate::Clouds) -> CloudModel {
    let whole = |f: &crate::CloudFront| {
        let sides = [&f.ahead, &f.behind].map(|s| [s.cover, s.brightness]);
        f.toward.is_finite()
            && f.edge.is_finite()
            && f.width.is_finite()
            && sides.iter().flatten().all(|n| n.is_finite())
    };
    let Some(front) = clouds.front.filter(whole) else {
        return CloudModel::default();
    };
    let toward = front.toward.normalize_or(Vec2::X);
    let side = |s: crate::CloudSide| [s.cover.clamp(0.0, 1.0), s.brightness.clamp(0.0, 20.0)];
    let (ahead, behind) = (side(front.ahead), side(front.behind));
    CloudModel {
        front: [
            toward.x,
            toward.y,
            front.edge.clamp(-1e6, 1e6),
            1.0 / front.width.max(100.0),
        ],
        sides: [ahead[0], ahead[1], behind[0], behind[1]],
        ..CloudModel::default()
    }
}

/// Clouds are so high that a low sun shines at them from a little below.
fn below(to_light: Vec3) -> Vec3 {
    let low = (1.0 - to_light.y / 0.25).clamp(0.0, 1.0);
    (to_light - Vec3::Y * 0.09 * low).normalize_or(Vec3::Y)
}

/// `SkyLight::cloud_lit` and `cloud_moonlit` are for the flat layer.
const SUN: f32 = 1.25;
const MOON: f32 = 1.4;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shadows_reach_beyond_the_fog_but_not_much() {
        for sight in [30.0, 155.0, 218.0, 500.0] {
            let side = shadow_side(sight);
            let full = side as f32 * SHADOW_PIXEL * 0.5 * SHADOW_FULL;
            assert!(side.is_multiple_of(2) && side <= SHADOW_SIDE);
            assert!((sight + SHADOW_MARGIN..sight + SHADOW_MARGIN + 7.0).contains(&full));
        }
        assert_eq!(shadow_side(f32::INFINITY), SHADOW_SIDE, "without fog");
        assert_eq!(shadow_side(5000.0), SHADOW_SIDE);
    }

    #[test]
    fn a_wind_that_turns_does_not_move_all_clouds() {
        let mut drift = Drift::default();
        drift.go_on(Vec2::new(10.0, 0.0), 1.0, None, 10_000.0);
        let step = drift.go_on(Vec2::new(0.0, 10.0), 1.0, None, 10_000.1);
        assert!(step.length() < 1.1, "{step}");
        // The same time is always the same place.
        let wind = Vec2::new(3.0, 1.0);
        drift.go_on(wind, 1.0, Some(500.0), 7.0);
        let there = drift.metres;
        assert_eq!(drift.go_on(wind, 1.0, Some(500.0), 9.0), DVec2::ZERO);
        assert_eq!(drift.metres, there);
        // Without a clock that jumps back.
        drift.go_on(wind, 1.0, None, 20.0);
        assert_eq!(drift.go_on(wind, 1.0, None, 19.0), DVec2::ZERO);
    }

    #[test]
    fn a_view_reaches_to_the_edges() {
        let camera = Camera::look_at(Vec3::ZERO, Vec3::NEG_Z);
        let view = View::new(&camera, (200, 100));
        assert!((view.right.length() / view.up.length() - 2.0).abs() < 1e-5);
        let edge = (view.forward + view.up).normalize();
        assert!((edge.dot(view.forward).acos() - camera.fov_y / 2.0).abs() < 1e-5);
    }
    fn globals(device: &wgpu::Device) -> wgpu::BindGroupLayout {
        device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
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
        })
    }

    fn clouds(device: &wgpu::Device) -> Clouds {
        let globals = globals(device);
        let sky = super::super::sky::SkyPass::new(device, &globals);
        let mut encoder = device.create_command_encoder(&Default::default());
        Clouds::new(device, &mut encoder, [&globals, sky.layout()], 4)
    }

    #[test]
    fn a_picture_is_finished_when_nothing_moves() {
        let (device, _queue) = wgpu::Device::noop(&wgpu::DeviceDescriptor::default());
        let mut clouds = clouds(&device);
        let level = level(CloudQuality::Medium).unwrap();
        let pictures = clouds.make_pictures(&device, (64, 32));
        let mut sky = Sky::default();
        sky.clouds.time = Some(1e7);
        let to_sun = Vec3::new(0.6, 0.8, 0.0);
        let light = crate::Light {
            direction: -to_sun,
            ..Default::default()
        };
        let cause = crate::sky::Cause::new(&sky, None, &light);
        let air = crate::scattering::Air::new(sky.haze);
        let mut calculation = crate::sky::Calculation::new(cause);
        assert!(calculation.go_on(&air, crate::sky::UP));
        let calculated = calculation.finish(&air);
        let mut run = |settings: &Cloudscape, sky: &Sky, x: f32, new_light| {
            let camera = Camera::look_at(Vec3::new(x, 0.0, 0.0), Vec3::new(x, 0.0, -9.0));
            let input = CloudInput {
                settings,
                sky,
                night: None,
                to_sun,
                to_main_light: to_sun,
                light: &calculated,
                new_light,
                camera: &camera,
                sight: 155.0,
                size: (128, 64),
                wind: Vec2::X,
                clock: 5.0,
            };
            clouds.advance(&input, &level, &pictures)
        };
        let usual = Cloudscape::default();
        let first = run(&usual, &sky, 0.0, true);
        assert_eq!(first.now[2], 0.0, "there is no old one");
        let second = run(&usual, &sky, 0.0, false);
        assert_eq!(second.now[2..], [1.0, 0.0]);
        assert!(second.map_offsets.iter().all(|o| o.abs() < 1.0));
        assert_eq!(run(&usual, &sky, 0.5, false).now[2..], [1.0, REPLACED]);
        sky.clouds.time = Some(2e7);
        assert_eq!(run(&usual, &sky, 0.5, false).now[2], 0.0, "another time");

        let strange = Cloudscape {
            base: f32::NAN,
            top: f32::NEG_INFINITY,
            density: f32::INFINITY,
            evolution: f32::NAN,
            shadows: 7.0,
            scale: f32::NAN,
            velocity: Some(Vec2::NAN),
            ..usual
        };
        let model = run(&strange, &sky, 0.5, false);
        assert!(bytemuck::cast_slice::<_, f32>(&[model])
            .iter()
            .all(|n| n.is_finite()));
        assert!(model.layer[1] > model.layer[0] && model.shadow[3] <= 1.0);
        let side = |cover| crate::CloudSide {
            cover,
            brightness: 1.0,
        };
        sky.clouds.front = Some(crate::CloudFront {
            toward: Vec2::new(3.0, 0.0),
            edge: -5000.0,
            width: 0.0,
            ahead: side(0.2),
            behind: side(9.0),
        });
        let moving = run(&usual, &sky, 0.5, false);
        assert_eq!(moving.front, [1.0, 0.0, -5000.0, 0.01]);
        assert_eq!(moving.sides, [0.2, 1.0, 1.0, 1.0]);
        assert_eq!(model.front, [0.0; 4], "nothing without one");
        sky.clouds.cover = 1.0;
        let closed = run(&usual, &sky, 0.5, false);
        assert_eq!(closed.shadow[3], 0.0, "the light is weak already");
    }

    /// `cargo test -p engine --release how_long_the_noise_takes -- --ignored --nocapture`
    #[test]
    #[ignore = "needs a graphics card, for some milliseconds"]
    fn how_long_the_noise_takes() {
        let instance = wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle());
        let adapter = pollster::block_on(instance.request_adapter(&Default::default())).unwrap();
        let (device, queue) =
            pollster::block_on(adapter.request_device(&Default::default())).unwrap();
        for _ in 0..3 {
            let start = std::time::Instant::now();
            let mut encoder = device.create_command_encoder(&Default::default());
            make_noise(&device, &mut encoder);
            let index = queue.submit([encoder.finish()]);
            let sent = start.elapsed();
            device
                .poll(wgpu::PollType::Wait {
                    submission_index: Some(index),
                    timeout: None,
                })
                .unwrap();
            println!(
                "noise: {sent:?} to send it, {:?} until it is there",
                start.elapsed()
            );
        }
        let start = std::time::Instant::now();
        clouds(&device);
        println!(
            "everything, with the sky and all shaders: {:?}",
            start.elapsed()
        );
    }
}
