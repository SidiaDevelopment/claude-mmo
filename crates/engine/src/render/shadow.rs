//! The shadow map: the scene's depth as seen from the light.

use glam::camera::rh;
use glam::{Mat4, Vec3};

use super::stats::texture_bytes;
use super::targets::DEPTH_FORMAT;
use crate::Camera;

/// Texels per side. With the default radius one texel covers 2 cm.
const RESOLUTION: u32 = 4096;
/// Things this far outside the covered area still cast shadows into it.
const CASTER_MARGIN: f32 = 60.0;
/// How much of the covered area lies in front of the camera's target instead
/// of around it: more of what is ahead is visible than of what is behind.
const AHEAD: f32 = 0.45;

/// What the light sees.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct ShadowView {
    pub view_projection: Mat4,
    /// Size of one texel in metres.
    pub texel: f32,
    /// Extent of the depth range in metres.
    pub depth: f32,
}

impl ShadowView {
    /// Covers a square with half the side length `radius` around the camera's
    /// target. The square moves in steps of whole texels and never changes its
    /// size or direction with the camera; otherwise the edges of all shadows
    /// would crawl while it moves.
    pub fn fit(camera: &Camera, light_direction: Vec3, radius: f32, resolution: u32) -> Self {
        let ahead = camera.target - camera.position;
        let ahead = Vec3::new(ahead.x, 0.0, ahead.z).normalize_or_zero();
        let center = camera.target + ahead * radius * AHEAD;

        let direction = light_direction.normalize_or(Vec3::NEG_Y);
        let up = if direction.y.abs() > 0.99 {
            Vec3::Z
        } else {
            Vec3::Y
        };
        let view = rh::view::look_at_mat4(Vec3::ZERO, direction, up);
        let texel = 2.0 * radius / resolution as f32;
        let center = (view.transform_point3(center) / texel).floor() * texel;
        // The light looks along -Z.
        let (near, far) = (-center.z - radius - CASTER_MARGIN, -center.z + radius);
        let projection = rh::proj::directx::orthographic(
            center.x - radius,
            center.x + radius,
            center.y - radius,
            center.y + radius,
            near,
            far,
        );
        Self {
            view_projection: projection * view,
            texel,
            depth: far - near,
        }
    }
}

pub(super) struct ShadowMap {
    pub view: wgpu::TextureView,
    pub resolution: u32,
    pub bytes: u64,
}

impl ShadowMap {
    pub fn new(device: &wgpu::Device) -> Self {
        let resolution = RESOLUTION.min(device.limits().max_texture_dimension_2d);
        let texture = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("shadow map"),
            size: wgpu::Extent3d {
                width: resolution,
                height: resolution,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: DEPTH_FORMAT,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
            view_formats: &[],
        });
        Self {
            view: texture.create_view(&Default::default()),
            resolution,
            bytes: texture_bytes(&texture),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const RADIUS: f32 = 40.0;
    const SUN: Vec3 = Vec3::new(-0.5, -1.0, -0.6);

    fn camera(offset: Vec3) -> Camera {
        Camera::look_at(offset + Vec3::new(0.0, 8.0, -9.0), offset)
    }

    fn fit(camera: &Camera) -> ShadowView {
        ShadowView::fit(camera, SUN, RADIUS, 4096)
    }

    #[test]
    fn covers_the_surroundings_of_the_target() {
        let target = Vec3::new(130.0, 1.5, -70.0);
        for sun in [SUN, Vec3::NEG_Y, Vec3::new(1.0, -0.4, 0.0)] {
            let m = ShadowView::fit(&camera(target), sun, RADIUS, 4096).view_projection;
            for at in [
                Vec3::ZERO,
                Vec3::new(0.0, 0.0, 40.0),
                Vec3::new(0.0, 0.0, -15.0),
                Vec3::new(20.0, 0.0, 15.0),
                Vec3::new(-20.0, 6.0, 15.0),
            ] {
                let p = m.project_point3(target + at);
                assert!(p.x.abs() < 1.0 && p.y.abs() < 1.0, "{sun} {at}: {p}");
                assert!(p.z > 0.0 && p.z < 1.0, "{sun} {at}: {p}");
            }
        }
    }

    #[test]
    fn what_is_closer_to_the_light_has_less_depth() {
        let view = fit(&camera(Vec3::ZERO));
        let near = view.view_projection.project_point3(-SUN * 5.0);
        let far = view.view_projection.project_point3(Vec3::ZERO);
        assert!(near.z < far.z);
        assert!((near - far).truncate().length() < 1e-5, "same light ray");
        let metres = (far.z - near.z) * view.depth;
        assert!((metres - SUN.length() * 5.0).abs() < 1e-2);
    }

    #[test]
    fn moves_in_whole_texels() {
        let fixed_point = Vec3::new(2.0, 0.0, 3.0);
        let texels = |offset| {
            let p = fit(&camera(offset))
                .view_projection
                .project_point3(fixed_point);
            p.truncate() * 0.5 * 4096.0
        };
        let start = texels(Vec3::ZERO);
        for step in 1..50 {
            let moved = texels(Vec3::new(0.013, 0.004, 0.031) * step as f32) - start;
            assert!((moved - moved.round()).length() < 0.02, "{moved}");
        }
    }

    #[test]
    fn texel_size_does_not_depend_on_the_camera() {
        let far_away = Camera::look_at(Vec3::new(90.0, 60.0, 5.0), Vec3::X * 77.0);
        assert_eq!(fit(&far_away).texel, fit(&camera(Vec3::ZERO)).texel);
        assert!((fit(&far_away).texel - 80.0 / 4096.0).abs() < 1e-6);
    }
}
