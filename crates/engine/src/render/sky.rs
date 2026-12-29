//! The calculated sky on the graphics device: its picture, the cube of what
//! surfaces reflect, and the pass that draws it. `crate::sky` calculates the
//! light. Nothing of this happens while the game has not set a [`Sky`], and
//! nearly nothing while neither the sky nor the sun changes.

use bytemuck::{Pod, Zeroable};
use glam::{Mat3, Vec2, Vec3};
use wgpu::util::DeviceExt;

use super::ahead::Ahead;
use super::clouds::{CloudInput, Clouds, ShadowPlace};
use super::gpu_timer::{GpuTimer, Pass};
use super::stats::texture_bytes;
use super::targets::{DEPTH_FORMAT, SAMPLES, SCENE_FORMAT};
use super::water::WaterModel;
use super::Scene;
use crate::rgb9e5::pack;
use crate::scattering::Air;
use crate::sky::{cloud_noise, Calculation, Cause, SkyLight, AROUND, NOISE, UP};
use crate::weather::part;
use crate::{CloudQuality, Light, LightLevels, Night, Sky, Weather};

/// Pixels along one side of the cube, and how many versions of it there are.
const CUBE: u32 = 64;
const LEVELS: u32 = 5;
const SIDES: u32 = 6;
const CUBE_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba16Float;
/// Rows of the picture that are calculated in one frame while the sun moves.
const ROWS_PER_FRAME: usize = 4;
/// Metres that the clouds' noise covers; the same is in the shader.
const LARGE: f64 = 13000.0;
const SMALL: f64 = 3700.0;

/// See `SkyModel` in the shader.
#[derive(Clone, Copy, Default, Pod, Zeroable)]
#[repr(C)]
struct SkyModel {
    to_sun: [f32; 4],
    disc: [f32; 4],
    ground: [f32; 4],
    cloud_lit: [f32; 4],
    cloud_shade: [f32; 4],
    cloud_mean: [f32; 4],
    cloud_offsets: [f32; 4],
    fog: [f32; 4],
    ambient: [[f32; 4]; 9],
    to_moon: [f32; 4],
    moon_disc: [f32; 4],
    moon_air: [f32; 4],
    cloud_moonlit: [f32; 4],
    to_stars: [[f32; 4]; 3],
    cloud_shadow: ShadowPlace,
    ground_by_sky: [f32; 4],
    levels: [f32; 4],
    weather: [f32; 4],
    flash: [f32; 4],
    to_flash: [f32; 4],
}

/// Seconds after which the stars twinkle in the same way again; the same is in
/// the shader.
const TWINKLE: f64 = 60.0;

pub(super) struct SkyPass {
    bindings: Bindings,
    bind_group: wgpu::BindGroup,
    /// Once the game has set a [`Cloudscape`].
    clouds: Option<Clouds>,
    clouds_ahead: Ahead<Clouds>,
    noise_ahead: Ahead<Vec<[u8; 2]>>,
    /// The same without the cube, the shadows of clouds and the light of water, for drawing
    /// into them.
    bare_bind_group: wgpu::BindGroup,
    no_cube: wgpu::Texture,
    model: wgpu::Buffer,
    picture: wgpu::Texture,
    cube: wgpu::Texture,
    /// Each side of each version.
    cube_views: Vec<wgpu::TextureView>,
    noise: wgpu::Texture,
    has_noise: bool,
    /// For groups 1 and 2 of `draw`. If its layout just left them out, wgpu 30
    /// would not notice that the graphics interface forgets group 3 on changing
    /// from a pipeline that has them; everything in it would be 0.
    nothing: wgpu::BindGroup,
    draw: wgpu::RenderPipeline,
    /// Of the scene that it is drawn into.
    samples: u32,
    fill_cube: wgpu::RenderPipeline,
    air: Option<Air>,
    /// What is being calculated for a sun that moves.
    next: Option<Calculation>,
    /// What the picture and the cube show, and the light that belongs to it.
    current: Option<(Cause, SkyLight)>,
    /// Whether that has changed in this frame, and not little by little.
    jumped: bool,
    to_sun: Vec3,
    on: bool,
}

/// What group 3 consists of.
struct Bindings {
    layout: wgpu::BindGroupLayout,
    model: wgpu::Buffer,
    picture: wgpu::TextureView,
    noise: wgpu::TextureView,
    sky_sampler: wgpu::Sampler,
    cloud_sampler: wgpu::Sampler,
    /// Of clouds and water, once there are any; and what is in their place.
    cloud_shadow: Option<wgpu::TextureView>,
    water_light: Option<wgpu::TextureView>,
    no_cloud_shadow: wgpu::TextureView,
    no_water_light: wgpu::TextureView,
    /// Not of the sky, but this group is in every shader of the scene and the
    /// other three are full; see `water.rs`.
    water: wgpu::Buffer,
    shore: wgpu::TextureView,
}

impl Bindings {
    /// `drawn`: with the shadows of clouds and the light of water, which are drawn anew in
    /// every frame. Whoever does that must not have them.
    fn group(&self, device: &wgpu::Device, cube: &wgpu::Texture, drawn: bool) -> wgpu::BindGroup {
        let cube = cube.create_view(&wgpu::TextureViewDescriptor {
            dimension: Some(wgpu::TextureViewDimension::Cube),
            ..Default::default()
        });
        let of = |view: &Option<wgpu::TextureView>, none: &wgpu::TextureView| {
            view.clone().filter(|_| drawn).unwrap_or(none.clone())
        };
        let cloud_shadow = of(&self.cloud_shadow, &self.no_cloud_shadow);
        let water_light = of(&self.water_light, &self.no_water_light);
        let resources = [
            self.model.as_entire_binding(),
            wgpu::BindingResource::TextureView(&self.picture),
            wgpu::BindingResource::Sampler(&self.sky_sampler),
            wgpu::BindingResource::TextureView(&cube),
            wgpu::BindingResource::TextureView(&self.noise),
            wgpu::BindingResource::Sampler(&self.cloud_sampler),
            wgpu::BindingResource::TextureView(&cloud_shadow),
            self.water.as_entire_binding(),
            wgpu::BindingResource::TextureView(&self.shore),
            wgpu::BindingResource::TextureView(&water_light),
        ];
        let mut entries = Vec::new();
        for (binding, resource) in (0..).zip(resources) {
            entries.push(wgpu::BindGroupEntry { binding, resource });
        }
        device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("sky"),
            layout: &self.layout,
            entries: &entries,
        })
    }
}

impl SkyPass {
    pub fn new(device: &wgpu::Device, globals: &wgpu::BindGroupLayout) -> Self {
        let texture = |label, side: [u32; 3], levels, format, usage| {
            device.create_texture(&wgpu::TextureDescriptor {
                label: Some(label),
                size: wgpu::Extent3d {
                    width: side[0],
                    height: side[1],
                    depth_or_array_layers: side[2],
                },
                mip_level_count: levels,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format,
                usage: wgpu::TextureUsages::TEXTURE_BINDING | usage,
                view_formats: &[],
            })
        };
        use wgpu::TextureUsages as Usage;
        let picture = texture(
            "sky",
            [AROUND as u32, UP as u32, 1],
            1,
            wgpu::TextureFormat::Rgb9e5Ufloat,
            Usage::COPY_DST,
        );
        let cube = texture(
            "sky cube",
            [CUBE, CUBE, SIDES],
            LEVELS,
            CUBE_FORMAT,
            Usage::RENDER_ATTACHMENT,
        );
        let noise = texture(
            "cloud noise",
            [NOISE as u32, NOISE as u32, 1],
            NOISE.ilog2() + 1,
            wgpu::TextureFormat::Rg8Unorm,
            Usage::COPY_DST,
        );
        let no_cube = texture("no sky cube", [1, 1, SIDES], 1, CUBE_FORMAT, Usage::empty());
        let cube_views = (0..LEVELS * SIDES)
            .map(|i| {
                cube.create_view(&wgpu::TextureViewDescriptor {
                    dimension: Some(wgpu::TextureViewDimension::D2),
                    base_mip_level: i / SIDES,
                    mip_level_count: Some(1),
                    base_array_layer: i % SIDES,
                    array_layer_count: Some(1),
                    ..Default::default()
                })
            })
            .collect();
        let model = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("sky"),
            contents: bytemuck::bytes_of(&SkyModel::default()),
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
        });

        let sampler = |label, address_mode| {
            device.create_sampler(&wgpu::SamplerDescriptor {
                label: Some(label),
                address_mode_u: address_mode,
                address_mode_v: address_mode,
                mag_filter: wgpu::FilterMode::Linear,
                min_filter: wgpu::FilterMode::Linear,
                mipmap_filter: wgpu::MipmapFilterMode::Linear,
                ..Default::default()
            })
        };
        let sky_sampler = sampler("sky", wgpu::AddressMode::ClampToEdge);
        let cloud_sampler = sampler("clouds", wgpu::AddressMode::Repeat);
        let entry = |binding, visibility, ty| wgpu::BindGroupLayoutEntry {
            binding,
            visibility,
            ty,
            count: None,
        };
        let picture_type = |view_dimension| wgpu::BindingType::Texture {
            sample_type: wgpu::TextureSampleType::Float { filterable: true },
            view_dimension,
            multisampled: false,
        };
        let filtering = wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering);
        let fragment = wgpu::ShaderStages::FRAGMENT;
        // `water_light.wgsl` asks for the waves too.
        let all = wgpu::ShaderStages::VERTEX_FRAGMENT | wgpu::ShaderStages::COMPUTE;
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("sky"),
            entries: &[
                entry(
                    0,
                    // Grass is lit in the vertex shader.
                    wgpu::ShaderStages::VERTEX_FRAGMENT,
                    wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: wgpu::BufferSize::new(size_of::<SkyModel>() as u64),
                    },
                ),
                entry(1, fragment, picture_type(wgpu::TextureViewDimension::D2)),
                // Grass looks up the shadows of clouds in the vertex shader.
                entry(2, all, filtering),
                entry(3, fragment, picture_type(wgpu::TextureViewDimension::Cube)),
                entry(4, fragment, picture_type(wgpu::TextureViewDimension::D2)),
                entry(5, fragment, filtering),
                entry(
                    6,
                    wgpu::ShaderStages::VERTEX_FRAGMENT,
                    picture_type(wgpu::TextureViewDimension::D2),
                ),
                entry(
                    7,
                    all,
                    wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: wgpu::BufferSize::new(size_of::<WaterModel>() as u64),
                    },
                ),
                entry(8, all, picture_type(wgpu::TextureViewDimension::D2)),
                entry(9, fragment, picture_type(wgpu::TextureViewDimension::D2)),
            ],
        });
        let empty = |label, format| {
            let texture = texture(label, [1, 1, 1], 1, format, Usage::empty());
            texture.create_view(&Default::default())
        };
        let bindings = Bindings {
            layout,
            model: model.clone(),
            picture: picture.create_view(&Default::default()),
            noise: noise.create_view(&Default::default()),
            sky_sampler,
            cloud_sampler,
            cloud_shadow: None,
            water_light: None,
            no_cloud_shadow: empty("no cloud shadows", wgpu::TextureFormat::R8Unorm),
            no_water_light: empty("no light from water", super::water_light::FORMAT),
            water: device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some("water waves"),
                contents: bytemuck::bytes_of(&WaterModel::default()),
                usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            }),
            shore: empty("no shore", wgpu::TextureFormat::Rgba16Float),
        };
        let no_entries = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("nothing"),
            entries: &[],
        });
        Self {
            nothing: device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("nothing"),
                layout: &no_entries,
                entries: &[],
            }),
            bind_group: bindings.group(device, &cube, true),
            bare_bind_group: bindings.group(device, &no_cube, false),
            no_cube,
            draw: draw_pipeline(
                device,
                [globals, &no_entries, &no_entries, &bindings.layout],
                false,
                SAMPLES,
            ),
            samples: SAMPLES,
            fill_cube: cube_pipeline(device, &bindings.layout),
            bindings,
            clouds: None,
            clouds_ahead: Ahead::default(),
            noise_ahead: Ahead::default(),
            model,
            picture,
            cube,
            cube_views,
            noise,
            has_noise: false,
            air: None,
            next: None,
            current: None,
            jumped: false,
            to_sun: Vec3::Y,
            on: false,
        }
    }

    /// For another number of samples in the scene. `globals`: layout of group 0. The
    /// clouds begin anew.
    pub fn set_samples(
        &mut self,
        device: &wgpu::Device,
        globals: &wgpu::BindGroupLayout,
        samples: u32,
    ) {
        let no_entries = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("nothing"),
            entries: &[],
        });
        let groups = [globals, &no_entries, &no_entries, &self.bindings.layout];
        self.draw = draw_pipeline(device, groups, false, samples);
        self.samples = samples;
        self.clouds = None;
        self.clouds_ahead = Ahead::default();
    }

    /// Of group 3 in the shaders.
    pub fn layout(&self) -> &wgpu::BindGroupLayout {
        &self.bindings.layout
    }

    pub fn bind_group(&self) -> &wgpu::BindGroup {
        &self.bind_group
    }

    /// Without what is drawn in every frame, for drawing that.
    pub fn bare_bind_group(&self) -> &wgpu::BindGroup {
        &self.bare_bind_group
    }

    /// The waves of the water, for `water_model.wgsl`.
    pub fn water(&self) -> &wgpu::Buffer {
        &self.bindings.water
    }

    /// The map of the shore for it.
    pub fn set_shore(&mut self, device: &wgpu::Device, shore: wgpu::TextureView) {
        self.bindings.shore = shore;
        self.bind_group = self.bindings.group(device, &self.cube, true);
        self.bare_bind_group = self.bindings.group(device, &self.no_cube, false);
    }

    /// The result of `water_light.wgsl`.
    pub fn set_water_light(&mut self, device: &wgpu::Device, light: wgpu::TextureView) {
        self.bindings.water_light = Some(light);
        self.bind_group = self.bindings.group(device, &self.cube, true);
    }

    pub fn buffer_bytes(&self) -> u64 {
        self.bindings.water.size()
            + self.model.size()
            + self.clouds.as_ref().map_or(0, Clouds::buffer_bytes)
    }

    /// Number and bytes.
    pub fn textures(&self) -> (usize, u64) {
        let all = [&self.picture, &self.cube, &self.noise];
        let clouds = self.clouds.as_ref().map_or((0, 0), Clouds::textures);
        let bytes: u64 = all.into_iter().map(texture_bytes).sum();
        (all.len() + clouds.0, bytes + clouds.1)
    }

    /// Call before anything is drawn. `lights`: whether ambient light comes from
    /// the sky; `clock`: seconds since start.
    #[allow(clippy::too_many_arguments)]
    pub fn prepare(
        &mut self,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        sky: Option<&Sky>,
        night: Option<&Night>,
        light: &Light,
        weather: (&Weather, Vec3),
        lights: bool,
        levels: &LightLevels,
        clock: f64,
        timer: &GpuTimer,
    ) {
        let was_on = std::mem::replace(&mut self.on, sky.is_some());
        let Some(sky) = sky else {
            if was_on {
                queue.write_buffer(&self.model, 0, bytemuck::bytes_of(&SkyModel::default()));
                self.next = None;
            }
            return;
        };
        if !std::mem::replace(&mut self.has_noise, true) {
            self.upload_noise(queue);
        }
        let to_sun = match night {
            Some(night) => night.to_sun(),
            None => -light.direction.normalize_or(Vec3::NEG_Y),
        };
        self.to_sun = to_sun;
        let cause = Cause::new(sky, night, light);
        let changed = self.advance(cause);
        let Some((_, seen)) = &self.current else {
            return;
        };
        let mut model = model(sky, to_sun, seen, lights, clock);
        let flash = weather.0.lightning.map_or(Vec3::ZERO, |l| l.around());
        add_levels(&mut model, seen, &cause, levels.sky, flash);
        if let Some(night) = night {
            add_night(&mut model, sky, night, seen, clock);
        }
        add_weather(&mut model, weather, clock);
        queue.write_buffer(&self.model, 0, bytemuck::bytes_of(&model));
        if changed {
            let texels: Vec<u32> = seen.picture.iter().map(|c| pack(*c)).collect();
            queue.write_texture(
                self.picture.as_image_copy(),
                bytemuck::cast_slice(&texels),
                wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(AROUND as u32 * 4),
                    rows_per_image: None,
                },
                self.picture.size(),
            );
            self.record_cube(encoder, timer);
        }
    }

    /// Makes on threads what is needed when a sky and clouds are first drawn. `globals`:
    /// layout of group 0.
    pub fn make_ahead(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        globals: &wgpu::BindGroupLayout,
    ) {
        if !self.has_noise {
            self.noise_ahead.begin(cloud_noise);
        }
        if self.clouds.is_some() {
            return;
        }
        let (device, queue) = (device.clone(), queue.clone());
        let (globals, sky) = (globals.clone(), self.bindings.layout.clone());
        let samples = self.samples;
        self.clouds_ahead.begin(move || {
            let label = Some("clouds ahead");
            let mut encoder =
                device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label });
            let clouds = Clouds::new(&device, &mut encoder, [&globals, &sky], samples);
            queue.submit([encoder.finish()]);
            clouds
        });
    }

    /// Whether the light of the sky is still that of an earlier sun.
    pub fn is_unfinished(&self) -> bool {
        self.next.is_some()
    }

    /// Call after [`prepare`](Self::prepare), in every frame. `globals`: group 0.
    #[allow(clippy::too_many_arguments)]
    pub fn prepare_clouds(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        scene: &Scene,
        size: (u32, u32),
        globals: (&wgpu::BindGroupLayout, &wgpu::BindGroup),
        timer: &GpuTimer,
    ) {
        let settings = scene.cloudscape.as_ref();
        let settings = settings.filter(|s| s.quality != CloudQuality::Off);
        let (Some(settings), Some(sky), Some((_, light))) =
            (settings, &scene.calculated_sky, &self.current)
        else {
            if let Some(clouds) = &mut self.clouds {
                clouds.pause();
            }
            return;
        };
        let clouds = self.clouds.get_or_insert_with(|| {
            let layouts = [globals.0, &self.bindings.layout];
            let make = || Clouds::new(device, encoder, layouts, self.samples);
            let clouds = self.clouds_ahead.take_or(make);
            self.bindings.cloud_shadow = Some(clouds.shadow().clone());
            self.bind_group = self.bindings.group(device, &self.cube, true);
            clouds
        });
        let input = CloudInput {
            settings,
            sky,
            night: scene.night.as_ref(),
            to_sun: self.to_sun,
            to_main_light: -scene.light.direction.normalize_or(Vec3::NEG_Y),
            light,
            new_light: self.jumped || scene.fresh_clouds,
            camera: &scene.camera,
            sight: match scene.effects.fog {
                true => scene.atmosphere.fog_end,
                false => f32::INFINITY,
            },
            size,
            wind: scene.grass.wind.direction,
            clock: scene.grass.clock,
        };
        let groups = [globals.1, &self.bare_bind_group];
        let shadow = clouds.record(device, queue, encoder, &input, groups, timer);
        let offset = std::mem::offset_of!(SkyModel, cloud_shadow) as u64;
        queue.write_buffer(&self.model, offset, bytemuck::bytes_of(&shadow));
    }

    /// Calculates. Returns whether `current` is another one now.
    fn advance(&mut self, wanted: Cause) -> bool {
        self.jumped = false;
        if self.current.as_ref().is_some_and(|(c, _)| *c == wanted) {
            self.next = None;
            return false;
        }
        let close = |cause: &Cause| cause.is_close_to(&wanted);
        let moves = self.current.as_ref().is_some_and(|(c, _)| close(c));
        // What has begun is finished, although the sun is already a little
        // further, or it would never be.
        let mut next = match self.next.take().filter(|n| moves && close(&n.cause)) {
            Some(next) => next,
            None => Calculation::new(wanted),
        };
        let haze = wanted.haze();
        if self.air.as_ref().is_none_or(|air| air.haze() != haze) {
            self.air = Some(Air::new(haze));
        }
        let Some(air) = &self.air else {
            return false;
        };
        let rows = if moves { ROWS_PER_FRAME } else { UP };
        if next.go_on(air, rows) {
            self.jumped = !moves;
            self.current = Some((next.cause, next.finish(air)));
            return true;
        }
        self.next = Some(next);
        false
    }

    fn upload_noise(&mut self, queue: &wgpu::Queue) {
        let mut pixels = self.noise_ahead.take_or(cloud_noise);
        let mut side = NOISE;
        for level in 0..self.noise.mip_level_count() {
            queue.write_texture(
                wgpu::TexelCopyTextureInfo {
                    mip_level: level,
                    ..self.noise.as_image_copy()
                },
                bytemuck::cast_slice(&pixels),
                wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(side as u32 * 2),
                    rows_per_image: None,
                },
                wgpu::Extent3d {
                    width: side as u32,
                    height: side as u32,
                    depth_or_array_layers: 1,
                },
            );
            pixels = halved(&pixels, side);
            side /= 2;
        }
    }

    fn record_cube(&self, encoder: &mut wgpu::CommandEncoder, timer: &GpuTimer) {
        let (mut begin, mut end) = timer.span(Pass::SkyCube);
        let last = self.cube_views.len() - 1;
        for (i, view) in (0..).zip(&self.cube_views) {
            let times = match i as usize {
                0 => begin.take(),
                i if i == last => end.take(),
                _ => None,
            };
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("sky cube"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                timestamp_writes: times,
                ..Default::default()
            });
            pass.set_pipeline(&self.fill_cube);
            pass.set_bind_group(3, &self.bare_bind_group, &[]);
            pass.draw(0..3, i..i + 1);
        }
    }

    /// In the scene pass, after everything that hides the sky. Returns whether
    /// there is one.
    pub fn draw(&self, pass: &mut wgpu::RenderPass<'_>) -> bool {
        let clouds = self.clouds.as_ref().filter(|_| self.on);
        if clouds.is_some_and(|clouds| clouds.draw(pass)) {
            return true;
        }
        if self.on {
            pass.set_pipeline(&self.draw);
            pass.set_bind_group(1, &self.nothing, &[]);
            pass.set_bind_group(2, &self.nothing, &[]);
            pass.draw(0..3, 0..1);
        }
        self.on
    }
}

fn model(sky: &Sky, to_sun: Vec3, light: &SkyLight, lights: bool, clock: f64) -> SkyModel {
    let with = |color: Vec3, last: f32| color.extend(last).to_array();
    let number = |value: f32| if value.is_finite() { value } else { 0.0 };
    let size = number(sky.sun_size).clamp(0.0, 20.0).to_radians();
    let level = Vec2::new(to_sun.x, to_sun.z).normalize_or(Vec2::X);
    let seconds = sky.clouds.time.unwrap_or(clock);
    // Only the part within the noise, which repeats: 32 bits are not enough for
    // the whole way. The small lumps are a little faster, so that clouds change.
    let moved = |velocity: f32, metres: f64| {
        -(f64::from(number(velocity)) * seconds / metres).rem_euclid(1.0) as f32
    };
    let velocity = sky.clouds.velocity;
    SkyModel {
        to_sun: with(to_sun, size.cos()),
        disc: with(light.disc, 1.0),
        ground: with(Vec3::ZERO, f32::from(u8::from(lights))),
        cloud_lit: with(light.cloud_lit, number(sky.clouds.cover).clamp(0.0, 1.0)),
        cloud_shade: with(light.cloud_shade, light.cloud_share),
        cloud_mean: with(light.cloud_mean, number(sky.fog.sun).clamp(0.0, 10.0)),
        cloud_offsets: [
            moved(velocity.x, LARGE),
            moved(velocity.y, LARGE),
            moved(velocity.x * 1.25, SMALL),
            moved(velocity.y * 1.25, SMALL),
        ],
        fog: [
            number(sky.fog.base),
            if sky.fog.falloff > 0.0 {
                1.0 / sky.fog.falloff.max(1.0)
            } else {
                0.0
            },
            level.x,
            level.y,
        ],
        ambient: light.ambient.map(|c| with(c, 0.0)),
        ..SkyModel::default()
    }
}

/// The light of the ground and what the weather does to all of it. `cause`: that of
/// this frame. The sun may be a little further than in `light`. `flash`: light that
/// comes from everywhere above.
fn add_levels(model: &mut SkyModel, light: &SkyLight, cause: &Cause, sky: f32, flash: Vec3) {
    let (by_sky, ground) = light.ground(cause, sky, flash);
    model.ground = ground.extend(model.ground[3]).to_array();
    model.ground_by_sky = by_sky.extend(cause.ground_brightness()).to_array();
    for color in &mut model.ambient {
        *color = color.map(|c| c * sky);
    }
    // Something like a half from everywhere, and the rest from above.
    for (color, part) in model.ambient[..2].iter_mut().zip([0.6, 0.4]) {
        for (color, more) in color.iter_mut().zip((flash * part).to_array()) {
            *color += more;
        }
    }
    model.levels = [sky, 0.0, 0.0, 0.0];
}

fn add_night(model: &mut SkyModel, sky: &Sky, night: &Night, light: &SkyLight, clock: f64) {
    let number = |value: f32, most: f32| {
        if value.is_finite() {
            value.clamp(0.0, most)
        } else {
            0.0
        }
    };
    let haze = number(sky.haze, 20.0);
    let size = number(night.moon_size, 20.0).to_radians();
    let turned = if night.turn.is_finite() {
        Mat3::from_quat(night.turn.normalize())
    } else {
        Mat3::IDENTITY
    };
    let seconds = night.time.unwrap_or(clock);
    let twinkle = (seconds.rem_euclid(TWINKLE) / TWINKLE) as f32;
    model.to_moon = night.to_moon().extend(size.sin()).to_array();
    model.moon_disc = (night.disc(haze) * sky.brightness.clamp(0.0, 1000.0))
        .extend(night.moon_phase() * night.dark())
        .to_array();
    model.moon_air = light.moon_air.extend(night.dark()).to_array();
    model.cloud_moonlit = light.cloud_moonlit.extend(haze).to_array();
    model.to_stars = [
        turned.x_axis.extend(night.starlight()).to_array(),
        turned.y_axis.extend(twinkle).to_array(),
        turned.z_axis.extend(0.0).to_array(),
    ];
}

/// Seconds after which rings on puddles begin anew.
const RINGS: f64 = 600.0;

fn add_weather(model: &mut SkyModel, (weather, eye): (&Weather, Vec3), clock: f64) {
    let seconds = weather.time.unwrap_or(clock).rem_euclid(RINGS);
    model.weather = [
        part(weather.wetness),
        part(weather.rain),
        seconds as f32,
        0.0,
    ];
    if let Some(flash) = weather.lightning {
        model.flash = flash.around().extend(part(flash.light)).to_array();
        model.to_flash = flash.direction_from(eye).extend(0.0).to_array();
    }
}

/// Four pixels become one.
fn halved(pixels: &[[u8; 2]], side: usize) -> Vec<[u8; 2]> {
    let half = side / 2;
    (0..half * half)
        .map(|i| {
            let first = i / half * 2 * side + i % half * 2;
            let four = [first, first + 1, first + side, first + side + 1];
            [0, 1].map(|channel| {
                let sum: u16 = four.iter().map(|i| u16::from(pixels[*i][channel])).sum();
                ((sum + 2) / 4) as u8
            })
        })
        .collect()
}

/// The sky with clouds that have a thickness, whose picture is group 1.
pub(super) fn volume_pipeline(
    device: &wgpu::Device,
    groups: [&wgpu::BindGroupLayout; 4],
    samples: u32,
) -> wgpu::RenderPipeline {
    draw_pipeline(device, groups, true, samples)
}

fn draw_pipeline(
    device: &wgpu::Device,
    groups: [&wgpu::BindGroupLayout; 4],
    volume: bool,
    samples: u32,
) -> wgpu::RenderPipeline {
    let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some("sky"),
        source: wgpu::ShaderSource::Wgsl(
            concat!(
                include_str!("tone.wgsl"),
                include_str!("common.wgsl"),
                include_str!("sky.wgsl"),
                include_str!("sky_night.wgsl"),
                include_str!("sky_draw.wgsl"),
                include_str!("cloud_sharp.wgsl"),
                include_str!("sky_volume.wgsl")
            )
            .into(),
        ),
    });
    let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
        label: Some("calculated sky"),
        bind_group_layouts: &groups.map(Some),
        immediate_size: 0,
    });
    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some("calculated sky"),
        layout: Some(&layout),
        vertex: wgpu::VertexState {
            module: &shader,
            entry_point: Some(if volume { "vs_volume" } else { "vs_model_sky" }),
            compilation_options: Default::default(),
            buffers: &[],
        },
        primitive: Default::default(),
        depth_stencil: Some(wgpu::DepthStencilState {
            format: DEPTH_FORMAT,
            depth_write_enabled: Some(false),
            // It lies exactly at the depth that the pass starts with.
            depth_compare: Some(wgpu::CompareFunction::LessEqual),
            stencil: Default::default(),
            bias: Default::default(),
        }),
        multisample: wgpu::MultisampleState {
            count: samples,
            ..Default::default()
        },
        fragment: Some(wgpu::FragmentState {
            module: &shader,
            entry_point: Some(if volume { "fs_volume" } else { "fs_model_sky" }),
            compilation_options: Default::default(),
            targets: &[Some(SCENE_FORMAT.into())],
        }),
        multiview_mask: None,
        cache: None,
    })
}

fn cube_pipeline(device: &wgpu::Device, sky: &wgpu::BindGroupLayout) -> wgpu::RenderPipeline {
    let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some("sky cube"),
        source: wgpu::ShaderSource::Wgsl(
            concat!(
                include_str!("tone.wgsl"),
                include_str!("common.wgsl"),
                include_str!("sky.wgsl"),
                include_str!("sky_cube.wgsl")
            )
            .into(),
        ),
    });
    let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
        label: Some("sky cube"),
        bind_group_layouts: &[None, None, None, Some(sky)],
        immediate_size: 0,
    });
    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some("sky cube"),
        layout: Some(&layout),
        vertex: wgpu::VertexState {
            module: &shader,
            entry_point: Some("vs_cube"),
            compilation_options: Default::default(),
            buffers: &[],
        },
        primitive: Default::default(),
        depth_stencil: None,
        multisample: Default::default(),
        fragment: Some(wgpu::FragmentState {
            module: &shader,
            entry_point: Some("fs_cube"),
            compilation_options: wgpu::PipelineCompilationOptions {
                constants: &[("LAST_LEVEL", f64::from(LEVELS - 1))],
                ..Default::default()
            },
            targets: &[Some(CUBE_FORMAT.into())],
        }),
        multiview_mask: None,
        cache: None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Color;

    fn pass() -> SkyPass {
        let (device, _) = wgpu::Device::noop(&wgpu::DeviceDescriptor::default());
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
        SkyPass::new(&device, &globals)
    }

    fn cause(sky: &Sky, degrees: f32) -> Cause {
        let (up, level) = degrees.to_radians().sin_cos();
        let light = Light {
            direction: -Vec3::new(level, up, 0.0),
            color: Color::WHITE,
            ..Light::default()
        };
        Cause::new(sky, None, &light)
    }

    #[test]
    fn a_new_sky_is_there_at_once_and_a_moving_sun_is_followed() {
        let (mut pass, sky) = (pass(), Sky::default());
        assert!(pass.advance(cause(&sky, 40.0)), "the first one");
        assert!(!pass.advance(cause(&sky, 40.0)), "nothing to do");
        // It moves in every frame, and still arrives again and again.
        let frames = UP.div_ceil(ROWS_PER_FRAME);
        let arrivals = (1..=frames * 3)
            .filter(|i| pass.advance(cause(&sky, 40.0 + *i as f32 * 0.01)))
            .count();
        assert_eq!(arrivals, 3);
        // When it stops, what is shown becomes exactly that.
        let last = cause(&sky, 40.5);
        for _ in 0..frames * 2 {
            pass.advance(last);
        }
        let (shown, slowly) = pass.current.as_ref().unwrap();
        assert!(*shown == last);
        let slowly = slowly.ambient;
        let mut other = self::pass();
        other.advance(last);
        assert_eq!(other.current.unwrap().1.ambient, slowly);

        assert!(pass.advance(cause(&sky, 5.0)), "far away");
        let hazy = Sky { haze: 4.0, ..sky };
        assert!(pass.advance(cause(&hazy, 5.0)), "another place");
    }

    #[test]
    fn a_night_that_passes_is_followed() {
        let (mut pass, sky) = (pass(), Sky::default());
        let cause = |hour| {
            let night = Night::at(hour, 50.0, 0.45);
            let (direction, color) = night.main_light(&sky);
            let light = Light {
                direction,
                color,
                ..Light::default()
            };
            Cause::new(&sky, Some(&night), &light)
        };
        assert!(pass.advance(cause(17.0)), "the first one");
        // Across the change from the sun to the moon.
        for i in 1..UP.div_ceil(ROWS_PER_FRAME) * 40 {
            let was = pass.next.is_some();
            let new = pass.advance(cause(17.0 + i as f32 * 0.005));
            assert!(!new || was, "step {i} was calculated at once");
        }
        assert!(pass.advance(self::cause(&sky, 40.0)), "without a night");
    }

    #[test]
    fn stars_only_twinkle_with_time() {
        let sky = Sky::default();
        let mut pass = pass();
        pass.advance(cause(&sky, 40.0));
        let light = &pass.current.as_ref().unwrap().1;
        let with = |night: &Night, clock| {
            let mut model = model(&sky, Vec3::Y, light, true, 0.0);
            add_night(&mut model, &sky, night, light, clock);
            model
        };
        let mut night = Night::at(0.0, 50.0, 0.5);
        let twinkle = |night: &Night, clock| with(night, clock).to_stars[1][3];
        assert_ne!(twinkle(&night, 1.0), twinkle(&night, 2.0));
        assert_eq!(twinkle(&night, 1.0), twinkle(&night, 1.0 + 1e4 * TWINKLE));
        night.time = Some(3.0);
        assert_eq!(twinkle(&night, 1.0), twinkle(&night, 2.0));
        assert!(with(&night, 0.0).to_stars[0][3] > 0.9);
        let noon = with(&Night::at(12.0, 50.0, 0.5), 0.0);
        assert_eq!(noon.to_stars[0][3], 0.0, "no stars by day");
        night.turn = glam::Quat::from_xyzw(f32::NAN, 0.0, 0.0, 1.0);
        night.moon_size = f32::NAN;
        let nonsense = with(&night, 0.0);
        assert!(bytemuck::cast_slice::<_, f32>(&[nonsense])
            .iter()
            .all(|n| n.is_finite()));
    }

    #[test]
    fn a_flash_lights_what_faces_the_sky() {
        let sky = Sky::default();
        let mut pass = pass();
        let cause = cause(&sky, 40.0);
        pass.advance(cause);
        let light = &pass.current.as_ref().unwrap().1;
        let with = |factor: f32, flash: Vec3| {
            let mut model = model(&sky, Vec3::Y, light, true, 0.0);
            add_levels(&mut model, light, &cause, factor, flash);
            model
        };
        let usual = with(1.0, Vec3::ZERO);
        let flash = with(1.0, Vec3::ONE);
        // The part that is the same everywhere, and the one that points up.
        let more = [0, 1].map(|i| flash.ambient[i][0] - usual.ambient[i][0]);
        assert!((more[0] + more[1] - 1.0).abs() < 1e-5, "{more:?}");
        assert!(flash.ground[1] > usual.ground[1]);
        let dark = with(0.0, Vec3::ZERO);
        assert!(dark.ground[1] < usual.ground[1]);
        assert_eq!(dark.ground_by_sky[..3], [0.0; 3]);
        assert_eq!(dark.ambient[0][..3], [0.0; 3]);
    }

    #[test]
    fn clouds_move_without_new_light() {
        let mut sky = Sky::default();
        let before = cause(&sky, 40.0);
        sky.clouds.time = Some(1e7);
        assert!(cause(&sky, 40.0) == before);
        let mut pass = pass();
        pass.advance(before);
        let light = &pass.current.as_ref().unwrap().1;
        let offsets = |clock| model(&sky, Vec3::Y, light, true, clock).cloud_offsets;
        assert_eq!(offsets(1.0), offsets(2.0), "a fixed time");
        assert!(offsets(0.0).iter().all(|o| (0.0..=1.0).contains(&o.abs())));
        let nothing = Sky {
            sun_size: f32::NAN,
            ..sky
        };
        assert_eq!(model(&nothing, Vec3::Y, light, true, 0.0).to_sun[3], 1.0);
    }
}
