use bytemuck::{Pod, Zeroable};
use glam::{Mat4, Vec3};

use super::batch::{Call, Frustum, Instance};
use super::gpu_timer::{GpuTimer, Pass};
use super::occlusion::Occlusion;
use super::shadow::{ShadowMap, ShadowView};
use super::stats::{distinct, PassStats, RenderStats};
use super::targets::{Targets, DEPTH_FORMAT, SAMPLES, SCENE_FORMAT};
use super::Scene;
use crate::animation::SkinVertex;
use crate::mesh_data::Vertex;
use crate::AmbientOcclusion;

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
    /// Exposure, 1 if there is tone mapping, 1 if there is ambient occlusion.
    tone: [f32; 4],
    /// Texel size in metres, texels per side, 1 / depth range in metres,
    /// 1 if there are shadows.
    shadow: [f32; 4],
}

const VERTEX_LAYOUT: wgpu::VertexBufferLayout<'static> = wgpu::VertexBufferLayout {
    array_stride: size_of::<Vertex>() as u64,
    step_mode: wgpu::VertexStepMode::Vertex,
    attributes: &wgpu::vertex_attr_array![
        0 => Float32x3, 1 => Float32x3, 2 => Float32x4, 3 => Float32, 12 => Float32x2,
    ],
};

const INSTANCE_LAYOUT: wgpu::VertexBufferLayout<'static> = wgpu::VertexBufferLayout {
    array_stride: size_of::<Instance>() as u64,
    step_mode: wgpu::VertexStepMode::Instance,
    attributes: &wgpu::vertex_attr_array![
        4 => Float32x4, 5 => Float32x4, 6 => Float32x4, 7 => Float32x4,
        8 => Float32x4, 9 => Uint32,
    ],
};

const SKIN_LAYOUT: wgpu::VertexBufferLayout<'static> = wgpu::VertexBufferLayout {
    array_stride: size_of::<SkinVertex>() as u64,
    step_mode: wgpu::VertexStepMode::Vertex,
    attributes: &wgpu::vertex_attr_array![10 => Uint16x4, 11 => Float32x4],
};

/// Draws lit meshes and, before that, their shadows.
pub(super) struct MeshPass {
    lit: Pipelines,
    shadows: Pipelines,
    depth: Pipelines,
    sky: wgpu::RenderPipeline,
    globals: wgpu::Buffer,
    globals_layout: wgpu::BindGroupLayout,
    globals_bind_group: wgpu::BindGroup,
    shadow_map: ShadowMap,
    shadow_sampler: wgpu::Sampler,
    occlusion: Occlusion,
    /// Shadow map and ambient occlusion.
    arriving_layout: wgpu::BindGroupLayout,
    arriving_bind_group: wgpu::BindGroup,
    instances: wgpu::Buffer,
    /// Joint matrices of all animated instances.
    palette: wgpu::Buffer,
    /// Kept between frames to reuse its memory.
    staging: Vec<Instance>,
}

/// One for each combination of (skinned, with holes).
struct Pipelines([(bool, bool, wgpu::RenderPipeline); 4]);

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
    pub fn new(device: &wgpu::Device, material_layout: &wgpu::BindGroupLayout) -> Self {
        let globals = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("globals"),
            size: size_of::<Globals>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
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
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Depth,
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::FRAGMENT,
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
            ],
        });
        let shadow_map = ShadowMap::new(device);
        // Compares first and blends the results: smooth shadow edges.
        let shadow_sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("shadow map"),
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            compare: Some(wgpu::CompareFunction::LessEqual),
            ..Default::default()
        });
        let occlusion = Occlusion::new(device);
        let arriving_bind_group = arriving_bind_group(
            device,
            &arriving_layout,
            &shadow_map.view,
            &shadow_sampler,
            occlusion.result(),
        );
        let shader = device.create_shader_module(wgpu::include_wgsl!("mesh.wgsl"));
        Self {
            lit: Pipelines::new(
                device,
                &shader,
                &[&globals_layout, material_layout, &arriving_layout],
                Purpose::Lit,
            ),
            shadows: Pipelines::new(
                device,
                &shader,
                &[&globals_layout, material_layout],
                Purpose::Shadow,
            ),
            depth: Pipelines::new(
                device,
                &shader,
                &[&globals_layout, material_layout],
                Purpose::Depth,
            ),
            sky: sky_pipeline(device, &shader, &globals_layout),
            globals_bind_group: globals_bind_group(device, &globals_layout, &globals, &palette),
            globals,
            globals_layout,
            shadow_map,
            shadow_sampler,
            occlusion,
            arriving_layout,
            arriving_bind_group,
            instances: instance_buffer(device, 256),
            palette,
            staging: Vec::new(),
        }
    }

    /// Without the meshes.
    pub fn buffer_bytes(&self) -> u64 {
        self.globals.size()
            + self.instances.size()
            + self.palette.size()
            + self.occlusion.buffer_bytes()
    }

    /// The shadow map and those of the ambient occlusion.
    pub fn texture_count(&self) -> usize {
        1 + self.occlusion.textures().0
    }

    pub fn texture_bytes(&self) -> u64 {
        self.shadow_map.bytes + self.occlusion.textures().1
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
        scene: &Scene,
        timer: &GpuTimer,
        detailed: bool,
    ) -> RenderStats {
        let light = &scene.light;
        let direction = light.direction.normalize_or(Vec3::NEG_Y);
        let view_projection = scene.camera.view_projection(targets.aspect());
        let resolution = self.shadow_map.resolution;
        let shadow = scene
            .shadows
            .then(|| ShadowView::fit(&scene.camera, direction, scene.shadow_radius, resolution));

        self.staging.clear();
        let camera_frustum = Frustum::new(view_projection);
        let calls = scene.draws.visible(&camera_frustum, &mut self.staging);
        let seen = self.staging.len();
        let shadow_calls = shadow.map_or_else(Vec::new, |s| {
            let light_frustum = Frustum::new(s.view_projection);
            scene.draws.visible(&light_frustum, &mut self.staging)
        });

        let Scene {
            camera,
            effects,
            atmosphere,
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
        let switch = |on: bool| f32::from(u8::from(on));
        let forward = (camera.target - camera.position).normalize_or(Vec3::NEG_Z);
        let right = forward.cross(camera.up).normalize_or(Vec3::X);
        let tan = (camera.fov_y * 0.5).tan();
        let globals = Globals {
            view_projection,
            light_view_projection: shadow.map_or(Mat4::IDENTITY, |s| s.view_projection),
            light_direction: direction.extend(0.0).to_array(),
            light_color: light.color.to_array(),
            sky_light: sky_light.to_array(),
            ground_light: ground_light.to_array(),
            sky_color: scene.sky.to_array(),
            fog_color: atmosphere.fog_color.to_array(),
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
                0.0,
            ],
            shadow: shadow.map_or([0.0; 4], |s| {
                [s.texel, resolution as f32, 1.0 / s.depth, 1.0]
            }),
        };
        queue.write_buffer(&self.globals, 0, bytemuck::bytes_of(&globals));

        let bytes: &[u8] = bytemuck::cast_slice(&self.staging);
        if bytes.len() as u64 > self.instances.size() {
            self.instances = instance_buffer(device, self.staging.len().next_power_of_two());
        }
        queue.write_buffer(&self.instances, 0, bytes);

        let palette = scene.draws.palette();
        let bytes: &[u8] = bytemuck::cast_slice(palette);
        if bytes.len() as u64 > self.palette.size() {
            self.palette = palette_buffer(device, palette.len().next_power_of_two());
            self.globals_bind_group =
                globals_bind_group(device, &self.globals_layout, &self.globals, &self.palette);
        }
        queue.write_buffer(&self.palette, 0, bytes);

        let quality = effects.ambient_occlusion;
        if self.occlusion.prepare(device, targets.size(), quality) {
            self.arriving_bind_group = arriving_bind_group(
                device,
                &self.arriving_layout,
                &self.shadow_map.view,
                &self.shadow_sampler,
                self.occlusion.result(),
            );
        }

        if shadow.is_some() {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("shadows"),
                depth_stencil_attachment: Some(depth_attachment(
                    &self.shadow_map.view,
                    wgpu::StoreOp::Store,
                )),
                timestamp_writes: timer.writes(Pass::Shadows),
                ..Default::default()
            });
            pass.set_bind_group(0, &self.globals_bind_group, &[]);
            self.draw(&mut pass, &self.shadows, &shadow_calls, true);
        }

        if let Some(view) = self.occlusion.depth() {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("depth"),
                depth_stencil_attachment: Some(depth_attachment(view, wgpu::StoreOp::Store)),
                timestamp_writes: timer.writes(Pass::Depth),
                ..Default::default()
            });
            pass.set_bind_group(0, &self.globals_bind_group, &[]);
            self.draw(&mut pass, &self.depth, &calls, true);
            drop(pass);
            self.occlusion.record(queue, encoder, camera, timer);
        }

        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("scene"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: targets.color_msaa(),
                depth_slice: None,
                resolve_target: Some(targets.frame_srgb_view()),
                ops: wgpu::Operations {
                    // The sky is drawn everywhere where nothing else is.
                    load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                    store: wgpu::StoreOp::Discard,
                },
            })],
            depth_stencil_attachment: Some(depth_attachment(
                targets.depth(),
                wgpu::StoreOp::Discard,
            )),
            timestamp_writes: timer.writes(Pass::Scene),
            ..Default::default()
        });
        pass.set_bind_group(0, &self.globals_bind_group, &[]);
        pass.set_bind_group(2, &self.arriving_bind_group, &[]);
        self.draw(&mut pass, &self.lit, &calls, false);
        pass.set_pipeline(&self.sky);
        pass.draw(0..3, 0..1);
        drop(pass);

        RenderStats {
            scene: PassStats::of_calls(&calls, false),
            shadows: PassStats::of_calls(&shadow_calls, true),
            depth: if self.occlusion.depth().is_some() {
                PassStats::of_calls(&calls, true)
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
                            .map(|part| part.texture.id),
                    )
            } else {
                0
            },
            ..Default::default()
        }
    }

    fn draw(
        &self,
        pass: &mut wgpu::RenderPass<'_>,
        pipelines: &Pipelines,
        calls: &[Call<'_>],
        shape_only: bool,
    ) {
        pass.set_vertex_buffer(1, self.instances.slice(..));
        for (skinned, masked, pipeline) in &pipelines.0 {
            let mut chosen = false;
            for call in calls.iter().filter(|c| c.mesh.is_skinned() == *skinned) {
                let parts = call.mesh.parts(shape_only).iter();
                let mut parts = parts.filter(|p| p.texture.masked == *masked).peekable();
                if parts.peek().is_none() {
                    continue;
                }
                if !std::mem::replace(&mut chosen, true) {
                    pass.set_pipeline(pipeline);
                }
                call.mesh.bind(pass);
                for part in parts {
                    pass.set_bind_group(1, &part.texture.bind_group, &[]);
                    pass.draw_indexed(part.indices.clone(), 0, call.instances.clone());
                }
            }
        }
    }
}

impl Pipelines {
    fn new(
        device: &wgpu::Device,
        shader: &wgpu::ShaderModule,
        groups: &[&wgpu::BindGroupLayout],
        purpose: Purpose,
    ) -> Self {
        let groups: Vec<_> = groups.iter().map(|g| Some(*g)).collect();
        let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("mesh"),
            bind_group_layouts: &groups,
            immediate_size: 0,
        });
        let lit = purpose == Purpose::Lit;
        let color_targets = [Some(SCENE_FORMAT.into())];
        let color_targets = if lit { &color_targets[..] } else { &[] };
        let pipeline = |skinned: bool, masked: bool| {
            let vertex_entry = match (purpose, skinned) {
                (Purpose::Lit, false) => "vs_fixed",
                (Purpose::Lit, true) => "vs_skinned",
                (Purpose::Shadow, false) => "vs_fixed_shadow",
                (Purpose::Shadow, true) => "vs_skinned_shadow",
                (Purpose::Depth, false) => "vs_fixed_depth",
                (Purpose::Depth, true) => "vs_skinned_depth",
            };
            let fragment_entry = match (lit, masked) {
                (true, false) => Some("fs_solid"),
                (true, true) => Some("fs_masked"),
                (false, true) => Some("fs_holes"),
                (false, false) => None,
            };
            let mut buffers = vec![Some(VERTEX_LAYOUT), Some(INSTANCE_LAYOUT)];
            if skinned {
                buffers.push(Some(SKIN_LAYOUT));
            }
            let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some(vertex_entry),
                layout: Some(&layout),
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
                    count: if lit { SAMPLES } else { 1 },
                    // The edges of holes are smoothed like those of triangles.
                    alpha_to_coverage_enabled: lit && masked,
                    ..Default::default()
                },
                fragment: fragment_entry.map(|entry| wgpu::FragmentState {
                    module: shader,
                    entry_point: Some(entry),
                    compilation_options: Default::default(),
                    targets: color_targets,
                }),
                multiview_mask: None,
                cache: None,
            });
            (skinned, masked, pipeline)
        };
        Self([
            pipeline(false, false),
            pipeline(true, false),
            pipeline(false, true),
            pipeline(true, true),
        ])
    }
}

/// Fills what no mesh covers.
fn sky_pipeline(
    device: &wgpu::Device,
    shader: &wgpu::ShaderModule,
    globals: &wgpu::BindGroupLayout,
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
            count: SAMPLES,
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

fn arriving_bind_group(
    device: &wgpu::Device,
    layout: &wgpu::BindGroupLayout,
    shadow_map: &wgpu::TextureView,
    shadow_sampler: &wgpu::Sampler,
    occlusion: &wgpu::TextureView,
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
mod tests {
    use std::sync::Arc;

    use super::*;
    use crate::render::mesh::Uploader;
    use crate::render::{DrawList, Mesh};
    use crate::{Atmosphere, Camera, Color, Effects, Light, Material, MeshData, TextureData};

    /// On a pretend device.
    #[test]
    fn a_known_scene_is_counted() {
        let (device, queue) = wgpu::Device::noop(&wgpu::DeviceDescriptor::default());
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
            atmosphere: Atmosphere::default(),
            effects: Effects::NONE,
            draws,
            shadows: true,
            shadow_radius: 40.0,
        };
        let targets = Targets::new(&device, (64, 64));
        let timer = GpuTimer::new(&device, &queue);
        let mut pass = MeshPass::new(&device, &uploader.textures.layout);
        let mut record = |scene: &Scene, detailed| {
            let mut encoder = device.create_command_encoder(&Default::default());
            pass.record(
                &device,
                &queue,
                &mut encoder,
                &targets,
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
        scene.shadows = false;
        let stats = record(&scene, false);
        assert_eq!((stats.scene, stats.shadows), (seen, PassStats::default()));
        assert_eq!(stats.meshes_drawn, 0, "not asked for");
    }

    #[test]
    fn each_texture_is_a_draw_call_but_the_shape_is_not_split() {
        let (device, queue) = wgpu::Device::noop(&wgpu::DeviceDescriptor::default());
        let uploader = Uploader::new(&device, &queue);
        let material = |shade: u8, alpha_cutoff| Material {
            texture: Arc::new(TextureData::new(1, 1, vec![shade; 4]).unwrap()),
            alpha_cutoff,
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
                .map(|p| (p.indices.clone(), p.texture.masked))
                .collect::<Vec<_>>()
        };
        let lit = [(0..36, false), (36..108, false), (108..180, true)];
        assert_eq!(ranges(false), lit);
        assert_eq!(ranges(true), [(0..108, false), (108..180, true)]);
        assert_eq!(uploader.textures.memory.count(), 2);

        let calls = [Call {
            mesh: &mesh,
            instances: 0..10,
        }];
        let stats = PassStats::of_calls(&calls, false);
        assert_eq!((stats.draw_calls, stats.triangles), (3, 600));
        assert_eq!(PassStats::of_calls(&calls, true).draw_calls, 2);
        drop(mesh);
        assert_eq!(uploader.textures.memory.count(), 0);
    }
}
