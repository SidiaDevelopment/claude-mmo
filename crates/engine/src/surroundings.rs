//! How much of the sky a place sees and what the sun throws back onto it, worked
//! out from the shape of the world while the game runs. `LIGHTS.md` describes how
//! to use it, `render/surroundings.rs` how it is calculated.

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;

use glam::{Mat4, Vec3};

use crate::{Color, Mesh};

/// How well ambient light follows the shape of the
/// [`Surroundings`]. Set it with
/// [`Context::set_lighting`](crate::Context::set_lighting).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Lighting {
    /// Only how much of the sky is hidden, in coarse steps of a metre.
    Low,
    /// Finer, and what the sun lights throws its light on.
    #[default]
    Medium,
    /// The same with smaller steps and more rays.
    High,
}

impl Lighting {
    /// Side of a cell in metres, unless the place is too large for it.
    pub(crate) fn cell(self) -> f32 {
        match self {
            Self::Low => 1.0,
            Self::Medium => 0.6,
            Self::High => 0.5,
        }
    }

    /// Directions in which each cell looks for the sky.
    pub(crate) fn sky_rays(self) -> u32 {
        match self {
            Self::Low => 24,
            Self::Medium => 48,
            Self::High => 80,
        }
    }

    /// Directions from which it gathers what the sun lights; 0 is without that.
    pub(crate) fn sun_rays(self) -> u32 {
        match self {
            Self::Low => 0,
            Self::Medium => 64,
            Self::High => 128,
        }
    }
}

/// Factors on the light of a scene, for the weather. Set them with
/// [`Context::set_light_levels`](crate::Context::set_light_levels), in every
/// frame if they change: nothing has to be calculated anew.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LightLevels {
    /// On the sun or the moon, its highlights and what surfaces throw back of it.
    pub sun: f32,
    /// On the light of the sky and on what is reflected of it. Not on how the sky
    /// itself looks.
    pub sky: f32,
    /// Light that comes from the whole sky in addition: a flash of lightning. It
    /// does not get to where the sky is not seen.
    pub flash: Color,
}

impl Default for LightLevels {
    fn default() -> Self {
        Self {
            sun: 1.0,
            sky: 1.0,
            flash: Color::BLACK,
        }
    }
}

impl LightLevels {
    /// Without impossible numbers.
    pub(crate) fn checked(self) -> Self {
        let number = |n: f32| {
            if n.is_finite() {
                n.clamp(0.0, 1000.0)
            } else {
                0.0
            }
        };
        let Color { r, g, b, .. } = self.flash;
        Self {
            sun: number(self.sun),
            sky: number(self.sky),
            flash: Color::linear(number(r), number(g), number(b)),
        }
    }
}

/// What the light of the [`Surroundings`] was last worked out with. All zero without
/// any.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct SurroundingsStats {
    /// Along x, y (up) and z.
    pub cells: [u32; 3],
    /// Side of a cell in metres.
    pub cell: f32,
    /// Memory on the graphics device, without the meshes.
    pub bytes: u64,
}

/// Everything of a place that hides the sky and does not move, for
/// [`Context::set_surroundings`](crate::Context::set_surroundings). Cloning is
/// cheap. It does nothing by itself: the first frame that uses it calculates what
/// is needed, on the graphics device.
#[derive(Debug, Clone)]
pub struct Surroundings(Arc<Place>);

#[derive(Debug)]
struct Place {
    id: u64,
    low: Vec3,
    high: Vec3,
    things: Vec<(Mesh, Mat4, Color)>,
}

impl Surroundings {
    /// `low` and `high`: the corners of the space in which light is calculated;
    /// outside of it everything sees the whole sky. It should begin below the
    /// ground and end above the roofs. `things`: what is in it, as it would be
    /// given to [`Context::draw`](crate::Context::draw). Meshes with a skeleton
    /// are left out.
    pub fn new(
        low: Vec3,
        high: Vec3,
        things: impl IntoIterator<Item = (Mesh, Mat4, Color)>,
    ) -> Self {
        static NEXT_ID: AtomicU64 = AtomicU64::new(1);
        let usable = low.is_finite() && high.is_finite();
        let (low, high) = if usable {
            (low.min(high), low.max(high).max(low.min(high) + 1.0))
        } else {
            (Vec3::ZERO, Vec3::ONE)
        };
        Self(Arc::new(Place {
            id: NEXT_ID.fetch_add(1, Ordering::Relaxed),
            low,
            high,
            things: things.into_iter().collect(),
        }))
    }

    pub(crate) fn id(&self) -> u64 {
        self.0.id
    }

    pub(crate) fn corners(&self) -> (Vec3, Vec3) {
        (self.0.low, self.0.high)
    }

    pub(crate) fn things(&self) -> &[(Mesh, Mat4, Color)] {
        &self.0.things
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn impossible_levels_are_corrected() {
        let odd = LightLevels {
            sun: f32::NAN,
            sky: -3.0,
            flash: Color::linear(f32::INFINITY, 2.0, -1.0),
        };
        let odd = odd.checked();
        assert_eq!((odd.sun, odd.sky), (0.0, 0.0));
        assert_eq!(odd.flash, Color::linear(0.0, 2.0, 0.0));
        assert_eq!(LightLevels::default().checked(), LightLevels::default());
    }

    #[test]
    fn corners_are_put_in_order() {
        let place = |low, high| Surroundings::new(low, high, []).corners();
        assert_eq!(place(Vec3::ONE, -Vec3::ONE), (-Vec3::ONE, Vec3::ONE));
        let (low, high) = place(Vec3::NAN, Vec3::ONE);
        assert!(low.is_finite() && (high - low).min_element() >= 1.0);
    }
}
