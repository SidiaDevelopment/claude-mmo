use std::borrow::Cow;
use std::collections::HashSet;

use bytemuck::{Pod, Zeroable};
use glam::{Mat4, Vec3};
use wgpu::util::DeviceExt;

use super::baked::{self, Baked};
use super::batch::{Call, Frustum, Instance, LevelView};
use super::effect_pass::EffectPass;
use super::gpu_timer::{GpuTimer, Pass};
use super::grass::{wind_settings, GrassPass};
use super::lights::{lights_in_view, GpuShadow, LightBuffers, ALL_SHADOWS};
use super::local_shadow::{Before, Kind, LocalShadows, SideDraw};
use super::mesh::Mesh;
use super::occlusion::Occlusion;
use super::particle_pass::ParticlePass;
use super::plume_pass::PlumePass;
use super::rain::{Layouts, RainPass};
use super::shadow::{Cascade, Cascades, ShadowMap, ShadowSettings};
use super::sky::SkyPass;
use super::stats::{distinct, PassStats, RenderStats};
use super::surroundings::{Settings, SurroundingsPass};
use super::targets::{Targets, DEPTH_FORMAT, SAMPLES, SCENE_FORMAT};
use super::texture::{Surface, Textures};
use super::water::WaterPass;
use super::Scene;
use crate::animation::SkinVertex;
use crate::lights::MOST_LIGHT_SHADOWS;
use crate::mesh_data::Vertex;
use crate::shadow_quality::MOST_CASCADES;
use crate::{AmbientOcclusion, Color, Light, LocalLightStats, ShadowQuality, SurfaceDetail};

/// Metres around the camera's target in which who moves throws a shadow of the sun, while
/// everything else is in a map of its own.
const MOVING_RADIUS: f32 = 24.0;

#[derive(Clone, Copy, Pod, Zeroable)]
#[repr(C)]
struct Globals {
    view_projection: Mat4,
    light_view_projection: Mat4,
    light_direction: [f32; 4],
    light_color: [f32; 4],
    /// Ambient light from above and from below.
    sky_light: [f32; 4],
    ground_light: [f32; 4],
    sky_color: [f32; 4],
    fog_color: [f32; 4],
    camera_position: [f32; 4],
    /// From the camera to the middle of the view at a distance of 1, and from
    /// there to its right and upper edge.
    view_forward: [f32; 4],
    view_right: [f32; 4],
    view_up: [f32; 4],
    /// Fog: start in metres, 1 / (end - start), 1 if there is any.
    fog: [f32; 4],
    /// Exposure, 1 if there is tone mapping, 1 if there is ambient occlusion,
    /// strength of glowing surfaces.
    tone: [f32; 4],
    /// 1 if there are local lights; how much of the light of sun, moon and sky
    /// an effect leaves (`Scene::dim`), which the five colours above already
    /// have in them; the others are not used.
    switches: [f32; 4],
    /// 1 if materials have detail, 1 if ground is displaced.
    detail: [f32; 4],
    /// Texel size in metres, texels per side, 1 / depth range in metres,
    /// 1 if there are shadows.
    shadow: [f32; 4],
    cascades: ShadowSettings,
    surroundings: Settings,
    baked: baked::Settings,
}

pub(super) const VERTEX_LAYOUT: wgpu::VertexBufferLayout<'static> = wgpu::VertexBufferLayout {
    array_stride: size_of::<Vertex>() as u64,
    step_mode: wgpu::VertexStepMode::Vertex,
    attributes: &wgpu::vertex_attr_array![
        0 => Float32x3, 1 => Float32x3, 2 => Float32x4, 3 => Float32, 12 => Float32x2,
        15 => Float32x4,
    ],
};

pub(super) const INSTANCE_LAYOUT: wgpu::VertexBufferLayout<'static> = wgpu::VertexBufferLayout {
    array_stride: size_of::<Instance>() as u64,
    step_mode: wgpu::VertexStepMode::Instance,
    attributes: &wgpu::vertex_attr_array![
        4 => Float32x4, 5 => Float32x4, 6 => Float32x4, 7 => Float32x4,
        8 => Float32x4, 9 => Uint32,
    ],
};

/// With [`Vertex::layers`], which a skinned vertex does not have.
pub(super) const LAYERED_VERTEX_LAYOUT: wgpu::VertexBufferLayout<'static> =
    wgpu::VertexBufferLayout {
        attributes: &wgpu::vertex_attr_array![
            0 => Float32x3, 1 => Float32x3, 2 => Float32x4, 3 => Float32, 12 => Float32x2,
            15 => Float32x4, 10 => Float32x2,
        ],
        ..VERTEX_LAYOUT
    };

const SKIN_LAYOUT: wgpu::VertexBufferLayout<'static> = wgpu::VertexBufferLayout {
    array_stride: size_of::<SkinVertex>() as u64,
    step_mode: wgpu::VertexStepMode::Vertex,
    attributes: &wgpu::vertex_attr_array![10 => Uint16x4, 11 => Float32x4],
};

/// Draws lit meshes and, before that, their shadows.
pub(super) struct MeshPass {
    pub grass: GrassPass,
    particles: ParticlePass,
    surfaces: EffectPass,
    plumes: PlumePass,
    lit: Pipelines,
    shadows: Pipelines,
    depth: Pipelines,
    sky: wgpu::RenderPipeline,
    /// For what depends on the number of samples.
    shader: wgpu::ShaderModule,
    samples: u32,
    calculated_sky: SkyPass,
    pub water: WaterPass,
    rain: RainPass,
    globals: wgpu::Buffer,
    globals_layout: wgpu::BindGroupLayout,
    globals_bind_group: wgpu::BindGroup,
    /// The same as `globals` with the light of the second cascade and those
    /// after it, for drawing into them.
    cascade_globals: Vec<(wgpu::Buffer, wgpu::BindGroup)>,
    shadow_map: ShadowMap,
    cascades: Cascades,
    /// Whether the last cascade is only for who moves.
    far: bool,
    shadow_sampler: wgpu::Sampler,
    lights: LightBuffers,
    /// Sharp ones for the closest lights, and plain ones for all.
    local_shadows: LocalShadows,
    plain_shadows: LocalShadows,
    /// Like `cascade_globals`, for the shadow maps of local lights that are
    /// drawn in one frame.
    local_globals: Vec<(wgpu::Buffer, wgpu::BindGroup)>,
    pub light_stats: LocalLightStats,
    occlusion: Occlusion,
    pub surroundings: SurroundingsPass,
    /// Shadow map, ambient occlusion, surroundings and local lights.
    /// What is worked out once for a place.
    baked: Baked,
    arriving_layout: wgpu::BindGroupLayout,
    arriving_bind_group: wgpu::BindGroup,
    instances: wgpu::Buffer,
    /// Joint matrices of all animated instances.
    palette: wgpu::Buffer,
    /// Kept between frames to reuse its memory.
    staging: Vec<Instance>,
}

/// One for each kind of (motion, surface) that the pass draws differently.
struct Pipelines(Vec<(Motion, Surface, wgpu::RenderPipeline)>);

/// What moves the vertices of a mesh.
#[derive(Clone, Copy, PartialEq)]
enum Motion {
    Fixed,
    Skinned,
    /// See [`Sway`](crate::Sway).
    Swaying,
}

#[derive(Clone, Copy, PartialEq)]
enum Purpose {
    /// Into the picture.
    Lit,
    /// Only depth, into the shadow map.
    Shadow,
    /// Only depth as the camera sees it, for the ambient occlusion.
    Depth,
}

impl MeshPass {
    pub fn new(device: &wgpu::Device, queue: &wgpu::Queue, textures: &Textures) -> Self {
        let uniforms = |label, size: usize| {
            device.create_buffer(&wgpu::BufferDescriptor {
                label: Some(label),
                size: size as u64,
                usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            })
        };
        let globals = uniforms("globals", size_of::<Globals>());
        let buffer_entry = |binding, visibility, ty| wgpu::BindGroupLayoutEntry {
            binding,
            visibility,
            ty: wgpu::BindingType::Buffer {
                ty,
                has_dynamic_offset: false,
                min_binding_size: None,
            },
            count: None,
        };
        let globals_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("globals"),
            entries: &[
                buffer_entry(
                    0,
                    wgpu::ShaderStages::VERTEX_FRAGMENT,
                    wgpu::BufferBindingType::Uniform,
                ),
                buffer_entry(
                    1,
                    wgpu::ShaderStages::VERTEX,
                    wgpu::BufferBindingType::Storage { read_only: true },
                ),
            ],
        });
        let palette = palette_buffer(device, 1024);
        let arriving_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("arriving light"),
            // Grass is lit in the vertex shader.
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Depth,
                        view_dimension: wgpu::TextureViewDimension::D2Array,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Comparison),
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 2,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: false },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 3,
                    visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D3,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 4,
                    visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
                // The local lights and their cells.
                buffer_entry(
                    5,
                    wgpu::ShaderStages::VERTEX_FRAGMENT,
                    wgpu::BufferBindingType::Storage { read_only: true },
                ),
                buffer_entry(
                    6,
                    wgpu::ShaderStages::VERTEX_FRAGMENT,
                    wgpu::BufferBindingType::Storage { read_only: true },
                ),
                wgpu::BindGroupLayoutEntry {
                    binding: 7,
                    visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Depth,
                        view_dimension: wgpu::TextureViewDimension::D2Array,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 8,
                    visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Depth,
                        view_dimension: wgpu::TextureViewDimension::D2Array,
                        multisampled: false,
                    },
                    count: None,
                },
                // What is worked out once for a place.
                wgpu::BindGroupLayoutEntry {
                    binding: 9,
                    visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Depth,
                        view_dimension: wgpu::TextureViewDimension::D2Array,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 10,
                    visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D3,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 11,
                    visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Depth,
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
            ],
        });
        let lights = LightBuffers::new(device);
        let local_shadows = LocalShadows::new(device, Kind::Sharp);
        let plain_shadows = LocalShadows::new(device, Kind::Plain);
        let shadow_map = ShadowMap::new(device, &ShadowQuality::default(), 1);
        let cascade_globals = (1..MOST_CASCADES)
            .map(|_| {
                let globals = uniforms("cascade globals", size_of::<Globals>());
                let group = globals_bind_group(device, &globals_layout, &globals, &palette);
                (globals, group)
            })
            .collect();
        // Compares first and blends the results: smooth shadow edges.
        let shadow_sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("shadow map"),
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            compare: Some(wgpu::CompareFunction::LessEqual),
            ..Default::default()
        });
        let occlusion = Occlusion::new(device);
        let surroundings = SurroundingsPass::new(device);
        let baked = Baked::new(device);
        let arriving_bind_group = arriving_bind_group(
            device,
            &arriving_layout,
            [&shadow_map.view, occlusion.result(), surroundings.result()],
            [&shadow_sampler, &surroundings.sampler],
            &lights,
            [&local_shadows.map.view, &plain_shadows.map.view],
            &baked,
        );
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("mesh"),
            source: wgpu::ShaderSource::Wgsl(
                concat!(
                    include_str!("tone.wgsl"),
                    include_str!("common.wgsl"),
                    include_str!("sky.wgsl"),
                    include_str!("shadow.wgsl"),
                    include_str!("lights.wgsl"),
                    include_str!("wind.wgsl"),
                    include_str!("water_model.wgsl"),
                    include_str!("wet.wgsl"),
                    include_str!("glint.wgsl"),
                    include_str!("mesh.wgsl"),
                    include_str!("sway.wgsl")
                )
                .into(),
            ),
        });
        let calculated_sky = SkyPass::new(device, &globals_layout);
        let sky_layout = calculated_sky.layout();
        Self {
            grass: GrassPass::new(
                device,
                &globals_layout,
                &arriving_layout,
                sky_layout,
                SAMPLES,
                Default::default(),
            ),
            particles: ParticlePass::new(
                device,
                queue,
                &globals_layout,
                &arriving_layout,
                &calculated_sky,
                SAMPLES,
            ),
            surfaces: EffectPass::new(
                device,
                queue,
                &globals_layout,
                &arriving_layout,
                &calculated_sky,
                SAMPLES,
            ),
            plumes: PlumePass::new(
                device,
                &globals_layout,
                &arriving_layout,
                &calculated_sky,
                SAMPLES,
            ),
            lit: Pipelines::new(
                device,
                &shader,
                &globals_layout,
                textures,
                Some([&arriving_layout, sky_layout]),
                Purpose::Lit,
                SAMPLES,
            ),
            shadows: Pipelines::new(
                device,
                &shader,
                &globals_layout,
                textures,
                None,
                Purpose::Shadow,
                1,
            ),
            depth: Pipelines::new(
                device,
                &shader,
                &globals_layout,
                textures,
                None,
                Purpose::Depth,
                1,
            ),
            sky: sky_pipeline(device, &shader, &globals_layout, SAMPLES),
            shader,
            samples: SAMPLES,
            calculated_sky,
            water: WaterPass::default(),
            rain: RainPass::default(),
            globals_bind_group: globals_bind_group(device, &globals_layout, &globals, &palette),
            globals,
            globals_layout,
            cascade_globals,
            shadow_map,
            cascades: Cascades::default(),
            far: false,
            shadow_sampler,
            lights,
            local_shadows,
            plain_shadows,
            local_globals: Vec::new(),
            light_stats: LocalLightStats::default(),
            occlusion,
            surroundings,
            baked,
            arriving_layout,
            arriving_bind_group,
            instances: instance_buffer(device, 256),
            palette,
            staging: Vec::new(),
        }
    }

    /// For each pixel of the scene.
    pub fn samples(&self) -> u32 {
        self.samples
    }

    /// Makes everything anew that is drawn into the scene: a pipeline is for one number
    /// of samples, and so are the shaders that read the scene.
    pub fn set_samples(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        textures: &Textures,
        samples: u32,
    ) {
        self.samples = samples;
        let (globals, arriving) = (&self.globals_layout, &self.arriving_layout);
        self.calculated_sky.set_samples(device, globals, samples);
        let sky = &self.calculated_sky;
        self.lit = Pipelines::new(
            device,
            &self.shader,
            globals,
            textures,
            Some([arriving, sky.layout()]),
            Purpose::Lit,
            samples,
        );
        self.sky = sky_pipeline(device, &self.shader, globals, samples);
        let memory = self.grass.memory.clone();
        self.grass = GrassPass::new(device, globals, arriving, sky.layout(), samples, memory);
        self.particles = ParticlePass::new(device, queue, globals, arriving, sky, samples);
        self.surfaces = EffectPass::new(device, queue, globals, arriving, sky, samples);
        self.plumes = PlumePass::new(device, globals, arriving, sky, samples);
        self.water.forget_samples();
        self.rain.forget_samples();
    }

    /// Without the meshes.
    pub fn buffer_bytes(&self) -> u64 {
        self.globals.size() * (1 + self.cascade_globals.len() + self.local_globals.len()) as u64
            + self.lights.bytes()
            + self.instances.size()
            + self.palette.size()
            + self.occlusion.buffer_bytes()
            + self.grass.buffer_bytes()
            + self.particles.buffer_bytes()
            + self.plumes.buffer_bytes()
            + self.surfaces.buffer_bytes()
            + self.calculated_sky.buffer_bytes()
            + self.water.buffer_bytes()
            + self.rain.buffer_bytes()
    }

    /// See `Renderer::make_ahead`.
    pub fn make_ahead(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        water: crate::WaterQuality,
    ) {
        let sky = self.calculated_sky.layout().clone();
        let (globals, arriving) = (&self.globals_layout, &self.arriving_layout);
        let layouts = [globals, arriving, &sky];
        self.water
            .make_ahead((device, queue), layouts, water, self.samples);
        let layouts = Layouts {
            globals,
            arriving,
            sky: &sky,
            samples: self.samples,
        };
        self.rain.make_ahead(device, queue, &layouts);
        self.plumes.make_ahead(device, queue);
        self.calculated_sky.make_ahead(device, queue, globals);
    }

    /// See `Context::is_still_light_finished`.
    pub fn is_still_light_finished(&self) -> bool {
        self.baked.is_finished()
    }

    pub fn is_sky_unfinished(&self) -> bool {
        self.calculated_sky.is_unfinished()
    }

    /// The shadow map, the sprites, those of the ambient occlusion and of the
    /// sky.
    pub fn texture_count(&self) -> usize {
        2 + self.occlusion.textures().0
            + self.calculated_sky.textures().0
            + self.water.textures().0
            + self.surroundings.textures().0
            + self.baked.textures().0
            + self.local_shadows.textures().0
            + self.surfaces.textures().0
            + self.plumes.textures().0
            + self.plain_shadows.textures().0
    }

    pub fn texture_bytes(&self) -> u64 {
        self.shadow_map.bytes
            + self.local_shadows.textures().1
            + self.plain_shadows.textures().1
            + self.particles.texture_bytes()
            + self.plumes.textures().1
            + self.occlusion.textures().1
            + self.calculated_sky.textures().1
            + self.surroundings.textures().1
            + self.baked.textures().1
            + self.water.textures().1
            + self.rain.texture_bytes()
            + self.surfaces.textures().1
    }

    /// Returns what it knows of the statistics. `detailed`: also what takes
    /// more than adding up.
    #[allow(clippy::too_many_arguments)]
    pub fn record(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        targets: &Targets,
        textures: &Textures,
        scene: &Scene,
        timer: &GpuTimer,
        detailed: bool,
    ) -> RenderStats {
        let sun = sun_of(scene);
        // A flash of lightning can take the place of the sun; the sky keeps its own.
        let eye = scene.camera.position;
        let light = &scene.weather.main_light(eye, &sun);
        let direction = light.direction.normalize_or(Vec3::NEG_Y);
        let view_projection = scene.camera.view_projection(targets.aspect());
        let quality = &scene.shadow_quality;
        let place = scene.surroundings.as_ref();
        // What is far away is read from a map of the whole place.
        let far = place.is_some() && quality.keeps_far();
        let maps = quality.maps(far);
        let new_shadow_map = scene.shadows && !self.shadow_map.fits(device, quality, maps);
        if new_shadow_map {
            self.shadow_map = ShadowMap::new(device, quality, maps);
        }
        // Below thick clouds, and between sun and moon, there is nothing to throw one.
        let shadows = scene.shadows && throws_shadows(light.color);
        if new_shadow_map || !shadows || far != self.far {
            self.cascades.forget();
        }
        self.far = far;
        let new_baked =
            self.prepare_baked(device, encoder, scene, shadows.then_some(direction), timer);
        let baked = place.is_some() && quality.still;
        let has_lamps = self.baked.has_lamps();
        // Lamps that are worked out already are none for everything else.
        let shining = || {
            let shining = scene.lights.shining();
            shining.filter(move |lamp| !(has_lamps && lamp.light.is_still()))
        };
        let shadow_radius = if baked {
            scene.shadow_radius.min(MOVING_RADIUS)
        } else {
            scene.shadow_radius
        };
        let resolution = self.shadow_map.resolution;
        // The device may not be able to do what was asked for.
        let quality = &ShadowQuality {
            resolution,
            ..*quality
        };
        let cascades: &[Cascade] = if shadows {
            self.cascades.update(
                &scene.camera,
                targets.aspect(),
                direction,
                shadow_radius,
                quality,
                far,
            )
        } else {
            &[]
        };
        let settings = ShadowSettings::new(cascades, resolution, scene.show_cascades, far);
        let shadow = cascades.first().map(|cascade| cascade.view);

        self.staging.clear();
        let camera_frustum = Frustum::new(view_projection);
        // Shadows are of the same triangles as the picture: other ones would
        // throw shadows onto their own surface.
        let level_view = if let Some(level) = scene.forced_level {
            LevelView::forced(level as usize)
        } else if scene.levels_of_detail {
            LevelView::new(&scene.camera, targets.size().1)
        } else {
            LevelView::FULL
        };
        let calls = scene
            .draws
            .visible(&camera_frustum, &level_view, &mut self.staging);
        let seen = self.staging.len();
        // One list for each cascade; `None` if it is not drawn in this frame.
        let shadow_calls: Vec<Option<Vec<Call>>> = cascades
            .iter()
            .enumerate()
            .map(|(i, cascade)| {
                let light = Frustum::new(cascade.view.view_projection);
                let wants = |center, radius| {
                    (i == 0 || !cascade.too_small(radius))
                        && cascade.wants(&camera_frustum, &light, center, radius)
                };
                cascade.draw.then(|| {
                    let only_moving = baked || far && i + 1 == cascades.len();
                    let of = |mesh: &Mesh| {
                        !only_moving || !(self.baked.has(mesh) || mesh.is_displaced())
                    };
                    let mut calls = scene
                        .draws
                        .chosen(of, wants, &level_view, &mut self.staging);
                    // Hundreds of thousands of triangles for the shadows of single
                    // stones, which are only seen from close by.
                    if i > 0 {
                        calls.retain(|call| !call.mesh.is_displaced());
                    }
                    calls
                })
            })
            .collect();

        // Local lights: which of them are in view, and their shadows.
        let settings_of_lights = &scene.lights.settings;
        let lights = lights_in_view(shining(), &scene.camera, &camera_frustum);
        // About where the player is, or what they look at from close by.
        let middle = {
            let ahead = scene.camera.target - scene.camera.position;
            scene.camera.position + ahead.clamp_length_max(20.0)
        };
        let (sharp, plain) = (&mut self.local_shadows, &mut self.plain_shadows);
        let choose = |shadows: &mut LocalShadows| {
            let (all, clock) = (shining(), scene.lights.clock());
            shadows.choose(device, settings_of_lights, all, &lights, middle, clock)
        };
        let (new_sharp, new_plain) = (choose(sharp), choose(plain));
        // Everything is gone through once for both.
        let mut spheres = sharp.spheres(&HashSet::new());
        let sharp_spheres = spheres.len();
        spheres.extend(plain.spheres(&sharp.finished()));
        let draws = &scene.draws;
        let mut near = draws.near(&spheres, |contents, i| sharp.moves(contents, i));
        let (near_sharp, near_plain) = near.split_at_mut(sharp_spheres);
        let levels = scene.levels_of_detail && scene.forced_level.is_none();
        let (camera, out) = (&camera_frustum, &mut self.staging);
        let sharp_sides = sharp.outdated(near_sharp, draws, camera, levels, out);
        let plain_sides = plain.outdated(near_plain, draws, camera, levels, out);
        // Each with the texture that it is drawn into.
        let local_sides: Vec<_> = (sharp_sides.iter().map(|side| (Kind::Sharp, side)))
            .chain(plain_sides.iter().map(|side| (Kind::Plain, side)))
            .collect();
        let mut local_settings = vec![GpuShadow::default(); ALL_SHADOWS];
        let (sharp, plain) = local_settings.split_at_mut(MOST_LIGHT_SHADOWS as usize);
        self.local_shadows.write_settings(sharp);
        self.plain_shadows.write_settings(plain);
        let new_lights = self.lights.upload(
            device,
            queue,
            &scene.camera,
            targets.aspect(),
            &lights,
            &local_settings,
            [&|id| self.local_shadows.slot(id), &|id| {
                self.plain_shadows.slot(id)
            }],
            settings_of_lights.daylight,
        ) || new_sharp
            || new_plain;
        let (waiting, oldest, oldest_own) = self.local_shadows.waiting();
        self.light_stats = LocalLightStats {
            lights: scene.lights.len(),
            seen: lights.len(),
            entries: self.lights.entries(),
            shadowed: (self.local_shadows.shadowed()).max(self.plain_shadows.shadowed()),
            shadow_maps: local_sides.len(),
            shadow_draw_calls: local_sides
                .iter()
                .flat_map(|(_, side)| [&side.first, &side.then])
                .map(|calls| PassStats::of_calls(calls, true).draw_calls)
                .sum(),
            shadow_time: timer.parts().local_shadows,
            waiting,
            oldest,
            oldest_own,
        };

        let Scene {
            camera,
            effects,
            atmosphere,
            levels,
            ..
        } = scene;
        let (sky_light, ground_light) = if effects.sky_light {
            (atmosphere.sky_light, atmosphere.ground_light)
        } else {
            // Even without a sky, surfaces facing up get a little more than
            // those facing down; otherwise everything in shadow is one flat
            // colour.
            (light.ambient, light.ambient.scaled(0.5))
        };
        let flash = scene.weather.lightning.map_or(Vec3::ZERO, |l| l.around());
        let above = |color: Color, part: f32| {
            let (color, flash) = (color.scaled(levels.sky), flash * part);
            Color::linear(color.r + flash.x, color.g + flash.y, color.b + flash.z)
        };
        // About a sixth is thrown back, as by a calculated sky's ground.
        let (sky_light, ground_light) = (above(sky_light, 1.0), above(ground_light, 0.16));
        let new_surroundings = self.surroundings.prepare(
            device,
            queue,
            encoder,
            textures,
            scene.surroundings.as_ref(),
            scene.lighting,
            -sun.direction.normalize_or(Vec3::NEG_Y),
            timer,
        );
        // The first two cascades reach about as far as the grass.
        let light_frustum = cascades[..cascades.len().min(2)]
            .last()
            .map(|c| Frustum::new(c.view.view_projection));
        let grass = self.grass.prepare(
            device,
            queue,
            &scene.grass,
            camera,
            &camera_frustum,
            light_frustum.as_ref(),
            targets.size().1,
        );
        let switch = |on: bool| f32::from(u8::from(on));
        let forward = (camera.target - camera.position).normalize_or(Vec3::NEG_Z);
        let right = forward.cross(camera.up).normalize_or(Vec3::X);
        let tan = (camera.fov_y * 0.5).tan();
        // An effect that darkens the world takes from what shines on it and from
        // what is seen of sky and fog; local lights are not in here. What a
        // calculated sky gives is darkened in the shaders, by the same factor.
        let left = scene_light_left(scene.dim);
        let darkened = |color: Color| {
            let [r, g, b, a] = color.to_array();
            [r * left, g * left, b * left, a]
        };
        let globals = Globals {
            view_projection,
            light_view_projection: shadow.map_or(Mat4::IDENTITY, |s| s.view_projection),
            light_direction: direction.extend(0.0).to_array(),
            light_color: darkened(light.color),
            sky_light: darkened(sky_light),
            ground_light: darkened(ground_light),
            sky_color: darkened(scene.sky),
            fog_color: darkened(atmosphere.fog_color),
            camera_position: camera.position.extend(1.0).to_array(),
            view_forward: forward.extend(0.0).to_array(),
            view_right: (right * tan * targets.aspect()).extend(0.0).to_array(),
            view_up: (right.cross(forward) * tan).extend(0.0).to_array(),
            fog: [
                atmosphere.fog_start,
                1.0 / (atmosphere.fog_end - atmosphere.fog_start).max(0.01),
                switch(effects.fog),
                0.0,
            ],
            tone: [
                atmosphere.exposure,
                switch(effects.tone_mapping),
                switch(effects.ambient_occlusion != AmbientOcclusion::Off),
                scene.post.emissive,
            ],
            switches: [switch(!lights.is_empty()), left, 0.0, 0.0],
            detail: [
                switch(effects.surface_detail != SurfaceDetail::Off),
                switch(effects.surface_detail == SurfaceDetail::Displacement),
                0.0,
                0.0,
            ],
            shadow: shadow.map_or([0.0; 4], |s| {
                [s.texel, resolution as f32, 1.0 / s.depth, 1.0]
            }),
            cascades: settings,
            surroundings: self.surroundings.settings(),
            baked: self.baked.settings,
        };
        queue.write_buffer(&self.globals, 0, bytemuck::bytes_of(&globals));
        for (cascade, (buffer, _)) in cascades.iter().skip(1).zip(&self.cascade_globals) {
            if cascade.draw {
                let globals = Globals {
                    light_view_projection: cascade.view.view_projection,
                    ..globals
                };
                queue.write_buffer(buffer, 0, bytemuck::bytes_of(&globals));
            }
        }

        while self.local_globals.len() < local_sides.len() {
            let buffer = globals_buffer(device, "local shadow globals");
            let group = globals_bind_group(device, &self.globals_layout, &buffer, &self.palette);
            self.local_globals.push((buffer, group));
        }
        for ((_, side), (buffer, _)) in local_sides.iter().zip(&self.local_globals) {
            let globals = Globals {
                light_view_projection: side.view,
                ..globals
            };
            queue.write_buffer(buffer, 0, bytemuck::bytes_of(&globals));
        }

        let bytes: &[u8] = bytemuck::cast_slice(&self.staging);
        if bytes.len() as u64 > self.instances.size() {
            self.instances = instance_buffer(device, self.staging.len().next_power_of_two());
        }
        queue.write_buffer(&self.instances, 0, bytes);

        // The wind is put in before: each upload of its own costs more than the copy.
        let mut palette = Cow::Borrowed(scene.draws.palette());
        if !scene.draws.sways().is_empty() {
            let wind = wind_settings(&scene.grass);
            let wind: &[u8] = bytemuck::bytes_of(&wind);
            let palette = palette.to_mut();
            for place in scene.draws.sways() {
                let settings = bytemuck::bytes_of_mut(&mut palette[*place as usize]);
                settings[..wind.len()].copy_from_slice(wind);
            }
        }
        let bytes: &[u8] = bytemuck::cast_slice(&palette);
        if bytes.len() as u64 > self.palette.size() {
            self.palette = palette_buffer(device, palette.len().next_power_of_two());
            self.globals_bind_group =
                globals_bind_group(device, &self.globals_layout, &self.globals, &self.palette);
            let others = self.cascade_globals.iter_mut();
            for (globals, group) in others.chain(&mut self.local_globals) {
                *group = globals_bind_group(device, &self.globals_layout, globals, &self.palette);
            }
        }
        queue.write_buffer(&self.palette, 0, bytes);

        let quality = effects.ambient_occlusion;
        let new_occlusion = self.occlusion.prepare(device, targets.size(), quality);
        if new_occlusion || new_shadow_map || new_lights || new_surroundings || new_baked {
            self.arriving_bind_group = arriving_bind_group(
                device,
                &self.arriving_layout,
                [
                    &self.shadow_map.view,
                    self.occlusion.result(),
                    self.surroundings.result(),
                ],
                [&self.shadow_sampler, &self.surroundings.sampler],
                &self.lights,
                [&self.local_shadows.map.view, &self.plain_shadows.map.view],
                &self.baked,
            );
        }

        self.record_sky(device, queue, encoder, targets, scene, timer);

        let water = self.water.prepare(
            (device, queue),
            scene,
            (light.color, direction),
            targets,
            [&self.globals_layout, &self.arriving_layout],
            &mut self.calculated_sky,
        );

        self.water
            .record_light(encoder, &self.calculated_sky, timer);

        let rain = self.rain.prepare(
            device,
            queue,
            &scene.weather,
            camera,
            targets.size().1,
            scene.grass.clock,
            scene.calculated_sky.is_some(),
            &Layouts {
                globals: &self.globals_layout,
                arriving: &self.arriving_layout,
                sky: self.calculated_sky.layout(),
                samples: self.samples,
            },
        );

        // All cascades of the frame are measured as one.
        let drawn = shadow_calls.iter().flatten().count();
        let mut times = [None, None];
        if drawn == 1 {
            times[0] = timer.writes(Pass::Shadows);
        } else if drawn > 1 {
            times = timer.span(Pass::Shadows).into();
        }
        let last = shadow_calls.iter().rposition(Option::is_some);
        for (i, calls) in shadow_calls.iter().enumerate() {
            let Some(calls) = calls else {
                continue;
            };
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("shadows"),
                depth_stencil_attachment: Some(depth_attachment(
                    &self.shadow_map.layers[i],
                    wgpu::StoreOp::Store,
                )),
                timestamp_writes: if drawn > 1 && last == Some(i) {
                    times[1].take()
                } else {
                    times[0].take()
                },
                ..Default::default()
            });
            let globals = match i {
                0 => &self.globals_bind_group,
                _ => &self.cascade_globals[i - 1].1,
            };
            pass.set_bind_group(0, globals, &[]);
            self.draw(&mut pass, &self.shadows, calls, true, |_| true);
            if i < 2 && !baked {
                self.grass.draw_shadows(&mut pass, &grass.shadows);
            }
        }

        self.record_local_shadows(encoder, &local_sides, timer);

        if let Some(view) = self.occlusion.depth() {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("depth"),
                depth_stencil_attachment: Some(depth_attachment(view, wgpu::StoreOp::Store)),
                timestamp_writes: timer.writes(Pass::Depth),
                ..Default::default()
            });
            pass.set_bind_group(0, &self.globals_bind_group, &[]);
            self.draw(&mut pass, &self.depth, &calls, true, |_| true);
            if scene.grass.view.occlusion {
                self.grass.draw_depth(&mut pass, &grass.seen);
            }
            drop(pass);
            self.occlusion.record(queue, encoder, camera, timer);
        }

        let particles = self.particles.prepare(
            device,
            queue,
            &scene.particles,
            camera,
            &camera_frustum,
            targets,
        );
        let surfaces = self.surfaces.prepare(
            device,
            queue,
            &scene.surfaces,
            camera,
            &camera_frustum,
            targets,
        );
        let plumes = self
            .plumes
            .prepare(device, queue, encoder, &scene.plumes, camera, targets);
        let particles_or_surfaces = particles + surfaces.instances + plumes;
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("scene"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: targets.color_msaa(),
                depth_slice: None,
                // The final pass reads the samples; see `post`.
                resolve_target: None,
                ops: wgpu::Operations {
                    // The sky is drawn everywhere where nothing else is.
                    load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                    store: wgpu::StoreOp::Store,
                },
            })],
            depth_stencil_attachment: Some(depth_attachment(
                targets.depth(),
                if particles_or_surfaces > 0 || water || rain {
                    wgpu::StoreOp::Store
                } else {
                    wgpu::StoreOp::Discard
                },
            )),
            timestamp_writes: timer.writes(Pass::Scene),
            occlusion_query_set: self.water.queries(),
            ..Default::default()
        });
        pass.set_bind_group(0, &self.globals_bind_group, &[]);
        pass.set_bind_group(2, &self.arriving_bind_group, &[]);
        pass.set_bind_group(3, self.calculated_sky.bind_group(), &[]);
        // What hides something before what it hides, which is then not shaded. The
        // ground costs the most for each pixel and hides next to nothing. Where it
        // is displaced it lies on top of the flat one.
        self.draw(&mut pass, &self.lit, &calls, false, |s| !s.is_ground());
        self.grass.draw(&mut pass, &grass.seen);
        for ground in [Surface::Displaced, Surface::Layered] {
            self.draw(&mut pass, &self.lit, &calls, false, |s| s == ground);
        }
        if !self.calculated_sky.draw(&mut pass) {
            pass.set_pipeline(&self.sky);
            pass.draw(0..3, 0..1);
        }
        self.water.look_for_it(&mut pass);
        drop(pass);
        self.water.end_look(encoder);
        let sky = &self.calculated_sky;
        let groups = [&self.globals_bind_group, &self.arriving_bind_group];
        if water {
            let groups = [groups[0], groups[1], sky.bind_group()];
            self.water.record(
                encoder,
                targets,
                groups,
                particles_or_surfaces > 0 || rain,
                timer,
            );
        }
        let lamps = !lights.is_empty();
        if rain {
            self.rain
                .record(encoder, targets, groups, sky, lamps, timer);
        }
        self.particles.record(
            encoder,
            targets,
            groups,
            sky,
            lamps,
            (&self.surfaces, &self.plumes),
            timer,
        );

        let grass_shadows = (0..shadow_calls.len().min(2)).map(|_| grass.shadows.stats());
        let shadow_calls: Vec<Call> = shadow_calls.into_iter().flatten().flatten().collect();
        RenderStats {
            scene: PassStats::of_calls(&calls, false),
            grass: grass.seen.stats(),
            particles: PassStats::of_particles(particles),
            surfaces,
            shadows: grass_shadows.fold(PassStats::of_calls(&shadow_calls, true), |sum, more| {
                sum + more
            }),
            depth: if self.occlusion.depth().is_some() {
                let grass = scene.grass.view.occlusion.then(|| grass.seen.stats());
                PassStats::of_calls(&calls, true) + grass.unwrap_or_default()
            } else {
                PassStats::default()
            },
            culled: scene.draws.len() - seen,
            meshes_drawn: if detailed {
                distinct(calls.iter().chain(&shadow_calls).map(|c| c.mesh.id()))
            } else {
                0
            },
            textures_bound: if detailed {
                // The shadow map is there without shadows too.
                1 + usize::from(self.occlusion.depth().is_some())
                    + distinct(
                        calls
                            .iter()
                            .flat_map(|c| c.mesh.parts(false))
                            .flat_map(|part| part.texture.picture_ids()),
                    )
            } else {
                0
            },
            ..Default::default()
        }
    }

    /// The sky and its clouds, for what is drawn afterwards. The globals have to be there.
    pub fn record_sky(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        targets: &Targets,
        scene: &Scene,
        timer: &GpuTimer,
    ) {
        self.calculated_sky.prepare(
            queue,
            encoder,
            scene.calculated_sky.as_ref(),
            scene.night.as_ref(),
            &sun_of(scene),
            (&scene.weather, scene.camera.position),
            scene.effects.sky_light,
            &scene.levels,
            scene.grass.clock,
            timer,
        );
        self.calculated_sky.prepare_clouds(
            device,
            queue,
            encoder,
            scene,
            targets.size(),
            (&self.globals_layout, &self.globals_bind_group),
            timer,
        );
    }

    /// Draws the shadow maps of local lights. First everything is copied, then
    /// everything is drawn, as far as possible: changing between the two costs time.
    fn record_local_shadows(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        sides: &[(Kind, &SideDraw)],
        timer: &GpuTimer,
    ) {
        if sides.is_empty() {
            return;
        }
        let shadows = |kind: Kind| match kind {
            Kind::Sharp => &self.local_shadows,
            Kind::Plain => &self.plain_shadows,
        };
        let is_copied = |side: &SideDraw| match side.before {
            Before::Kept(_) => true,
            Before::There => side.keep.is_some(),
            Before::Nothing => false,
        };
        let sides = || sides.iter().zip(&self.local_globals);
        let begun = sides().filter(|((_, side), _)| side.before == Before::Nothing);
        let continued = sides().filter(|((_, side), _)| !side.then.is_empty());
        let passes = begun.clone().count() + continued.clone().count();
        // Copies are measured too, but only a pass can take the time.
        let (mut begin, mut end) = timer.span(Pass::LocalShadows);
        let mark = |encoder: &mut wgpu::CommandEncoder,
                    time: Option<wgpu::RenderPassTimestampWrites>| {
            encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
                label: Some("time of local shadows"),
                timestamp_writes: time.map(|time| wgpu::ComputePassTimestampWrites {
                    query_set: time.query_set,
                    beginning_of_pass_write_index: time.beginning_of_pass_write_index,
                    end_of_pass_write_index: time.end_of_pass_write_index,
                }),
            });
        };
        if sides().any(|((_, side), _)| is_copied(side)) {
            mark(encoder, begin.take());
        }
        for ((kind, side), _) in sides() {
            match (side.before, side.keep) {
                (Before::Kept(place), _) => shadows(*kind).put_back(encoder, place, side.layer),
                (Before::There, Some(place)) => shadows(*kind).keep(encoder, side.layer, place),
                _ => {}
            }
        }
        let mut drawn = 0;
        let mut draw = |encoder: &mut wgpu::CommandEncoder,
                        (kind, side): &(Kind, &SideDraw),
                        globals: &wgpu::BindGroup,
                        calls: &[Call],
                        load: wgpu::LoadOp<f32>| {
            drawn += 1;
            let last = if drawn == passes { end.take() } else { None };
            let times = match (begin.take(), last) {
                (Some(begin), Some(end)) => Some(wgpu::RenderPassTimestampWrites {
                    end_of_pass_write_index: end.end_of_pass_write_index,
                    ..begin
                }),
                (begin, end) => begin.or(end),
            };
            let layer = &shadows(*kind).map.layers[side.layer];
            let mut attachment = depth_attachment(layer, wgpu::StoreOp::Store);
            attachment.depth_ops = Some(wgpu::Operations {
                load,
                store: wgpu::StoreOp::Store,
            });
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("local shadows"),
                depth_stencil_attachment: Some(attachment),
                timestamp_writes: times,
                ..Default::default()
            });
            pass.set_bind_group(0, globals, &[]);
            draw_calm(&self.shadows, &mut pass, &self.instances, calls);
        };
        for (at, (_, globals)) in begun.clone() {
            draw(encoder, at, globals, &at.1.first, wgpu::LoadOp::Clear(1.0));
        }
        for ((kind, side), _) in begun {
            if let Some(place) = side.keep {
                shadows(*kind).keep(encoder, side.layer, place);
            }
        }
        for (at, (_, globals)) in continued {
            draw(encoder, at, globals, &at.1.then, wgpu::LoadOp::Load);
        }
        // Somebody has left a map, and nothing else has happened.
        if passes == 0 {
            mark(encoder, end.take());
        }
    }

    /// See [`Baked`]. `direction`: of the light, if it throws shadows.
    fn prepare_baked(
        &mut self,
        device: &wgpu::Device,
        encoder: &mut wgpu::CommandEncoder,
        scene: &Scene,
        direction: Option<Vec3>,
        timer: &GpuTimer,
    ) -> bool {
        let quality = &scene.shadow_quality;
        let sun = match quality {
            _ if !scene.shadows => None,
            quality if quality.still => Some(baked::SunMaps::Single),
            quality if quality.keeps_far() => Some(baked::SunMaps::Smooth),
            _ => None,
        };
        let lamps = scene.lights.settings.still;
        let place = scene.surroundings.as_ref();
        let place = place.filter(|_| sun.is_some() || lamps);
        let wanted = place.map(|place| baked::Wanted {
            place,
            sun,
            direction,
            lamps: lamps.then(|| scene.lights.still().collect()),
            daylight: super::lights::beside(scene.lights.settings.daylight),
            hurry: scene.unseen,
        });
        let tools = baked::Tools {
            timer,
            sampler: &self.shadow_sampler,
            draw: &|pass, instances, calls| draw_calm(&self.shadows, pass, instances, calls),
            view: &|view| {
                let globals = Globals {
                    light_view_projection: view,
                    ..Globals::zeroed()
                };
                let globals = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                    label: Some("still shadow globals"),
                    contents: bytemuck::bytes_of(&globals),
                    usage: wgpu::BufferUsages::UNIFORM,
                });
                globals_bind_group(device, &self.globals_layout, &globals, &self.palette)
            },
        };
        self.baked.prepare(device, encoder, &tools, wanted)
    }

    /// Only the surfaces that are wanted.
    fn draw(
        &self,
        pass: &mut wgpu::RenderPass<'_>,
        pipelines: &Pipelines,
        calls: &[Call<'_>],
        shape_only: bool,
        wanted: impl Fn(Surface) -> bool,
    ) {
        pass.set_vertex_buffer(1, self.instances.slice(..));
        for (motion, surface, pipeline) in pipelines.0.iter().filter(|p| wanted(p.1)) {
            let (skinned, sways) = (*motion == Motion::Skinned, *motion == Motion::Swaying);
            let mut chosen = false;
            for call in calls.iter().filter(|c| c.mesh.is_skinned() == skinned) {
                let parts = call.mesh.parts(shape_only).iter();
                let mut parts = parts
                    .filter(|p| p.texture.surface == *surface && p.sways == sways)
                    .peekable();
                if parts.peek().is_none() {
                    continue;
                }
                if !std::mem::replace(&mut chosen, true) {
                    pass.set_pipeline(pipeline);
                }
                call.mesh.bind(pass);
                for part in parts {
                    pass.set_bind_group(1, &part.texture.bind_group, &[]);
                    pass.draw_indexed(part.at(call.level), 0, call.instances.clone());
                }
            }
        }
    }
}

/// Into a shadow map that is kept. Plants stand still in it: a map that
/// moves with the wind would have to be drawn in every frame.
fn draw_calm(
    pipelines: &Pipelines,
    pass: &mut wgpu::RenderPass<'_>,
    instances: &wgpu::Buffer,
    calls: &[Call<'_>],
) {
    pass.set_vertex_buffer(1, instances.slice(..));
    for (motion, surface, pipeline) in &pipelines.0 {
        if *motion == Motion::Swaying {
            continue;
        }
        let skinned = *motion == Motion::Skinned;
        let mut chosen = false;
        for call in calls.iter().filter(|c| c.mesh.is_skinned() == skinned) {
            let parts = call.mesh.parts(true).iter();
            let mut parts = parts.filter(|p| p.texture.surface == *surface).peekable();
            if parts.peek().is_none() {
                continue;
            }
            if !std::mem::replace(&mut chosen, true) {
                pass.set_pipeline(pipeline);
            }
            call.mesh.bind(pass);
            for part in parts {
                pass.set_bind_group(1, &part.texture.bind_group, &[]);
                pass.draw_indexed(part.at(call.level), 0, call.instances.clone());
            }
        }
    }
}

/// The part of the light of sun, moon and sky that `Scene::dim` leaves. The
/// amount is meant roughly as the eye sees it, on the screen: with the light
/// itself, 0.5 would hardly show; with the curve of the screen (2.2), the tone
/// mapping would have swallowed everything dark long before 1.
fn scene_light_left(dim: f32) -> f32 {
    if dim.is_finite() {
        (1.0 - dim.clamp(0.0, 1.0)).powf(1.5)
    } else {
        1.0
    }
}

/// The weather does the same to the sun everywhere.
fn sun_of(scene: &Scene) -> Light {
    Light {
        color: scene.light.color.scaled(scene.levels.sun),
        ..scene.light
    }
}

impl Pipelines {
    fn new(
        device: &wgpu::Device,
        shader: &wgpu::ShaderModule,
        globals: &wgpu::BindGroupLayout,
        textures: &Textures,
        arriving: Option<[&wgpu::BindGroupLayout; 2]>,
        purpose: Purpose,
        samples: u32,
    ) -> Self {
        let layout = |surface| {
            let material = textures.layout(surface);
            let [light, sky] = [arriving.map(|a| a[0]), arriving.map(|a| a[1])];
            let groups = [Some(globals), Some(material), light, sky];
            device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some("mesh"),
                bind_group_layouts: &groups[..if arriving.is_some() { 4 } else { 2 }],
                immediate_size: 0,
            })
        };
        let lit = purpose == Purpose::Lit;
        let color_targets = [Some(SCENE_FORMAT.into())];
        let color_targets = if lit { &color_targets[..] } else { &[] };
        let pipeline = |motion: Motion, surface: Surface| {
            let masked = surface.is_masked();
            let vertex_entry = match (purpose, motion) {
                (Purpose::Lit, _) if surface == Surface::Layered => "vs_layered",
                (Purpose::Lit, _) if surface == Surface::Displaced => "vs_displaced",
                (Purpose::Shadow, _) if surface == Surface::Displaced => "vs_displaced_shadow",
                (Purpose::Depth, _) if surface == Surface::Displaced => "vs_displaced_depth",
                (Purpose::Lit, Motion::Fixed) => "vs_fixed",
                (Purpose::Lit, Motion::Skinned) => "vs_skinned",
                (Purpose::Shadow, Motion::Fixed) => "vs_fixed_shadow",
                (Purpose::Shadow, Motion::Skinned) => "vs_skinned_shadow",
                (Purpose::Depth, Motion::Fixed) => "vs_fixed_depth",
                (Purpose::Depth, Motion::Skinned) => "vs_skinned_depth",
                (Purpose::Lit, Motion::Swaying) => "vs_sway",
                (Purpose::Shadow, Motion::Swaying) => "vs_sway_shadow",
                (Purpose::Depth, Motion::Swaying) => "vs_sway_depth",
            };
            let constants = [("SWAYS", 1.0)];
            let constants = if lit && motion == Motion::Swaying {
                &constants[..]
            } else {
                &[]
            };
            // One sample cannot be there in part.
            let one_sample = [("LEAST_COVERAGE", 0.5)];
            let constants = if lit && masked && samples == 1 {
                [constants, &one_sample].concat()
            } else {
                constants.to_vec()
            };
            let fragment_entry = match (lit, surface) {
                (true, Surface::Solid) => Some("fs_solid"),
                (true, Surface::Detailed) => Some("fs_detailed"),
                (true, Surface::Layered | Surface::Displaced) => Some("fs_layered"),
                (true, Surface::Masked) => Some("fs_masked"),
                (true, Surface::DetailedMasked) => Some("fs_detailed_masked"),
                (false, _) => masked.then_some("fs_holes"),
            };
            let mut buffers = vec![Some(VERTEX_LAYOUT), Some(INSTANCE_LAYOUT)];
            if motion == Motion::Skinned {
                buffers.push(Some(SKIN_LAYOUT));
            }
            if surface.is_ground() {
                buffers[0] = Some(LAYERED_VERTEX_LAYOUT);
            }
            let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some(vertex_entry),
                layout: Some(&layout(surface)),
                vertex: wgpu::VertexState {
                    module: shader,
                    entry_point: Some(vertex_entry),
                    compilation_options: Default::default(),
                    buffers: &buffers,
                },
                primitive: wgpu::PrimitiveState {
                    // Open meshes (leaves, cloth) cast shadows from both sides.
                    cull_mode: (purpose != Purpose::Shadow).then_some(wgpu::Face::Back),
                    ..Default::default()
                },
                depth_stencil: Some(wgpu::DepthStencilState {
                    format: DEPTH_FORMAT,
                    depth_write_enabled: Some(true),
                    depth_compare: Some(wgpu::CompareFunction::Less),
                    stencil: Default::default(),
                    bias: Default::default(),
                }),
                multisample: wgpu::MultisampleState {
                    count: samples,
                    // The edges of holes are smoothed like those of triangles.
                    alpha_to_coverage_enabled: lit && masked && samples > 1,
                    ..Default::default()
                },
                fragment: fragment_entry.map(|entry| wgpu::FragmentState {
                    module: shader,
                    entry_point: Some(entry),
                    compilation_options: wgpu::PipelineCompilationOptions {
                        constants: &constants,
                        ..Default::default()
                    },
                    targets: color_targets,
                }),
                multiview_mask: None,
                cache: None,
            });
            (motion, surface, pipeline)
        };
        let mut pipelines = Vec::new();
        for surface in Surface::ALL {
            // For the other passes these are plain; see `Mesh::parts`.
            if !lit && surface.has_plain_shape() && surface != Surface::Solid {
                continue;
            }
            pipelines.push(pipeline(Motion::Fixed, surface));
            if !surface.is_ground() {
                pipelines.push(pipeline(Motion::Skinned, surface));
                pipelines.push(pipeline(Motion::Swaying, surface));
            }
        }
        Self(pipelines)
    }
}

/// Fills what no mesh covers.
fn sky_pipeline(
    device: &wgpu::Device,
    shader: &wgpu::ShaderModule,
    globals: &wgpu::BindGroupLayout,
    samples: u32,
) -> wgpu::RenderPipeline {
    let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
        label: Some("sky"),
        bind_group_layouts: &[Some(globals)],
        immediate_size: 0,
    });
    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some("sky"),
        layout: Some(&layout),
        vertex: wgpu::VertexState {
            module: shader,
            entry_point: Some("vs_sky"),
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
            module: shader,
            entry_point: Some("fs_sky"),
            compilation_options: Default::default(),
            targets: &[Some(SCENE_FORMAT.into())],
        }),
        multiview_mask: None,
        cache: None,
    })
}

fn globals_buffer(device: &wgpu::Device, label: &str) -> wgpu::Buffer {
    device.create_buffer(&wgpu::BufferDescriptor {
        label: Some(label),
        size: size_of::<Globals>() as u64,
        usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    })
}

fn arriving_bind_group(
    device: &wgpu::Device,
    layout: &wgpu::BindGroupLayout,
    [shadow_map, occlusion, surroundings]: [&wgpu::TextureView; 3],
    [shadow_sampler, surroundings_sampler]: [&wgpu::Sampler; 2],
    lights: &LightBuffers,
    [sharp_shadow_map, plain_shadow_map]: [&wgpu::TextureView; 2],
    baked: &Baked,
) -> wgpu::BindGroup {
    device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("arriving light"),
        layout,
        entries: &[
            wgpu::BindGroupEntry {
                binding: 0,
                resource: wgpu::BindingResource::TextureView(shadow_map),
            },
            wgpu::BindGroupEntry {
                binding: 1,
                resource: wgpu::BindingResource::Sampler(shadow_sampler),
            },
            wgpu::BindGroupEntry {
                binding: 2,
                resource: wgpu::BindingResource::TextureView(occlusion),
            },
            wgpu::BindGroupEntry {
                binding: 3,
                resource: wgpu::BindingResource::TextureView(surroundings),
            },
            wgpu::BindGroupEntry {
                binding: 4,
                resource: wgpu::BindingResource::Sampler(surroundings_sampler),
            },
            wgpu::BindGroupEntry {
                binding: 5,
                resource: lights.lights.as_entire_binding(),
            },
            wgpu::BindGroupEntry {
                binding: 6,
                resource: lights.cells.as_entire_binding(),
            },
            wgpu::BindGroupEntry {
                binding: 7,
                resource: wgpu::BindingResource::TextureView(sharp_shadow_map),
            },
            wgpu::BindGroupEntry {
                binding: 8,
                resource: wgpu::BindingResource::TextureView(plain_shadow_map),
            },
            wgpu::BindGroupEntry {
                binding: 9,
                resource: wgpu::BindingResource::TextureView(baked.sun_map()),
            },
            wgpu::BindGroupEntry {
                binding: 10,
                resource: wgpu::BindingResource::TextureView(baked.lamp_light()),
            },
            wgpu::BindGroupEntry {
                binding: 11,
                resource: wgpu::BindingResource::TextureView(baked.tops()),
            },
        ],
    })
}

fn depth_attachment(
    view: &wgpu::TextureView,
    store: wgpu::StoreOp,
) -> wgpu::RenderPassDepthStencilAttachment<'_> {
    wgpu::RenderPassDepthStencilAttachment {
        view,
        depth_ops: Some(wgpu::Operations {
            load: wgpu::LoadOp::Clear(1.0),
            store,
        }),
        stencil_ops: None,
    }
}

fn globals_bind_group(
    device: &wgpu::Device,
    layout: &wgpu::BindGroupLayout,
    globals: &wgpu::Buffer,
    palette: &wgpu::Buffer,
) -> wgpu::BindGroup {
    device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("globals"),
        layout,
        entries: &[
            wgpu::BindGroupEntry {
                binding: 0,
                resource: globals.as_entire_binding(),
            },
            wgpu::BindGroupEntry {
                binding: 1,
                resource: palette.as_entire_binding(),
            },
        ],
    })
}

fn instance_buffer(device: &wgpu::Device, count: usize) -> wgpu::Buffer {
    device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("mesh instances"),
        size: (count * size_of::<Instance>()) as u64,
        usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    })
}

fn palette_buffer(device: &wgpu::Device, count: usize) -> wgpu::Buffer {
    device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("joint matrices"),
        size: (count * size_of::<Mat4>()) as u64,
        usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    })
}

#[cfg(test)]
mod dim_tests {
    use super::scene_light_left;

    #[test]
    fn a_darkened_world_keeps_less_light_the_more_it_is_dimmed() {
        assert_eq!(scene_light_left(0.0), 1.0);
        assert_eq!(scene_light_left(1.0), 0.0);
        // About half as bright to the eye is a third of the light.
        assert!((scene_light_left(0.5) - 0.3536).abs() < 1e-3);
        let mut before = 1.0;
        for step in 1..=10 {
            let left = scene_light_left(step as f32 / 10.0);
            assert!(left < before);
            before = left;
        }
        // Impossible numbers darken nothing, or no more than everything.
        assert_eq!(scene_light_left(f32::NAN), 1.0);
        assert_eq!(scene_light_left(-3.0), 1.0);
        assert_eq!(scene_light_left(7.0), 0.0);
    }
}

/// Whether the shadows of this light can be seen. Of a weaker one it cannot be told
/// whether it is there: where shadows begin nothing jumps.
fn throws_shadows(color: Color) -> bool {
    color.r.max(color.g).max(color.b) > 0.002
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::*;
    use crate::render::mesh::Uploader;
    use crate::render::{DrawList, Mesh};
    use crate::{
        Atmosphere, Camera, Color, Detail, Displacement, Effects, HeightMap, Layer, Light,
        Lighting, Material, MeshData, PointLight, Surroundings, Sway, SwayParts, TextureData,
        Water, WaterQuality,
    };

    /// The offsets come from the order in the layouts.
    #[test]
    fn the_layouts_fit_the_vertex() {
        use std::mem::offset_of;
        let layout = LAYERED_VERTEX_LAYOUT.attributes;
        let offset = |location: u32| {
            let attribute = layout.iter().find(|a| a.shader_location == location);
            attribute.unwrap().offset as usize
        };
        for (location, expected) in [
            (0, offset_of!(Vertex, position)),
            (1, offset_of!(Vertex, normal)),
            (2, offset_of!(Vertex, color)),
            (3, offset_of!(Vertex, glow)),
            (12, offset_of!(Vertex, uv)),
            (15, offset_of!(Vertex, tangent)),
            (10, offset_of!(Vertex, layers)),
        ] {
            assert_eq!(offset(location), expected, "location {location}");
        }
        let plain = VERTEX_LAYOUT.attributes;
        assert_eq!(plain, &layout[..plain.len()]);
    }

    /// On a pretend device.
    #[test]
    fn a_known_scene_is_counted() {
        let (device, queue) = crate::render::gpu::noop();
        let uploader = Uploader::new(&device, &queue);
        let memory = &uploader.meshes;
        let mesh = |data: &MeshData| Mesh::upload(&uploader, data, None).unwrap();
        let cube = MeshData::cuboid(Vec3::ONE);
        let cube_bytes = size_of_val(&cube.vertices[..]) + size_of_val(&cube.indices[..]);
        let (cube, plane) = (mesh(&cube), mesh(&MeshData::plane(4.0)));
        let unused = mesh(&MeshData::cuboid(Vec3::ONE));
        assert_eq!((cube.triangles(), cube.vertices()), (12, 24));
        assert_eq!((plane.triangles(), plane.vertices()), (2, 4));
        assert_eq!(memory.count(), 3);
        let all = memory.bytes();
        drop(unused);
        assert_eq!(memory.count(), 2);
        assert_eq!(all - memory.bytes(), cube_bytes as u64);

        let mut draws = DrawList::default();
        draws.add(&plane, [(Mat4::IDENTITY, Color::WHITE)]);
        // Three in front of the camera; one far behind it, where neither the
        // camera nor the light looks.
        for at in [Vec3::ZERO, Vec3::X, Vec3::Y, Vec3::Z * 500.0] {
            draws.add(&cube, [(Mat4::from_translation(at), Color::WHITE)]);
        }
        let mut scene = Scene {
            camera: Camera::look_at(Vec3::new(0.0, 3.0, 10.0), Vec3::ZERO),
            light: Light::default(),
            sky: Color::WHITE,
            calculated_sky: None,
            night: None,
            cloudscape: None,
            atmosphere: Atmosphere::default(),
            effects: Effects::NONE,
            surroundings: None,
            lighting: Default::default(),
            levels: Default::default(),
            draws,
            grass: Default::default(),
            shadows: true,
            shadow_radius: 40.0,
            shadow_quality: ShadowQuality::SINGLE,
            show_cascades: false,
            levels_of_detail: true,
            forced_level: None,
            post: Default::default(),
            particles: Default::default(),
            surfaces: Default::default(),
            plumes: Default::default(),
            lights: Default::default(),
            dim: 0.0,
            flash: [0.0; 4],
            water: None,
            weather: Default::default(),
            lids: Vec::new(),
            contacts: Default::default(),
            unseen: false,
            fresh_clouds: false,
        };
        let targets = Targets::new(&device, (64, 64));
        let timer = GpuTimer::new(&device, &queue);
        let mut pass = MeshPass::new(&device, &queue, &uploader.textures);
        let mut record = |scene: &Scene, detailed| {
            let mut encoder = device.create_command_encoder(&Default::default());
            pass.record(
                &device,
                &queue,
                &mut encoder,
                &targets,
                &uploader.textures,
                scene,
                &timer,
                detailed,
            )
        };
        let seen = PassStats {
            draw_calls: 2,
            instances: 4,
            triangles: 2 + 3 * 12,
            vertices: 4 + 3 * 24,
        };
        let stats = record(&scene, true);
        assert_eq!((stats.scene, stats.shadows), (seen, seen));
        assert_eq!((stats.culled, stats.meshes_drawn), (1, 2));
        assert_eq!(stats.depth, PassStats::default());
        scene.effects = Effects::ALL;
        let stats = record(&scene, true);
        assert_eq!((stats.scene, stats.depth), (seen, seen));
        assert_eq!(stats.textures_bound, 3, "shadow map, occlusion, white");
        let around = [(cube.clone(), Mat4::IDENTITY, Color::WHITE)];
        scene.surroundings = Some(Surroundings::new(-Vec3::ONE * 8.0, Vec3::ONE * 8.0, around));
        for lighting in [Lighting::Low, Lighting::Medium, Lighting::High] {
            scene.lighting = lighting;
            for turned in [0.0, 0.5, 0.5] {
                scene.light.direction = Vec3::new(turned, -1.0, 0.0);
                assert_eq!(record(&scene, true).scene, seen, "with surroundings");
            }
        }
        scene.surroundings = None;
        scene.light = Light::default();
        scene.light.color = Color::BLACK;
        let stats = record(&scene, false);
        assert_eq!((stats.scene, stats.shadows), (seen, PassStats::default()));
        scene.light = Light::default();
        scene.shadows = false;
        let stats = record(&scene, false);
        assert_eq!((stats.scene, stats.shadows), (seen, PassStats::default()));
        assert_eq!(stats.meshes_drawn, 0, "not asked for");

        scene.shadows = true;
        scene.shadow_quality = ShadowQuality::MEDIUM;
        // The cubes are in all four; one that the light does not reach in none.
        let all = record(&scene, false).shadows;
        assert_eq!(all, seen + seen + seen + seen);
        let mut calls = [0; 4];
        for calls in &mut calls {
            *calls = record(&scene, false).shadows.draw_calls;
        }
        calls.sort_unstable();
        assert_eq!(calls, [6, 6, 6, 8], "the last cascade is not always drawn");
        scene.shadow_quality.reuse = false;
        assert_eq!(record(&scene, false).shadows, all);
        // Far away the cubes are in the map of the place.
        let around = [(cube.clone(), Mat4::IDENTITY, Color::WHITE)];
        scene.surroundings = Some(Surroundings::new(-Vec3::ONE * 8.0, Vec3::ONE * 8.0, around));
        for turned in [0.0, 0.002, 0.004, 0.6, 0.0] {
            scene.light.direction = Vec3::new(turned, -1.0, 0.0);
            let shadows = record(&scene, false).shadows;
            assert_eq!(shadows.triangles, 3 * 2 + 2 * 36, "{turned}");
        }
        scene.surroundings = None;
        scene.light = Light::default();

        scene.calculated_sky = Some(Default::default());
        assert_eq!(record(&scene, false).scene, seen, "with a sky");

        for quality in [WaterQuality::Low, WaterQuality::Medium, WaterQuality::High] {
            scene.water = Some(Water {
                quality,
                ..Water::default()
            });
            scene.lids = vec![[0.0; 3]; 6];
            assert_eq!(record(&scene, false).scene, seen, "with water");
        }

        let _light = scene.lights.create(PointLight::campfire(Vec3::Y * 2.0));
        assert_eq!(record(&scene, false).scene, seen, "with a local light");
        assert_eq!(pass.light_stats.shadow_maps, 12, "sharp and plain ones");
        assert!(pass.light_stats.shadow_draw_calls > 0);
        let mut record = |scene: &Scene| {
            let mut encoder = device.create_command_encoder(&Default::default());
            pass.record(
                &device,
                &queue,
                &mut encoder,
                &targets,
                &uploader.textures,
                scene,
                &timer,
                false,
            );
            pass.light_stats
        };
        let stats = record(&scene);
        assert_eq!((stats.seen, stats.shadowed, stats.shadow_maps), (1, 1, 0));
        assert!(stats.entries > 0);

        // A ball with many triangles is small in this picture of 64 pixels:
        // it is drawn with fewer of them, in the shadows too.
        let ball = mesh(&MeshData::sphere(1.0, 48));
        let full = ball.triangles();
        assert!(ball.levels() > 1 && full > 2000);
        scene.draws.clear();
        for at in [Vec3::ZERO, Vec3::X * 3.0] {
            scene
                .draws
                .add(&ball, [(Mat4::from_translation(at), Color::WHITE)]);
        }
        scene.shadow_quality = ShadowQuality::SINGLE;
        let mut record = |scene: &Scene| {
            let mut encoder = device.create_command_encoder(&Default::default());
            let (device, textures) = (&device, &uploader.textures);
            pass.record(
                device,
                &queue,
                &mut encoder,
                &targets,
                textures,
                scene,
                &timer,
                false,
            )
        };
        let coarse = record(&scene);
        assert_eq!((coarse.scene.instances, coarse.scene.draw_calls), (2, 1));
        assert!(coarse.scene.triangles < full, "{:?}", coarse.scene);
        assert_eq!(coarse.shadows.triangles, coarse.scene.triangles);
        scene.levels_of_detail = false;
        let fine = record(&scene);
        assert_eq!(fine.scene.triangles, 2 * full);
        assert_eq!(fine.shadows.triangles, 2 * full);
        assert_eq!(fine.scene.vertices, coarse.scene.vertices);
    }

    #[test]
    fn instances_are_drawn_at_the_level_of_their_size() {
        let (device, queue) = crate::render::gpu::noop();
        let uploader = Uploader::new(&device, &queue);
        let ball = Mesh::upload(&uploader, &MeshData::sphere(1.0, 48), None).unwrap();
        let cube = Mesh::upload(&uploader, &MeshData::cuboid(Vec3::ONE), None).unwrap();
        assert!(ball.levels() >= 3);
        assert_eq!((cube.levels(), cube.level(0.1)), (1, 0));
        // Coarser as it gets smaller, and never more triangles.
        let sizes = [1e6, 1000.0, 300.0, 100.0, 30.0, 10.0, 3.0, 0.0];
        let levels = sizes.map(|pixels| ball.level(pixels));
        assert!(levels.is_sorted(), "{levels:?}");
        assert_eq!((levels[0], levels[7]), (0, ball.levels() - 1));
        for pair in levels.windows(2) {
            assert!(ball.triangles_at(pair[1]) <= ball.triangles_at(pair[0]));
        }
        assert_eq!(ball.triangles_at(0), ball.triangles());
        assert_eq!(ball.triangles_at(99), ball.triangles());

        let mut draws = DrawList::default();
        let distances = [3.0, 4000.0, 5.0, 4100.0, 40.0, 0.5];
        for distance in distances {
            let at = Mat4::from_translation(Vec3::NEG_Z * distance);
            draws.add(&ball, [(at, Color::WHITE)]);
            draws.add(&cube, [(at, Color::WHITE)]);
        }
        let camera = Camera::look_at(Vec3::ZERO, Vec3::NEG_Z);
        let view = LevelView::new(&camera, 1440);
        let mut out = Vec::new();
        let calls = draws.chosen(|_| true, |_, _| true, &view, &mut out);
        // The ball has a call for each level in use, the cube one.
        let (balls, cubes) = calls.split_at(calls.len() - 1);
        assert_eq!((cubes[0].level, cubes[0].instances.len()), (0, 6));
        assert!(balls.len() >= 2);
        let mut end = 0;
        let mut seen = 0;
        for call in balls {
            assert_eq!(call.instances.start, end);
            end = call.instances.end;
            for instance in &out[call.instances.start as usize..end as usize] {
                let distance = -instance.model[3][2];
                assert!(distances.contains(&distance));
                let pixels = crate::model_import::radius_in_pixels(
                    (ball.bounds().1 - ball.bounds().0).length() * 0.5,
                    distance,
                    camera.fov_y,
                    1440.0,
                );
                assert_eq!(call.level, ball.level(pixels), "at {distance} m");
                seen += 1;
            }
        }
        assert_eq!(seen, 6);
        let closest = &out[balls[0].instances.start as usize..balls[0].instances.end as usize];
        assert_eq!(balls[0].level, 0);
        // The eye is inside the one at half a metre.
        assert!(closest.iter().any(|i| i.model[3][2] == -0.5));
        let farthest = balls.last().unwrap();
        assert_eq!(
            (farthest.level, farthest.instances.len()),
            (ball.levels() - 1, 2)
        );
        let stats = PassStats::of_calls(balls, false);
        assert!(stats.triangles < 6 * ball.triangles());
        assert!(stats.triangles > 2 * ball.triangles());

        // Switched off: one call in full detail.
        out.clear();
        let calls = draws.chosen(|_| true, |_, _| true, &LevelView::FULL, &mut out);
        assert_eq!(calls.len(), 2);
        assert_eq!((calls[0].level, calls[0].instances.len()), (0, 6));
    }

    #[test]
    fn every_level_has_all_parts_and_the_shape_in_one_piece() {
        let (device, queue) = crate::render::gpu::noop();
        let uploader = Uploader::new(&device, &queue);
        let material = |shade: u8, alpha_cutoff| Material {
            alpha_cutoff,
            ..Material::new(Arc::new(TextureData::new(1, 1, vec![shade; 4]).unwrap()))
        };
        let ball =
            |x: f32| MeshData::sphere(1.0, 32).transformed(Mat4::from_translation(Vec3::X * x));
        let mut data = ball(0.0).textured(material(200, Some(0.5)));
        data.append(&ball(3.0).textured(material(90, None)));
        data.append(&ball(6.0));
        let mesh = Mesh::upload(&uploader, &data, None).unwrap();
        assert!(mesh.levels() > 1);
        let (parts, shape) = (mesh.parts(false), mesh.parts(true));
        assert_eq!((parts.len(), shape.len()), (3, 2));
        let mut end = 0;
        for level in 0..mesh.levels() {
            let ranges: Vec<_> = parts.iter().map(|p| p.at(level)).collect();
            for range in &ranges {
                assert_eq!(range.start, end);
                assert!(range.end > range.start && (range.end - range.start) % 3 == 0);
                end = range.end;
            }
            assert_eq!(
                u64::from(end - ranges[0].start) / 3,
                mesh.triangles_at(level)
            );
            // Both plain parts as one, and the one with holes.
            assert_eq!(shape[0].at(level), ranges[0].start..ranges[1].end);
            assert_eq!(shape[1].at(level), ranges[2]);
        }
        assert_eq!(parts[0].at(0), parts[0].indices);
        assert_eq!(parts[0].at(99), parts[0].indices);
        // It moves in the wind with the same levels.
        let swaying = mesh.swaying(Sway::default());
        assert_eq!(swaying.levels(), mesh.levels());
        assert_eq!(swaying.parts(false)[2].at(1), parts[2].at(1));

        // Ground keeps every triangle.
        let layer = crate::Layer {
            texture: TextureData::white(),
            scale: 1.0,
            relief: 0.0,
            detail: Default::default(),
        };
        let ground = ball(0.0).textured(Material {
            layers: vec![layer],
            ..material(90, None)
        });
        let ground = Mesh::upload(&uploader, &ground, None).unwrap();
        assert_eq!(ground.parts(false)[0].texture.surface, Surface::Layered);
        assert_eq!(ground.levels(), 1);
    }

    fn empty_scene() -> Scene {
        Scene {
            camera: Camera::look_at(Vec3::new(0.0, 3.0, 10.0), Vec3::ZERO),
            light: Light::default(),
            sky: Color::WHITE,
            calculated_sky: None,
            night: None,
            cloudscape: None,
            atmosphere: Atmosphere::default(),
            effects: Effects::NONE,
            surroundings: None,
            lighting: Default::default(),
            levels: Default::default(),
            draws: DrawList::default(),
            grass: Default::default(),
            shadows: false,
            shadow_radius: 40.0,
            shadow_quality: ShadowQuality::SINGLE,
            show_cascades: false,
            levels_of_detail: true,
            forced_level: None,
            post: Default::default(),
            particles: Default::default(),
            surfaces: Default::default(),
            plumes: Default::default(),
            lights: Default::default(),
            dim: 0.0,
            flash: [0.0; 4],
            water: None,
            weather: Default::default(),
            lids: Vec::new(),
            contacts: Default::default(),
            unseen: false,
            fresh_clouds: false,
        }
    }

    /// On a pretend device: the shaders and the layouts fit, and what is drawn
    /// is counted.
    #[test]
    fn surfaces_of_light_are_drawn_with_the_particles() {
        use crate::render::EffectPicture;
        use crate::{EffectLook, EffectShape, ParticleStyle, RibbonPoint};
        // As many textures in one shader as the engine asks of a real card.
        let limits = wgpu::Limits {
            max_sampled_textures_per_shader_stage: 24,
            ..Default::default()
        };
        let (device, queue) = wgpu::Device::noop(&wgpu::DeviceDescriptor {
            required_limits: limits,
            ..Default::default()
        });
        let uploader = Uploader::new(&device, &queue);
        let memory = &uploader.textures.memory;
        let picture = EffectPicture::upload(
            &device,
            &queue,
            memory,
            (2, 2),
            &[255; 16],
            Default::default(),
        )
        .unwrap();
        let mut scene = empty_scene();
        let targets = Targets::new(&device, (64, 64));
        let timer = GpuTimer::new(&device, &queue);
        let mut pass = MeshPass::new(&device, &queue, &uploader.textures);
        let mut record = |scene: &Scene, targets: &Targets| {
            let mut encoder = device.create_command_encoder(&Default::default());
            let textures = &uploader.textures;
            let stats = pass.record(
                &device,
                &queue,
                &mut encoder,
                targets,
                textures,
                scene,
                &timer,
                false,
            );
            queue.submit([encoder.finish()]);
            (stats.surfaces, pass.surfaces.textures().0)
        };
        assert_eq!(record(&scene, &targets), (PassStats::default(), 0));

        let with_picture = EffectLook {
            picture: Some(picture.clone()),
            mask: Some(picture.clone()),
            ..EffectLook::default()
        };
        // From far to near: two with the same pictures, then one without.
        for (shape, z, look) in [
            (EffectShape::Quad, -2.0, &with_picture),
            (EffectShape::Ring { inner: 0.5 }, -1.0, &with_picture),
            (EffectShape::Sphere, 0.0, &EffectLook::default()),
        ] {
            let place = Mat4::from_translation(Vec3::Z * z);
            scene.surfaces.add(shape, place, look);
        }
        let seen = PassStats {
            draw_calls: 2,
            instances: 3,
            triangles: 2 + 64 * 2 + 32 * 16 * 2,
            vertices: 4 + 65 * 2 + 33 * 17,
        };
        assert_eq!(record(&scene, &targets), (seen, 0));
        // With particles between them, and with something that bends: that needs
        // a copy of the scene, which stays for the next time.
        scene
            .particles
            .burst(&ParticleStyle::sparks(), Mat4::IDENTITY, 30);
        let lens = EffectLook {
            alpha: 0.0,
            distort: 0.5,
            ..EffectLook::default()
        };
        scene.surfaces.add(EffectShape::Dome, Mat4::IDENTITY, &lens);
        let edge = |x: f32| RibbonPoint {
            a: Vec3::new(x, 0.0, 1.0),
            b: Vec3::new(x, 1.0, 1.0),
            along: x,
        };
        scene
            .surfaces
            .add_ribbon(&[edge(0.0), edge(0.5), edge(1.0)], &with_picture);
        let (stats, copies) = record(&scene, &targets);
        // The ribbon is the closest, and has the pictures of the farthest two.
        assert_eq!((stats.instances, stats.draw_calls, copies), (5, 3, 1));
        // Another size of the frame, and nothing more to draw.
        let larger = Targets::new(&device, (128, 64));
        assert_eq!(record(&scene, &larger).0.instances, 5);
        scene.surfaces.clear();
        assert_eq!(record(&scene, &larger), (PassStats::default(), 1));
        // Out of view nothing is made, and nothing copied.
        let behind = Mat4::from_translation(Vec3::Z * 50.0);
        scene.surfaces.add(EffectShape::Dome, behind, &lens);
        assert_eq!(record(&scene, &larger), (PassStats::default(), 1));
        scene.surfaces.clear();
        // Clouds of smoke, one of them behind the camera, at two sizes. Of the
        // second one, one side is odd.
        let smoke = crate::Plume::default();
        for place in [Mat4::IDENTITY, behind, Mat4::from_translation(Vec3::X)] {
            scene.plumes.add(place, &smoke);
        }
        record(&scene, &larger);
        record(&scene, &Targets::new(&device, (65, 48)));
        // The two of the noise, the depth, and one for each that is seen.
        assert_eq!(pass.plumes.textures().0, 5);
        // The picture is not held by the pass once nothing shows it.
        drop((with_picture, picture));
        assert_eq!(memory.count(), 0);
    }

    /// On a pretend device, which checks shaders, layouts and pipelines: everything that
    /// is drawn into the scene fits each number of samples, also after a change.
    #[test]
    fn everything_fits_other_numbers_of_samples() {
        use crate::{EffectLook, EffectShape, ParticleStyle, RainQuality};
        let (device, queue) = crate::render::gpu::noop();
        let uploader = Uploader::new(&device, &queue);
        let cube = MeshData::cuboid(Vec3::ONE);
        let cube = Mesh::upload(&uploader, &cube, None).unwrap();
        let mut scene = empty_scene();
        scene.effects = Effects::ALL;
        scene.calculated_sky = Some(Default::default());
        scene.cloudscape = Some(Default::default());
        scene.water = Some(Water::default());
        scene.weather.rain = 1.0;
        scene.weather.quality = RainQuality::Medium;
        scene.draws.add(&cube, [(Mat4::IDENTITY, Color::WHITE)]);
        let bends = EffectLook {
            distort: 0.5,
            ..EffectLook::default()
        };
        scene
            .surfaces
            .add(EffectShape::Dome, Mat4::IDENTITY, &bends);
        scene
            .particles
            .burst(&ParticleStyle::sparks(), Mat4::IDENTITY, 30);
        let timer = GpuTimer::new(&device, &queue);
        let mut pass = MeshPass::new(&device, &queue, &uploader.textures);
        let mut targets = Targets::new(&device, (64, 64));
        for (samples, percent) in [(4, 100), (1, 100), (1, 50), (4, 100)] {
            if pass.samples() != samples {
                pass.set_samples(&device, &queue, &uploader.textures, samples);
            }
            targets.ensure(&device, (64, 64), percent, samples);
            let mut encoder = device.create_command_encoder(&Default::default());
            let stats = pass.record(
                &device,
                &queue,
                &mut encoder,
                &targets,
                &uploader.textures,
                &scene,
                &timer,
                false,
            );
            queue.submit([encoder.finish()]);
            assert_eq!(stats.scene.instances, 1);
            assert_eq!(stats.surfaces.instances, 1);
        }
    }

    #[test]
    fn a_swaying_mesh_shares_its_memory() {
        let (device, queue) = crate::render::gpu::noop();
        let uploader = Uploader::new(&device, &queue);
        let picture = Arc::new(TextureData::new(1, 1, vec![200; 4]).unwrap());
        let leaves = Material {
            alpha_cutoff: Some(0.5),
            ..Material::new(picture)
        };
        let mut data = MeshData::cuboid(Vec3::ONE);
        data.append(&MeshData::cuboid(Vec3::new(1.0, 2.0, 1.0)).textured(leaves));
        let still = Mesh::upload(&uploader, &data, None).unwrap();
        let before = (uploader.meshes.count(), uploader.meshes.bytes());
        let sways = |mesh: &Mesh, shape| mesh.parts(shape).iter().map(|p| p.sways).collect();
        let moving = still.swaying(Sway::default());
        for shape in [false, true] {
            let (a, b): (Vec<bool>, Vec<bool>) = (sways(&still, shape), sways(&moving, shape));
            assert_eq!((a, b), (vec![false, false], vec![false, true]));
        }
        let whole = moving.swaying(Sway {
            parts: SwayParts::All,
            ..Sway::default()
        });
        assert_eq!(sways(&whole, true) as Vec<bool>, [true, true]);
        assert!(still.sway().is_none() && still.sway_reach() == 0.0);
        assert!(whole.sway().unwrap().is_finite() && whole.sway_reach() > 0.5);
        assert_eq!(whole.bounds(), still.bounds());
        assert_eq!((uploader.meshes.count(), uploader.meshes.bytes()), before);
        drop((still, moving));
        assert_eq!(uploader.meshes.count(), 1, "still used");

        // One place in the palette for all instances of a mesh.
        let mut draws = DrawList::default();
        for x in [0.0, 1.0] {
            let at = Mat4::from_translation(Vec3::X * x);
            draws.add(&whole, [(at, Color::WHITE), (at, Color::WHITE)]);
        }
        assert_eq!((draws.palette().len(), draws.sways()), (1, &[0][..]));
        drop(draws);
        drop(whole);
        assert_eq!((uploader.meshes.count(), uploader.meshes.bytes()), (0, 0));
    }

    #[test]
    fn a_layered_material_only_differs_in_the_picture() {
        let (device, queue) = crate::render::gpu::noop();
        let uploader = Uploader::new(&device, &queue);
        let texture = |shade: u8| Arc::new(TextureData::new(1, 1, vec![shade; 4]).unwrap());
        let mut ground = Material::new(texture(1));
        ground.layers = vec![Layer {
            texture: texture(2),
            scale: 1.0,
            relief: 0.0,
            detail: Detail::default(),
        }];
        let data = MeshData::plane(1.0).textured(ground);
        let mesh = Mesh::upload(&uploader, &data, None).unwrap();
        assert_eq!(mesh.parts(false)[0].texture.surface, Surface::Layered);
        assert_eq!(mesh.parts(true)[0].texture.surface, Surface::Solid);
        let has = |purpose: &Pipelines| purpose.0.iter().any(|p| p.1 == Surface::Layered);
        let pass = MeshPass::new(&device, &queue, &uploader.textures);
        assert!(has(&pass.lit) && !has(&pass.shadows) && !has(&pass.depth));
    }

    #[test]
    fn displaced_ground_has_its_own_shadow() {
        let (device, queue) = crate::render::gpu::noop();
        let uploader = Uploader::new(&device, &queue);
        let texture = |shade: u8| Arc::new(TextureData::new(1, 1, vec![shade; 4]).unwrap());
        let flat = Material {
            detail: Detail {
                height: Some(HeightMap {
                    texture: texture(200),
                    metres: 0.25,
                    level: 0.5,
                }),
                ..Detail::default()
            },
            ..Material::new(texture(1))
        };
        let displaced = Material {
            displacement: Some(Displacement {
                spacing: 0.1,
                fade_start: 5.0,
                fade_end: 9.0,
            }),
            ..flat.clone()
        };
        let mut data = MeshData::plane(1.0).textured(flat);
        data.append(&MeshData::plane(1.0).textured(displaced));
        data.append(&MeshData::plane(1.0));
        let mesh = Mesh::upload(&uploader, &data, None).unwrap();
        let surfaces = |shape_only| {
            let parts = mesh.parts(shape_only).iter();
            parts.map(|p| p.texture.surface).collect::<Vec<_>>()
        };
        use Surface::{Detailed, Displaced, Solid};
        assert_eq!(surfaces(false), [Solid, Detailed, Displaced]);
        assert_eq!(surfaces(true), [Solid, Displaced]);
        assert_eq!(mesh.reach(), 0.25);
        let pass = MeshPass::new(&device, &queue, &uploader.textures);
        for pipelines in [&pass.lit, &pass.shadows, &pass.depth] {
            assert!(pipelines.0.iter().any(|p| p.1 == Displaced));
        }
        // The colour is shared, the detail is not: plain materials do not
        // keep the height, and have it in two pictures.
        assert_eq!(uploader.textures.memory.count(), 4);
    }

    #[test]
    fn each_texture_is_a_draw_call_but_the_shape_is_not_split() {
        let (device, queue) = crate::render::gpu::noop();
        let uploader = Uploader::new(&device, &queue);
        let material = |shade: u8, alpha_cutoff| Material {
            alpha_cutoff,
            ..Material::new(Arc::new(TextureData::new(1, 1, vec![shade; 4]).unwrap()))
        };
        let (wood, leaves) = (material(90, None), material(200, Some(0.5)));
        let cube = MeshData::cuboid(Vec3::ONE);
        let mut data = cube.clone().textured(leaves.clone());
        data.append(&cube.clone().textured(wood.clone()));
        data.append(&cube);
        data.append(&cube.clone().textured(leaves));
        data.append(&cube.clone().textured(wood));
        let mesh = Mesh::upload(&uploader, &data, None).unwrap();
        let ranges = |shape_only| {
            let parts = mesh.parts(shape_only).iter();
            parts
                .map(|p| (p.indices.clone(), p.texture.surface == Surface::Masked))
                .collect::<Vec<_>>()
        };
        let lit = [(0..36, false), (36..108, false), (108..180, true)];
        assert_eq!(ranges(false), lit);
        assert_eq!(ranges(true), [(0..108, false), (108..180, true)]);
        assert_eq!(uploader.textures.memory.count(), 2);

        let calls = [Call {
            mesh: &mesh,
            instances: 0..10,
            level: 0,
        }];
        let stats = PassStats::of_calls(&calls, false);
        assert_eq!((stats.draw_calls, stats.triangles), (3, 600));
        assert_eq!(PassStats::of_calls(&calls, true).draw_calls, 2);
        drop(mesh);
        assert_eq!(uploader.textures.memory.count(), 0);
    }

    #[test]
    fn threads_that_upload_at_once_share_their_pictures() {
        let (device, queue) = crate::render::gpu::noop();
        let uploader = Arc::new(Uploader::new(&device, &queue));
        let loader = crate::render::Uploads::new(uploader.clone(), Arc::default());
        // The same picture read twice, as by two models.
        let model = || {
            let picture = TextureData::new(8, 8, vec![90; 256]).unwrap();
            MeshData::cuboid(Vec3::ONE).textured(Material::new(Arc::new(picture)))
        };
        let meshes: Vec<Mesh> = std::thread::scope(|scope| {
            let threads = [0; 8].map(|_| scope.spawn(|| loader.create_mesh(&model()).unwrap()));
            threads.map(|thread| thread.join().unwrap()).into()
        });
        assert_eq!(uploader.textures.memory.count(), 1);
        assert_eq!(uploader.meshes.count(), 8);
        drop(meshes);
        assert_eq!(uploader.textures.memory.count(), 0);
    }
}
