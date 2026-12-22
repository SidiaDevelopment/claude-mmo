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

/// How dark tones look at night: eyes hardly see colours then. It only does
/// something while there is a [`Night`](crate::Night), as much as it is dark, and
/// not to what a lamp lights. Set it with
/// [`Context::set_night_look`](crate::Context::set_night_look).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct NightLook {
    /// How much colour dark tones lose, 0 to 1.
    pub desaturation: f32,
    /// How much bluer they get, 0 to 1.
    pub blue: f32,
    /// What counts as dark: light as bright as this gets half of it. White paper
    /// in the sun is about 1.
    pub below: f32,
}

impl NightLook {
    /// Colours as by day.
    pub const NONE: Self = Self {
        desaturation: 0.0,
        blue: 0.0,
        below: 0.1,
    };

    pub(crate) fn checked(self) -> Self {
        let number = |n: f32, most: f32| {
            if n.is_finite() {
                n.clamp(0.0, most)
            } else {
                0.0
            }
        };
        Self {
            desaturation: number(self.desaturation, 1.0),
            blue: number(self.blue, 1.0),
            below: number(self.below, 100.0).max(1e-3),
        }
    }

    /// For the shader. `dark`: 0 by day, 1 at night.
    pub(crate) fn when(&self, dark: f32) -> [f32; 3] {
        [self.desaturation * dark, self.blue * dark, self.below]
    }
}

impl Default for NightLook {
    fn default() -> Self {
        Self {
            desaturation: 0.5,
            blue: 0.4,
            below: 0.1,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct PostSettings {
    pub bloom: Option<Bloom>,
    /// Factor on the light of glowing surfaces.
    pub emissive: f32,
    pub night: NightLook,
    /// Factor on light maps and ambient cubes.
    pub baked: f32,
}

impl Default for PostSettings {
    fn default() -> Self {
        Self {
            bloom: None,
            emissive: 1.0,
            night: NightLook::default(),
            baked: 1.0,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_look_of_the_night_needs_a_night() {
        let look = NightLook::default();
        assert_eq!(look.when(0.0)[..2], [0.0, 0.0]);
        assert_eq!(look.when(1.0)[..2], [look.desaturation, look.blue]);
        let odd = NightLook {
            desaturation: f32::NAN,
            blue: 7.0,
            below: 0.0,
        };
        let odd = odd.checked();
        assert_eq!((odd.desaturation, odd.blue), (0.0, 1.0));
        assert!(odd.below > 0.0);
    }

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
