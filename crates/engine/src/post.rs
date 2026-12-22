//! What happens to the finished picture.

/// Very bright light spreads into its surroundings, as in a camera and in the
/// eye: lamps, fire and magic seem to glow. Set it with
/// [`Context::set_bloom`](crate::Context::set_bloom); `crates/engine/POST.md`
/// has advice.
///
/// Only what is about as bright as `threshold` glows. Surfaces with
/// [`Vertex::glow`](crate::Vertex::glow) are as bright as white paper unless
/// [`Context::set_emissive_strength`](crate::Context::set_emissive_strength)
/// makes them brighter.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Bloom {
    /// Part of the bright light that is spread: 0.2 is a hint, 0.5 is a lot.
    pub intensity: f32,
    /// Light as bright as this is spread, and nothing below half of it. 1.5 is
    /// about white paper in the sun, a bright sky 2, after the exposure. With 0 everything is
    /// spread, which looks like a dirty lens; then use a small intensity.
    pub threshold: f32,
    /// How far, from 0 to 1. It is a part of the picture, not a distance in the
    /// world, and does not depend on the resolution.
    pub radius: f32,
}

impl Default for Bloom {
    fn default() -> Self {
        Self {
            intensity: 0.2,
            threshold: 4.0,
            radius: 0.7,
        }
    }
}

impl Bloom {
    /// Without impossible numbers. `None` if nothing of it would be seen.
    pub(crate) fn checked(self) -> Option<Self> {
        let Self {
            intensity,
            threshold,
            radius,
        } = self;
        let finite = [intensity, threshold, radius].iter().all(|n| n.is_finite());
        (finite && intensity > 0.0).then(|| Self {
            intensity: intensity.min(4.0),
            threshold: threshold.max(0.0),
            radius: radius.clamp(0.0, 1.0),
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct PostSettings {
    pub bloom: Option<Bloom>,
    /// Factor on the light of glowing surfaces.
    pub emissive: f32,
}

impl Default for PostSettings {
    fn default() -> Self {
        Self {
            bloom: None,
            emissive: 1.0,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn impossible_bloom_is_none() {
        let with = |intensity, radius| Bloom {
            intensity,
            radius,
            ..Bloom::default()
        };
        assert_eq!(Bloom::default().checked(), Some(Bloom::default()));
        assert_eq!(with(0.0, 0.5).checked(), None);
        assert_eq!(with(f32::NAN, 0.5).checked(), None);
        assert_eq!(with(0.1, f32::INFINITY).checked(), None);
        assert_eq!(with(0.1, 7.0).checked(), Some(with(0.1, 1.0)));
    }
}
