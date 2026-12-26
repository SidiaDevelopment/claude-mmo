//! What a playing effect does to the camera.

use std::ops::{Add, AddAssign, Mul};

use engine::{Camera, Quat, Vec3};

/// How the camera is moved and turned in this frame. Apply it to the camera
/// that is drawn with, not to the one that the game keeps:
/// `ctx.set_camera(shake.apply(camera))`.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Shake {
    /// Metres, along the axes of the world.
    pub offset: Vec3,
    /// Radians: nodding (x), turning to the side (y) and rolling (z).
    pub turn: Vec3,
}

impl Shake {
    pub const NONE: Self = Self {
        offset: Vec3::ZERO,
        turn: Vec3::ZERO,
    };

    pub fn is_none(&self) -> bool {
        *self == Self::NONE
    }

    /// The camera, moved and turned.
    pub fn apply(&self, camera: Camera) -> Camera {
        if self.is_none() || !self.offset.is_finite() || !self.turn.is_finite() {
            return camera;
        }
        let forward = camera.target - camera.position;
        let Some(ahead) = forward.try_normalize() else {
            return camera;
        };
        let Some(right) = ahead.cross(camera.up).try_normalize() else {
            return camera;
        };
        let up = right.cross(ahead);
        let turn = Quat::from_axis_angle(up, self.turn.y)
            * Quat::from_axis_angle(right, self.turn.x)
            * Quat::from_axis_angle(ahead, self.turn.z);
        let position = camera.position + self.offset;
        Camera {
            position,
            target: position + turn * forward,
            up: turn * up,
            ..camera
        }
    }
}

impl Add for Shake {
    type Output = Shake;
    fn add(self, other: Shake) -> Shake {
        Shake {
            offset: self.offset + other.offset,
            turn: self.turn + other.turn,
        }
    }
}

impl AddAssign for Shake {
    fn add_assign(&mut self, other: Shake) {
        *self = *self + other;
    }
}

impl Mul<f32> for Shake {
    type Output = Shake;
    fn mul(self, factor: f32) -> Shake {
        Shake {
            offset: self.offset * factor,
            turn: self.turn * factor,
        }
    }
}

/// Three numbers from -1 to 1 that wander smoothly, about once for each whole
/// number of `at`. The same `at` and `seed` always give the same.
pub(crate) fn wander(at: f64, seed: u32) -> Vec3 {
    Vec3::new(
        noise(at, seed),
        noise(at * 1.13 + 7.0, seed ^ 0x9e37_79b9),
        noise(at * 0.89 + 13.0, seed ^ 0x85eb_ca6b),
    )
}

/// -1 to 1, smooth, another random value at each whole number.
fn noise(at: f64, seed: u32) -> f32 {
    let value = |step: i64| {
        // The last steps of `splitmix64`.
        let mut n = (step as u64).wrapping_add(u64::from(seed).wrapping_mul(0x9e37_79b9_7f4a_7c15));
        n = (n ^ (n >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        n = (n ^ (n >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        ((n ^ (n >> 31)) >> 40) as f32 / 8_388_607.5 - 1.0
    };
    if !at.is_finite() {
        return 0.0;
    }
    let step = at.floor();
    let part = (at - step) as f32;
    let part = part * part * (3.0 - 2.0 * part);
    let (from, to) = (value(step as i64), value(step as i64 + 1));
    from + (to - from) * part
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_same_time_shakes_the_same_way() {
        assert_eq!(wander(3.7, 5), wander(3.7, 5));
        assert_ne!(wander(3.7, 5), wander(3.7, 6));
        for step in 0..200 {
            let v = wander(f64::from(step) * 0.173, 9);
            assert!(v.abs().max_element() <= 1.0);
        }
        assert_eq!(wander(f64::NAN, 1), Vec3::ZERO);
    }

    #[test]
    fn a_shaken_camera_is_moved_and_looks_elsewhere() {
        let camera = Camera::look_at(Vec3::new(0.0, 2.0, 10.0), Vec3::ZERO);
        assert_eq!(Shake::NONE.apply(camera), camera);
        let shake = Shake {
            offset: Vec3::new(0.1, 0.0, 0.0),
            turn: Vec3::new(0.0, 0.02, 0.0),
        };
        let shaken = shake.apply(camera);
        assert_eq!(shaken.position, camera.position + shake.offset);
        let before = (camera.target - camera.position).normalize();
        let after = (shaken.target - shaken.position).normalize();
        assert!((before.angle_between(after) - 0.02).abs() < 1e-4);
        // The distance to what it looks at stays.
        let far = |c: Camera| (c.target - c.position).length();
        assert!((far(shaken) - far(camera)).abs() < 1e-4);
    }
}
