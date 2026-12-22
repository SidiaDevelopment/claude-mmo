//! Third-person camera that orbits the player.

use std::ops::RangeInclusive;

use engine::{Camera, Ray, Vec2, Vec3};
use gamedata::Obstacle;

use super::raycast;

const MIN_DISTANCE: f32 = 3.0;
const MAX_DISTANCE: f32 = 25.0;
/// Height above the ground from almost level to almost straight down.
const PITCH: (f32, f32) = (0.05, 1.45);
/// Space kept between the camera and what blocks its view.
const CLEARANCE: f32 = 0.35;

/// What the player can choose about the view.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CameraOptions {
    /// The camera looks at the point this many metres above the character's
    /// feet and turns around it: it is the middle of the picture from every
    /// side.
    pub height: f32,
    /// Vertical field of view in degrees.
    pub fov: f32,
}

impl CameraOptions {
    pub const HEIGHT: RangeInclusive<f32> = 0.0..=4.0;
    pub const FOV: RangeInclusive<f32> = 40.0..=100.0;
}

impl Default for CameraOptions {
    fn default() -> Self {
        Self {
            height: 1.5,
            fov: 60.0,
        }
    }
}

pub struct OrbitCamera {
    /// Horizontal direction the camera looks in, in the protocol's yaw
    /// convention: 0 looks along +Z.
    pub yaw: f32,
    /// How far the camera looks down, radians.
    pub pitch: f32,
    pub distance: f32,
    /// Point looked at, from the character, and angle by which the view is
    /// turned to the right of `yaw`; both to make room for windows.
    off: Vec3,
    aside: f32,
    /// Shorter than `distance` while an obstacle is in the way.
    actual: f32,
}

impl OrbitCamera {
    pub fn new(yaw: f32) -> Self {
        Self {
            yaw,
            // High enough to see a monster close in front of the character.
            pitch: 0.78,
            distance: 10.0,
            off: Vec3::ZERO,
            aside: 0.0,
            actual: 10.0,
        }
    }

    pub fn set(&mut self, yaw: f32, pitch: Option<f32>, distance: Option<f32>) {
        self.yaw = yaw;
        self.pitch = pitch.unwrap_or(self.pitch).clamp(PITCH.0, PITCH.1);
        let wanted = distance.unwrap_or(self.distance);
        self.distance = wanted.clamp(MIN_DISTANCE, MAX_DISTANCE);
    }

    /// `orbit`: mouse movement right and down as angles. Right turns the view
    /// to the right, down tilts it down. `scroll`: positive zooms in.
    pub fn control(&mut self, orbit: Vec2, scroll: f32) {
        self.yaw = (self.yaw - orbit.x).rem_euclid(std::f32::consts::TAU);
        self.pitch = (self.pitch + orbit.y).clamp(PITCH.0, PITCH.1);
        self.distance = (self.distance * 0.88f32.powf(scroll)).clamp(MIN_DISTANCE, MAX_DISTANCE);
    }

    /// World direction (x, z) of a movement given as (right, forward).
    pub fn to_world(&self, movement: Vec2) -> [f32; 2] {
        let (sin, cos) = self.yaw.sin_cos();
        // Facing +Z with Y up, right is -X.
        [
            sin * movement.y - cos * movement.x,
            cos * movement.y + sin * movement.x,
        ]
    }

    /// Moves the picture to the left by the angle `aside`, and its centre from
    /// the character by `off`. Movement keys and turning are not affected.
    pub fn make_room(&mut self, off: Vec3, aside: f32, dt: f32) {
        let part = 1.0 - (-8.0 * dt).exp();
        self.off += (off - self.off) * part;
        self.aside += (aside - self.aside) * part;
    }

    /// The camera for a character standing at `feet`.
    pub fn place(
        &mut self,
        feet: Vec3,
        options: &CameraOptions,
        obstacles: &[Obstacle],
        dt: f32,
    ) -> Camera {
        let target = feet + self.off + Vec3::Y * options.height;
        let (sin, cos) = self.yaw.sin_cos();
        let level = self.pitch.cos();
        let back = Vec3::new(-sin * level, self.pitch.sin(), -cos * level);
        let ray = Ray {
            origin: target,
            direction: back,
        };
        let free = raycast::first_obstacle(&ray, obstacles)
            .map_or(f32::INFINITY, |d| (d - CLEARANCE).max(0.6));
        let wanted = self.distance.min(free);
        // Closer at once, so nothing is ever seen from inside; back smoothly.
        self.actual = if wanted < self.actual {
            let zooming = self.actual <= free;
            if zooming {
                approach(self.actual, wanted, dt)
            } else {
                wanted
            }
        } else {
            approach(self.actual, wanted, dt)
        };
        let position = target + back * self.actual;
        let (sin, cos) = (self.yaw - self.aside).sin_cos();
        let ahead = Vec3::new(sin * level, -self.pitch.sin(), cos * level);
        Camera {
            fov_y: options.fov.to_radians(),
            ..Camera::look_at(position, position + ahead * self.actual)
        }
    }
}

fn approach(from: f32, to: f32, dt: f32) -> f32 {
    from + (to - from) * (1.0 - (-14.0 * dt).exp())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::f32::consts::FRAC_PI_2;

    fn close(a: [f32; 2], b: [f32; 2]) -> bool {
        (a[0] - b[0]).abs() < 1e-5 && (a[1] - b[1]).abs() < 1e-5
    }

    #[test]
    fn movement_follows_the_view() {
        let forward = Vec2::new(0.0, 1.0);
        let right = Vec2::new(1.0, 0.0);
        let mut camera = OrbitCamera::new(0.0);
        assert!(close(camera.to_world(forward), [0.0, 1.0]));
        assert!(close(camera.to_world(right), [-1.0, 0.0]));
        camera.yaw = FRAC_PI_2;
        assert!(close(camera.to_world(forward), [1.0, 0.0]));
        assert!(close(camera.to_world(right), [0.0, 1.0]));
    }

    #[test]
    fn right_on_the_keyboard_is_right_on_the_screen() {
        for yaw in [0.0, 1.0, 2.5, 4.0] {
            let mut orbit = OrbitCamera::new(yaw);
            let camera = orbit.place(Vec3::ZERO, &CameraOptions::default(), &[], 1.0);
            let [x, z] = orbit.to_world(Vec2::new(1.0, 0.0));
            let size = Vec2::new(800.0, 600.0);
            let here = camera.world_to_screen(Vec3::ZERO, size).visible().unwrap();
            let there = camera.world_to_screen(Vec3::new(x, 0.0, z), size);
            assert!(there.visible().unwrap().x > here.x + 10.0);
        }
    }

    #[test]
    fn the_chosen_height_stays_in_the_middle() {
        let size = Vec2::new(1280.0, 720.0);
        let feet = Vec3::new(12.0, 0.0, -7.0);
        for yaw in [0.0, 2.0, 5.0] {
            for pitch in [PITCH.0, 0.4, 0.78, 1.2, PITCH.1] {
                for distance in [MIN_DISTANCE, 10.0, MAX_DISTANCE] {
                    for (height, fov) in [(0.0, 40.0), (1.5, 60.0), (4.0, 100.0)] {
                        let mut orbit = OrbitCamera::new(0.0);
                        orbit.set(yaw, Some(pitch), Some(distance));
                        let options = CameraOptions { height, fov };
                        let camera = orbit.place(feet, &options, &[], 1.0);
                        let target = feet + Vec3::Y * height;
                        let at = camera.world_to_screen(target, size).visible().unwrap();
                        let off = (at - size * 0.5).length();
                        assert!(off < 0.5, "{yaw} {pitch} {distance} {height}: {at}");
                    }
                }
            }
        }
    }

    #[test]
    fn room_for_windows_is_made_at_the_right() {
        let size = Vec2::new(1280.0, 720.0);
        for yaw in [0.0, 2.0, 5.0] {
            let mut orbit = OrbitCamera::new(yaw);
            orbit.make_room(Vec3::ZERO, 0.35, 10.0);
            let camera = orbit.place(Vec3::ZERO, &CameraOptions::default(), &[], 1.0);
            let at = camera.world_to_screen(Vec3::Y, size).visible().unwrap();
            assert!((150.0..500.0).contains(&at.x), "{at}");
        }
    }

    #[test]
    fn camera_is_behind_the_view_direction_and_above_ground() {
        let mut orbit = OrbitCamera::new(0.0);
        orbit.control(Vec2::new(0.0, -9.0), 0.0);
        let camera = orbit.place(Vec3::ZERO, &CameraOptions::default(), &[], 1.0);
        assert!(camera.position.z < 0.0 && camera.position.y > 0.0);
    }

    #[test]
    fn a_monster_close_in_front_is_seen_over_the_head() {
        let camera = OrbitCamera::new(0.0).place(Vec3::ZERO, &CameraOptions::default(), &[], 1.0);
        let head = Vec3::Y * 1.9;
        let to = head - camera.position;
        // Where the line of sight over the head is 2 m farther on.
        let height = head.y + to.y / to.z * 2.0;
        assert!(height < 0.2, "{height}");
    }

    #[test]
    fn an_obstacle_behind_pulls_the_camera_in() {
        let wall = Obstacle::Box {
            center: [0.0, -4.0],
            half_extents: [5.0, 1.0],
            height: 10.0,
        };
        let mut orbit = OrbitCamera::new(0.0);
        let camera = orbit.place(Vec3::ZERO, &CameraOptions::default(), &[wall], 0.016);
        assert!(camera.position.z > -3.0, "{}", camera.position);
        for _ in 0..200 {
            orbit.place(Vec3::ZERO, &CameraOptions::default(), &[], 0.016);
        }
        assert!((orbit.actual - orbit.distance).abs() < 0.01);
    }

    #[test]
    fn a_wider_field_of_view_shows_more() {
        let size = Vec2::new(1280.0, 720.0);
        let from_middle = |fov| {
            let options = CameraOptions { height: 0.0, fov };
            let camera = OrbitCamera::new(0.0).place(Vec3::ZERO, &options, &[], 1.0);
            let at = camera.world_to_screen(Vec3::X, size).visible().unwrap();
            (at.x - 640.0).abs()
        };
        assert!(from_middle(40.0) > from_middle(60.0));
        assert!(from_middle(60.0) > from_middle(100.0));
    }

    #[test]
    fn zoom_is_limited() {
        let mut orbit = OrbitCamera::new(0.0);
        orbit.control(Vec2::ZERO, 100.0);
        assert_eq!(orbit.distance, MIN_DISTANCE);
        orbit.control(Vec2::ZERO, -100.0);
        assert_eq!(orbit.distance, MAX_DISTANCE);
    }
}
