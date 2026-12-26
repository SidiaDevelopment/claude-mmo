//! Draws the clouds of `plume` over the finished scene, in the pass of the
//! particles ([`particle_pass`](super::particle_pass) owns it and decides what
//! comes when): a cloud counts as one place, where its transform puts it, and
//! is drawn after everything that is farther away than that.
//!
//! Each cloud is one triangle over the whole picture; the shader finds out
//! where its box is. The lumps come from the two pictures that the clouds of
//! the sky are made of, made a second time when the first cloud is drawn.

use bytemuck::{Pod, Zeroable};
use glam::{Mat4, Vec3};

use super::clouds::make_noise;
use super::sky::SkyPass;
use super::stats::texture_bytes;
use super::targets::{Targets, DEPTH_FORMAT, SAMPLES, SCENE_FORMAT};
use crate::plume::{PlumeData, PlumeList, MOST_PLUMES};
use crate::Camera;

#[derive(Clone, Copy, Pod, Zeroable)]
#[repr(C)]
struct Settings {
    near: f32,
    far: f32,
    count: f32,
    unused: f32,
    /// Of the frame, in pixels.
    size: [f32; 2],
    unused_too: [f32; 2],
    plumes: [PlumeData; MOST_PLUMES],
}

pub(super) struct PlumePass {
    /// Without and with local lights.
    pipelines: [wgpu::RenderPipeline; 2],
    /// Whether local lights are wanted on what was prepared.
    lamps: bool,
    layout: wgpu::BindGroupLayout,
    sampler: wgpu::Sampler,
    settings: wgpu::Buffer,
    /// `None` before the first cloud.
    noise: Option<[wgpu::Texture; 2]>,
    /// With the size of the depth picture that it reads.
    bind_group: Option<((u32, u32), wgpu::BindGroup)>,
    /// Kept between frames to reuse its memory.
    staging: Vec<PlumeData>,
    /// How far each is along the camera's axis.
    depths: Vec<f32>,
}

impl PlumePass {
    pub fn new(
        device: &wgpu::Device,
        globals: &wgpu::BindGroupLayout,
        arriving: &wgpu::BindGroupLayout,
        sky: &SkyPass,
    ) -> Self {
        let entry = |binding, ty| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty,
            count: None,
        };
        let lumps = wgpu::BindingType::Texture {
            sample_type: wgpu::TextureSampleType::Float { filterable: true },
            view_dimension: wgpu::TextureViewDimension::D3,
            multisampled: false,
        };
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("plumes"),
            entries: &[
                entry(
                    0,
                    wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                ),
                entry(
                    1,
                    wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Depth,
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: true,
                    },
                ),
                entry(2, lumps),
                entry(3, lumps),
                entry(
                    4,
                    wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                ),
            ],
        });
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("plumes"),
            source: wgpu::ShaderSource::Wgsl(
                concat!(
                    include_str!("tone.wgsl"),
                    include_str!("common.wgsl"),
                    include_str!("sky.wgsl"),
                    include_str!("shadow.wgsl"),
                    include_str!("lights.wgsl"),
                    include_str!("plumes.wgsl")
                )
                .into(),
            ),
        });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("plumes"),
            bind_group_layouts: &[
                Some(globals),
                Some(&layout),
                Some(arriving),
                Some(sky.layout()),
            ],
            immediate_size: 0,
        });
        let pipeline = |constants: &[(&str, f64)]| {
            let options = wgpu::PipelineCompilationOptions {
                constants,
                ..Default::default()
            };
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some("plumes"),
                layout: Some(&pipeline_layout),
                vertex: wgpu::VertexState {
                    module: &shader,
                    entry_point: Some("vs_plume"),
                    compilation_options: options.clone(),
                    buffers: &[],
                },
                primitive: Default::default(),
                // The shader reads how far the scene is and stops there.
                depth_stencil: Some(wgpu::DepthStencilState {
                    format: DEPTH_FORMAT,
                    depth_write_enabled: Some(false),
                    depth_compare: Some(wgpu::CompareFunction::Always),
                    stencil: Default::default(),
                    bias: Default::default(),
                }),
                multisample: wgpu::MultisampleState {
                    count: SAMPLES,
                    ..Default::default()
                },
                fragment: Some(wgpu::FragmentState {
                    module: &shader,
                    entry_point: Some("fs_plume"),
                    compilation_options: options,
                    targets: &[Some(wgpu::ColorTargetState {
                        blend: Some(wgpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING),
                        ..SCENE_FORMAT.into()
                    })],
                }),
                multiview_mask: None,
                cache: None,
            })
        };
        Self {
            pipelines: [pipeline(&[]), pipeline(&[("LAMPS", 1.0)])],
            lamps: false,
            layout,
            sampler: device.create_sampler(&wgpu::SamplerDescriptor {
                label: Some("plumes"),
                address_mode_u: wgpu::AddressMode::Repeat,
                address_mode_v: wgpu::AddressMode::Repeat,
                address_mode_w: wgpu::AddressMode::Repeat,
                mag_filter: wgpu::FilterMode::Linear,
                min_filter: wgpu::FilterMode::Linear,
                ..Default::default()
            }),
            settings: device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("plumes"),
                size: size_of::<Settings>() as u64,
                usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            }),
            noise: None,
            bind_group: None,
            staging: Vec::new(),
            depths: Vec::new(),
        }
    }

    pub fn buffer_bytes(&self) -> u64 {
        self.settings.size()
    }

    pub fn texture_bytes(&self) -> u64 {
        let noise = self.noise.iter().flatten();
        noise.map(texture_bytes).sum()
    }

    /// Returns how many there are to draw.
    pub fn prepare(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        list: &PlumeList,
        camera: &Camera,
        targets: &Targets,
    ) -> usize {
        list.build(&mut self.staging);
        self.lamps = list.lamps;
        self.depths.clear();
        if self.staging.is_empty() {
            return 0;
        }
        let forward = (camera.target - camera.position).normalize_or(Vec3::NEG_Z);
        for plume in &self.staging {
            // Where it stands. Two that stand at one place, a cloud and the
            // wall of dust around it, are then drawn in the order asked for.
            let world = Mat4::from_cols_array_2d(&plume.to_world).transform_point3(Vec3::ZERO);
            self.depths.push((world - camera.position).dot(forward));
        }
        let size = targets.size();
        let mut settings = Settings {
            near: camera.near,
            far: camera.far,
            count: self.staging.len() as f32,
            unused: 0.0,
            size: [size.0 as f32, size.1 as f32],
            unused_too: [0.0; 2],
            plumes: [PlumeData::zeroed(); MOST_PLUMES],
        };
        for (to, from) in settings.plumes.iter_mut().zip(&self.staging) {
            *to = *from;
        }
        queue.write_buffer(&self.settings, 0, bytemuck::bytes_of(&settings));

        let noise = self
            .noise
            .get_or_insert_with(|| make_noise(device, encoder));
        // Every other size comes with other targets.
        if self.bind_group.as_ref().is_none_or(|(s, _)| *s != size) {
            let views = noise.each_ref().map(|t| t.create_view(&Default::default()));
            let resources = [
                self.settings.as_entire_binding(),
                wgpu::BindingResource::TextureView(targets.depth()),
                wgpu::BindingResource::TextureView(&views[0]),
                wgpu::BindingResource::TextureView(&views[1]),
                wgpu::BindingResource::Sampler(&self.sampler),
            ];
            let entries: Vec<_> = (0..)
                .zip(resources)
                .map(|(binding, resource)| wgpu::BindGroupEntry { binding, resource })
                .collect();
            let bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("plumes"),
                layout: &self.layout,
                entries: &entries,
            });
            self.bind_group = Some((size, bind_group));
        }
        self.staging.len()
    }

    /// How far each of what was prepared is, in the order it was asked for;
    /// nothing if there is nothing to draw with.
    pub fn depths(&self) -> &[f32] {
        if self.bind_group.is_some() {
            &self.depths
        } else {
            &[]
        }
    }

    /// Draws one of what was prepared. `lamps`: there are local lights.
    pub fn draw(&self, pass: &mut wgpu::RenderPass<'_>, plume: usize, lamps: bool) {
        let Some((_, group)) = &self.bind_group else {
            return;
        };
        if plume >= self.staging.len() {
            return;
        }
        pass.set_pipeline(&self.pipelines[usize::from(lamps && self.lamps)]);
        pass.set_bind_group(1, group, &[]);
        pass.draw(0..3, plume as u32..plume as u32 + 1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_settings_are_as_the_shader_reads_them() {
        // Eight numbers, then the clouds: each two matrices and seven times four numbers.
        assert_eq!(size_of::<PlumeData>(), 240);
        assert_eq!(size_of::<Settings>(), 32 + MOST_PLUMES * 240);
        assert_eq!(std::mem::offset_of!(Settings, plumes), 32);
    }
}
