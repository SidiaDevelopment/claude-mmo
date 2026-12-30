//! The shadow maps of the sun: the scene's depth as seen from the light. Either
//! a single one around the camera's target, or up to four cascades, each for
//! what is up to a certain distance from the camera.
//!
//! A cascade covers a sphere around everything the camera can see up to its
//! distance. A sphere, because its size does not change when the camera turns;
//! together with moves in whole texels that keeps the edges of shadows still.

use bytemuck::{Pod, Zeroable};
use glam::camera::rh;
use glam::{Mat4, Vec3};

use super::batch::Frustum;
use super::stats::texture_bytes;
use super::targets::DEPTH_FORMAT;
use crate::shadow_quality::MOST_CASCADES;
use crate::{Camera, ShadowQuality};

/// Things up to this much higher than the covered area still cast shadows into
/// it. How far away they may be follows from how low the light stands...
const CASTER_HEIGHT: f32 = 60.0;
/// ...up to this distance: at 6 degrees. Lower still, there is little direct
/// light left, and it comes through the most haze.
const FARTHEST_CASTER: f32 = 600.0;
/// How much of the covered area lies in front of the camera's target instead
/// of around it: more of what is ahead is visible than of what is behind.
const AHEAD: f32 = 0.45;
/// Which part of a cascade's distance it has for itself, before it begins to
/// change into the next one. The next has larger texels, so small shadows such as
/// those of the tiles on a roof get lost in it. If that happened within a few
/// metres, one would see a line go over the roofs with the camera. So a cascade
/// begins to change about where the one before ends, and there is no line.
const OWN: f32 = 0.4;
/// The first one is for the player and who is next to them: longer sharp.
const OWN_OF_FIRST: f32 = 0.65;
/// In the last one shadows fade to light: only near its end.
const OWN_OF_LAST: f32 = 0.7;
/// How much larger a cascade is than what it has to cover, as a part of its
/// radius: for the filter, and for using it again while the camera moves...
const SLACK: f32 = 0.05;
/// ...as long as it moves no further than this.
const REUSE_SLACK: f32 = 0.02;
/// Cosine of the largest turn of the light (0.1 degrees) for that.
const REUSE_TURN: f32 = 0.999_998_5;
/// Casters with a smaller radius than this many texels are left out of all but
/// the first cascade.
const SMALLEST: f32 = 1.5;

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
        Self::around(center, light_direction, radius, resolution)
    }

    /// Covers a sphere, and what stands between it and the light. What is left out
    /// there would leave holes in shadows that open and close as the camera moves.
    fn around(center: Vec3, light_direction: Vec3, radius: f32, resolution: u32) -> Self {
        let direction = light_direction.normalize_or(Vec3::NEG_Y);
        let up = if direction.y.abs() > 0.99 {
            Vec3::Z
        } else {
            Vec3::Y
        };
        let view = rh::view::look_at_mat4(Vec3::ZERO, direction, up);
        let texel = 2.0 * radius / resolution as f32;
        let center = (view.transform_point3(center) / texel).floor() * texel;
        let before = (CASTER_HEIGHT / direction.y.abs().max(1e-3)).min(FARTHEST_CASTER);
        // The light looks along -Z.
        let (near, far) = (-center.z - radius - before, -center.z + radius);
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

/// One shadow map in a frame.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct Cascade {
    pub view: ShadowView,
    /// Distance from the camera to which it counts; `None` for a single map.
    pub end: Option<f32>,
    /// Whether it has to be drawn in this frame.
    pub draw: bool,
    /// What it covers, and the light it was made for.
    center: Vec3,
    radius: f32,
    direction: Vec3,
}

impl Cascade {
    /// Whether something in this sphere can throw a shadow that is seen.
    pub fn wants(&self, seen: &Frustum, light: &Frustum, center: Vec3, radius: f32) -> bool {
        if !light.touches(center, radius) {
            return false;
        }
        // A single map stays as simple as it was.
        if self.end.is_none() {
            return true;
        }
        // The map may be used for some frames in which the camera moves on.
        let radius = radius + self.radius * SLACK;
        seen.touches_on_the_way(center, radius, self.direction * self.view.depth)
    }

    /// Whether something is so small that it only shows close to the camera.
    pub fn too_small(&self, radius: f32) -> bool {
        radius < SMALLEST * self.view.texel
    }
}

/// Which part of the world each shadow map shows. Remembers those that are not
/// drawn in every frame.
#[derive(Default)]
pub(super) struct Cascades {
    held: Vec<Cascade>,
    frame: u32,
}

impl Cascades {
    /// Call when the contents of the shadow maps are lost or out of date.
    pub fn forget(&mut self) {
        self.held.clear();
    }

    /// The cascades of the next frame. `radius` is for a single one. `far`: the last one is
    /// only for who moves, see [`ShadowQuality::live`].
    pub fn update(
        &mut self,
        camera: &Camera,
        aspect: f32,
        direction: Vec3,
        radius: f32,
        quality: &ShadowQuality,
        far: bool,
    ) -> &[Cascade] {
        self.frame = self.frame.wrapping_add(1);
        let count = quality.maps(far) as usize;
        if count <= 1 {
            self.held = vec![Cascade {
                view: ShadowView::fit(camera, direction, radius, quality.resolution),
                end: None,
                draw: true,
                center: camera.target,
                radius,
                direction,
            }];
            return &self.held;
        }
        self.held.truncate(count);
        let forward = (camera.target - camera.position).normalize_or(Vec3::NEG_Z);
        for i in 0..count {
            let end = cascade_end(quality, i);
            let (ahead, radius) = sphere(camera, aspect, end);
            let center = camera.position + forward * ahead;
            let radius = radius * (1.0 + SLACK);
            let old = self.held.get(i).copied();
            let usable = old.filter(|old| {
                old.end == Some(end)
                    && (old.radius - radius).abs() < 1e-3 * radius
                    && old.direction.dot(direction) > REUSE_TURN
                    && old.center.distance(center) < REUSE_SLACK * radius
            });
            // Only the last one is not drawn in every frame: of four every fourth
            // time, of three every second. Closer by one sees that a shadow lags
            // behind who throws it.
            let due =
                far || i + 1 < count || self.frame.is_multiple_of(1 << count.saturating_sub(2));
            let cascade = match usable {
                Some(old) if quality.reuse && !due => Cascade { draw: false, ..old },
                _ => Cascade {
                    view: ShadowView::around(center, direction, radius, quality.resolution),
                    end: Some(end),
                    draw: true,
                    center,
                    radius,
                    direction,
                },
            };
            match self.held.get_mut(i) {
                Some(slot) => *slot = cascade,
                None => self.held.push(cascade),
            }
        }
        &self.held
    }
}

/// Distance from the camera at which a cascade ends: each reaches the same
/// factor further than the one before.
fn cascade_end(quality: &ShadowQuality, index: usize) -> f32 {
    let last = quality.cascades.saturating_sub(1).max(1);
    let part = index as f32 / last as f32;
    quality.first * (quality.distance / quality.first).powf(part)
}

/// The smallest sphere around everything in view that is at most this far from
/// the camera: how far ahead its middle is, and its radius.
fn sphere(camera: &Camera, aspect: f32, distance: f32) -> (f32, f32) {
    let tan = (camera.fov_y * 0.5).tan() * (1.0 + aspect * aspect).sqrt();
    let (sin, cos) = tan.atan().sin_cos();
    if sin > cos {
        (distance * cos, distance * sin)
    } else {
        (distance * 0.5 / cos, distance * 0.5 / cos)
    }
}

/// See `Cascade` in `shadow.wgsl`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Pod, Zeroable)]
#[repr(C)]
struct CascadeSettings {
    view_projection: Mat4,
    size: [f32; 4],
}

/// See `Cascades` in `shadow.wgsl`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Pod, Zeroable)]
#[repr(C)]
pub(super) struct ShadowSettings {
    numbers: [f32; 4],
    maps: [CascadeSettings; MOST_CASCADES],
}

impl ShadowSettings {
    pub fn new(cascades: &[Cascade], resolution: u32, show: bool, far: bool) -> Self {
        let mut settings = Self {
            numbers: [
                cascades.len() as f32,
                resolution as f32,
                f32::from(u8::from(show)),
                f32::from(u8::from(far)),
            ],
            ..Self::default()
        };
        let last = cascades.len().saturating_sub(1);
        for (i, (slot, cascade)) in settings.maps.iter_mut().zip(cascades).enumerate() {
            let own = match i {
                0 => OWN_OF_FIRST,
                _ if i == last => OWN_OF_LAST,
                _ => OWN,
            };
            let (begin, per_metre) = cascade
                .end
                .map_or((0.0, 0.0), |end| (end * own, 1.0 / (end * (1.0 - own))));
            *slot = CascadeSettings {
                view_projection: cascade.view.view_projection,
                size: [
                    cascade.view.texel,
                    1.0 / cascade.view.depth,
                    begin,
                    per_metre,
                ],
            };
        }
        settings
    }
}

pub(super) struct ShadowMap {
    /// All cascades, for reading.
    pub view: wgpu::TextureView,
    /// Each on its own, for drawing.
    pub layers: Vec<wgpu::TextureView>,
    pub resolution: u32,
    pub bytes: u64,
}

impl ShadowMap {
    /// Whether it is what this quality needs, with that many `maps`.
    pub fn fits(&self, device: &wgpu::Device, quality: &ShadowQuality, maps: u32) -> bool {
        let limit = device.limits().max_texture_dimension_2d;
        self.layers.len() == maps as usize && self.resolution == quality.resolution.min(limit)
    }

    pub fn new(device: &wgpu::Device, quality: &ShadowQuality, maps: u32) -> Self {
        let resolution = quality
            .resolution
            .min(device.limits().max_texture_dimension_2d);
        let texture = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("shadow map"),
            size: wgpu::Extent3d {
                width: resolution,
                height: resolution,
                depth_or_array_layers: maps,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: DEPTH_FORMAT,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
            view_formats: &[],
        });
        let layer = |i| {
            texture.create_view(&wgpu::TextureViewDescriptor {
                label: Some("shadow map"),
                dimension: Some(wgpu::TextureViewDimension::D2),
                base_array_layer: i,
                array_layer_count: Some(1),
                ..Default::default()
            })
        };
        Self {
            view: texture.create_view(&wgpu::TextureViewDescriptor {
                label: Some("shadow maps"),
                dimension: Some(wgpu::TextureViewDimension::D2Array),
                ..Default::default()
            }),
            layers: (0..maps).map(layer).collect(),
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

    const WIDE: f32 = 16.0 / 9.0;

    /// Everything the camera sees up to `distance`, at its edges.
    fn seen(camera: &Camera, distance: f32) -> Vec<Vec3> {
        let forward = (camera.target - camera.position).normalize();
        let right = forward.cross(Vec3::Y).normalize();
        let up = right.cross(forward);
        let tan = (camera.fov_y * 0.5).tan();
        let mut points = vec![camera.position];
        for x in [-1.0, -0.5, 0.0, 0.5, 1.0] {
            for y in [-1.0, 0.0, 1.0] {
                let ray = forward + right * tan * WIDE * x + up * tan * y;
                points.push(camera.position + ray.normalize() * distance);
            }
        }
        points
    }

    #[test]
    fn cascades_cover_what_is_seen_even_when_they_are_used_again() {
        let quality = ShadowQuality::MEDIUM;
        let mut cascades = Cascades::default();
        let mut skipped = 0;
        for step in 0..200 {
            let step = step as f32;
            // Walks, and turns faster and faster.
            let at = Vec3::new(step * 0.1, 3.0, step * 0.05);
            let angle = step * step * 0.0002;
            let camera = Camera::look_at(at, at + Vec3::new(angle.sin(), -0.3, angle.cos()));
            let found = cascades.update(&camera, WIDE, SUN.normalize(), RADIUS, &quality, false);
            assert_eq!(found.len(), 4);
            assert!(found[..3].iter().all(|c| c.draw));
            skipped += found.iter().filter(|c| !c.draw).count();
            for cascade in found {
                let end = cascade.end.unwrap();
                for point in seen(&camera, end) {
                    let p = cascade.view.view_projection.project_point3(point);
                    // The filter reads three texels beyond.
                    let edge = p.x.abs().max(p.y.abs()) + 6.0 / 2048.0;
                    assert!(edge < 1.0 && p.z > 0.0 && p.z < 1.0, "{step} {end}: {p}");
                }
            }
        }
        assert!(skipped > 20 && skipped < 150, "{skipped}");
    }

    #[test]
    fn cascades_move_in_whole_texels_and_keep_their_size() {
        let quality = ShadowQuality {
            reuse: false,
            ..ShadowQuality::MEDIUM
        };
        let mut cascades = Cascades::default();
        let point = Vec3::new(2.0, 0.0, 3.0);
        let mut first: Option<Vec<(glam::Vec2, f32)>> = None;
        for step in 0..40 {
            let step = step as f32;
            let at = Vec3::new(0.013, 0.004, 0.031) * step + Vec3::Y * 3.0;
            let angle = step * 0.01;
            let camera = Camera::look_at(at, at + Vec3::new(angle.sin(), -0.3, angle.cos()));
            let now: Vec<_> = cascades
                .update(&camera, WIDE, SUN.normalize(), RADIUS, &quality, false)
                .iter()
                .map(|c| {
                    let p = c.view.view_projection.project_point3(point);
                    (p.truncate() * 0.5 * 2048.0, c.view.texel)
                })
                .collect();
            let first = first.get_or_insert_with(|| now.clone());
            for ((a, texel), (b, same)) in now.iter().zip(first.iter()) {
                assert_eq!(texel, same);
                let moved = *a - *b;
                assert!((moved - moved.round()).length() < 0.03, "{moved}");
            }
        }
    }

    #[test]
    fn cascades_grow_evenly_to_the_whole_distance() {
        let quality = ShadowQuality::MEDIUM;
        let ends = [0, 1, 2, 3].map(|i| cascade_end(&quality, i));
        assert!((ends[0] - 16.0).abs() < 1e-3 && (ends[3] - 160.0).abs() < 1e-2);
        assert!((ends[1] / ends[0] - ends[3] / ends[2]).abs() < 1e-3);
        // The first one is sharper than the single map.
        let mut cascades = Cascades::default();
        let camera = camera(Vec3::ZERO);
        let first = cascades.update(&camera, WIDE, SUN.normalize(), RADIUS, &quality, false)[0];
        assert!(first.view.texel < fit(&camera).texel);
    }

    #[test]
    fn only_the_last_map_is_not_drawn_in_every_frame() {
        for (quality, every) in [(ShadowQuality::LOW, 2), (ShadowQuality::HIGH, 4)] {
            let mut cascades = Cascades::default();
            let mut drawn = [0; 4];
            for _ in 0..9 {
                let found =
                    cascades.update(&camera(Vec3::ZERO), WIDE, SUN, RADIUS, &quality, false);
                for (count, cascade) in drawn.iter_mut().zip(found) {
                    *count += i32::from(cascade.draw);
                }
            }
            let last = quality.cascades as usize - 1;
            assert!(drawn[..last].iter().all(|n| *n == 9), "{drawn:?}");
            assert!(
                (9 / every..=9 / every + 2).contains(&drawn[last]),
                "{drawn:?}"
            );
        }
    }

    #[test]
    fn a_turning_light_is_never_out_of_date() {
        let mut cascades = Cascades::default();
        let camera = camera(Vec3::ZERO);
        for i in 0..8 {
            let sun = Vec3::new(i as f32 * 0.1, -1.0, 0.3).normalize();
            let found = cascades.update(&camera, WIDE, sun, RADIUS, &ShadowQuality::HIGH, false);
            assert!(found.iter().all(|c| c.draw));
        }
        cascades.forget();
        let sun = Vec3::new(0.7, -1.0, 0.3).normalize();
        let found = cascades.update(&camera, WIDE, sun, RADIUS, &ShadowQuality::HIGH, false);
        assert!(found.iter().all(|c| c.draw), "nothing to use again");
    }

    #[test]
    fn a_cascade_changes_into_the_next_without_a_line() {
        for quality in [
            ShadowQuality::LOW,
            ShadowQuality::MEDIUM,
            ShadowQuality::HIGH,
        ] {
            let mut cascades = Cascades::default();
            let found = cascades.update(&camera(Vec3::ZERO), WIDE, SUN, RADIUS, &quality, false);
            let settings = ShadowSettings::new(found, quality.resolution, false, false);
            for (map, cascade) in settings.maps.iter().zip(found) {
                let ([.., begin, per_metre], end) = (map.size, cascade.end.unwrap());
                assert!((begin + 1.0 / per_metre - end).abs() < 1e-2);
                assert!(end - begin > 0.25 * end, "{begin} {end}");
            }
        }
    }

    #[test]
    fn a_low_sun_reaches_far_away_casters() {
        let camera = camera(Vec3::ZERO);
        // About as at seven in the morning; the clock tower of the town is 20 m high.
        for degrees in [10.0_f32, 15.0, 40.0, 90.0] {
            let (sin, cos) = degrees.to_radians().sin_cos();
            let sun = Vec3::new(-cos, -sin, 0.0);
            let mut cascades = Cascades::default();
            let first = cascades.update(&camera, WIDE, sun, RADIUS, &ShadowQuality::HIGH, false)[0];
            // The top of something whose shadow ends at the feet of the player.
            let top = -sun * 20.0 / sin;
            let at = first.view.view_projection.project_point3(top);
            assert!(at.z > 0.0 && at.z < 1.0, "{degrees}: {at}");
            let light = Frustum::new(first.view.view_projection);
            let seen = Frustum::new(camera.view_projection(WIDE));
            assert!(first.wants(&seen, &light, top, 0.1), "{degrees}");
        }
    }

    #[test]
    fn a_cascade_draws_only_what_can_be_seen() {
        let mut cascades = Cascades::default();
        // Looks along +Z.
        let camera = camera(Vec3::ZERO);
        let sun = Vec3::new(0.0, -1.0, 1.0).normalize();
        let last = cascades.update(&camera, WIDE, sun, RADIUS, &ShadowQuality::MEDIUM, false)[3];
        let seen = Frustum::new(camera.view_projection(WIDE));
        let light = Frustum::new(last.view.view_projection);
        let wants = |at: Vec3| last.wants(&seen, &light, at, 2.0);
        assert!(wants(Vec3::new(0.0, 0.0, 50.0)));
        assert!(wants(Vec3::new(0.0, 15.0, -25.0)), "its shadow falls ahead");
        assert!(!wants(Vec3::new(0.0, 0.0, 400.0)), "beyond the shadows");
        assert!(last.too_small(0.1) && !last.too_small(1.0));
        // Away from the view.
        let sun = Vec3::new(-1.0, -1.0, 0.0).normalize();
        let last = cascades.update(&camera, WIDE, sun, RADIUS, &ShadowQuality::MEDIUM, false)[3];
        let light = Frustum::new(last.view.view_projection);
        assert!(!last.wants(&seen, &light, Vec3::new(-90.0, 0.0, 0.0), 2.0));
        assert!(last.wants(&seen, &light, Vec3::new(90.0, 0.0, 0.0), 2.0));
    }
}
