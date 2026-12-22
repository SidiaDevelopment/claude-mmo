use bytemuck::{Pod, Zeroable};

/// A colour in **linear** light, components usually 0..=1.
///
/// Use [`Color::srgb`] or [`Color::hex`] for the values a colour picker shows;
/// use [`Color::linear`] only for values that already are linear (glTF factors,
/// light intensities, which may exceed 1).
#[derive(Debug, Clone, Copy, PartialEq, Pod, Zeroable)]
#[repr(C)]
pub struct Color {
    pub r: f32,
    pub g: f32,
    pub b: f32,
    /// Stored but not blended: everything in the 3D scene is drawn opaque.
    pub a: f32,
}

impl Color {
    pub const WHITE: Self = Self::linear(1.0, 1.0, 1.0);
    pub const BLACK: Self = Self::linear(0.0, 0.0, 0.0);

    pub const fn linear(r: f32, g: f32, b: f32) -> Self {
        Self { r, g, b, a: 1.0 }
    }

    /// From sRGB components in 0..=1 (what design tools show, divided by 255).
    pub fn srgb(r: f32, g: f32, b: f32) -> Self {
        Self::linear(srgb_to_linear(r), srgb_to_linear(g), srgb_to_linear(b))
    }

    /// From a web-style hex number: `Color::hex(0xff8800)`.
    pub fn hex(rgb: u32) -> Self {
        let channel = |shift: u32| ((rgb >> shift) & 0xff) as f32 / 255.0;
        Self::srgb(channel(16), channel(8), channel(0))
    }

    /// Multiplies red, green and blue; use it for light intensity.
    pub fn scaled(self, factor: f32) -> Self {
        Self {
            r: self.r * factor,
            g: self.g * factor,
            b: self.b * factor,
            a: self.a,
        }
    }

    pub fn to_array(self) -> [f32; 4] {
        [self.r, self.g, self.b, self.a]
    }
}

pub(crate) fn srgb_to_linear(c: f32) -> f32 {
    if c <= 0.04045 {
        c / 12.92
    } else {
        ((c + 0.055) / 1.055).powf(2.4)
    }
}

pub(crate) fn linear_to_srgb(c: f32) -> f32 {
    if c <= 0.003_130_8 {
        c * 12.92
    } else {
        c.powf(1.0 / 2.4) * 1.055 - 0.055
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hex_decodes_channels_in_order_and_to_linear() {
        let c = Color::hex(0xff8000);
        assert!((c.r - 1.0).abs() < 1e-6);
        assert!((c.g - 0.2158).abs() < 1e-3);
        assert_eq!(c.b, 0.0);
        assert_eq!(c.a, 1.0);
    }
}
