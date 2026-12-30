//! Turns the shape of a place ([`Surroundings`]) into what ambient light needs to
//! know of it, on the graphics device:
//!
//! 1. The meshes are drawn into cells (`solid.wgsl`): how much hides a view
//!    through each, which way it faces and what colour it has.
//! 2. Each cell looks for the sky in a few dozen directions
//!    (`surroundings.wgsl`). This happens once for a place.
//! 3. Each cell looks for the sun, and then, in half as many cells, for what the
//!    sun lights. That is done again when the sun has moved, a layer in each
//!    frame.
//!
//! If there is light of another part of the same world already, the new one is worked out
//! beside it over some frames ([`Coming`]), and takes its place when it is finished. Where
//! only one of the two knows the light, that comes and goes slowly ([`Fade`]).
//!
//! The scene reads one picture with all results; `ambient_at` in `sky.wgsl` knows
//! what is where in it. They are parts of light, not light: how bright sun and
//! sky are is multiplied when a pixel is drawn.

use std::ops::Range;
use std::time::Instant;

use bytemuck::{Pod, Zeroable};
use glam::{Mat4, UVec3, Vec2, Vec3, Vec3Swizzles};
use wgpu::util::DeviceExt;

use super::batch::Instance;
use super::gpu_timer::{GpuTimer, Pass};
use super::mesh_pass::{INSTANCE_LAYOUT, LAYERED_VERTEX_LAYOUT, VERTEX_LAYOUT};
use super::texture::{Surface, Textures};
use crate::{Lighting, Surroundings, SurroundingsStats};

/// The same are in the shaders.
const PER_CELL: u64 = 10;
const PIXELS: u32 = 3;
/// Versions of the pictures of the cells, each half as large.
const LEVELS: u32 = 3;
/// Metres that are looked along each ray.
const REACH: f32 = 26.0;
/// Larger places get larger cells.
const MOST_CELLS: u64 = 3_200_000;
const FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8Unorm;
/// The light is calculated anew when the sun has moved by this angle (0.4 degrees),
/// as a cosine.
const MOVED: f32 = 0.999_975;
/// Frames in which the sun looks for all cells.
const SHINE_FRAMES: u32 = 4;

#[derive(Clone, Copy, Pod, Zeroable)]
#[repr(C)]
struct PlaceSettings {
    low: [f32; 4],
    cells: [u32; 4],
    to_sun: [f32; 4],
    rays: [u32; 4],
}

/// For the scene's shaders; see `Globals::surroundings` there.
pub(super) type Settings = [[f32; 4]; 4];

/// How a place is divided.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Cells {
    low: Vec3,
    /// Metres.
    side: f32,
    /// Along x, z and y.
    count: UVec3,
}

impl Cells {
    fn new(low: Vec3, high: Vec3, wanted: f32, most_side: u32, most_bytes: u64) -> Self {
        let size = high - low;
        let most = MOST_CELLS.min(most_bytes / (PER_CELL * 4));
        let mut side = wanted;
        loop {
            // The smaller versions need numbers that can be halved.
            let along = |metres: f32| ((metres / side).ceil() as u32).max(1).next_multiple_of(4);
            let count = UVec3::new(along(size.x), along(size.z), along(size.y));
            let all = count.as_u64vec3().element_product();
            // The last one has the light of the sun behind it.
            let longest = count.x.max(count.y).max(count.z * 2);
            let pixels = count.max_element() * PIXELS;
            if all <= most && longest <= most_side && pixels <= 8192 {
                return Self { low, side, count };
            }
            side *= 1.1;
        }
    }

    /// Its corners along x and z, in metres.
    fn area(&self) -> (Vec2, Vec2) {
        let low = self.low.xz();
        (low, low + self.count.xy().as_vec2() * self.side)
    }

    fn settings(&self, last: u32, to_sun: Vec3, rays: [u32; 3]) -> PlaceSettings {
        PlaceSettings {
            low: self.low.extend(self.side).to_array(),
            cells: self.count.extend(last).to_array(),
            to_sun: to_sun.extend(REACH).to_array(),
            rays: [rays[0], rays[1], rays[2], 0],
        }
    }
}

/// What has been calculated for one place.
struct Volume {
    place: u64,
    lighting: Lighting,
    cells: Cells,
    settings: wgpu::Buffer,
    shine: wgpu::BindGroup,
    gather: wgpu::BindGroup,
    out_shone: wgpu::BindGroup,
    out_result: wgpu::BindGroup,
    bytes: u64,
    /// Where the sun was for the light that is there or being calculated.
    to_sun: Vec3,
    /// Next step of that.
    step: u32,
}

impl Volume {
    /// Steps until the light of the sun is there.
    fn steps(&self) -> u32 {
        SHINE_FRAMES + self.cells.count.z / 2
    }
}

/// Frames in which the cells look for the sky, while others are shown.
const SEE_FRAMES: u32 = 8;

/// What has to be done for a new place before the sun is looked for.
struct Coming {
    volume: Volume,
    result: wgpu::TextureView,
    /// For the two below; in it is the first layer of cells.
    start: wgpu::Buffer,
    fill: Vec<(wgpu::BindGroup, wgpu::BindGroup, UVec3)>,
    see: [wgpu::BindGroup; 2],
    spread: wgpu::BindGroup,
    rays: [u32; 2],
    /// Next frame of this.
    frame: u32,
}

/// Seconds in which the light of a part of a place comes or goes.
const FADES: f32 = 0.8;
/// No frame counts as longer than this, or a slow one would be a jump.
const LONGEST: f32 = 0.05;

/// Between two places that lie partly over each other: first what the next one does not
/// have goes, then the next one is shown, and what the last one did not have comes.
struct Fade {
    /// What both have, in metres along x and z.
    both: (Vec2, Vec2),
    /// How much there is of the rest, from 0 to 1.
    rest: f32,
    /// It goes, because another place is ready; otherwise it comes.
    goes: bool,
}

impl Fade {
    fn between(a: &Cells, b: &Cells, goes: bool) -> Self {
        let ((a_low, a_high), (b_low, b_high)) = (a.area(), b.area());
        Self {
            both: (a_low.max(b_low), a_high.min(b_high)),
            rest: f32::from(u8::from(goes)),
            goes,
        }
    }

    /// Nothing is left when all is there.
    fn come(self, step: f32) -> Option<Self> {
        let rest = self.rest + step;
        (rest < 1.0).then_some(Self {
            rest,
            goes: false,
            ..self
        })
    }
}

pub(super) struct SurroundingsPass {
    /// Made when they are first needed.
    pipelines: Option<Box<Steps>>,
    /// One pixel, while there is nothing.
    nothing: wgpu::TextureView,
    result: Option<wgpu::TextureView>,
    volume: Option<Volume>,
    /// Takes its place.
    coming: Option<Box<Coming>>,
    fade: Option<Fade>,
    /// When the last frame was.
    last: Instant,
    pub sampler: wgpu::Sampler,
}

struct Steps {
    solid: Vec<(Surface, wgpu::RenderPipeline)>,
    solid_layout: wgpu::BindGroupLayout,
    read_layout: wgpu::BindGroupLayout,
    /// For three pictures and for one.
    write_layouts: [wgpu::BindGroupLayout; 2],
    fill: wgpu::ComputePipeline,
    shrink: wgpu::ComputePipeline,
    see: wgpu::ComputePipeline,
    spread: wgpu::ComputePipeline,
    shine: wgpu::ComputePipeline,
    gather: wgpu::ComputePipeline,
}

impl SurroundingsPass {
    pub fn new(device: &wgpu::Device) -> Self {
        let nothing = picture(device, "no surroundings", UVec3::ONE, 1);
        Self {
            pipelines: None,
            nothing: nothing.create_view(&Default::default()),
            result: None,
            volume: None,
            coming: None,
            fade: None,
            last: Instant::now(),
            sampler: device.create_sampler(&wgpu::SamplerDescriptor {
                label: Some("surroundings"),
                mag_filter: wgpu::FilterMode::Linear,
                min_filter: wgpu::FilterMode::Linear,
                mipmap_filter: wgpu::MipmapFilterMode::Linear,
                ..Default::default()
            }),
        }
    }

    /// For the shaders of the scene.
    pub fn result(&self) -> &wgpu::TextureView {
        self.result.as_ref().unwrap_or(&self.nothing)
    }

    /// Number and bytes.
    pub fn textures(&self) -> (usize, u64) {
        let coming = self.coming.as_ref().map(|coming| &coming.volume);
        let all = self.volume.iter().chain(coming);
        all.fold((0, 0), |(n, bytes), v| (n + 6, bytes + v.bytes))
    }

    pub fn stats(&self) -> SurroundingsStats {
        let stats = self.volume.as_ref().map(|volume| SurroundingsStats {
            cells: volume.cells.count.xzy().to_array(),
            cell: volume.cells.side,
            bytes: volume.bytes,
        });
        stats.unwrap_or_default()
    }

    pub fn settings(&self) -> Settings {
        let Some(volume) = &self.volume else {
            return Settings::default();
        };
        let Cells { low, side, count } = volume.cells;
        let size = count.xzy().as_vec3() * side;
        // Until the first light of the sun is there, it is guessed as in `Low`.
        let has_sun = volume.lighting.sun_rays() > 0 && volume.to_sun != Vec3::ZERO;
        let behind = if volume.lighting.sun_rays() > 0 {
            count.z / 2
        } else {
            0
        };
        let (rest, part) = self.fade.as_ref().map_or((1.0, [0.0; 4]), |fade| {
            let [from, to] = [fade.both.0, fade.both.1].map(|at| (at - low.xz()) / size.xz());
            (fade.rest, [from.x, from.y, to.x, to.y])
        });
        [
            low.extend(1.0).to_array(),
            [1.0 / size.x, 1.0 / size.y, 1.0 / size.z, side],
            [
                count.z as f32,
                behind as f32,
                f32::from(u8::from(has_sun)),
                rest,
            ],
            part,
        ]
    }

    /// Call before the scene is drawn. Returns whether `result` is another one.
    #[allow(clippy::too_many_arguments)]
    pub fn prepare(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        textures: &Textures,
        place: Option<&Surroundings>,
        lighting: Lighting,
        to_light: Vec3,
        at_once: bool,
        timer: &GpuTimer,
    ) -> bool {
        let now = Instant::now();
        let step = (now - self.last).as_secs_f32().min(LONGEST) / FADES;
        self.last = now;
        let Some(place) = place else {
            (self.volume, self.coming, self.fade) = (None, None, None);
            return self.result.take().is_some();
        };
        let wanted = (place.id(), lighting);
        let is = |volume: &Volume| (volume.place, volume.lighting) == wanted;
        self.coming = self.coming.take().filter(|coming| is(&coming.volume));
        // It comes back if the place that it went for is not wanted any more.
        self.fade = self.fade.take().and_then(|fade| {
            let goes = fade.goes && self.coming.is_some();
            if goes {
                Some(fade)
            } else {
                fade.come(step)
            }
        });
        let beside = |v: &Volume| !is(v) && v.lighting == lighting && !at_once;
        if let (Some(old), Some(steps)) =
            (self.volume.as_mut().filter(|v| beside(v)), &self.pipelines)
        {
            let Some(coming) = &mut self.coming else {
                let coming = steps.begin(
                    device,
                    encoder,
                    &self.sampler,
                    &self.nothing,
                    place,
                    lighting,
                );
                self.coming = Some(Box::new(coming));
                return false;
            };
            if coming.frame <= SEE_FRAMES + 1 {
                steps.go_on(queue, encoder, coming);
                steps.follow_sun(queue, encoder, old, to_light, false, timer);
                return false;
            }
            if coming.volume.step < coming.volume.steps() {
                steps.follow_sun(queue, encoder, &mut coming.volume, to_light, false, timer);
                return false;
            }
            steps.follow_sun(queue, encoder, old, to_light, false, timer);
            let (from, to) = (old.cells, coming.volume.cells);
            if from.area() != to.area() {
                let fade = self
                    .fade
                    .get_or_insert_with(|| Fade::between(&from, &to, true));
                // What the last place did not have is still coming.
                if fade.goes {
                    fade.rest -= step;
                }
                if !fade.goes || fade.rest > 0.0 {
                    return false;
                }
                self.fade = Some(Fade::between(&from, &to, false));
            }
            if let Some(coming) = self.coming.take() {
                self.volume = Some(coming.volume);
                self.result = Some(coming.result);
            }
            return true;
        }
        self.coming = None;
        let known = self.volume.as_ref();
        let new = known.is_none_or(|v| (v.place, v.lighting) != (place.id(), lighting));
        if new {
            // Both at once would be a lot of memory.
            (self.volume, self.fade) = (None, None);
            let steps = self
                .pipelines
                .get_or_insert_with(|| Box::new(Steps::new(device, textures)));
            let coming = steps.begin(
                device,
                encoder,
                &self.sampler,
                &self.nothing,
                place,
                lighting,
            );
            steps.finish(encoder, &coming);
            self.volume = Some(coming.volume);
            self.result = Some(coming.result);
        }
        if let (Some(volume), Some(steps)) = (&mut self.volume, &self.pipelines) {
            steps.follow_sun(queue, encoder, volume, to_light, new, timer);
        }
        new
    }
}

fn picture(device: &wgpu::Device, label: &str, size: UVec3, levels: u32) -> wgpu::Texture {
    device.create_texture(&wgpu::TextureDescriptor {
        label: Some(label),
        size: wgpu::Extent3d {
            width: size.x,
            height: size.y,
            depth_or_array_layers: size.z,
        },
        mip_level_count: levels,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D3,
        format: FORMAT,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::STORAGE_BINDING,
        view_formats: &[],
    })
}

fn level_of(texture: &wgpu::Texture, level: u32) -> wgpu::TextureView {
    texture.create_view(&wgpu::TextureViewDescriptor {
        base_mip_level: level,
        mip_level_count: Some(1),
        ..Default::default()
    })
}

/// Groups of 4x4x4 for so many cells.
fn groups(cells: UVec3) -> [u32; 3] {
    cells.map(|n| n.div_ceil(4)).to_array()
}

impl Steps {
    fn new(device: &wgpu::Device, textures: &Textures) -> Self {
        let entry = |binding, visibility, ty| wgpu::BindGroupLayoutEntry {
            binding,
            visibility,
            ty,
            count: None,
        };
        let buffer = |ty| wgpu::BindingType::Buffer {
            ty,
            has_dynamic_offset: false,
            min_binding_size: None,
        };
        let uniform = buffer(wgpu::BufferBindingType::Uniform);
        let storage = |read_only| buffer(wgpu::BufferBindingType::Storage { read_only });
        let group = |label, entries: &[wgpu::BindGroupLayoutEntry]| {
            device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                label: Some(label),
                entries,
            })
        };
        let solid_layout = group(
            "solid",
            &[
                entry(0, wgpu::ShaderStages::VERTEX_FRAGMENT, uniform),
                entry(1, wgpu::ShaderStages::FRAGMENT, storage(false)),
            ],
        );
        let compute = wgpu::ShaderStages::COMPUTE;
        let cells = wgpu::BindingType::Texture {
            sample_type: wgpu::TextureSampleType::Float { filterable: true },
            view_dimension: wgpu::TextureViewDimension::D3,
            multisampled: false,
        };
        let filtering = wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering);
        let read_layout = group(
            "surroundings",
            &[
                entry(0, compute, uniform),
                entry(1, compute, storage(true)),
                entry(2, compute, cells),
                entry(3, compute, cells),
                entry(4, compute, cells),
                entry(5, compute, filtering),
                entry(6, compute, cells),
                entry(7, compute, cells),
            ],
        );
        let written = |binding| {
            let ty = wgpu::BindingType::StorageTexture {
                access: wgpu::StorageTextureAccess::WriteOnly,
                format: FORMAT,
                view_dimension: wgpu::TextureViewDimension::D3,
            };
            entry(binding, compute, ty)
        };
        let write_layouts = [
            group("three pictures", &[written(0), written(1), written(2)]),
            group("one picture", &[written(0)]),
        ];

        let module = |label, source: &str| {
            device.create_shader_module(wgpu::ShaderModuleDescriptor {
                label: Some(label),
                source: wgpu::ShaderSource::Wgsl(source.into()),
            })
        };
        let shader = module("surroundings", include_str!("surroundings.wgsl"));
        let step = |entry_point, write| {
            let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some(entry_point),
                bind_group_layouts: &[Some(&read_layout), Some(write)],
                immediate_size: 0,
            });
            device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
                label: Some(entry_point),
                layout: Some(&layout),
                module: &shader,
                entry_point: Some(entry_point),
                compilation_options: Default::default(),
                cache: None,
            })
        };
        let [three, one] = &write_layouts;
        let solid_shader = module("solid", include_str!("solid.wgsl"));
        let solid = Surface::ALL.map(|surface| {
            let pipeline = solid_pipeline(device, &solid_shader, &solid_layout, textures, surface);
            (surface, pipeline)
        });
        Self {
            solid: solid.into(),
            fill: step("cs_fill", three),
            shrink: step("cs_shrink", three),
            see: step("cs_see", one),
            spread: step("cs_spread", one),
            shine: step("cs_shine", one),
            gather: step("cs_gather", one),
            solid_layout,
            read_layout,
            write_layouts,
        }
    }

    /// Draws a place into its cells, and prepares what follows from them.
    fn begin(
        &self,
        device: &wgpu::Device,
        encoder: &mut wgpu::CommandEncoder,
        sampler: &wgpu::Sampler,
        nothing: &wgpu::TextureView,
        place: &Surroundings,
        lighting: Lighting,
    ) -> Coming {
        let limits = device.limits();
        let (low, high) = place.corners();
        let cells = Cells::new(
            low,
            high,
            lighting.cell(),
            limits.max_texture_dimension_3d,
            limits
                .max_storage_buffer_binding_size
                .min(limits.max_buffer_size),
        );
        let count = cells.count;
        let sums = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("solid"),
            size: count.as_u64vec3().element_product() * PER_CELL * 4,
            usage: wgpu::BufferUsages::STORAGE,
            mapped_at_creation: false,
        });
        self.draw_solid(device, encoder, &cells, &sums, place);

        let solid = ["solid", "solid sides", "solid colours"]
            .map(|label| picture(device, label, count, LEVELS));
        let seen = picture(device, "seen sky", count, 1);
        let shone = picture(device, "seen sun", count, 1);
        let behind = if lighting.sun_rays() > 0 {
            count.z / 2
        } else {
            0
        };
        let size = UVec3::new(count.x, count.y, count.z + behind);
        let result = picture(device, "surroundings", size, 1);
        let bytes = |texture: &wgpu::Texture| -> u64 {
            (0..texture.mip_level_count())
                .map(|level| {
                    let size = texture.size().mip_level_size(level, texture.dimension());
                    u64::from(size.width)
                        * u64::from(size.height)
                        * u64::from(size.depth_or_array_layers)
                        * 4
                })
                .sum()
        };
        let all = solid.iter().chain([&seen, &shone, &result]);
        let bytes = all.map(bytes).sum();

        let whole = |texture: &wgpu::Texture| texture.create_view(&Default::default());
        let settings = |first: u32| {
            let rays = [lighting.sky_rays(), lighting.sun_rays(), first];
            let settings = cells.settings(0, Vec3::ZERO, rays);
            device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some("surroundings"),
                contents: bytemuck::bytes_of(&settings),
                usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            })
        };
        let start = settings(0);
        let no_sums = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("nothing solid"),
            size: 4,
            usage: wgpu::BufferUsages::STORAGE,
            mapped_at_creation: false,
        });
        let read = |settings: &wgpu::Buffer,
                    sums: &wgpu::Buffer,
                    solid: [&wgpu::TextureView; 3],
                    light: [&wgpu::TextureView; 2]| {
            let view = wgpu::BindingResource::TextureView;
            let resources = [
                settings.as_entire_binding(),
                sums.as_entire_binding(),
                view(solid[0]),
                view(solid[1]),
                view(solid[2]),
                wgpu::BindingResource::Sampler(sampler),
                view(light[0]),
                view(light[1]),
            ];
            let entries: Vec<_> = (0..)
                .zip(resources)
                .map(|(binding, resource)| wgpu::BindGroupEntry { binding, resource })
                .collect();
            device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("surroundings"),
                layout: &self.read_layout,
                entries: &entries,
            })
        };
        let write = |views: &[wgpu::TextureView]| {
            let entries: Vec<_> = (0..)
                .zip(views)
                .map(|(binding, view)| wgpu::BindGroupEntry {
                    binding,
                    resource: wgpu::BindingResource::TextureView(view),
                })
                .collect();
            device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("surroundings"),
                layout: &self.write_layouts[usize::from(views.len() == 1)],
                entries: &entries,
            })
        };
        let levels = |level| solid.each_ref().map(|texture| level_of(texture, level));
        let views = solid.each_ref().map(whole);
        let views = views.each_ref();
        let (seen, shone, result) = (whole(&seen), whole(&shone), whole(&result));

        let empty = [nothing; 3];
        let all = read(&start, &sums, empty, [nothing; 2]);
        let mut fill = vec![(all, write(&levels(0)), count)];
        for level in 1..LEVELS {
            let from = levels(level - 1);
            let from = read(&start, &no_sums, from.each_ref(), [nothing; 2]);
            let size = UVec3::from_array(count.to_array().map(|n| (n >> level).max(1)));
            fill.push((from, write(&levels(level)), size));
        }
        let see = [
            read(&start, &no_sums, views, [nothing; 2]),
            write(std::slice::from_ref(&seen)),
        ];
        let spread = read(&start, &no_sums, empty, [&seen, nothing]);
        let out_result = write(std::slice::from_ref(&result));

        let settings = settings(0);
        let volume = Volume {
            place: place.id(),
            lighting,
            cells,
            shine: read(&settings, &no_sums, views, [&seen, nothing]),
            gather: read(&settings, &no_sums, views, [&seen, &shone]),
            settings,
            out_shone: write(&[shone]),
            out_result,
            bytes,
            to_sun: Vec3::ZERO,
            step: u32::MAX,
        };
        Coming {
            volume,
            result,
            start,
            fill,
            see,
            spread,
            rays: [lighting.sky_rays(), lighting.sun_rays()],
            frame: 0,
        }
    }

    /// All that does not depend on the sun, at once: some milliseconds.
    fn finish(&self, encoder: &mut wgpu::CommandEncoder, coming: &Coming) {
        let mut pass = encoder.begin_compute_pass(&Default::default());
        self.fill(&mut pass, coming);
        let count = coming.volume.cells.count;
        let [see, seen] = &coming.see;
        run(&mut pass, &self.see, [see, seen], count);
        let spread = [&coming.spread, &coming.volume.out_result];
        run(&mut pass, &self.spread, spread, count);
    }

    /// The same, a part in each frame.
    fn go_on(&self, queue: &wgpu::Queue, encoder: &mut wgpu::CommandEncoder, coming: &mut Coming) {
        let cells = coming.volume.cells;
        let count = cells.count;
        let mut pass = encoder.begin_compute_pass(&Default::default());
        let layers = count.z.div_ceil(SEE_FRAMES).next_multiple_of(4);
        match coming.frame {
            0 => self.fill(&mut pass, coming),
            frame if frame <= SEE_FRAMES => {
                let first = (frame - 1) * layers;
                if first < count.z {
                    let [sky, sun] = coming.rays;
                    let settings = cells.settings(0, Vec3::ZERO, [sky, sun, first]);
                    queue.write_buffer(&coming.start, 0, bytemuck::bytes_of(&settings));
                    let [see, seen] = &coming.see;
                    let some = UVec3::new(count.x, count.y, layers.min(count.z - first));
                    run(&mut pass, &self.see, [see, seen], some);
                }
            }
            _ => {
                let spread = [&coming.spread, &coming.volume.out_result];
                run(&mut pass, &self.spread, spread, count);
            }
        }
        drop(pass);
        coming.frame += 1;
    }

    fn fill(&self, pass: &mut wgpu::ComputePass, coming: &Coming) {
        for (i, (from, to, size)) in coming.fill.iter().enumerate() {
            let pipeline = if i == 0 { &self.fill } else { &self.shrink };
            run(pass, pipeline, [from, to], *size);
        }
    }

    fn draw_solid(
        &self,
        device: &wgpu::Device,
        encoder: &mut wgpu::CommandEncoder,
        cells: &Cells,
        sums: &wgpu::Buffer,
        place: &Surroundings,
    ) {
        let things = place.things();
        let instances: Vec<Instance> = things
            .iter()
            .map(|(_, at, tint)| Instance::new(*at, *tint, 0))
            .collect();
        if instances.is_empty() {
            return;
        }
        let instances = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("solid instances"),
            contents: bytemuck::cast_slice(&instances),
            usage: wgpu::BufferUsages::VERTEX,
        });
        let UVec3 { x, y: z, z: y } = cells.count * PIXELS;
        // Nothing is drawn into it, but a pass needs something to draw into.
        let target = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("solid"),
            size: wgpu::Extent3d {
                width: x.max(z),
                height: z.max(y),
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::R8Unorm,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
            view_formats: &[],
        });
        let target = target.create_view(&Default::default());
        // Along x, y and z; what is then to the right and up is in the shader.
        for (axis, (width, height)) in (0..).zip([(z, y), (x, z), (x, y)]) {
            let settings = cells.settings(axis, Vec3::ZERO, [0; 3]);
            let settings = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some("solid"),
                contents: bytemuck::bytes_of(&settings),
                usage: wgpu::BufferUsages::UNIFORM,
            });
            let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("solid"),
                layout: &self.solid_layout,
                entries: &[
                    wgpu::BindGroupEntry {
                        binding: 0,
                        resource: settings.as_entire_binding(),
                    },
                    wgpu::BindGroupEntry {
                        binding: 1,
                        resource: sums.as_entire_binding(),
                    },
                ],
            });
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("solid"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &target,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                        store: wgpu::StoreOp::Discard,
                    },
                })],
                ..Default::default()
            });
            pass.set_viewport(0.0, 0.0, width as f32, height as f32, 0.0, 1.0);
            pass.set_bind_group(0, &group, &[]);
            pass.set_vertex_buffer(1, instances.slice(..));
            for (surface, pipeline) in &self.solid {
                pass.set_pipeline(pipeline);
                for run in same_mesh(things) {
                    let mesh = &things[run.start as usize].0;
                    let parts = mesh.parts(false).iter();
                    let mut parts = parts.filter(|p| p.texture.surface == *surface).peekable();
                    if mesh.is_skinned() || parts.peek().is_none() {
                        continue;
                    }
                    mesh.bind(&mut pass);
                    for part in parts {
                        pass.set_bind_group(1, &part.texture.bind_group, &[]);
                        pass.draw_indexed(part.indices.clone(), 0, run.clone());
                    }
                }
            }
        }
    }

    /// One step of the light of the sun, if it has moved. `new`: everything at
    /// once.
    fn follow_sun(
        &self,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        volume: &mut Volume,
        to_light: Vec3,
        new: bool,
        timer: &GpuTimer,
    ) {
        if volume.lighting.sun_rays() == 0 {
            return;
        }
        let idle = volume.step >= volume.steps();
        if idle {
            if volume.to_sun.dot(to_light) > MOVED {
                return;
            }
            volume.to_sun = to_light;
            volume.step = 0;
        }
        let count = volume.cells.count;
        let half = count / 2;
        let rays = |first| {
            [
                volume.lighting.sky_rays(),
                volume.lighting.sun_rays(),
                first,
            ]
        };
        let first = match volume.step {
            _ if new => 0,
            step if step < SHINE_FRAMES => step * shine_layers(count.z),
            step => step - SHINE_FRAMES,
        };
        let settings = volume.cells.settings(0, volume.to_sun, rays(first));
        queue.write_buffer(&volume.settings, 0, bytemuck::bytes_of(&settings));
        let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
            label: Some("surroundings"),
            timestamp_writes: timer.compute_writes(Pass::Surroundings),
        });
        let mut run = |pipeline, a, b, cells| {
            pass.set_pipeline(pipeline);
            pass.set_bind_group(0, a, &[]);
            pass.set_bind_group(1, b, &[]);
            let [x, y, z] = groups(cells);
            pass.dispatch_workgroups(x, y, z);
        };
        if new {
            run(&self.shine, &volume.shine, &volume.out_shone, count);
            run(&self.gather, &volume.gather, &volume.out_result, half);
            volume.step = u32::MAX;
            return;
        }
        if volume.step < SHINE_FRAMES {
            let some = UVec3::new(count.x, count.y, shine_layers(count.z));
            run(&self.shine, &volume.shine, &volume.out_shone, some);
        } else {
            // One group is four layers: the next three steps have nothing to do.
            let some = UVec3::new(half.x, half.y, 1);
            run(&self.gather, &volume.gather, &volume.out_result, some);
            volume.step += 3;
        }
        volume.step += 1;
    }
}

fn run(
    pass: &mut wgpu::ComputePass,
    pipeline: &wgpu::ComputePipeline,
    [a, b]: [&wgpu::BindGroup; 2],
    cells: UVec3,
) {
    pass.set_pipeline(pipeline);
    pass.set_bind_group(0, a, &[]);
    pass.set_bind_group(1, b, &[]);
    let [x, y, z] = groups(cells);
    pass.dispatch_workgroups(x, y, z);
}

/// Layers of cells in which the sun is looked for in one frame: whole groups.
fn shine_layers(all: u32) -> u32 {
    all.div_ceil(SHINE_FRAMES).next_multiple_of(4)
}

/// Neighbours in the list that can be drawn together.
fn same_mesh(
    things: &[(crate::Mesh, Mat4, crate::Color)],
) -> impl Iterator<Item = Range<u32>> + '_ {
    let mut end = 0;
    things
        .chunk_by(|a, b| a.0.id() == b.0.id())
        .map(move |chunk| {
            let start = end;
            end += chunk.len() as u32;
            start..end
        })
}

fn solid_pipeline(
    device: &wgpu::Device,
    shader: &wgpu::ShaderModule,
    group: &wgpu::BindGroupLayout,
    textures: &Textures,
    surface: Surface,
) -> wgpu::RenderPipeline {
    let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
        label: Some("solid"),
        bind_group_layouts: &[Some(group), Some(textures.layout(surface))],
        immediate_size: 0,
    });
    let ground = surface.is_ground();
    let (vertex, fragment) = match surface {
        _ if ground => ("vs_solid_ground", "fs_solid_ground"),
        _ if surface.is_masked() => ("vs_solid", "fs_solid_masked"),
        _ => ("vs_solid", "fs_solid"),
    };
    let vertices = if ground {
        LAYERED_VERTEX_LAYOUT
    } else {
        VERTEX_LAYOUT
    };
    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some("solid"),
        layout: Some(&layout),
        vertex: wgpu::VertexState {
            module: shader,
            entry_point: Some(vertex),
            compilation_options: Default::default(),
            buffers: &[Some(vertices), Some(INSTANCE_LAYOUT)],
        },
        primitive: Default::default(),
        depth_stencil: None,
        multisample: Default::default(),
        fragment: Some(wgpu::FragmentState {
            module: shader,
            entry_point: Some(fragment),
            compilation_options: Default::default(),
            targets: &[Some(wgpu::ColorTargetState {
                format: wgpu::TextureFormat::R8Unorm,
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

    #[test]
    fn large_places_get_larger_cells() {
        let cells = |size: Vec3| Cells::new(Vec3::ZERO, size, 0.5, 2048, 128 << 20);
        let small = cells(Vec3::new(20.0, 10.0, 30.0));
        assert_eq!(small.side, 0.5);
        assert_eq!(small.count, UVec3::new(40, 60, 20), "x, z, y");
        let large = cells(Vec3::new(2000.0, 40.0, 3000.0));
        assert!(large.side > 1.0);
        let all = large.count.as_u64vec3().element_product();
        assert!(all <= MOST_CELLS && all * PER_CELL * 4 <= 128 << 20);
        assert!(large.count.max_element() <= 2048);
        for n in large.count.to_array() {
            assert_eq!(n % 4, 0);
        }
    }

    #[test]
    fn light_that_only_one_place_has_comes_and_goes() {
        let at = |x: f32| {
            Cells::new(
                Vec3::X * x,
                Vec3::new(x + 200.0, 40.0, 200.0),
                2.0,
                2048,
                128 << 20,
            )
        };
        let fade = Fade::between(&at(0.0), &at(40.0), true);
        assert_eq!(fade.both, (Vec2::new(40.0, 0.0), Vec2::new(200.0, 200.0)));
        assert_eq!(fade.rest, 1.0);
        let mut fade = Some(Fade::between(&at(0.0), &at(40.0), false));
        let mut frames = 0;
        while let Some(now) = fade {
            assert!((0.0..1.0).contains(&now.rest));
            fade = now.come(LONGEST / FADES);
            frames += 1;
        }
        assert!(frames >= 15, "{frames}");
    }

    #[test]
    fn every_layer_sees_the_sun() {
        for layers in (4..80).step_by(4) {
            assert!(shine_layers(layers) * SHINE_FRAMES >= layers, "{layers}");
            assert_eq!(shine_layers(layers) % 4, 0);
        }
    }
}
