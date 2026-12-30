//! How good the shadows of the sun are.

/// Most shadow maps that the sun can have.
pub(crate) const MOST_CASCADES: usize = 4;

/// Sharpness and range of the sun's shadows; see
/// [`Context::set_shadow_quality`](crate::Context::set_shadow_quality) and
/// `crates/engine/SHADOWS.md`.
///
/// With several cascades there is one shadow map for what is close to the
/// camera, one for a larger area with larger texels, and so on. They cover what
/// the camera sees up to `distance`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ShadowQuality {
    /// Shadow maps, from 1 to 4. With 1 it is a single square around the
    /// camera's target, of the size that
    /// [`Context::set_shadow_radius`](crate::Context::set_shadow_radius) says;
    /// the other distances here are not used then.
    pub cascades: u32,
    /// Texels along one side of each map.
    pub resolution: u32,
    /// Metres from the camera to which the first and sharpest map reaches. The
    /// others grow evenly from there.
    pub first: f32,
    /// Metres from the camera at which shadows end. They fade out before.
    pub distance: f32,
    /// The last map is drawn again only every fourth frame, of three maps every
    /// second, unless the camera or the light turned.
    pub reuse: bool,
    /// What stands still ([`Surroundings`](crate::Surroundings)) is drawn into one map of
    /// the whole place, again only when the light has moved. The other maps are then only
    /// for who moves. For slow graphics cards.
    pub still: bool,
    /// Where there are [`Surroundings`](crate::Surroundings), only this many of the
    /// `cascades` are drawn all the time. What is farther away is looked up in a map of the
    /// whole place as with `still`, but that is drawn in pieces and follows the sun
    /// smoothly; one more map is for who moves there. 0: all are drawn all the time.
    pub live: u32,
}

impl ShadowQuality {
    /// One map without cascades, as it is without any setting: sharp, but it
    /// ends about 40 m from the player.
    pub const SINGLE: Self = Self {
        cascades: 1,
        resolution: 4096,
        first: 16.0,
        distance: 80.0,
        reuse: true,
        still: false,
        live: 0,
    };
    /// Less than half the memory of [`SINGLE`](Self::SINGLE).
    pub const LOW: Self = Self {
        cascades: 3,
        resolution: 1536,
        first: 14.0,
        distance: 100.0,
        reuse: true,
        still: false,
        live: 0,
    };
    /// As much memory as [`SINGLE`](Self::SINGLE).
    pub const MEDIUM: Self = Self {
        cascades: 4,
        resolution: 2048,
        first: 16.0,
        distance: 160.0,
        reuse: true,
        still: false,
        live: 2,
    };
    /// Everything that stands still is worked out once.
    pub const BAKED: Self = Self {
        cascades: 1,
        resolution: 1024,
        first: 16.0,
        distance: 80.0,
        reuse: true,
        still: true,
        live: 0,
    };
    pub const HIGH: Self = Self {
        cascades: 4,
        resolution: 3072,
        first: 16.0,
        distance: 180.0,
        reuse: true,
        still: false,
        live: 2,
    };

    /// Whether what is far away is read from a map of the whole place, if there is one.
    pub(crate) fn keeps_far(&self) -> bool {
        self.live > 0 && self.live < self.cascades && !self.still
    }

    /// How many maps are drawn for the camera. `far`: that of the place is used too.
    pub(crate) fn maps(&self, far: bool) -> u32 {
        if far {
            self.live + 1
        } else {
            self.cascades
        }
    }

    /// Makes usable numbers out of any.
    pub(crate) fn checked(self) -> Self {
        let or = |value: f32, other: f32| if value.is_finite() { value } else { other };
        let first = or(self.first, Self::SINGLE.first).max(1.0);
        Self {
            cascades: self.cascades.clamp(1, MOST_CASCADES as u32),
            resolution: self.resolution.clamp(256, 8192),
            first,
            distance: or(self.distance, Self::SINGLE.distance).max(first + 1.0),
            reuse: self.reuse,
            still: self.still,
            live: self.live,
        }
    }
}

impl Default for ShadowQuality {
    fn default() -> Self {
        Self::SINGLE
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn impossible_numbers_become_usable() {
        for level in [
            ShadowQuality::SINGLE,
            ShadowQuality::LOW,
            ShadowQuality::MEDIUM,
            ShadowQuality::HIGH,
        ] {
            assert_eq!(level.checked(), level);
        }
        let bad = ShadowQuality {
            cascades: 0,
            resolution: 0,
            first: f32::NAN,
            distance: -1.0,
            reuse: false,
            still: false,
            live: 0,
        };
        let good = bad.checked();
        assert_eq!((good.cascades, good.resolution), (1, 256));
        assert!(good.first >= 1.0 && good.distance > good.first);
        let many = ShadowQuality {
            cascades: 9,
            ..ShadowQuality::HIGH
        };
        assert_eq!(many.checked().cascades, 4);
    }
}
