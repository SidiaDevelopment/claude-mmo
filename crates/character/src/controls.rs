//! What keys and the mouse mean for a character and its camera.

use engine::Vec2;

/// Radians of camera turn per mouse count.
pub const ORBIT_SPEED: f32 = 0.005;

/// The keys for walking: which of them are held.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Held {
    pub forward: bool,
    pub back: bool,
    pub left: bool,
    pub right: bool,
}

impl Held {
    /// Wanted movement: (to the right, forward), length up to 1.
    pub fn movement(self) -> Vec2 {
        Vec2::new(
            f32::from(self.right) - f32::from(self.left),
            f32::from(self.forward) - f32::from(self.back),
        )
        .clamp_length_max(1.0)
    }
}
