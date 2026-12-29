//! Draws the surfaces and ribbons of `effects` over the finished scene, in the
//! pass of the particles ([`particle_pass`](super::particle_pass) owns it and
//! decides what comes when). All of them are one list of triangles that is made
//! anew for each frame; the pictures on them are the only reason for more than
//! one draw call.
//!
//! What bends the scene behind it needs a copy of that scene, which is only made
//! in frames that have such a surface.

use std::collections::HashMap;
use std::ops::Range;

use bytemuck::{Pod, Zeroable};

use super::batch::Frustum;
use super::sky::SkyPass;
use super::stats::{texture_bytes, PassStats};
use super::targets::{reading_scene, Targets, DEPTH_FORMAT, SCENE_FORMAT};
use crate::effects::{EffectDraw, EffectGeometry, EffectList, EffectVertex, LookData};
use crate::Camera;

#[derive(Clone, Copy, Pod, Zeroable)]
#[repr(C)]
struct Settings {
    near: f32,
    far: f32,
    unused: [f32; 2],
    /// Of the frame, in pixels.
    size: [f32; 2],
    unused_too: [f32; 2],
}

/// The pictures of a draw: the numbers of its picture and its mask, 0 for none.
type Pictures = (u64, u64);

pub(super) struct EffectPass {
    /// What is seen of a surface, and what it bends.
    pipelines: [wgpu::RenderPipeline; 2],
    layout: wgpu::BindGroupLayout,
    copy_pipeline: wgpu::RenderPipeline,
    copy_layout: wgpu::BindGroupLayout,
    sampler: wgpu::Sampler,
    settings: wgpu::Buffer,
    /// For looks without a picture.
    white: wgpu::TextureView,
    /// Instead of the copy of the scene while nothing has needed one.
    blank: wgpu::TextureView,
    vertices: Option<wgpu::Buffer>,
    indices: Option<wgpu::Buffer>,
    looks: wgpu::Buffer,
    /// Kept between frames to reuse its memory.
    geometry: EffectGeometry,
    /// One for each draw of the geometry.
    pictures: Vec<Pictures>,
    /// Everything but the pictures is the same in all of them. Those of the
    /// last frame are kept.
    groups: HashMap<Pictures, wgpu::BindGroup>,
    /// The number of the targets that the groups and the copy read.
    targets: u64,
    copy: Option<SceneCopy>,
}

/// The scene before the pass, for one set of targets.
struct SceneCopy {
    texture: wgpu::Texture,
    view: wgpu::TextureView,
    /// To make it.
    group: wgpu::BindGroup,
}

impl EffectPass {
    /// `samples`: of the scene.
    pub fn new(
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        globals: &wgpu::BindGroupLayout,
        arriving: &wgpu::BindGroupLayout,
        sky: &SkyPass,
        samples: u32,
    ) -> Self {
        let entry = |binding, ty| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
            ty,
            count: None,
        };
        let texture = |sample_type, multisampled| wgpu::BindingType::Texture {
            sample_type,
            view_dimension: wgpu::TextureViewDimension::D2,
            multisampled,
        };
        let buffer = |ty| wgpu::BindingType::Buffer {
            ty,
            has_dynamic_offset: false,
            min_binding_size: None,
        };
        let filterable = wgpu::TextureSampleType::Float { filterable: true };
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("effects"),
            entries: &[
                entry(0, buffer(wgpu::BufferBindingType::Uniform)),
                entry(1, texture(wgpu::TextureSampleType::Depth, samples > 1)),
                entry(
                    2,
                    buffer(wgpu::BufferBindingType::Storage { read_only: true }),
                ),
                entry(
                    3,
                    wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                ),
                entry(4, texture(filterable, false)),
                entry(5, texture(filterable, false)),
                entry(6, texture(filterable, false)),
            ],
        });
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("effects"),
            source: wgpu::ShaderSource::Wgsl(reading_scene(
                concat!(
                    include_str!("tone.wgsl"),
                    include_str!("common.wgsl"),
                    include_str!("sky.wgsl"),
                    include_str!("effects.wgsl")
                ),
                samples,
            )),
        });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("effects"),
            bind_group_layouts: &[
                Some(globals),
                Some(&layout),
                Some(arriving),
                Some(sky.layout()),
            ],
            immediate_size: 0,
        });
        let pipeline = |fragment: &str| {
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some("effects"),
                layout: Some(&pipeline_layout),
                vertex: wgpu::VertexState {
                    module: &shader,
                    entry_point: Some("vs_effect"),
                    compilation_options: Default::default(),
                    buffers: &[Some(wgpu::VertexBufferLayout {
                        array_stride: size_of::<EffectVertex>() as u64,
                        step_mode: wgpu::VertexStepMode::Vertex,
                        attributes: &VERTEX_ATTRIBUTES,
                    })],
                },
                // Seen from both sides.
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
                    entry_point: Some(fragment),
                    compilation_options: Default::default(),
                    targets: &[Some(wgpu::ColorTargetState {
                        // The shader decides for each surface whether it hides
                        // (alpha) or only adds (no alpha), as for the particles.
                        blend: Some(wgpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING),
                        ..SCENE_FORMAT.into()
                    })],
                }),
                multiview_mask: None,
                cache: None,
            })
        };

        let copy_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("copy for effects"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ..entry(0, buffer(wgpu::BufferBindingType::Uniform))
                },
                wgpu::BindGroupLayoutEntry {
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ..entry(
                        1,
                        texture(
                            wgpu::TextureSampleType::Float { filterable: false },
                            samples > 1,
                        ),
                    )
                },
                wgpu::BindGroupLayoutEntry {
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ..entry(2, texture(wgpu::TextureSampleType::Depth, samples > 1))
                },
            ],
        });
        let copy_shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("copy for effects"),
            source: wgpu::ShaderSource::Wgsl(reading_scene(
                include_str!("effect_copy.wgsl"),
                samples,
            )),
        });
        let copy_pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("copy for effects"),
            bind_group_layouts: &[Some(&copy_layout)],
            immediate_size: 0,
        });
        let copy_pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("copy for effects"),
            layout: Some(&copy_pipeline_layout),
            vertex: wgpu::VertexState {
                module: &copy_shader,
                entry_point: Some("vs_copy"),
                compilation_options: Default::default(),
                buffers: &[],
            },
            primitive: Default::default(),
            depth_stencil: None,
            multisample: Default::default(),
            fragment: Some(wgpu::FragmentState {
                module: &copy_shader,
                entry_point: Some("fs_copy"),
                compilation_options: Default::default(),
                targets: &[Some(SCENE_FORMAT.into())],
            }),
            multiview_mask: None,
            cache: None,
        });

        let one_pixel = |label, format, pixel: &[u8]| {
            let size = wgpu::Extent3d {
                width: 1,
                height: 1,
                depth_or_array_layers: 1,
            };
            let texture = device.create_texture(&wgpu::TextureDescriptor {
                label: Some(label),
                size,
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format,
                usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
                view_formats: &[],
            });
            queue.write_texture(
                texture.as_image_copy(),
                pixel,
                wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(pixel.len() as u32),
                    rows_per_image: None,
                },
                size,
            );
            texture.create_view(&Default::default())
        };
        Self {
            pipelines: [pipeline("fs_effect"), pipeline("fs_bend")],
            layout,
            copy_pipeline,
            copy_layout,
            sampler: device.create_sampler(&wgpu::SamplerDescriptor {
                label: Some("effects"),
                address_mode_u: wgpu::AddressMode::Repeat,
                address_mode_v: wgpu::AddressMode::Repeat,
                mag_filter: wgpu::FilterMode::Linear,
                min_filter: wgpu::FilterMode::Linear,
                mipmap_filter: wgpu::MipmapFilterMode::Linear,
                // Rings on the ground are seen at a flat angle.
                anisotropy_clamp: 8,
                ..Default::default()
            }),
            settings: device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("effects"),
                size: size_of::<Settings>() as u64,
                usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            }),
            white: one_pixel("white", wgpu::TextureFormat::Rgba8Unorm, &[255; 4]),
            blank: one_pixel("no copy for effects", SCENE_FORMAT, &[0; 8]),
            vertices: None,
            indices: None,
            looks: looks_buffer(device, 64 * size_of::<LookData>() as u64),
            geometry: EffectGeometry::default(),
            pictures: Vec::new(),
            groups: HashMap::new(),
            targets: 0,
            copy: None,
        }
    }

    pub fn buffer_bytes(&self) -> u64 {
        let size = |buffer: &Option<wgpu::Buffer>| buffer.as_ref().map_or(0, wgpu::Buffer::size);
        self.settings.size() + self.looks.size() + size(&self.vertices) + size(&self.indices)
    }

    /// The copy of the scene, if there is one.
    pub fn textures(&self) -> (usize, u64) {
        let copy = self.copy.as_ref();
        copy.map_or((0, 0), |copy| (1, texture_bytes(&copy.texture)))
    }

    /// Makes and uploads what the frame's surfaces consist of. Returns what
    /// there is to draw.
    pub fn prepare(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        list: &EffectList,
        camera: &Camera,
        frustum: &Frustum,
        targets: &Targets,
    ) -> PassStats {
        // What is out of view is not made, and causes no copy of the scene.
        let seen = |middle, sides: &[_]| frustum.touches_box(middle, sides);
        list.build(camera, seen, &mut self.geometry);
        let geometry = &self.geometry;
        if geometry.draws.is_empty() {
            // Nothing is shown any more: the pictures can go.
            self.groups.clear();
            return PassStats::default();
        }

        let mut new_groups = targets.id() != self.targets;
        if new_groups {
            self.targets = targets.id();
            self.copy = None;
        }
        let upload = |buffer: &mut Option<wgpu::Buffer>, bytes: &[u8], label, usage| {
            let needed = bytes.len() as u64;
            if buffer.as_ref().is_none_or(|b| b.size() < needed) {
                *buffer = Some(device.create_buffer(&wgpu::BufferDescriptor {
                    label: Some(label),
                    size: needed.next_power_of_two(),
                    usage: usage | wgpu::BufferUsages::COPY_DST,
                    mapped_at_creation: false,
                }));
            }
            if let Some(buffer) = buffer {
                queue.write_buffer(buffer, 0, bytes);
            }
        };
        upload(
            &mut self.vertices,
            bytemuck::cast_slice(&geometry.vertices),
            "effect corners",
            wgpu::BufferUsages::VERTEX,
        );
        upload(
            &mut self.indices,
            bytemuck::cast_slice(&geometry.indices),
            "effect triangles",
            wgpu::BufferUsages::INDEX,
        );
        let looks: &[u8] = bytemuck::cast_slice(&geometry.looks);
        if self.looks.size() < looks.len() as u64 {
            self.looks = looks_buffer(device, (looks.len() as u64).next_power_of_two());
            new_groups = true;
        }
        queue.write_buffer(&self.looks, 0, looks);
        let size = targets.size();
        let settings = Settings {
            near: camera.near,
            far: camera.far,
            unused: [0.0; 2],
            size: [size.0 as f32, size.1 as f32],
            unused_too: [0.0; 2],
        };
        queue.write_buffer(&self.settings, 0, bytemuck::bytes_of(&settings));

        let bends = geometry.draws.iter().any(|draw| draw.distorts);
        if bends && self.copy.is_none() {
            self.copy = Some(self.new_copy(device, targets));
            new_groups = true;
        }

        if new_groups {
            self.groups.clear();
        }
        self.pictures.clear();
        let number = |picture: &Option<_>| picture.as_ref().map_or(0, super::EffectPicture::id);
        for draw in &self.geometry.draws {
            let pictures = (number(&draw.pictures[0]), number(&draw.pictures[1]));
            self.pictures.push(pictures);
            if self.groups.contains_key(&pictures) {
                continue;
            }
            let white = &self.white;
            let view = |picture: usize| {
                let view = draw.pictures[picture].as_ref().map_or(white, |p| p.view());
                wgpu::BindingResource::TextureView(view)
            };
            let copy = self.copy.as_ref().map_or(&self.blank, |copy| &copy.view);
            let resources = [
                self.settings.as_entire_binding(),
                wgpu::BindingResource::TextureView(targets.depth()),
                self.looks.as_entire_binding(),
                wgpu::BindingResource::Sampler(&self.sampler),
                view(0),
                view(1),
                wgpu::BindingResource::TextureView(copy),
            ];
            let entries: Vec<_> = (0..).zip(resources).map(entry).collect();
            let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("effects"),
                layout: &self.layout,
                entries: &entries,
            });
            self.groups.insert(pictures, group);
        }
        // A picture that is not shown any more is not kept from being freed.
        let shown = &self.pictures;
        self.groups.retain(|pictures, _| shown.contains(pictures));

        let geometry = &self.geometry;
        PassStats {
            draw_calls: runs(&self.pictures).count(),
            instances: geometry.draws.len(),
            triangles: geometry.indices.len() as u64 / 3,
            vertices: geometry.vertices.len() as u64,
        }
    }

    fn new_copy(&self, device: &wgpu::Device, targets: &Targets) -> SceneCopy {
        let (width, height) = targets.size();
        let texture = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("copy for effects"),
            size: wgpu::Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: SCENE_FORMAT,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
            view_formats: &[],
        });
        let resources = [
            self.settings.as_entire_binding(),
            wgpu::BindingResource::TextureView(targets.color_msaa()),
            wgpu::BindingResource::TextureView(targets.depth()),
        ];
        let entries: Vec<_> = (0..).zip(resources).map(entry).collect();
        SceneCopy {
            view: texture.create_view(&Default::default()),
            texture,
            group: device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("copy for effects"),
                layout: &self.copy_layout,
                entries: &entries,
            }),
        }
    }

    /// What was prepared, the farthest first.
    pub fn draws(&self) -> &[EffectDraw] {
        &self.geometry.draws
    }

    /// Whether [`record_copy`](Self::record_copy) has something to do.
    pub fn bends(&self) -> bool {
        self.geometry.draws.iter().any(|draw| draw.distorts)
    }

    /// Copies the scene as it is, before the pass that draws into it.
    pub fn record_copy(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        timestamp_writes: Option<wgpu::RenderPassTimestampWrites<'_>>,
    ) {
        let Some(copy) = &self.copy else {
            return;
        };
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("copy for effects"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: &copy.view,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                    store: wgpu::StoreOp::Store,
                },
            })],
            timestamp_writes,
            ..Default::default()
        });
        pass.set_pipeline(&self.copy_pipeline);
        pass.set_bind_group(0, &copy.group, &[]);
        pass.draw(0..3, 0..1);
    }

    /// Before everything else of the pass: what bends the scene, the farthest
    /// first. Nothing that the pass has drawn by then is lost that way.
    pub fn draw_bends(&self, pass: &mut wgpu::RenderPass<'_>) {
        if !self.bends() || !self.bind(pass, 1) {
            return;
        }
        for (draw, pictures) in self.geometry.draws.iter().zip(&self.pictures) {
            if let (true, Some(group)) = (draw.distorts, self.groups.get(pictures)) {
                pass.set_bind_group(1, group, &[]);
                pass.draw_indexed(draw.indices.clone(), 0, 0..1);
            }
        }
    }

    /// Draws some of [`draws`](Self::draws) as they are seen.
    pub fn draw(&self, pass: &mut wgpu::RenderPass<'_>, draws: Range<usize>) {
        if draws.is_empty() || !self.bind(pass, 0) {
            return;
        }
        let first = draws.start;
        for run in runs(&self.pictures[draws]) {
            let (from, to) = (first + run.start, first + run.end - 1);
            let draws = &self.geometry.draws;
            if let Some(group) = self.groups.get(&self.pictures[from]) {
                pass.set_bind_group(1, group, &[]);
                // They follow one another in the list of triangles.
                pass.draw_indexed(draws[from].indices.start..draws[to].indices.end, 0, 0..1);
            }
        }
    }

    /// Returns whether there is anything to draw with.
    fn bind(&self, pass: &mut wgpu::RenderPass<'_>, pipeline: usize) -> bool {
        let (Some(vertices), Some(indices)) = (&self.vertices, &self.indices) else {
            return false;
        };
        pass.set_pipeline(&self.pipelines[pipeline]);
        pass.set_vertex_buffer(0, vertices.slice(..));
        pass.set_index_buffer(indices.slice(..), wgpu::IndexFormat::Uint32);
        true
    }
}

const VERTEX_ATTRIBUTES: [wgpu::VertexAttribute; 4] =
    wgpu::vertex_attr_array![0 => Float32x3, 1 => Uint32, 2 => Float32x4, 3 => Float32x4];

fn entry((binding, resource): (u32, wgpu::BindingResource<'_>)) -> wgpu::BindGroupEntry<'_> {
    wgpu::BindGroupEntry { binding, resource }
}

fn looks_buffer(device: &wgpu::Device, size: u64) -> wgpu::Buffer {
    device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("effect looks"),
        size,
        usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    })
}

/// The parts of a list in which the same thing follows itself.
fn runs<T: PartialEq>(items: &[T]) -> impl Iterator<Item = Range<usize>> + '_ {
    let mut next = 0;
    std::iter::from_fn(move || {
        let first = next;
        let item = items.get(first)?;
        next += items[first..].iter().take_while(|i| *i == item).count();
        Some(first..next)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_layout_fits_the_vertex() {
        use std::mem::offset_of;
        let offsets = VERTEX_ATTRIBUTES.map(|a| a.offset as usize);
        let expected = [
            offset_of!(EffectVertex, position),
            offset_of!(EffectVertex, look),
            offset_of!(EffectVertex, normal),
            offset_of!(EffectVertex, push),
        ];
        assert_eq!(offsets, expected);
        assert_eq!(offset_of!(EffectVertex, u), expected[2] + 12);
        assert_eq!(offset_of!(EffectVertex, v), expected[3] + 12);
        assert_eq!(size_of::<EffectVertex>(), 48);
        // As `Look` in the shader: nine times four numbers.
        assert_eq!(size_of::<LookData>(), 144);
        assert_eq!(size_of::<Settings>(), 32);
    }

    #[test]
    fn what_follows_itself_is_one_run() {
        let found: Vec<_> = runs(&[1, 1, 2, 1, 3, 3, 3]).collect();
        assert_eq!(found, [0..2, 2..3, 3..4, 4..7]);
        assert_eq!(runs::<u8>(&[]).count(), 0);
    }
}
