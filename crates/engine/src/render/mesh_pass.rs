use bytemuck::{Pod, Zeroable};
use glam::Mat4;

use super::batch::{Call, Frustum, Instance};
use super::gpu_timer::{GpuTimer, Pass};
use super::shadow::{ShadowMap, ShadowView};
use super::stats::{distinct, PassStats, RenderStats};
use super::targets::{Targets, DEPTH_FORMAT, SAMPLES, SCENE_FORMAT};
use super::Scene;
use crate::animation::SkinVertex;
use crate::mesh_data::Vertex;

#[derive(Clone, Copy, Pod, Zeroable)]
#[repr(C)]
struct Globals {
    view_projection: Mat4,
    light_view_projection: Mat4,
    light_direction: [f32; 4],
    light_color: [f32; 4],
    ambient: [f32; 4],
    /// Texel size in metres, texels per side, 1 / depth range in metres,
    /// 1 if there are shadows.
    shadow: [f32; 4],
}

const VERTEX_LAYOUT: wgpu::VertexBufferLayout<'static> = wgpu::VertexBufferLayout {
    array_stride: size_of::<Vertex>() as u64,
    step_mode: wgpu::VertexStepMode::Vertex,
    attributes: &wgpu::vertex_attr_array![
        0 => Float32x3, 1 => Float32x3, 2 => Float32x4, 3 => Float32,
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
    depth_only: Pipelines,
    globals: wgpu::Buffer,
    globals_layout: wgpu::BindGroupLayout,
    globals_bind_group: wgpu::BindGroup,
    shadow_map: ShadowMap,
    shadow_bind_group: wgpu::BindGroup,
    instances: wgpu::Buffer,
    /// Joint matrices of all animated instances.
    palette: wgpu::Buffer,
    /// Kept between frames to reuse its memory.
    staging: Vec<Instance>,
}

struct Pipelines {
    fixed: wgpu::RenderPipeline,
    skinned: wgpu::RenderPipeline,
}

impl MeshPass {
    pub fn new(device: &wgpu::Device) -> Self {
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
        let shadow_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("shadow map"),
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
            ],
        });
        let shadow_map = ShadowMap::new(device);
        // Compares first and blends the results: smooth shadow edges.
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("shadow map"),
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            compare: Some(wgpu::CompareFunction::LessEqual),
            ..Default::default()
        });
        let shadow_bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("shadow map"),
            layout: &shadow_layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(&shadow_map.view),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::Sampler(&sampler),
                },
            ],
        });
        let shader = device.create_shader_module(wgpu::include_wgsl!("mesh.wgsl"));
        Self {
            lit: Pipelines::new(device, &shader, &[&globals_layout, &shadow_layout], true),
            depth_only: Pipelines::new(device, &shader, &[&globals_layout], false),
            globals_bind_group: globals_bind_group(device, &globals_layout, &globals, &palette),
            globals,
            globals_layout,
            shadow_map,
            shadow_bind_group,
            instances: instance_buffer(device, 256),
            palette,
            staging: Vec::new(),
        }
    }

    /// Without the meshes.
    pub fn buffer_bytes(&self) -> u64 {
        self.globals.size() + self.instances.size() + self.palette.size()
    }

    pub fn shadow_map_bytes(&self) -> u64 {
        self.shadow_map.bytes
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
        let direction = light.direction.normalize_or(glam::Vec3::NEG_Y);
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

        let globals = Globals {
            view_projection,
            light_view_projection: shadow.map_or(Mat4::IDENTITY, |s| s.view_projection),
            light_direction: direction.extend(0.0).to_array(),
            light_color: light.color.to_array(),
            ambient: light.ambient.to_array(),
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
            self.draw(&mut pass, &self.depth_only, &shadow_calls);
        }

        let sky = scene.sky;
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("scene"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: targets.color_msaa(),
                depth_slice: None,
                resolve_target: Some(targets.frame_srgb_view()),
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Clear(wgpu::Color {
                        r: sky.r.into(),
                        g: sky.g.into(),
                        b: sky.b.into(),
                        a: 1.0,
                    }),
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
        pass.set_bind_group(1, &self.shadow_bind_group, &[]);
        self.draw(&mut pass, &self.lit, &calls);

        RenderStats {
            scene: PassStats::of_calls(&calls),
            shadows: PassStats::of_calls(&shadow_calls),
            culled: scene.draws.len() - seen,
            meshes_drawn: if detailed {
                distinct(calls.iter().chain(&shadow_calls).map(|c| c.mesh.id()))
            } else {
                0
            },
            // The shadow map; it is there without shadows too.
            textures_bound: usize::from(detailed),
            ..Default::default()
        }
    }

    fn draw(&self, pass: &mut wgpu::RenderPass<'_>, pipelines: &Pipelines, calls: &[Call<'_>]) {
        pass.set_vertex_buffer(1, self.instances.slice(..));
        for (skinned, pipeline) in [(false, &pipelines.fixed), (true, &pipelines.skinned)] {
            pass.set_pipeline(pipeline);
            for call in calls.iter().filter(|c| c.mesh.is_skinned() == skinned) {
                call.mesh.draw(pass, call.instances.clone());
            }
        }
    }
}

impl Pipelines {
    /// `lit`: into the scene. Otherwise depth only, into the shadow map.
    fn new(
        device: &wgpu::Device,
        shader: &wgpu::ShaderModule,
        groups: &[&wgpu::BindGroupLayout],
        lit: bool,
    ) -> Self {
        let groups: Vec<_> = groups.iter().map(|g| Some(*g)).collect();
        let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("mesh"),
            bind_group_layouts: &groups,
            immediate_size: 0,
        });
        let color_targets = [Some(SCENE_FORMAT.into())];
        let pipeline = |entry_point, buffers: &[Option<wgpu::VertexBufferLayout<'_>>]| {
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some(entry_point),
                layout: Some(&layout),
                vertex: wgpu::VertexState {
                    module: shader,
                    entry_point: Some(entry_point),
                    compilation_options: Default::default(),
                    buffers,
                },
                primitive: wgpu::PrimitiveState {
                    // Open meshes (leaves, cloth) cast shadows from both sides.
                    cull_mode: lit.then_some(wgpu::Face::Back),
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
                    ..Default::default()
                },
                fragment: lit.then(|| wgpu::FragmentState {
                    module: shader,
                    entry_point: Some("fs_main"),
                    compilation_options: Default::default(),
                    targets: &color_targets,
                }),
                multiview_mask: None,
                cache: None,
            })
        };
        let names = if lit {
            ["vs_fixed", "vs_skinned"]
        } else {
            ["vs_fixed_shadow", "vs_skinned_shadow"]
        };
        Self {
            fixed: pipeline(names[0], &[Some(VERTEX_LAYOUT), Some(INSTANCE_LAYOUT)]),
            skinned: pipeline(
                names[1],
                &[
                    Some(VERTEX_LAYOUT),
                    Some(INSTANCE_LAYOUT),
                    Some(SKIN_LAYOUT),
                ],
            ),
        }
    }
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

    use glam::Vec3;

    use super::*;
    use crate::render::stats::MeshMemory;
    use crate::render::{DrawList, Mesh};
    use crate::{Camera, Color, Light, MeshData};

    /// On a pretend device.
    #[test]
    fn a_known_scene_is_counted() {
        let (device, queue) = wgpu::Device::noop(&wgpu::DeviceDescriptor::default());
        let memory = Arc::new(MeshMemory::default());
        let mesh = |data: &MeshData| Mesh::upload(&device, &memory, data, None).unwrap();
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
            draws,
            shadows: true,
            shadow_radius: 40.0,
        };
        let targets = Targets::new(&device, (64, 64));
        let timer = GpuTimer::new(&device, &queue);
        let mut pass = MeshPass::new(&device);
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
        scene.shadows = false;
        let stats = record(&scene, false);
        assert_eq!((stats.scene, stats.shadows), (seen, PassStats::default()));
        assert_eq!(stats.meshes_drawn, 0, "not asked for");
    }
}
