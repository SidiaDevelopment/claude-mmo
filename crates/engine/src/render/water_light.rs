//! Sunlight on the ground below the waves, for the best quality: rays go through the
//! surface as it is in this moment and are counted where they arrive
//! (`water_light.wgsl`). `water.wgsl` reads the result.

use std::f64::consts::TAU;

use glam::{Vec2, Vec3};

use super::stats::texture_bytes;
use crate::{Camera, Color};

pub(super) const FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba16Float;
/// Texels along each side of a square, `SIDE` in the shader, and its smaller versions.
pub(super) const SIDE: u32 = 1024;
const LEVELS: u32 = 5;
/// Metres along the sides of the two squares.
const SIZES: [f32; 2] = [20.48, 81.92];
/// The shader shows no net of light that is farther away from the camera than this.
pub(super) const REACH: f32 = 60.0;
/// Nor on anything higher above the calm water, `GLINTS_END` in `glint.wgsl`.
pub(super) const HIGHEST: f32 = 2.4;
/// Metres between a place on the water and what it throws light onto, at most.
pub(super) const ASIDE: f32 = HIGHEST * MOST_ASIDE;
const MOST_ASIDE: f32 = 2.5;
const GRAVITY: f64 = 9.81;

pub(super) const CROSSING: usize = 12;
/// Short waves that go all ways, more of them with the wind: length in metres, degrees
/// beside the wind, where it begins, and how steep it is beside the others.
const SHORT: [(f64, f32, f64, f32); CROSSING] = [
    (2.30, 24.0, 0.3, 0.8),
    (1.90, -41.0, 2.9, 0.8),
    (1.55, 78.0, 5.1, 0.9),
    (1.31, -8.0, 1.7, 1.0),
    (1.12, -103.0, 4.4, 0.9),
    (0.97, 52.0, 0.9, 1.0),
    (0.83, 151.0, 3.6, 0.9),
    (0.71, -66.0, 2.2, 1.0),
    (0.62, 17.0, 5.8, 0.9),
    (0.53, 118.0, 1.2, 0.7),
    (0.46, -147.0, 4.9, 0.6),
    (0.39, -29.0, 3.1, 0.6),
];

/// Of [`SHORT`] at this time: direction times 2 pi / length, height, angle. All together
/// have a slope of 1 on average, as the ripples of `water_pattern.rs`.
pub(super) fn crossing(along: Vec2, time: f64) -> [[f32; 4]; CROSSING] {
    let square: f32 = SHORT.iter().map(|wave| wave.3 * wave.3 * 0.5).sum();
    SHORT.map(|(length, turn, begin, steep)| {
        let k = TAU / length;
        let way = Vec2::from_angle(turn.to_radians()).rotate(along) * k as f32;
        // Only an angle: 32 bits would not be enough for a time of some days.
        let angle = (begin - (GRAVITY * k).sqrt() * time).rem_euclid(TAU);
        let height = steep / square.sqrt() / k as f32;
        [way.x, way.y, height, angle as f32]
    })
}

/// How far light goes sideways in the water for each metre that it goes down.
pub(super) fn lean(to_light: Vec3) -> Vec2 {
    let bent = Vec2::new(to_light.x, to_light.z) / 1.33;
    let lean = bent / (1.0 - bent.length_squared()).max(0.1).sqrt();
    if lean.is_finite() {
        lean
    } else {
        Vec2::ZERO
    }
}

/// Metres towards the light, for each metre of height, from a place above the water to
/// where on it light is thrown up to that place. A low sun would reach far below a pier.
pub(super) fn thrown(to_light: Vec3) -> Vec2 {
    let aside = Vec2::new(to_light.x, to_light.z) / to_light.y.max(0.05);
    if aside.is_finite() {
        aside.clamp_length_max(MOST_ASIDE)
    } else {
        Vec2::ZERO
    }
}

/// Whether light of this colour throws a net at all: the shader shows none of the moon.
pub(super) fn is_bright(light: Color) -> bool {
    light.r * 0.2126 + light.g * 0.7152 + light.b * 0.0722 > 0.25
}

/// `light_areas` and `light_middles` in `water_model.wgsl`. The squares lie in front of the camera
/// and move by whole texels, also of their smaller versions: so their lines stay where
/// they are.
pub(super) fn areas(camera: &Camera) -> ([[f32; 4]; 2], [f32; 4]) {
    let forward = (camera.target - camera.position).normalize_or_zero();
    let flat = |v: Vec3| Vec2::new(v.x, v.z);
    let middles = SIZES.map(|size| {
        let middle = flat(camera.position) + flat(forward) * size * 0.3;
        if middle.is_finite() {
            middle
        } else {
            Vec2::ZERO
        }
    });
    let areas = [0, 1].map(|i| {
        let texel = SIZES[i] / SIDE as f32;
        let step = texel * (1 << (LEVELS - 1)) as f32;
        let corner = ((middles[i] - SIZES[i] * 0.5) / step).round() * step;
        [corner.x, corner.y, texel, 0.0]
    });
    let [near, far] = middles;
    (areas, [near.x, near.y, far.x, far.y])
}

pub(super) struct WaterLight {
    texture: wgpu::Texture,
    /// How much light each texel has got, 1024 for as much as below flat water. The two
    /// squares below the water, then the same two above it.
    pub arrived: wgpu::Buffer,
    rays: wgpu::ComputePipeline,
    picture: wgpu::ComputePipeline,
    half: wgpu::ComputePipeline,
    /// What rays and the picture need.
    group: wgpu::BindGroup,
    /// For each smaller version.
    halves: Vec<wgpu::BindGroup>,
}

impl WaterLight {
    /// `settings`: of the water. `sky`: layout of the group with its waves.
    pub fn new(
        device: &wgpu::Device,
        sky: &wgpu::BindGroupLayout,
        settings: &wgpu::Buffer,
        [pattern, foam]: [&wgpu::Texture; 2],
        sampler: &wgpu::Sampler,
    ) -> Self {
        let texture = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("light below water"),
            size: wgpu::Extent3d {
                width: SIDE,
                height: SIDE,
                depth_or_array_layers: 1,
            },
            mip_level_count: LEVELS,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: FORMAT,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::STORAGE_BINDING,
            view_formats: &[],
        });
        let arrived = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("rays below water"),
            size: u64::from(SIDE * SIDE) * 4 * 4,
            // A test reads it.
            usage: wgpu::BufferUsages::STORAGE
                | wgpu::BufferUsages::COPY_DST
                | wgpu::BufferUsages::COPY_SRC,
            mapped_at_creation: false,
        });
        let entry = |binding, ty| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::COMPUTE,
            ty,
            count: None,
        };
        let buffer = |ty| wgpu::BindingType::Buffer {
            ty,
            has_dynamic_offset: false,
            min_binding_size: None,
        };
        let read = wgpu::BindingType::Texture {
            sample_type: wgpu::TextureSampleType::Float { filterable: true },
            view_dimension: wgpu::TextureViewDimension::D2,
            multisampled: false,
        };
        let written = wgpu::BindingType::StorageTexture {
            access: wgpu::StorageTextureAccess::WriteOnly,
            format: FORMAT,
            view_dimension: wgpu::TextureViewDimension::D2,
        };
        let filtering = wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering);
        let layout = |label, entries: &[wgpu::BindGroupLayoutEntry]| {
            device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                label: Some(label),
                entries,
            })
        };
        let rays_layout = layout(
            "rays below water",
            &[
                entry(0, buffer(wgpu::BufferBindingType::Uniform)),
                entry(3, read),
                entry(4, filtering),
                entry(6, read),
                entry(
                    10,
                    buffer(wgpu::BufferBindingType::Storage { read_only: false }),
                ),
                entry(11, written),
            ],
        );
        let half_layout = layout(
            "half of light below water",
            &[entry(11, written), entry(12, read)],
        );

        let level = |level| {
            texture.create_view(&wgpu::TextureViewDescriptor {
                base_mip_level: level,
                mip_level_count: Some(1),
                ..Default::default()
            })
        };
        let group = |label, layout, resources: &[(u32, wgpu::BindingResource)]| {
            let entries: Vec<_> = resources
                .iter()
                .map(|(binding, resource)| wgpu::BindGroupEntry {
                    binding: *binding,
                    resource: resource.clone(),
                })
                .collect();
            device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some(label),
                layout,
                entries: &entries,
            })
        };
        use wgpu::BindingResource::{Sampler, TextureView};
        let whole = |texture: &wgpu::Texture| texture.create_view(&Default::default());
        let rays_group = group(
            "rays below water",
            &rays_layout,
            &[
                (0, settings.as_entire_binding()),
                (3, TextureView(&whole(pattern))),
                (4, Sampler(sampler)),
                (6, TextureView(&whole(foam))),
                (10, arrived.as_entire_binding()),
                (11, TextureView(&level(0))),
            ],
        );
        let halves = (1..LEVELS)
            .map(|i| {
                group(
                    "half of light below water",
                    &half_layout,
                    &[
                        (11, TextureView(&level(i))),
                        (12, TextureView(&level(i - 1))),
                    ],
                )
            })
            .collect();

        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("light below water"),
            source: wgpu::ShaderSource::Wgsl(
                concat!(
                    include_str!("tone.wgsl"),
                    include_str!("common.wgsl"),
                    include_str!("sky.wgsl"),
                    include_str!("water_model.wgsl"),
                    include_str!("water_ripples.wgsl"),
                    include_str!("water_light.wgsl")
                )
                .into(),
            ),
        });
        let pipeline = |entry, layouts: &[Option<&wgpu::BindGroupLayout>]| {
            let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some(entry),
                bind_group_layouts: layouts,
                immediate_size: 0,
            });
            device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
                label: Some(entry),
                layout: Some(&layout),
                module: &shader,
                entry_point: Some(entry),
                compilation_options: Default::default(),
                cache: None,
            })
        };
        Self {
            rays: pipeline("cs_rays", &[None, Some(&rays_layout), None, Some(sky)]),
            picture: pipeline("cs_picture", &[None, Some(&rays_layout)]),
            half: pipeline("cs_half", &[None, Some(&half_layout)]),
            group: rays_group,
            halves,
            texture,
            arrived,
        }
    }

    pub fn texture(&self) -> &wgpu::Texture {
        &self.texture
    }

    pub fn buffer_bytes(&self) -> u64 {
        self.arrived.size()
    }

    pub fn texture_bytes(&self) -> u64 {
        texture_bytes(&self.texture) * 4 / 3
    }

    /// Call before the water is drawn. `sky`: the group with its waves.
    pub fn record(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        sky: &wgpu::BindGroup,
        times: Option<wgpu::ComputePassTimestampWrites<'_>>,
    ) {
        encoder.clear_buffer(&self.arrived, 0, None);
        let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
            label: Some("light below water"),
            timestamp_writes: times,
        });
        let groups = SIDE / 8;
        pass.set_pipeline(&self.rays);
        pass.set_bind_group(1, &self.group, &[]);
        pass.set_bind_group(3, sky, &[]);
        pass.dispatch_workgroups(groups, groups, 2);
        pass.set_pipeline(&self.picture);
        pass.dispatch_workgroups(groups, groups, 1);
        pass.set_pipeline(&self.half);
        for (i, half) in (1..).zip(&self.halves) {
            pass.set_bind_group(1, half, &[]);
            pass.dispatch_workgroups(groups >> i, groups >> i, 1);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn short_waves_never_jump_and_are_as_steep_as_ripples() {
        let near = |a: f32, b: f32| (a - b).cos() > 0.99;
        for time in [0.0, 59.99, 1.8e9] {
            let (now, next) = (crossing(Vec2::X, time), crossing(Vec2::X, time + 0.01));
            for (a, b) in now.iter().zip(&next) {
                assert_eq!(a[..3], b[..3]);
                assert!(near(a[3], b[3]), "{time}: {a:?} {b:?}");
            }
            let square: f32 = now
                .iter()
                .map(|[x, y, height, _]| (x * x + y * y) * height * height * 0.5)
                .sum();
            assert!((square - 1.0).abs() < 1e-3, "{square}");
        }
    }

    #[test]
    fn squares_move_by_whole_texels_of_every_size() {
        for step in 0..200 {
            let eye = Vec3::new(step as f32 * 0.137 - 9.0, 3.0, step as f32 * -0.093);
            let camera = Camera::look_at(eye, eye + Vec3::new(1.0, -0.4, 2.0));
            let (areas, middles) = areas(&camera);
            for (i, [x, z, texel, _]) in areas.into_iter().enumerate() {
                let size = texel * SIDE as f32;
                let coarse = texel * 16.0;
                for (corner, middle) in [(x, middles[i * 2]), (z, middles[i * 2 + 1])] {
                    let whole = corner / coarse;
                    assert!((whole - whole.round()).abs() < 1e-3, "{corner}");
                    assert!((corner + size * 0.5 - middle).abs() <= coarse * 0.51);
                }
                // The camera is inside, before the light fades.
                assert!((eye.x - middles[i * 2]).abs() < size * 0.36);
                assert!((eye.z - middles[i * 2 + 1]).abs() < size * 0.36);
            }
        }
    }

    #[test]
    fn low_light_leans_but_never_lies_down() {
        assert_eq!(lean(Vec3::Y), Vec2::ZERO);
        let low = lean(Vec3::new(1.0, 0.0, 0.0));
        assert!(low.x > 1.0 && low.x < 1.3 && low.y == 0.0, "{low}");
        assert_eq!(lean(Vec3::NAN), Vec2::ZERO);
        assert_eq!(thrown(Vec3::Y), Vec2::ZERO);
        let slanted = thrown(Vec3::new(0.0, 0.8, 0.6));
        assert!((slanted - Vec2::new(0.0, 0.75)).length() < 1e-6);
        assert!((thrown(Vec3::X).length() - MOST_ASIDE).abs() < 1e-5);
        assert_eq!(thrown(Vec3::NAN), Vec2::ZERO);
    }
}
