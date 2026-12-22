use glam::camera::rh;
use glam::{Mat4, Vec2, Vec3, Vec4Swizzles};

/// Perspective camera. The game places it freely each frame with
/// [`Context::set_camera`](crate::Context::set_camera).
///
/// World space is right-handed, Y up, in metres.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Camera {
    pub position: Vec3,
    /// The point looked at. Must differ from `position`, and the view
    /// direction must not be parallel to `up`.
    pub target: Vec3,
    pub up: Vec3,
    /// Vertical field of view in radians.
    pub fov_y: f32,
    pub near: f32,
    pub far: f32,
}

impl Default for Camera {
    fn default() -> Self {
        Self::look_at(Vec3::new(0.0, 5.0, 10.0), Vec3::ZERO)
    }
}

/// Where a world position appears on screen. Positions are in UI points,
/// origin top left (the same units egui and [`Input`](crate::Input) use).
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Projected {
    /// Inside the window.
    Visible(Vec2),
    /// In front of the camera but outside the window (or beyond the far plane).
    OffScreen(Vec2),
    /// Behind the camera (or closer than the near plane): there is no
    /// meaningful screen position.
    BehindCamera,
}

impl Projected {
    /// The position if it is inside the window. The usual choice for labels.
    pub fn visible(self) -> Option<Vec2> {
        match self {
            Self::Visible(p) => Some(p),
            _ => None,
        }
    }
}

/// A half line in world space. `direction` has length 1.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Ray {
    pub origin: Vec3,
    pub direction: Vec3,
}

impl Ray {
    pub fn at(&self, distance: f32) -> Vec3 {
        self.origin + self.direction * distance
    }

    /// Distance along the ray to a plane, or `None` if the ray is parallel to
    /// it or points away from it.
    pub fn intersect_plane(&self, point_on_plane: Vec3, normal: Vec3) -> Option<f32> {
        let facing = self.direction.dot(normal);
        if facing.abs() < 1e-6 {
            return None;
        }
        let distance = (point_on_plane - self.origin).dot(normal) / facing;
        (distance.is_finite() && distance >= 0.0).then_some(distance)
    }

    /// The point where the ray meets the horizontal plane at height `y`.
    pub fn intersect_ground(&self, y: f32) -> Option<Vec3> {
        self.intersect_plane(Vec3::new(0.0, y, 0.0), Vec3::Y)
            .map(|d| self.at(d))
    }

    /// Distance to the first hit of a sphere, 0 if the ray starts inside it.
    pub fn intersect_sphere(&self, center: Vec3, radius: f32) -> Option<f32> {
        let to_center = center - self.origin;
        let along = to_center.dot(self.direction);
        let closest_sq = to_center.length_squared() - along * along;
        let half_chord_sq = radius * radius - closest_sq;
        if half_chord_sq < 0.0 {
            return None;
        }
        let half_chord = half_chord_sq.sqrt();
        (along + half_chord >= 0.0).then(|| (along - half_chord).max(0.0))
    }
}

impl Camera {
    /// 60 degree vertical field of view, near 0.1 m, far 1000 m, Y up.
    pub fn look_at(position: Vec3, target: Vec3) -> Self {
        Self {
            position,
            target,
            up: Vec3::Y,
            fov_y: 60f32.to_radians(),
            near: 0.1,
            far: 1000.0,
        }
    }

    pub fn view(&self) -> Mat4 {
        rh::view::look_at_mat4(self.position, self.target, self.up)
    }

    /// Projection with depth 0 (near) to 1 (far). `aspect` is width / height.
    pub fn projection(&self, aspect: f32) -> Mat4 {
        rh::proj::directx::perspective(self.fov_y, aspect, self.near, self.far)
    }

    pub fn view_projection(&self, aspect: f32) -> Mat4 {
        self.projection(aspect) * self.view()
    }

    /// Projects a world position into a viewport of the given size.
    pub fn world_to_screen(&self, world: Vec3, viewport: Vec2) -> Projected {
        let clip = self.view_projection(viewport.x / viewport.y) * world.extend(1.0);
        // clip.w is the distance along the view direction.
        if clip.w.is_nan() || clip.w < self.near {
            return Projected::BehindCamera;
        }
        let ndc = clip.xyz() / clip.w;
        let screen = Vec2::new(ndc.x + 1.0, 1.0 - ndc.y) * 0.5 * viewport;
        let inside = ndc.x.abs() <= 1.0 && ndc.y.abs() <= 1.0 && ndc.z <= 1.0;
        if inside {
            Projected::Visible(screen)
        } else {
            Projected::OffScreen(screen)
        }
    }

    /// The ray from the camera through a screen position.
    pub fn screen_to_ray(&self, screen: Vec2, viewport: Vec2) -> Ray {
        let ndc = screen / viewport * 2.0 - 1.0;
        let tan = (self.fov_y * 0.5).tan();
        let aspect = viewport.x / viewport.y;
        // Built from the camera axes rather than an inverted matrix, which
        // loses precision with a far plane this much larger than the near one.
        let forward = (self.target - self.position).normalize_or(Vec3::NEG_Z);
        let right = forward.cross(self.up).normalize_or(Vec3::X);
        let up = right.cross(forward);
        let direction = forward + right * (ndc.x * tan * aspect) - up * (ndc.y * tan);
        Ray {
            origin: self.position,
            direction: direction.normalize(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const VIEWPORT: Vec2 = Vec2::new(1280.0, 720.0);

    fn camera() -> Camera {
        Camera::look_at(Vec3::new(3.0, 6.0, 9.0), Vec3::new(0.5, 1.0, -2.0))
    }

    #[test]
    fn target_is_in_the_center() {
        let p = camera().world_to_screen(camera().target, VIEWPORT);
        let p = p.visible().unwrap();
        assert!((p - VIEWPORT * 0.5).length() < 0.01, "{p}");
    }

    #[test]
    fn screen_axes_point_right_and_down() {
        let cam = Camera::look_at(Vec3::new(0.0, 0.0, 10.0), Vec3::ZERO);
        let right = cam.world_to_screen(Vec3::X, VIEWPORT).visible().unwrap();
        let up = cam.world_to_screen(Vec3::Y, VIEWPORT).visible().unwrap();
        assert!(right.x > 640.0 && (right.y - 360.0).abs() < 0.01);
        assert!(up.y < 360.0 && (up.x - 640.0).abs() < 0.01);
        // One metre covers the same number of pixels both ways: no stretching.
        assert!(((right.x - 640.0) - (360.0 - up.y)).abs() < 0.01);
    }

    #[test]
    fn projection_round_trips_through_the_ray() {
        let cam = camera();
        for viewport in [VIEWPORT, Vec2::new(500.0, 900.0)] {
            for screen in [
                Vec2::ZERO,
                Vec2::new(17.0, 300.0),
                viewport * 0.5,
                viewport - 1.0,
            ] {
                let ray = cam.screen_to_ray(screen, viewport);
                assert!((ray.direction.length() - 1.0).abs() < 1e-5);
                for distance in [0.5, 10.0, 200.0] {
                    let back = cam.world_to_screen(ray.at(distance), viewport);
                    let (Projected::Visible(back) | Projected::OffScreen(back)) = back else {
                        panic!("point in front of the camera reported as behind");
                    };
                    assert!((back - screen).length() < 0.1, "{screen} -> {back}");
                }
            }
        }
    }

    #[test]
    fn world_to_screen_to_ground_round_trip() {
        let cam = camera();
        let world = Vec3::new(-1.5, 0.0, 0.7);
        let screen = cam.world_to_screen(world, VIEWPORT).visible().unwrap();
        let hit = cam
            .screen_to_ray(screen, VIEWPORT)
            .intersect_ground(0.0)
            .unwrap();
        assert!((hit - world).length() < 1e-2, "{hit}");
    }

    #[test]
    fn behind_and_off_screen_are_distinguished() {
        let cam = Camera::look_at(Vec3::ZERO, Vec3::NEG_Z);
        let project = |p| cam.world_to_screen(p, VIEWPORT);
        assert_eq!(project(Vec3::Z), Projected::BehindCamera);
        assert_eq!(project(Vec3::ZERO), Projected::BehindCamera);
        assert_eq!(project(Vec3::new(50.0, 0.0, 0.0)), Projected::BehindCamera);
        assert_eq!(project(Vec3::splat(f32::NAN)), Projected::BehindCamera);
        assert!(matches!(
            project(Vec3::new(50.0, 0.0, -1.0)),
            Projected::OffScreen(p) if p.x > VIEWPORT.x
        ));
        assert!(matches!(
            project(Vec3::new(0.0, 0.0, -2000.0)),
            Projected::OffScreen(_)
        ));
    }

    #[test]
    fn ray_plane() {
        let down = Ray {
            origin: Vec3::new(1.0, 5.0, 2.0),
            direction: Vec3::NEG_Y,
        };
        assert_eq!(down.intersect_ground(0.0), Some(Vec3::new(1.0, 0.0, 2.0)));
        assert_eq!(down.intersect_ground(6.0), None, "plane is behind the ray");
        let level = Ray {
            direction: Vec3::X,
            ..down
        };
        assert_eq!(level.intersect_ground(0.0), None, "parallel");
        assert_eq!(
            level.intersect_plane(Vec3::new(4.0, 0.0, 0.0), Vec3::NEG_X),
            Some(3.0)
        );
    }

    #[test]
    fn ray_sphere() {
        let ray = Ray {
            origin: Vec3::ZERO,
            direction: Vec3::X,
        };
        assert_eq!(ray.intersect_sphere(Vec3::X * 5.0, 1.0), Some(4.0));
        assert_eq!(ray.intersect_sphere(Vec3::X * -5.0, 1.0), None);
        assert_eq!(ray.intersect_sphere(Vec3::new(5.0, 2.0, 0.0), 1.0), None);
        assert_eq!(ray.intersect_sphere(Vec3::ZERO, 1.0), Some(0.0));
    }
}
